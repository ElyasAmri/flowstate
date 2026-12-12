//! Cross-platform process primitives the engine needs the same answers from
//! on every host: whether a pid is alive, which process a pid names (so a
//! record can outlive the process that made it, issue #279), and how to tear
//! down a spawned shell together with everything it spawned.
//!
//! Unix has one story: a child spawned as the leader of its own process
//! group is killed as a group (`killpg`), and `kill(pid, 0)` probes liveness.
//! Windows has neither process groups in that sense nor signals, so the same
//! two answers come from different machinery: a Job Object (every descendant
//! of an assigned process joins the job, and `TerminateJobObject` ends them
//! all at once) and `OpenProcess` + `GetExitCodeProcess` for liveness. This
//! module owns both so no caller carries its own `#[cfg]` ladder.

use std::io;

use tokio::process::{Child, Command};

/// Build a noninteractive command without allocating a Windows console.
pub fn std_command(program: impl AsRef<std::ffi::OsStr>) -> std::process::Command {
    let command = std::process::Command::new(program);
    #[cfg(windows)]
    let command = {
        use std::os::windows::process::CommandExt;
        let mut command = command;
        command.creation_flags(windows_sys::Win32::System::Threading::CREATE_NO_WINDOW);
        command
    };
    command
}

/// Whether a process with this pid currently exists.
///
/// Unix: signal-0 probe. Only ESRCH means dead; EPERM means the pid exists
/// but belongs to another user. Windows: a queryable handle whose exit code
/// is still `STILL_ACTIVE`; a pid that cannot be opened is dead only on
/// ERROR_INVALID_PARAMETER (no such process), and any other failure (an
/// access-denied open of another user's process) counts as alive: the pid
/// is taken, just not by something this user may inspect. Either way a
/// recycled pid can keep a stale record looking
/// live; callers treat the answer as hygiene, not proof.
#[cfg(unix)]
pub fn pid_is_alive(pid: u32) -> bool {
    if pid > i32::MAX as u32 {
        return false;
    }
    let rc = unsafe { libc::kill(pid as libc::pid_t, 0) };
    !(rc == -1 && io::Error::last_os_error().raw_os_error() == Some(libc::ESRCH))
}

#[cfg(windows)]
pub fn pid_is_alive(pid: u32) -> bool {
    use windows_sys::Win32::Foundation::{
        CloseHandle, GetLastError, ERROR_INVALID_PARAMETER, STILL_ACTIVE,
    };
    use windows_sys::Win32::System::Threading::{
        GetExitCodeProcess, OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION,
    };
    // SAFETY: plain Win32 calls on a handle this function opens and closes.
    unsafe {
        let handle = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
        if handle.is_null() {
            return GetLastError() != ERROR_INVALID_PARAMETER;
        }
        let mut code = 0u32;
        let ok = GetExitCodeProcess(handle, &mut code);
        CloseHandle(handle);
        ok == 0 || code == STILL_ACTIVE as u32
    }
}

/// A process named well enough to be recognised again later: its pid plus
/// the kernel's start time for that pid. A pid alone is recycled; the pair is
/// not in practice, so a record carrying it can be checked across a restart
/// (a background task detached at exit and reattached on resume, issue
/// #279). Serialised into the session's detached-tasks sidecar.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct ProcessIdentity {
    pub pid: u32,
    /// [`pid_start_time`] as read when the record was made.
    pub start: u64,
}

impl ProcessIdentity {
    /// Name the live process `pid`; `None` when it is already gone.
    pub fn of(pid: u32) -> Option<Self> {
        pid_start_time(pid).map(|start| Self { pid, start })
    }

    /// Whether THIS process (not merely some process with this pid) is still
    /// running.
    pub fn is_alive(&self) -> bool {
        pid_start_time(self.pid) == Some(self.start)
    }

    /// Unknown process identity or access failures are not evidence of death.
    pub fn is_confirmed_dead(&self) -> bool {
        match pid_start_time(self.pid) {
            Some(start) => start != self.start,
            // A zombie has exited and only holds its pid until reaped, so it is
            // never THIS process running, even under a subreaper that has not
            // reaped it yet. A signal-0 probe still succeeds on it.
            None => pid_is_zombie(self.pid) || !pid_is_alive(self.pid),
        }
    }
}

#[cfg(target_os = "linux")]
fn pid_is_zombie(pid: u32) -> bool {
    std::fs::read_to_string(format!("/proc/{pid}/stat")).is_ok_and(|stat| {
        stat.rfind(')')
            .and_then(|end| stat[end + 1..].split_ascii_whitespace().next())
            == Some("Z")
    })
}

#[cfg(not(target_os = "linux"))]
fn pid_is_zombie(_pid: u32) -> bool {
    false
}

