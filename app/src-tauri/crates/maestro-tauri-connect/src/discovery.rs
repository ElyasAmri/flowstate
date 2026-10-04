//! Find a running maestro server to attach to.
//!
//! Maestro advertises every `--serve` listener in `~/.config/maestro/servers/<port>.json`
//! (see the harness `discovery` module). We read those lockfiles directly, the
//! same way the VSCode extension and Chrome native host do, rather than depend
//! on the harness crate, so this connector stays light and reusable.

use std::path::{Path, PathBuf};

/// A maestro server we can dial: its `/ext` port and the matching auth token.
#[derive(Clone)]
pub struct Server {
    pub port: u16,
    pub token: String,
}

/// All servers worth trying, best candidate first. An explicit
/// `MAESTRO_SERVER_PORT` + `MAESTRO_TOKEN` pair leads (useful when the app and
/// engine are launched together); advertised lockfiles follow, ranked so a
/// server whose recorded cwd contains our own project directory sorts ahead of
/// unrelated ones, most-recently-started first within each group. Returns
/// empty when nothing is advertised yet.
///
/// The caller tries each in turn and stops at the first that accepts its
/// registration, so a stale lockfile or a port now owned by an unrelated
/// server (wrong token) is skipped rather than blocking discovery: several
/// maestro instances (e.g. a couple of projects) can run at once without
/// wedging the connector on the wrong one.
pub fn discover_all() -> Vec<Server> {
    let mut out = Vec::new();
    if let (Ok(port), Ok(token)) = (
        std::env::var("MAESTRO_SERVER_PORT"),
        std::env::var("MAESTRO_TOKEN"),
    ) {
        if let Ok(port) = port.parse::<u16>() {
            out.push(Server { port, token });
        }
    }
    if let Some(dir) = servers_dir() {
        out.extend(
            ranked_candidates(
                &dir,
                &project_dir()
                    .map(|p| p.display().to_string())
                    .unwrap_or_default(),
            )
            .into_iter()
            .map(|c| Server {
                port: c.port,
                token: c.token,
            }),
        );
    }
    out
}

/// Shared project resolution for Flowstate and its connector.
/// `FLOWSTATE_PROJECT_DIR` wins over `MAESTRO_PROJECT_DIR`, then the process cwd.
pub fn project_dir() -> std::io::Result<PathBuf> {
    project_override(|name| std::env::var(name).ok())
        .map(Ok)
        .unwrap_or_else(std::env::current_dir)
}

fn project_override(env: impl Fn(&str) -> Option<String>) -> Option<PathBuf> {
    env("FLOWSTATE_PROJECT_DIR")
        .or_else(|| env("MAESTRO_PROJECT_DIR"))
        .map(PathBuf::from)
}

/// One parsed lockfile entry, before ranking.
struct Candidate {
    port: u16,
    token: String,
    cwd: Option<String>,
    pid: u64,
    started_at_ms: u64,
}

/// Parse the lockfiles in `dir`, then rank them: entries whose recorded cwd is
/// `our_dir` or an ancestor of it sort ahead of the rest, each group
/// most-recently-started first. Mirrors Claude Code's IDE-lockfile
/// workspace-folder match (`utils/ide.ts` `detectIDEs`) rather than the bare
/// recency sort this connector used before: recency alone silently prefers
/// whichever maestro happened to start last, even when it belongs to an
/// unrelated project.
///
/// Two maestro instances started in the same project tie on everything but
/// recency, so the newest wins by default. That is arbitrary from the user's
/// point of view, so the tie is logged (chosen and ignored ports) with the
/// `MAESTRO_SERVER_PORT` override named, instead of being resolved silently.
fn ranked_candidates(dir: &Path, our_dir: &str) -> Vec<Candidate> {
    let (mut same_project, mut other): (Vec<Candidate>, Vec<Candidate>) = parse_lockfiles(dir)
        .into_iter()
        .partition(|c| c.cwd.as_deref().is_some_and(|cwd| contains(cwd, our_dir)));
    same_project.sort_by_key(|c| std::cmp::Reverse(c.started_at_ms));
    other.sort_by_key(|c| std::cmp::Reverse(c.started_at_ms));
    if let [chosen, ignored @ ..] = same_project.as_slice() {
        if !ignored.is_empty() {
            let ignored = ignored
                .iter()
                .map(|c| format!("port {} (pid {})", c.port, c.pid))
                .collect::<Vec<_>>()
                .join(", ");
            log::warn!(
                "maestro-connect: {} maestro servers share this project ({our_dir}); \
                 attaching to port {} (pid {}, most recently started), ignoring {ignored}. \
                 Set MAESTRO_SERVER_PORT (with MAESTRO_TOKEN) to pin one.",
                same_project.len(),
                chosen.port,
                chosen.pid,
            );
        }
    }
    same_project.append(&mut other);
    same_project
}

