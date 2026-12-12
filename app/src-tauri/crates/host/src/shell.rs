//! Host interpreter selection and explicit target-shell argument quoting.

/// Quote one literal argument for a POSIX shell, including an empty argument.
/// This does not validate executable options or make a whole command safe.
pub fn quote_posix(value: &str) -> String {
    format!("'{}'", value.replace('\'', "'\"'\"'"))
}

/// Quote one literal argument for PowerShell, independent of the host OS.
pub fn quote_powershell(value: &str) -> String {
    format!("'{}'", value.replace('\'', "''"))
}

#[cfg(test)]
mod tests {
    #[test]
    fn target_shell_quoting_preserves_literal_metacharacters() {
        assert_eq!(super::quote_posix(""), "''");
        assert_eq!(super::quote_powershell(""), "''");
        assert_eq!(super::quote_posix("it's; $x"), "'it'\"'\"'s; $x'");
        assert_eq!(super::quote_powershell("it's; $x"), "'it''s; $x'");
    }
}

#[cfg(windows)]
use std::{process::Stdio, sync::OnceLock};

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
        let ok = crate::process::std_command("pwsh")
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