/// The start time of the live process `pid`, in a platform-specific unit
/// that is stable for the process's lifetime and differs between two
/// processes that reuse a pid: jiffies since boot (Linux), microseconds
/// since the epoch (macOS), or the creation `FILETIME` (Windows). `None` for
/// a pid that is dead, a zombie, or not queryable.
#[cfg(target_os = "linux")]
pub fn pid_start_time(pid: u32) -> Option<u64> {
    let stat = std::fs::read_to_string(format!("/proc/{pid}/stat")).ok()?;
    // The comm field is parenthesised and may itself contain spaces or
    // parens; everything after its closing paren is whitespace-separated,
    // starting with the state (field 3), so starttime (field 22) is at 19.
    let rest = &stat[stat.rfind(')')? + 1..];
    let mut fields = rest.split_ascii_whitespace();
    if fields.next()? == "Z" {
        return None;
    }
    fields.nth(18)?.parse().ok()
}

#[cfg(target_os = "macos")]
pub fn pid_start_time(pid: u32) -> Option<u64> {
    if pid > i32::MAX as u32 {
        return None;
    }
    // SAFETY: a plain proc_pidinfo read into a zeroed, correctly sized
    // struct; the call reports how many bytes it filled.
    let mut info: libc::proc_bsdinfo = unsafe { std::mem::zeroed() };
    let size = std::mem::size_of::<libc::proc_bsdinfo>() as libc::c_int;
    let filled = unsafe {
        libc::proc_pidinfo(
            pid as libc::c_int,
            libc::PROC_PIDTBSDINFO,
            0,
            &mut info as *mut _ as *mut libc::c_void,
            size,
        )
    };
    if filled != size || info.pbi_status == libc::SZOMB {
        return None;
    }
    Some(info.pbi_start_tvsec * 1_000_000 + info.pbi_start_tvusec)
}

#[cfg(windows)]
pub fn pid_start_time(pid: u32) -> Option<u64> {
    windows_identity::start_time_with(windows_handle_start_time(pid), || {
        windows_identity::snapshot_start_time(pid)
    })
}

#[cfg(windows)]
fn windows_handle_start_time(pid: u32) -> Result<Option<u64>, ()> {
    use windows_sys::Win32::Foundation::{
        CloseHandle, GetLastError, ERROR_INVALID_PARAMETER, FILETIME, STILL_ACTIVE,
    };
    use windows_sys::Win32::System::Threading::{
        GetExitCodeProcess, GetProcessTimes, OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION,
    };
    // SAFETY: plain Win32 calls on a handle this function opens and closes;
    // the FILETIME outputs are plain data.
    unsafe {
        let handle = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
        if handle.is_null() {
            return if GetLastError() == ERROR_INVALID_PARAMETER {
                Ok(None)
            } else {
                Err(())
            };
        }
        let mut creation: FILETIME = std::mem::zeroed();
        let mut exit: FILETIME = std::mem::zeroed();
        let mut kernel: FILETIME = std::mem::zeroed();
        let mut user: FILETIME = std::mem::zeroed();
        let timed = GetProcessTimes(handle, &mut creation, &mut exit, &mut kernel, &mut user);
        // An exited process whose handle someone still holds stays openable;
        // only a running one counts.
        let mut code = 0u32;
        let queried = GetExitCodeProcess(handle, &mut code) != 0;
        CloseHandle(handle);
        if queried && code != STILL_ACTIVE as u32 {
            return Ok(None);
        }
        if timed == 0 || !queried {
            return Err(());
        }
        Ok(Some(
            (u64::from(creation.dwHighDateTime) << 32) | u64::from(creation.dwLowDateTime),
        ))
    }
}

#[cfg(windows)]
mod windows_identity {
    use windows_sys::Wdk::System::SystemInformation::{
        NtQuerySystemInformation, SystemProcessInformation,
    };
    use windows_sys::Win32::Foundation::STATUS_INFO_LENGTH_MISMATCH;
    use windows_sys::Win32::System::WindowsProgramming::SYSTEM_PROCESS_INFORMATION;

    const HEADER_SIZE: usize = std::mem::size_of::<SYSTEM_PROCESS_INFORMATION>();
    const PID_OFFSET: usize = std::mem::offset_of!(SYSTEM_PROCESS_INFORMATION, UniqueProcessId);
    // The SDK hides CreateTime in Reserved1. The native layout is:
    // WorkingSetPrivateSize (8), HardFaultCount (4), NumberOfThreadsHighWatermark
    // (4), CycleTime (8), CreateTime (8), UserTime (8), KernelTime (8).
    // CreateTime is the same 100ns-since-1601 kernel value as GetProcessTimes,
    // not a wall-clock estimate or a conversion through milliseconds.
    const CREATE_OFFSET: usize = std::mem::offset_of!(SYSTEM_PROCESS_INFORMATION, Reserved1) + 24;
    const MAX_BYTES: usize = 16 * 1024 * 1024;

    pub(super) fn start_time_with(
        handle: Result<Option<u64>, ()>,
        snapshot: impl FnOnce() -> Option<u64>,
    ) -> Option<u64> {
        // A definitively exited handle must not be resurrected by a snapshot.
        handle.unwrap_or_else(|()| snapshot())
    }

    pub(super) fn snapshot_start_time(pid: u32) -> Option<u64> {
        query_start_time(pid, |buffer, returned| {
            // SAFETY: initialized, 8-byte-aligned writable storage; the length
            // is bounded below u32::MAX and the API retains no pointers.
            unsafe {
                NtQuerySystemInformation(
                    SystemProcessInformation,
                    buffer.as_mut_ptr().cast(),
                    std::mem::size_of_val(buffer) as u32,
                    returned,
                )
            }
        })
    }

