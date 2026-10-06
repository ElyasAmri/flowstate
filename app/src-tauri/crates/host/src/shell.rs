//! Host interpreter selection.

#[cfg(windows)]
use std::{os::windows::process::CommandExt, process::Stdio, sync::OnceLock};

/// The Windows shell executable to use, detected once: prefer PowerShell 7+
/// (`pwsh`) when installed, falling back to the built-in Windows PowerShell 5.1
/// (`powershell`). pwsh 7 is a better default (it supports the `&&`/`||`
/// pipeline operators and honors `$ErrorActionPreference='Stop'` for native-exe
/// exits), so the tool description and execution both key off this.
///
/// Detection spawns `pwsh` once with a no-op command; the result is cached for
/// the process. Called from the synchronous `description()` at startup, so the
/// detection cost is paid before any turn runs.
#[cfg(windows)]
pub fn windows_shell() -> &'static str {
    static SHELL: OnceLock<&'static str> = OnceLock::new();
    SHELL.get_or_init(|| {
        let ok = std::process::Command::new("pwsh")
            .creation_flags(windows_sys::Win32::System::Threading::CREATE_NO_WINDOW)
            .arg("-NoProfile")
            .arg("-NoLogo")
            .arg("-Command")
            .arg("exit 0")
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .map(|s| s.success())
            .unwrap_or(false);
        if ok {
            "pwsh"
        } else {
            "powershell"
        }
    })
}
