//! Lazy, main-worktree-only rendezvous for the Tauri surface.
use crate::process::ProcessIdentity;
use std::fs::{File, OpenOptions};
use std::io;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Worktree(PathBuf);

impl Worktree {
    pub fn from_launch_dir(cwd: &Path) -> io::Result<Self> {
        let (tree, supported) = Self::resolve(cwd)?;
        if !supported {
            return Err(io::Error::other(
                "Tauri control is unsupported for linked Git worktrees",
            ));
        }
        Ok(tree)
    }

    fn resolve(cwd: &Path) -> io::Result<(Self, bool)> {
        let output = std::process::Command::new("git")
            .args([
                "rev-parse",
                "--path-format=absolute",
                "--show-toplevel",
                "--absolute-git-dir",
                "--git-common-dir",
            ])
            .current_dir(cwd)
            .env_remove("GIT_DIR")
            .env_remove("GIT_WORK_TREE")
            .env_remove("GIT_COMMON_DIR")
            .output()?;
        let text = String::from_utf8_lossy(&output.stdout);
        let paths: Vec<_> = text.lines().collect();
        if !output.status.success() || paths.len() != 3 {
            return Err(io::Error::other(
                "Tauri control is unsupported outside a main Git worktree",
            ));
        }
        let git = std::fs::canonicalize(paths[1])?;
        let common = std::fs::canonicalize(paths[2])?;
        Ok((Self(common.join("maestro-tauri")), git == common))
    }

    fn prepare(&self) -> io::Result<()> {
        std::fs::create_dir_all(&self.0)?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&self.0, std::fs::Permissions::from_mode(0o700))?;
        }
        Ok(())
    }

    fn lock(&self) -> io::Result<File> {
        self.prepare()?;
        OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .open(self.0.join("owner.lock"))
    }

    pub fn advertise(&self) -> io::Result<Advertisement> {
        self.advertise_status("app-")
    }

    fn advertise_status(&self, prefix: &str) -> io::Result<Advertisement> {
        self.prepare()?;
        let process = identity()?;
        let path = self
            .0
            .join(format!("{prefix}{}-{}.json", process.pid, process.start));
        write_json(&path, &process)?;
        Ok(Advertisement { path })
    }

    pub fn available(&self) -> bool {
        self.has_live_status("app-")
    }

    fn has_live_status(&self, prefix: &str) -> bool {
        std::fs::read_dir(&self.0)
            .into_iter()
            .flatten()
            .flatten()
            .any(|entry| {
                entry.file_name().to_string_lossy().starts_with(prefix)
                    && read_json::<ProcessIdentity>(&entry.path()).is_some_and(|p| p.is_alive())
            })
    }

    /// Diagnose a linked-only app without treating it as connectable.
    pub fn ensure_supported_app(&self) -> io::Result<()> {
        if !self.available() && self.has_live_status("unsupported-app-") {
            return Err(io::Error::other("Tauri app launch is unsupported: the running app is in a linked Git worktree; launch it in the main worktree"));
        }
        Ok(())
    }

    pub fn claim(&self, port: u16, token: &str) -> io::Result<Claim> {
        let file = self.lock()?;
        file.try_lock().map_err(|error| match error {
            std::fs::TryLockError::WouldBlock => io::Error::new(
                io::ErrorKind::WouldBlock,
                "Tauri app is in use by another Maestro process",
            ),
            std::fs::TryLockError::Error(error) => error,
        })?;
        if !self.available() {
            self.ensure_supported_app()?;
            return Err(io::Error::other(
                "no Tauri app is available in this main worktree",
            ));
        }
        let request = Request {
            owner: identity()?,
            port,
            token: token.to_owned(),
            nonce: uuid::Uuid::new_v4().to_string(),
        };
        let path = self.0.join("request.json");
        write_json(&path, &request)?;
        Ok(Claim {
            file: Some(file),
            path,
            request,
        })
    }

    /// Never trust a stale record alone: the owning kernel lock and process
    /// creation identity must both still exist (including after PID reuse).
    pub fn request(&self) -> Option<Request> {
        let request: Request = read_json(&self.0.join("request.json"))?;
        if !request.owner.is_alive() {
            return None;
        }
        let file = self.lock().ok()?;
        match file.try_lock() {
            Ok(()) => None,
            Err(std::fs::TryLockError::WouldBlock) => Some(request),
            Err(_) => None,
        }
    }
}