    fn query_start_time(
        pid: u32,
        mut query: impl FnMut(&mut [u64], &mut u32) -> i32,
    ) -> Option<u64> {
        let mut bytes = 64 * 1024;
        // Processes/threads can appear between sizing and filling the buffer.
        // Bound both allocation and retries rather than looping indefinitely.
        for _ in 0..8 {
            if bytes > MAX_BYTES {
                return None;
            }
            let mut buffer = Vec::<u64>::new();
            let words = bytes.div_ceil(8);
            buffer.try_reserve_exact(words).ok()?;
            buffer.resize(words, 0);
            let mut returned = 0;
            let status = query(&mut buffer, &mut returned);
            if status == STATUS_INFO_LENGTH_MISMATCH {
                bytes = (returned as usize).max(bytes * 2);
                continue;
            }
            if status < 0 || returned as usize > std::mem::size_of_val(buffer.as_slice()) {
                return None;
            }
            // SAFETY: every byte in the u64 storage is initialized, and the
            // returned length has been checked against its allocation.
            let snapshot = unsafe {
                std::slice::from_raw_parts(buffer.as_ptr().cast::<u8>(), returned as usize)
            };
            return parse_start_time(snapshot, pid);
        }
        None
    }

    fn parse_start_time(mut snapshot: &[u8], pid: u32) -> Option<u64> {
        loop {
            let header = snapshot.get(..HEADER_SIZE)?;
            let next = u32::from_ne_bytes(header[..4].try_into().ok()?) as usize;
            if next != 0
                && (next < HEADER_SIZE
                    || !next.is_multiple_of(8)
                    || next > snapshot.len() - HEADER_SIZE)
            {
                return None;
            }
            let observed = usize::from_ne_bytes(
                header[PID_OFFSET..PID_OFFSET + size_of::<usize>()]
                    .try_into()
                    .ok()?,
            );
            if observed == pid as usize {
                let start =
                    i64::from_ne_bytes(header[CREATE_OFFSET..CREATE_OFFSET + 8].try_into().ok()?);
                // Idle/synthetic or redacted entries are not identity evidence.
                return (pid != 0 && start > 0).then_some(start as u64);
            }
            if next == 0 {
                return None;
            }
            snapshot = snapshot.get(next..)?;
        }
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        fn entry(pid: u32, start: i64, next: u32) -> Vec<u8> {
            let mut bytes = vec![0; HEADER_SIZE];
            bytes[..4].copy_from_slice(&next.to_ne_bytes());
            bytes[PID_OFFSET..PID_OFFSET + size_of::<usize>()]
                .copy_from_slice(&(pid as usize).to_ne_bytes());
            bytes[CREATE_OFFSET..CREATE_OFFSET + 8].copy_from_slice(&start.to_ne_bytes());
            bytes
        }

        #[test]
        fn handle_success_and_exit_skip_fallback_but_failure_uses_it() {
            assert_eq!(
                start_time_with(Ok(Some(123)), || panic!("snapshot")),
                Some(123)
            );
            assert_eq!(start_time_with(Ok(None), || panic!("snapshot")), None);
            // PID zero is reserved; ERROR_INVALID_PARAMETER is conclusive, not
            // a reason to enumerate every process for each dead session owner.
            assert_eq!(super::super::windows_handle_start_time(0), Ok(None));
            let snapshot = entry(42, 456, 0);
            assert_eq!(
                start_time_with(Err(()), || parse_start_time(&snapshot, 42)),
                Some(456)
            );
            assert_eq!(start_time_with(Err(()), || None), None);
        }

        #[test]
        fn snapshot_preserves_exact_identity_and_walks_entries() {
            let start = 134_000_000_123_456_789;
            let mut snapshot = entry(41, 123, HEADER_SIZE as u32);
            snapshot.extend(entry(42, start, 0));
            assert_eq!(parse_start_time(&snapshot, 42), Some(start as u64));
            assert_ne!(parse_start_time(&snapshot, 42), Some(start as u64 + 1));
            assert_eq!(parse_start_time(&snapshot, 43), None);
        }

        #[test]
        fn malformed_or_redacted_snapshot_has_no_identity() {
            assert_eq!(parse_start_time(&[], 42), None);
            assert_eq!(
                parse_start_time(&entry(42, 123, 0)[..HEADER_SIZE - 1], 42),
                None
            );
            for next in [1, HEADER_SIZE as u32, u32::MAX] {
                assert_eq!(parse_start_time(&entry(42, 123, next), 42), None);
            }
            let mut truncated_next = entry(42, 123, HEADER_SIZE as u32);
            truncated_next.extend([0; 8]);
            assert_eq!(parse_start_time(&truncated_next, 42), None);
            for start in [0, -1] {
                assert_eq!(parse_start_time(&entry(42, start, 0), 42), None);
            }
            assert_eq!(parse_start_time(&entry(0, 123, 0), 0), None);
        }

        #[test]
        fn snapshot_query_retries_growth_and_bounds_failures() {
            let mut calls = 0;
            let result = query_start_time(42, |buffer, returned| {
                calls += 1;
                if calls == 1 {
                    *returned = 128 * 1024;
                    return STATUS_INFO_LENGTH_MISMATCH;
                }
                let entry = entry(42, 123, 0);
                for (word, bytes) in buffer.iter_mut().zip(entry.as_chunks::<8>().0) {
                    *word = u64::from_ne_bytes(*bytes);
                }
                *returned = entry.len() as u32;
                0
            });
            assert_eq!(result, Some(123));
            assert_eq!(calls, 2);
            assert_eq!(query_start_time(42, |_, _| -1), None);
            assert_eq!(
                query_start_time(42, |_, n| {
                    *n = u32::MAX;
                    0
                }),
                None
            );
            assert_eq!(
                query_start_time(42, |_, n| {
                    *n = u32::MAX;
                    STATUS_INFO_LENGTH_MISMATCH
                }),
                None
            );
            let mut calls = 0;
            assert_eq!(
                query_start_time(42, |_, _| {
                    calls += 1;
                    STATUS_INFO_LENGTH_MISMATCH
                }),
                None
            );
            assert_eq!(calls, 8);
        }

        #[test]
        fn native_snapshot_matches_handle_creation_filetime() {
            let pid = std::process::id();
            let handle = super::super::windows_handle_start_time(pid)
                .unwrap()
                .unwrap();
            assert_eq!(snapshot_start_time(pid), Some(handle));
        }
    }
}

