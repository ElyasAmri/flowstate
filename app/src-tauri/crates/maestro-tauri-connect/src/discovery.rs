//! Find a running maestro server to attach to.
//!
//! Maestro advertises every `--serve` listener in `~/.maestro/servers/<port>.json`
//! (see the harness `discovery` module). We read those lockfiles directly -- the
//! same way the VSCode extension and Chrome native host do -- rather than depend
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
/// unrelated ones -- most-recently-started first within each group. Returns
/// empty when nothing is advertised yet.
///
/// The caller tries each in turn and stops at the first that accepts its
/// registration, so a stale lockfile or a port now owned by an unrelated
/// server (wrong token) is skipped rather than blocking discovery -- several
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
            ranked_candidates(&dir, &project_dir())
                .into_iter()
                .map(|c| Server {
                    port: c.port,
                    token: c.token,
                }),
        );
    }
    out
}

/// Forget an advertised server by deleting its lockfile, so a dead or
/// unrelated listener is not retried on every future discovery pass. Call
/// this only after a dial or registration definitively fails (connect error,
/// timeout, or an `unauthorized` rejection) -- never on an ambiguous close,
/// since a transient hiccup on a genuinely live server should not evict a
/// good lockfile. Best-effort: a missing or unremovable file is not an error.
pub fn forget(port: u16) {
    if let Some(path) = servers_dir().map(|d| d.join(format!("{port}.json"))) {
        let _ = std::fs::remove_file(path);
    }
}

/// The project directory this app is driving: `MAESTRO_PROJECT_DIR` overrides
/// (keeps tests hermetic), otherwise the process cwd. Mirrors the resolution
/// `commands::flows::project_dir` uses in the desktop app, so lockfile
/// matching agrees with what the editor considers "this project."
fn project_dir() -> String {
    std::env::var("MAESTRO_PROJECT_DIR").unwrap_or_else(|_| {
        std::env::current_dir()
            .map(|p| p.display().to_string())
            .unwrap_or_default()
    })
}

/// One parsed lockfile entry, before ranking.
struct Candidate {
    port: u16,
    token: String,
    cwd: Option<String>,
    started_at_ms: u64,
}

/// Parse the lockfiles in `dir`, then rank them: entries whose recorded cwd is
/// `our_dir` or an ancestor of it sort ahead of the rest, each group
/// most-recently-started first. Mirrors Claude Code's IDE-lockfile
/// workspace-folder match (`utils/ide.ts` `detectIDEs`) rather than the bare
/// recency sort this connector used before -- recency alone silently prefers
/// whichever maestro happened to start last, even when it belongs to an
/// unrelated project.
fn ranked_candidates(dir: &Path, our_dir: &str) -> Vec<Candidate> {
    let (mut same_project, mut other): (Vec<Candidate>, Vec<Candidate>) = parse_lockfiles(dir)
        .into_iter()
        .partition(|c| c.cwd.as_deref().is_some_and(|cwd| contains(cwd, our_dir)));
    same_project.sort_by_key(|c| std::cmp::Reverse(c.started_at_ms));
    other.sort_by_key(|c| std::cmp::Reverse(c.started_at_ms));
    same_project.append(&mut other);
    same_project
}

/// True if `dir` is `ancestor` itself or nested under it. Boundary-checked on
/// the path separator so e.g. `/foo` does not match `/foobar`.
fn contains(ancestor: &str, dir: &str) -> bool {
    let ancestor = ancestor.trim_end_matches(['/', '\\']);
    if ancestor.is_empty() {
        return false;
    }
    dir == ancestor
        || dir.starts_with(&format!("{ancestor}/"))
        || dir.starts_with(&format!("{ancestor}\\"))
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
            let started_at_ms = v.get("started_at_ms").and_then(|x| x.as_u64()).unwrap_or(0);
            Some(Candidate {
                port: port as u16,
                token,
                cwd,
                started_at_ms,
            })
        })
        .collect()
}

/// `~/.maestro/servers`. Mirrors the harness home resolution: on Windows
/// USERPROFILE is canonical (git-bash sets HOME to a POSIX path std::fs cannot
/// use); elsewhere HOME wins.
fn servers_dir() -> Option<PathBuf> {
    #[cfg(windows)]
    let home = std::env::var_os("USERPROFILE").or_else(|| std::env::var_os("HOME"));
    #[cfg(not(windows))]
    let home = std::env::var_os("HOME").or_else(|| std::env::var_os("USERPROFILE"));
    home.map(|h| PathBuf::from(h).join(".maestro").join("servers"))
}

#[cfg(test)]
mod tests {
    use super::*;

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
        // Started first, but its cwd is our project -- should still win.
        write(
            "1.json",
            r#"{"port":1111,"token":"ours","cwd":"/work/proj","started_at_ms":100}"#,
        );
        // Started more recently, unrelated project -- must not shadow it.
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
    fn contains_checks_path_separator_boundary() {
        assert!(contains("/work/proj", "/work/proj"));
        assert!(contains("/work/proj", "/work/proj/sub"));
        assert!(!contains("/work/proj", "/work/projected"));
        assert!(!contains("/work/proj", "/work/other"));
    }

    #[test]
    fn ranked_candidates_missing_dir_is_empty() {
        let missing = std::env::temp_dir().join("maestro-disc-does-not-exist-xyz");
        assert!(ranked_candidates(&missing, "/anything").is_empty());
    }
}