/// True if `dir` is `ancestor` itself or nested under it. Boundary-checked on
/// the path separator so e.g. `/foo` does not match `/foobar`. On Windows the
/// comparison ignores case, treats `/` and `\` alike and drops a `\\?\`
/// verbatim prefix, since one directory renders every one of those ways
/// depending on who recorded it (issue #259).
fn contains(ancestor: &str, dir: &str) -> bool {
    let ancestor = fold(ancestor);
    let ancestor = ancestor.trim_end_matches(['/', '\\']);
    if ancestor.is_empty() {
        return false;
    }
    let dir = fold(dir);
    dir == ancestor
        || dir.starts_with(&format!("{ancestor}/"))
        || dir.starts_with(&format!("{ancestor}\\"))
}

/// The form [`contains`] compares paths in: unchanged off Windows, where
/// case is significant and `\` is an ordinary character.
#[cfg(windows)]
fn fold(path: &str) -> String {
    let path = path.replace('/', "\\");
    match path.strip_prefix(r"\\?\UNC\") {
        Some(rest) => format!(r"\\{rest}").to_lowercase(),
        None => path.strip_prefix(r"\\?\").unwrap_or(&path).to_lowercase(),
    }
}

#[cfg(not(windows))]
fn fold(path: &str) -> &str {
    path
}

/// Parse the lockfiles in `dir` into candidates. Unparseable or incomplete
/// files are skipped.
fn parse_lockfiles(dir: &Path) -> Vec<Candidate> {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return Vec::new();
    };
    entries
        .flatten()
        .filter(|e| e.path().extension().and_then(|x| x.to_str()) == Some("json"))
        .filter_map(|e| std::fs::read_to_string(e.path()).ok())
        .filter_map(|text| serde_json::from_str::<serde_json::Value>(&text).ok())
        .filter_map(|v| {
            let port = v.get("port").and_then(|x| x.as_u64())?;
            let token = v.get("token").and_then(|x| x.as_str())?.to_string();
            let cwd = v.get("cwd").and_then(|x| x.as_str()).map(|s| s.to_string());
            let pid = v.get("pid").and_then(|x| x.as_u64()).unwrap_or(0);
            let started_at_ms = v.get("started_at_ms").and_then(|x| x.as_u64()).unwrap_or(0);
            Some(Candidate {
                port: port as u16,
                token,
                cwd,
                pid,
                started_at_ms,
            })
        })
        .collect()
}

/// `~/.config/maestro/servers`. Mirrors the harness home resolution: on Windows
/// USERPROFILE is canonical (git-bash sets HOME to a POSIX path std::fs cannot
/// use); elsewhere HOME wins.
fn servers_dir() -> Option<PathBuf> {
    servers_dir_from(|name| std::env::var_os(name))
}