/// Hosts without a start-time source fall back to liveness alone: the
/// identity check degrades to `pid_is_alive`.
#[cfg(not(any(target_os = "linux", target_os = "macos", windows)))]
pub fn pid_start_time(pid: u32) -> Option<u64> {
    pid_is_alive(pid).then_some(0)
}

/// Tear down the process tree led by `pid` without a handle to it: the tree
/// a reattached background task belongs to (issue #279). On unix the leader
/// heads its own process group (see [`ProcessTree::spawn`]), so the signal
/// goes to the group: `SIGTERM`, or `SIGKILL` with `force`. Windows has no
/// graceful signal; the leader and every descendant in the parent-pid tree
/// are terminated outright either way.
pub fn signal_pid_tree(pid: u32, force: bool) {
    #[cfg(unix)]
    {
        let signal = if force { libc::SIGKILL } else { libc::SIGTERM };
        // SAFETY: plain signals to a pid/pgid the caller recorded at spawn.
        unsafe {
            libc::killpg(pid as libc::pid_t, signal);
            libc::kill(pid as libc::pid_t, signal);
        }
    }
    #[cfg(windows)]
    {
        let _ = force;
        let mut pids = windows::descendants(pid);
        pids.push(pid);
        windows::terminate_pids(&pids);
    }
}

/// The shell that runs scripts written for `sh`: `sh` itself on unix; on
/// Windows a discovered bash (Git for Windows, whose `usr\bin` is not on
/// PATH by default; MSYS2; any `bash.exe` on PATH) or WSL's launcher.
pub enum PosixShell {
    /// A native shell invoked as `<program> -c <script>`.
    Sh(std::path::PathBuf),
    /// `wsl.exe bash -c <script>`: WSL when Windows has no native bash.
    Wsl,
}

impl PosixShell {
    /// A command that runs `script` under this shell.
    pub fn command(&self, script: &str) -> std::process::Command {
        match self {
            Self::Sh(program) => {
                let mut c = std::process::Command::new(program);
                c.args(["-c", script]);
                c
            }
            Self::Wsl => {
                let mut c = std::process::Command::new("wsl.exe");
                c.args(["bash", "-c", script]);
                c
            }
        }
    }

    /// The program name, for messages.
    pub fn program(&self) -> String {
        match self {
            Self::Sh(p) => p.display().to_string(),
            Self::Wsl => "wsl.exe".to_string(),
        }
    }
}

/// The host's POSIX shell, resolved once. `None` only on a Windows host with
/// neither a bash.exe nor WSL; callers then say so rather than substituting
/// PowerShell for an sh script.
pub fn posix_shell() -> Option<&'static PosixShell> {
    static SHELL: std::sync::OnceLock<Option<PosixShell>> = std::sync::OnceLock::new();
    SHELL.get_or_init(find_posix_shell).as_ref()
}

#[cfg(not(windows))]
fn find_posix_shell() -> Option<PosixShell> {
    Some(PosixShell::Sh(std::path::PathBuf::from("sh")))
}