/// A linked-worktree app advertises diagnostics in its repository's common
/// directory, but never receives a connectable worktree identity.
pub struct AppLaunch {
    tree: Worktree,
    supported: bool,
}

impl AppLaunch {
    pub fn from_launch_dir(cwd: &Path) -> io::Result<Self> {
        let (tree, supported) = Worktree::resolve(cwd)?;
        Ok(Self { tree, supported })
    }

    pub fn advertise(&self) -> io::Result<Advertisement> {
        self.tree.advertise_status(if self.supported {
            "app-"
        } else {
            "unsupported-app-"
        })
    }

    pub fn worktree(&self) -> Option<&Worktree> {
        self.supported.then_some(&self.tree)
    }
}

/// Capture at binary startup, before session cwd changes or resume processing.
pub fn launch_worktree() -> Result<Worktree, String> {
    static LAUNCH: OnceLock<Result<Worktree, String>> = OnceLock::new();
    LAUNCH
        .get_or_init(|| {
            std::env::current_dir()
                .and_then(|cwd| Worktree::from_launch_dir(&cwd))
                .map_err(|e| e.to_string())
        })
        .clone()
}

fn identity() -> io::Result<ProcessIdentity> {
    ProcessIdentity::of(std::process::id())
        .ok_or_else(|| io::Error::other("cannot identify the current process"))
}

#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
pub struct Request {
    pub owner: ProcessIdentity,
    pub port: u16,
    pub token: String,
    pub nonce: String,
}

pub struct Claim {
    file: Option<File>,
    path: PathBuf,
    pub request: Request,
}

impl Claim {
    /// A successful claim belongs to the PROCESS, not a bridge/session/socket.
    /// Deliberately retain this descriptor until kernel process teardown.
    pub fn commit(mut self) {
        if let Some(file) = self.file.take() {
            std::mem::forget(file);
        }
    }
}

impl Drop for Claim {
    fn drop(&mut self) {
        if self.file.is_some() {
            let _ = std::fs::remove_file(&self.path);
        }
    }
}

pub struct Advertisement {
    path: PathBuf,
}
impl Drop for Advertisement {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.path);
    }
}