fn servers_dir_from(env: impl Fn(&str) -> Option<std::ffi::OsString>) -> Option<PathBuf> {
    let nonempty = |name| env(name).filter(|v| !v.is_empty());
    if let Some(home) = nonempty("MAESTRO_HOME") {
        return Some(PathBuf::from(home).join("servers"));
    }
    if let Some(config) = nonempty("XDG_CONFIG_HOME") {
        return Some(PathBuf::from(config).join("maestro/servers"));
    }
    #[cfg(windows)]
    let home = nonempty("USERPROFILE").or_else(|| nonempty("HOME"));
    #[cfg(not(windows))]
    let home = nonempty("HOME").or_else(|| nonempty("USERPROFILE"));
    home.map(|h| PathBuf::from(h).join(".config/maestro/servers"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn project_override_prefers_flowstate_then_maestro() {
        let resolve = |flowstate: Option<&str>, maestro: Option<&str>| {
            project_override(|name| match name {
                "FLOWSTATE_PROJECT_DIR" => flowstate.map(str::to_owned),
                "MAESTRO_PROJECT_DIR" => maestro.map(str::to_owned),
                _ => None,
            })
        };
        assert_eq!(
            resolve(Some("flowstate"), Some("maestro")),
            Some(PathBuf::from("flowstate"))
        );
        assert_eq!(
            resolve(None, Some("maestro")),
            Some(PathBuf::from("maestro"))
        );
        assert_eq!(resolve(None, None), None);
    }

    #[test]
    fn servers_dir_respects_home_precedence_and_empty_values() {
        let resolve = |vars: &[(&str, &str)]| {
            servers_dir_from(|name| {
                vars.iter()
                    .find(|(key, _)| *key == name)
                    .map(|(_, value)| (*value).into())
            })
        };
        assert_eq!(
            resolve(&[
                ("MAESTRO_HOME", "custom"),
                ("XDG_CONFIG_HOME", "xdg"),
                ("HOME", "home")
            ]),
            Some(PathBuf::from("custom").join("servers"))
        );
        assert_eq!(
            resolve(&[
                ("MAESTRO_HOME", ""),
                ("XDG_CONFIG_HOME", "xdg"),
                ("HOME", "home")
            ]),
            Some(PathBuf::from("xdg").join("maestro/servers"))
        );
        for key in ["HOME", "USERPROFILE"] {
            assert_eq!(
                resolve(&[("MAESTRO_HOME", ""), ("XDG_CONFIG_HOME", ""), (key, "home")]),
                Some(PathBuf::from("home").join(".config/maestro/servers"))
            );
        }
        let preferred = if cfg!(windows) { "profile" } else { "home" };
        assert_eq!(
            resolve(&[("HOME", "home"), ("USERPROFILE", "profile")]),
            Some(PathBuf::from(preferred).join(".config/maestro/servers"))
        );
        assert_eq!(resolve(&[]), None);
        assert_eq!(resolve(&[("HOME", ""), ("USERPROFILE", "")]), None);
    }

    #[test]
    fn ranked_candidates_orders_by_recency_and_skips_junk() {
        let dir = std::env::temp_dir().join(format!("maestro-disc-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let write = |name: &str, body: &str| std::fs::write(dir.join(name), body).unwrap();
        // Two valid lockfiles, oldest written first, neither matching our_dir.
        write(
            "1.json",
            r#"{"port":1111,"token":"old","started_at_ms":100}"#,
        );
        write(
            "2.json",
            r#"{"port":2222,"token":"new","started_at_ms":200}"#,
        );
        // Junk that must be ignored: not JSON, missing token, wrong extension.
        write("bad.json", "not json");
        write("incomplete.json", r#"{"port":3333}"#);
        write("notalock.txt", r#"{"port":4444,"token":"x"}"#);

        let servers = ranked_candidates(&dir, "/somewhere/else");
        std::fs::remove_dir_all(&dir).ok();

        let ports: Vec<u16> = servers.iter().map(|s| s.port).collect();
        // Most-recently-started first; junk dropped.
        assert_eq!(ports, vec![2222, 1111]);
        assert_eq!(servers[0].token, "new");
    }

    #[test]
    fn ranked_candidates_prefers_matching_project_over_recency() {
        let dir = std::env::temp_dir().join(format!("maestro-disc-cwd-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let write = |name: &str, body: &str| std::fs::write(dir.join(name), body).unwrap();
        // Started first, but its cwd is our project: should still win.
        write(
            "1.json",
            r#"{"port":1111,"token":"ours","cwd":"/work/proj","started_at_ms":100}"#,
        );
        // Started more recently, unrelated project: must not shadow it.
        write(
            "2.json",
            r#"{"port":2222,"token":"theirs","cwd":"/work/other","started_at_ms":200}"#,
        );

        let servers = ranked_candidates(&dir, "/work/proj/subdir");
        std::fs::remove_dir_all(&dir).ok();

        let ports: Vec<u16> = servers.iter().map(|s| s.port).collect();
        assert_eq!(ports, vec![1111, 2222]);
    }

    #[test]
    fn ranked_candidates_breaks_same_project_tie_by_recency() {
        let dir = std::env::temp_dir().join(format!("maestro-disc-tie-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let write = |name: &str, body: &str| std::fs::write(dir.join(name), body).unwrap();
        // Two instances of the same project: identical cwd, different start
        // times and pids. The newest wins (and the tie is logged).
        write(
            "1.json",
            r#"{"port":1111,"token":"old","cwd":"/work/proj","pid":11,"started_at_ms":100}"#,
        );
        write(
            "2.json",
            r#"{"port":2222,"token":"new","cwd":"/work/proj","pid":22,"started_at_ms":200}"#,
        );

        let servers = ranked_candidates(&dir, "/work/proj");
        std::fs::remove_dir_all(&dir).ok();

        let ports: Vec<u16> = servers.iter().map(|s| s.port).collect();
        assert_eq!(ports, vec![2222, 1111]);
        let pids: Vec<u64> = servers.iter().map(|s| s.pid).collect();
        assert_eq!(pids, vec![22, 11]);
    }

    #[test]
    fn contains_checks_path_separator_boundary() {
        assert!(contains("/work/proj", "/work/proj"));
        assert!(contains("/work/proj", "/work/proj/sub"));
        assert!(!contains("/work/proj", "/work/projected"));
        assert!(!contains("/work/proj", "/work/other"));
    }

    #[cfg(windows)]
    #[test]
    fn contains_matches_every_windows_spelling_of_one_directory() {
        // Lockfile written by the engine, project dir handed over by the
        // desktop app or git-bash: drive-letter case, slash direction and a
        // canonicalize-style verbatim prefix all name the same place.
        assert!(contains(r"C:\work\proj", r"c:\work\proj"));
        assert!(contains(r"C:\work\proj", "C:/work/proj/sub"));
        assert!(contains("C:/work/proj", r"C:\Work\Proj\sub"));
        assert!(contains(r"\\?\C:\work\proj", r"C:\work\proj"));
        assert!(contains(r"C:\work\proj\", r"c:/work/proj"));
        assert!(!contains(r"C:\work\proj", r"C:\work\projected"));
        assert!(!contains(r"C:\work\proj", r"D:\work\proj"));
    }

    #[cfg(not(windows))]
    #[test]
    fn contains_is_case_sensitive_off_windows() {
        assert!(!contains("/work/proj", "/work/Proj"));
    }

    #[test]
    fn ranked_candidates_missing_dir_is_empty() {
        let missing = std::env::temp_dir().join("maestro-disc-does-not-exist-xyz");
        assert!(ranked_candidates(&missing, "/anything").is_empty());
    }
}