#[cfg(windows)]
fn find_posix_shell() -> Option<PosixShell> {
    let mut candidates: Vec<std::path::PathBuf> = Vec::new();
    for root in ["ProgramFiles", "ProgramFiles(x86)", "LocalAppData"] {
        if let Some(base) = std::env::var_os(root) {
            let base = std::path::PathBuf::from(base);
            candidates.push(base.join("Git").join("usr").join("bin").join("bash.exe"));
            candidates.push(base.join("Git").join("bin").join("bash.exe"));
            candidates.push(
                base.join("Programs")
                    .join("Git")
                    .join("usr")
                    .join("bin")
                    .join("bash.exe"),
            );
        }
    }
    for root in ["C:\\msys64", "C:\\msys32"] {
        candidates.push(
            std::path::PathBuf::from(root)
                .join("usr")
                .join("bin")
                .join("bash.exe"),
        );
    }
    if let Some(path) = std::env::var_os("PATH") {
        candidates.extend(std::env::split_paths(&path).map(|d| d.join("bash.exe")));
    }
    if let Some(found) = candidates.into_iter().find(|p| p.is_file()) {
        return Some(PosixShell::Sh(found));
    }
    // `wsl.exe` ships with Windows even when no distro is installed, in
    // which case it prints setup help instead of running bash; only a
    // launcher that can actually run a command counts.
    let wsl_runs = std::env::var_os("PATH")
        .is_some_and(|path| std::env::split_paths(&path).any(|d| d.join("wsl.exe").is_file()))
        && std::process::Command::new("wsl.exe")
            .args(["-e", "bash", "-c", "exit 0"])
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .status()
            .is_ok_and(|s| s.success());
    wsl_runs.then_some(PosixShell::Wsl)
}

/// A spawned child that leads its own process tree, plus the handle that
/// tears the whole tree down.
///
/// Derefs to the tokio [`Child`], so callers wait on it, take its pipes and
/// read its pid exactly as before; the only new verbs are [`terminate`] and
/// [`kill`], which reach every descendant rather than the leader alone.
///
/// On Windows the tree is a Job Object the child is assigned to right after
/// spawn. With `kill_on_drop` the job carries `KILL_ON_JOB_CLOSE`, so
/// dropping this value (the future was abandoned, the turn was cancelled)
/// takes the whole tree with it, which is the Windows spelling of tokio's
/// `kill_on_drop` plus the group leadership unix gets from `process_group`.
/// Without it the job only groups: a detached background task outlives the
/// handle by design and is torn down only through [`terminate`]. An explicit
/// teardown also walks the parent-pid tree and terminates each descendant,
/// the backstop for shells whose children escape the job (the Store build of
/// pwsh does that).
///
/// [`terminate`]: ProcessTree::terminate
/// [`kill`]: ProcessTree::kill
pub struct ProcessTree {
    child: Child,
    #[cfg(windows)]
    job: Option<windows::Job>,
}

impl ProcessTree {
    /// Spawn `cmd` as the leader of a fresh process tree. `kill_on_drop`
    /// maps onto tokio's flag (the leader dies with this value) and, on
    /// Windows, onto the job's kill-on-close limit (so do its descendants).
    pub fn spawn(cmd: &mut Command, kill_on_drop: bool) -> io::Result<Self> {
        cmd.kill_on_drop(kill_on_drop);
        #[cfg(unix)]
        {
            // New process group whose leader pgid equals the child pid, so a
            // later killpg(child_pid) reaches the shell and everything it
            // spawned.
            cmd.process_group(0);
        }
        #[cfg(windows)]
        {
            use windows_sys::Win32::System::Threading::{
                CREATE_NEW_PROCESS_GROUP, CREATE_NO_WINDOW,
            };

            // Tool processes are noninteractive: isolate signals without opening
            // a console when the host is a Windows GUI application.
            cmd.creation_flags(CREATE_NEW_PROCESS_GROUP | CREATE_NO_WINDOW);
        }
        let child = cmd.spawn()?;
        #[cfg(windows)]
        let job = windows::Job::adopt(&child, kill_on_drop);
        Ok(Self {
            child,
            #[cfg(windows)]
            job,
        })
    }

    /// Ask the whole tree to stop, then make sure of it and reap the leader:
    /// `SIGTERM` to the group on unix (a server gets to flush), a hard job
    /// termination on Windows (which has no graceful signal to send), and
    /// `start_kill` on the leader either way as the belt-and-braces fallback.
    pub async fn terminate(&mut self) {
        #[cfg(unix)]
        self.signal_group(libc::SIGTERM);
        #[cfg(windows)]
        self.terminate_job();
        let _ = self.child.start_kill();
        let _ = self.child.wait().await;
    }

    /// Kill the whole tree outright (`SIGKILL` to the group on unix) and reap
    /// the leader.
    pub async fn kill(&mut self) {
        #[cfg(unix)]
        self.signal_group(libc::SIGKILL);
        #[cfg(windows)]
        self.terminate_job();
        let _ = self.child.start_kill();
        let _ = self.child.wait().await;
    }