fn read_json<T: serde::de::DeserializeOwned>(path: &Path) -> Option<T> {
    serde_json::from_slice(&std::fs::read(path).ok()?).ok()
}
fn write_json(path: &Path, value: &impl serde::Serialize) -> io::Result<()> {
    let temp = path.with_extension(format!("{}.tmp", uuid::Uuid::new_v4()));
    std::fs::write(&temp, serde_json::to_vec(value)?)?;
    let result = std::fs::rename(&temp, path);
    if result.is_err() {
        let _ = std::fs::remove_file(temp);
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fixture() -> (tempfile::TempDir, Worktree) {
        let dir = tempfile::tempdir().unwrap();
        let tree = Worktree(dir.path().join("rendezvous"));
        (dir, tree)
    }

    #[test]
    fn idle_and_dead_owner_discovery_do_not_contend_with_claims() {
        let (_dir, tree) = fixture();
        let _app = tree.advertise().unwrap();
        assert!(tree.request().is_none());
        assert!(!tree.0.join("owner.lock").exists());
        let mut owner = identity().unwrap();
        owner.start ^= 1;
        write_json(
            &tree.0.join("request.json"),
            &Request {
                owner,
                port: 1234,
                token: "stale".into(),
                nonce: "stale".into(),
            },
        )
        .unwrap();
        assert!(tree.request().is_none());
        assert!(!tree.0.join("owner.lock").exists());
    }

    #[test]
    fn lazy_claim_excludes_competitors_and_failed_claim_releases() {
        let (_dir, tree) = fixture();
        assert!(tree.claim(1234, "token").is_err());
        let _app = tree.advertise().unwrap();
        assert!(tree.request().is_none());
        let claim = tree.claim(1234, "token").unwrap();
        assert_eq!(tree.request().unwrap().nonce, claim.request.nonce);
        assert!(tree
            .claim(2345, "other")
            .err()
            .unwrap()
            .to_string()
            .contains("in use"));
        drop(claim);
        assert!(tree.request().is_none());
        assert!(tree.claim(2345, "other").is_ok());
    }

    #[test]
    fn stale_record_and_recycled_pid_are_not_owners() {
        let (_dir, tree) = fixture();
        let _app = tree.advertise().unwrap();
        let claim = tree.claim(1234, "token").unwrap();
        let mut request = claim.request.clone();
        request.owner.start ^= 1;
        write_json(&claim.path, &request).unwrap();
        assert!(tree.request().is_none());
        drop(claim);
        write_json(&tree.0.join("request.json"), &request).unwrap();
        assert!(tree.request().is_none());
        assert!(tree.claim(2345, "new").is_ok());
    }

    #[test]
    fn process_owner_child() {
        let Some(path) = std::env::var_os("MAESTRO_TEST_TAURI_OWNER") else {
            return;
        };
        let tree = Worktree(PathBuf::from(path));
        tree.claim(1234, "child").unwrap().commit();
        std::fs::write(tree.0.join("ready"), b"ready").unwrap();
        loop {
            std::thread::park();
        }
    }

    #[test]
    fn committed_owner_survives_app_restart_and_crash_releases_lock() {
        let (_dir, tree) = fixture();
        let app = tree.advertise().unwrap();
        let mut child = std::process::Command::new(std::env::current_exe().unwrap())
            .args([
                "--exact",
                "tauri::tests::process_owner_child",
                "--nocapture",
            ])
            .env("MAESTRO_TEST_TAURI_OWNER", &tree.0)
            .stdout(std::process::Stdio::null())
            .spawn()
            .unwrap();
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(15);
        while !tree.0.join("ready").exists() && std::time::Instant::now() < deadline {
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
        let ready = tree.0.join("ready").exists();
        let owner = tree.request();
        drop(app);
        let _restarted = tree.advertise().unwrap();
        let blocked = tree.claim(2345, "competitor").is_err();
        child.kill().unwrap();
        child.wait().unwrap();
        assert!(ready);
        assert_eq!(owner.unwrap().owner.pid, child.id());
        assert!(blocked);
        assert!(tree.request().is_none());
        assert!(tree.claim(2345, "recovered").is_ok());
    }

    #[test]
    fn main_worktree_subdirectories_match_but_linked_and_non_git_fail() {
        let dir = tempfile::tempdir().unwrap();
        assert!(Worktree::from_launch_dir(dir.path())
            .unwrap_err()
            .to_string()
            .contains("unsupported"));
        let git = |args: &[&str]| {
            assert!(std::process::Command::new("git")
                .current_dir(dir.path())
                .args(args)
                .output()
                .unwrap()
                .status
                .success());
        };
        git(&["init"]);
        git(&[
            "-c",
            "user.name=Test",
            "-c",
            "user.email=test@example.com",
            "commit",
            "--allow-empty",
            "-m",
            "init",
        ]);
        std::fs::create_dir(dir.path().join("sub")).unwrap();
        let main = Worktree::from_launch_dir(dir.path()).unwrap();
        assert_eq!(
            main,
            Worktree::from_launch_dir(&dir.path().join("sub")).unwrap()
        );
        git(&["worktree", "add", "linked", "-b", "linked"]);
        assert!(Worktree::from_launch_dir(&dir.path().join("linked")).is_err());
        let linked = AppLaunch::from_launch_dir(&dir.path().join("linked")).unwrap();
        assert!(linked.worktree().is_none());
        let unsupported = linked.advertise().unwrap();
        assert!(!main.available());
        assert!(main
            .claim(1234, "test")
            .err()
            .unwrap()
            .to_string()
            .contains("unsupported"));
        assert!(main.request().is_none());
        let main_launch = AppLaunch::from_launch_dir(&dir.path().join("sub")).unwrap();
        assert_eq!(main_launch.worktree(), Some(&main));
        let eligible = main_launch.advertise().unwrap();
        assert!(main.claim(1234, "test").is_ok());
        drop(eligible);
        assert!(main
            .claim(1234, "test")
            .err()
            .unwrap()
            .to_string()
            .contains("unsupported"));
        drop(unsupported);
        assert!(main
            .claim(1234, "test")
            .err()
            .unwrap()
            .to_string()
            .contains("no Tauri app"));
    }
}