    /// Stop a host before a synchronous filesystem operation releases its cwd.
    pub fn kill_and_wait(&mut self) -> io::Result<()> {
        #[cfg(unix)]
        self.signal_group(libc::SIGKILL);
        #[cfg(windows)]
        self.terminate_job();
        self.child.start_kill()?;
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
        loop {
            if self.child.try_wait()?.is_some() {
                return Ok(());
            }
            if std::time::Instant::now() >= deadline {
                return Err(io::Error::new(
                    io::ErrorKind::TimedOut,
                    "process did not stop",
                ));
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
    }

    /// Let the tree outlive this process: undo the kill-on-drop arrangement
    /// `spawn` made (the job's kill-on-close limit on Windows, tokio's drop
    /// kill of the leader elsewhere) and forget the leader instead of
    /// reaping it. Nothing is signalled. Used at exit for a run the user
    /// asked to keep (`tui.detach_tasks_on_exit`); the pipes this process
    /// holds still close with it, so a child that keeps writing to them may
    /// end on its own.
    pub fn detach(self) {
        #[cfg(windows)]
        if let Some(job) = &self.job {
            job.release();
        }
        std::mem::forget(self.child);
    }

    #[cfg(unix)]
    fn signal_group(&self, signal: libc::c_int) {
        if let Some(pid) = self.child.id() {
            // SAFETY: plain killpg on the group the child leads (pid == pgid,
            // see `spawn`); the pid comes from a live handle this value owns.
            unsafe {
                libc::killpg(pid as libc::pid_t, signal);
            }
        }
    }

    #[cfg(windows)]
    fn terminate_job(&self) {
        // The job catches everything that inherited it. Packaged (MSIX /
        // Store) shells are the exception: the Store build of pwsh spawns
        // its children outside the job it was assigned to, so the parent-pid
        // walk below is what reaches THEIR descendants. Snapshot first: once
        // the leader is gone its children are reparented and the links are
        // lost.
        let descendants = self
            .child
            .id()
            .map(windows::descendants)
            .unwrap_or_default();
        if let Some(job) = &self.job {
            job.terminate();
        }
        windows::terminate_pids(&descendants);
    }
}

impl std::ops::Deref for ProcessTree {
    type Target = Child;
    fn deref(&self) -> &Child {
        &self.child
    }
}

impl std::ops::DerefMut for ProcessTree {
    fn deref_mut(&mut self) -> &mut Child {
        &mut self.child
    }
}

#[cfg(windows)]
mod windows {
    use std::os::windows::io::RawHandle;

    use windows_sys::Win32::Foundation::{CloseHandle, HANDLE, INVALID_HANDLE_VALUE};
    use windows_sys::Win32::System::Diagnostics::ToolHelp::{
        CreateToolhelp32Snapshot, Process32FirstW, Process32NextW, PROCESSENTRY32W,
        TH32CS_SNAPPROCESS,
    };
    use windows_sys::Win32::System::JobObjects::{
        AssignProcessToJobObject, CreateJobObjectW, JobObjectExtendedLimitInformation,
        SetInformationJobObject, TerminateJobObject, JOBOBJECT_EXTENDED_LIMIT_INFORMATION,
        JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE,
    };
    use windows_sys::Win32::System::Threading::{OpenProcess, TerminateProcess, PROCESS_TERMINATE};

    /// Every live process below `root` in the parent-pid tree, nearest first.
    /// Best-effort textual lineage (the same walk `taskkill /T` does): a
    /// reparented orphan is invisible, and a recycled parent pid could in
    /// theory adopt a stranger. The job is the primary mechanism; this is the
    /// backstop for shells whose children escape it.
    pub(super) fn descendants(root: u32) -> Vec<u32> {
        let mut parents: Vec<(u32, u32)> = Vec::new();
        // SAFETY: a snapshot handle owned and closed here; the entry struct
        // is sized before the first read as the API requires.
        unsafe {
            let snap = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0);
            if snap == INVALID_HANDLE_VALUE {
                return Vec::new();
            }
            let mut entry: PROCESSENTRY32W = std::mem::zeroed();
            entry.dwSize = std::mem::size_of::<PROCESSENTRY32W>() as u32;
            if Process32FirstW(snap, &mut entry) != 0 {
                loop {
                    parents.push((entry.th32ProcessID, entry.th32ParentProcessID));
                    if Process32NextW(snap, &mut entry) == 0 {
                        break;
                    }
                }
            }
            CloseHandle(snap);
        }
        let mut out = Vec::new();
        let mut frontier = vec![root];
        while let Some(parent) = frontier.pop() {
            for &(pid, ppid) in &parents {
                if ppid == parent && pid != root && !out.contains(&pid) {
                    out.push(pid);
                    frontier.push(pid);
                }
            }
        }
        out
    }

    /// Terminate each pid that can be opened for termination.
    pub(super) fn terminate_pids(pids: &[u32]) {
        for &pid in pids {
            // SAFETY: plain Win32 calls on a handle opened and closed here.
            unsafe {
                let handle = OpenProcess(PROCESS_TERMINATE, 0, pid);
                if handle.is_null() {
                    continue;
                }
                TerminateProcess(handle, 1);
                CloseHandle(handle);
            }
        }
    }

    /// An owned Job Object handle. Closing it (drop) ends every process in
    /// the job when it was created with the kill-on-close limit.
    pub(super) struct Job(HANDLE);

    // SAFETY: a job handle is a plain kernel object reference with no thread
    // affinity; it is used from the spawning task and the watcher task alike.
    unsafe impl Send for Job {}
    unsafe impl Sync for Job {}

    impl Job {
        /// Create a job and put `child` in it. Best-effort: `None` when the
        /// job cannot be created or the child cannot be assigned (a host that
        /// forbids nesting the harness's own job), in which case the caller
        /// falls back to killing the leader alone. The assignment happens
        /// right after spawn rather than under `CREATE_SUSPENDED` (std gives
        /// no thread handle to resume); the shell takes far longer to start
        /// than the gap, so nothing escapes in practice.
        pub(super) fn adopt(child: &tokio::process::Child, kill_on_close: bool) -> Option<Self> {
            let process = child.raw_handle()?;
            // SAFETY: plain Win32 calls; every handle used is either freshly
            // created here (and closed on failure) or borrowed from a live
            // child.
            unsafe {
                let job = CreateJobObjectW(std::ptr::null(), std::ptr::null());
                if job.is_null() {
                    tracing::debug!(target: "maestro_engine::process", "CreateJobObject failed: {}", std::io::Error::last_os_error());
                    return None;
                }
                let job = Job(job);
                if kill_on_close {
                    let mut info: JOBOBJECT_EXTENDED_LIMIT_INFORMATION = std::mem::zeroed();
                    info.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
                    let ok = SetInformationJobObject(
                        job.0,
                        JobObjectExtendedLimitInformation,
                        &info as *const _ as *const std::ffi::c_void,
                        std::mem::size_of::<JOBOBJECT_EXTENDED_LIMIT_INFORMATION>() as u32,
                    );
                    if ok == 0 {
                        tracing::debug!(target: "maestro_engine::process", "SetInformationJobObject failed: {}", std::io::Error::last_os_error());
                        return None;
                    }
                }
                if AssignProcessToJobObject(job.0, process as RawHandle as HANDLE) == 0 {
                    tracing::debug!(target: "maestro_engine::process", "AssignProcessToJobObject failed: {}", std::io::Error::last_os_error());
                    return None;
                }
                Some(job)
            }
        }

        /// End every process in the job.
        pub(super) fn terminate(&self) {
            // SAFETY: the handle is owned and open until drop.
            unsafe {
                TerminateJobObject(self.0, 1);
            }
        }

        /// Clear the kill-on-close limit so closing the handle (drop, or
        /// process exit) leaves the job's processes running. Best-effort:
        /// a failure is logged and the limit stays.
        pub(super) fn release(&self) {
            // SAFETY: plain Win32 call on the owned, open handle; the info
            // struct is fully initialised (zeroed, no limit flags).
            unsafe {
                let info: JOBOBJECT_EXTENDED_LIMIT_INFORMATION = std::mem::zeroed();
                let ok = SetInformationJobObject(
                    self.0,
                    JobObjectExtendedLimitInformation,
                    &info as *const _ as *const std::ffi::c_void,
                    std::mem::size_of::<JOBOBJECT_EXTENDED_LIMIT_INFORMATION>() as u32,
                );
                if ok == 0 {
                    tracing::debug!(target: "maestro_engine::process", "SetInformationJobObject (release) failed: {}", std::io::Error::last_os_error());
                }
            }
        }
    }

    impl Drop for Job {
        fn drop(&mut self) {
            // SAFETY: owned handle, closed exactly once.
            unsafe {
                CloseHandle(self.0);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn own_pid_is_alive_and_impossible_one_is_not() {
        assert!(pid_is_alive(std::process::id()));
        // Far above any platform's pid range (Windows pids are multiples of
        // 4 well below this; unix caps at PID_MAX).
        assert!(!pid_is_alive(u32::MAX - 1));
    }

    #[test]
    fn exited_child_is_dead_while_its_handle_is_still_held() {
        // A finished child whose `Child` (and, on Windows, whose process
        // handle) is still held: openable, but not running.
        #[cfg(windows)]
        let mut cmd = std::process::Command::new("cmd");
        #[cfg(windows)]
        cmd.args(["/C", "exit 0"]);
        #[cfg(not(windows))]
        let mut cmd = std::process::Command::new("true");
        let mut child = cmd.spawn().expect("spawn child");
        let pid = child.id();
        child.wait().expect("wait child");
        assert!(!pid_is_alive(pid));
        drop(child);
        assert!(!pid_is_alive(pid));
    }

    #[cfg(windows)]
    #[tokio::test]
    async fn shell_tree_has_no_console_and_preserves_output() {
        for kill_on_drop in [true, false] {
            let mut cmd = Command::new(crate::shell::windows_shell());
            cmd.args([
                "-NoProfile",
                "-NonInteractive",
                "-Command",
                "Add-Type -Name ConsoleProbe -Namespace Test -MemberDefinition \
                 '[System.Runtime.InteropServices.DllImport(\"kernel32.dll\")] public static extern System.IntPtr GetConsoleWindow();'; \
                 if ([Test.ConsoleProbe]::GetConsoleWindow() -ne [IntPtr]::Zero) { exit 42 }; \
                 [Console]::Out.Write('stdout'); [Console]::Error.Write('stderr')",
            ])
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::piped());
            let tree = ProcessTree::spawn(&mut cmd, kill_on_drop).expect("spawn shell");
            let output = tree.child.wait_with_output().await.expect("shell output");
            assert!(output.status.success(), "{output:?}");
            assert_eq!(output.stdout, b"stdout");
            assert_eq!(output.stderr, b"stderr");
        }
    }

    #[tokio::test]
    async fn terminate_reaps_leader_and_its_descendants() {
        // A shell that starts a long-lived grandchild, records its pid, then
        // waits on it. The grandchild would outlive a leader-only kill; the
        // tree kill must take it too, and both pids must read dead after.
        let dir = tempfile::tempdir().unwrap();
        let pid_file = dir.path().join("grandchild.pid");
        let mut cmd = if cfg!(windows) {
            let mut c = Command::new("pwsh");
            c.args([
                "-NoProfile",
                "-NonInteractive",
                "-Command",
                &format!(
                    "$p = Start-Process ping -ArgumentList '-n 60 127.0.0.1' -PassThru \
                     -WindowStyle Hidden; [IO.File]::WriteAllText('{}', [string]$p.Id); \
                     $p.WaitForExit()",
                    pid_file.display()
                ),
            ]);
            c
        } else {
            let mut c = Command::new("sh");
            c.args([
                "-c",
                &format!("sleep 60 & echo $! > '{}'; wait", pid_file.display()),
            ]);
            c
        };
        cmd.stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null());
        let mut tree = ProcessTree::spawn(&mut cmd, true).expect("spawn");
        let pid = tree.id().expect("pid");
        assert!(pid_is_alive(pid));
        let grandchild = {
            let deadline = std::time::Instant::now() + std::time::Duration::from_secs(20);
            loop {
                if let Some(p) = std::fs::read_to_string(&pid_file)
                    .ok()
                    .and_then(|s| s.trim().parse::<u32>().ok())
                {
                    break p;
                }
                assert!(
                    std::time::Instant::now() < deadline,
                    "grandchild never started"
                );
                tokio::time::sleep(std::time::Duration::from_millis(50)).await;
            }
        };
        assert!(pid_is_alive(grandchild));
        tree.terminate().await;
        assert!(!pid_is_alive(pid), "leader must be reaped");
        // Termination is asynchronous for the descendants; give it a moment.
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
        while pid_is_alive(grandchild) && std::time::Instant::now() < deadline {
            tokio::time::sleep(std::time::Duration::from_millis(50)).await;
        }
        assert!(
            !pid_is_alive(grandchild),
            "grandchild must die with the tree"
        );
    }

    #[test]
    fn identity_names_live_process_and_notices_it_end() {
        let me = ProcessIdentity::of(std::process::id()).expect("own identity");
        assert!(me.is_alive());
        assert_eq!(pid_start_time(u32::MAX - 1), None);

        let mut cmd = if cfg!(windows) {
            let mut c = std::process::Command::new("ping");
            c.args(["-n", "60", "127.0.0.1"]);
            c
        } else {
            let mut c = std::process::Command::new("sleep");
            c.arg("60");
            c
        };
        cmd.stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null());
        let mut child = cmd.spawn().expect("spawn sleeper");
        let identity = ProcessIdentity::of(child.id()).expect("sleeper identity");
        assert!(identity.is_alive());
        // A different start time with the same pid is another process.
        let stranger = ProcessIdentity {
            pid: identity.pid,
            start: identity.start.wrapping_add(1),
        };
        assert!(!stranger.is_alive());
        child.kill().expect("kill sleeper");
        child.wait().expect("reap sleeper");
        assert!(!identity.is_alive(), "a reaped process must read dead");
    }

    #[test]
    fn signal_pid_tree_ends_process_by_pid_alone() {
        let mut cmd = if cfg!(windows) {
            let mut c = std::process::Command::new("ping");
            c.args(["-n", "60", "127.0.0.1"]);
            c
        } else {
            let mut c = std::process::Command::new("sleep");
            c.arg("60");
            c
        };
        cmd.stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null());
        #[cfg(unix)]
        {
            use std::os::unix::process::CommandExt;
            cmd.process_group(0);
        }
        let mut child = cmd.spawn().expect("spawn sleeper");
        let pid = child.id();
        signal_pid_tree(pid, true);
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
        loop {
            if let Ok(Some(_)) = child.try_wait() {
                break;
            }
            assert!(
                std::time::Instant::now() < deadline,
                "sleeper {pid} survived signal_pid_tree"
            );
            std::thread::sleep(std::time::Duration::from_millis(50));
        }
    }

    #[tokio::test]
    async fn detach_releases_kill_on_drop_tree() {
        // Spawned to die on drop (the foreground shell's arrangement), then
        // detached: the leader must survive the handle going away. Cleaned
        // up by pid afterwards, since nothing else holds it.
        let mut cmd = if cfg!(windows) {
            let mut c = Command::new("ping");
            c.args(["-n", "60", "127.0.0.1"]);
            c
        } else {
            let mut c = Command::new("sleep");
            c.arg("60");
            c
        };
        cmd.stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null());
        let tree = ProcessTree::spawn(&mut cmd, true).expect("spawn");
        let pid = tree.id().expect("pid");
        tree.detach();
        tokio::time::sleep(std::time::Duration::from_millis(300)).await;
        let alive = pid_is_alive(pid);
        #[cfg(windows)]
        windows::terminate_pids(&[pid]);
        #[cfg(unix)]
        // SAFETY: plain kill of a pid this test spawned moments ago.
        unsafe {
            libc::kill(pid as libc::pid_t, libc::SIGKILL);
        }
        assert!(alive, "detached leader {pid} died with its handle");
    }
}
