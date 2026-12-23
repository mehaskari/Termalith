//! Import of saved sessions from an OpenSSH client config (`~/.ssh/config`).
//!
//! Supported subset (documented, not "full compatibility"): `Host` blocks
//! with `*`, `?` and `!` patterns, top-level defaults, and the keywords
//! `HostName`, `User`, `Port`, `IdentityFile`. Like OpenSSH, the first value
//! obtained for a keyword wins. Anything else that would change how a
//! connection behaves (ProxyJump, ProxyCommand, Match, Include, …) is
//! reported as a warning instead of being silently ignored.

use std::collections::{HashMap, HashSet};
use std::path::Path;

use rusqlite::Connection;
use serde::Serialize;

use crate::AppError;
use crate::sessions::{AuthMethod, SessionId, SessionInput, SessionProtocol, SessionStore};

/// Folder imported sessions are placed in.
pub const IMPORT_FOLDER: &str = "SSH config";

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ImportCandidate {
    pub alias: String,
    pub input: SessionInput,
    pub warnings: Vec<String>,
    /// `ProxyJump` naming another session, linked on import.
    pub jump_alias: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ImportReport {
    pub created: Vec<String>,
    /// Aliases skipped because a session with that name already exists.
    pub skipped: Vec<String>,
    /// `alias -> jump` links that could not be made (no such session).
    pub unresolved_jumps: Vec<String>,
    /// Entries of the source file that were not imported, with the reason.
    pub not_imported: Vec<String>,
}

struct Block {
    patterns: Vec<String>,
    /// Lowercased keyword -> values, in file order.
    options: Vec<(String, String)>,
}

/// Keywords that change connection behaviour but are not imported.
const UNSUPPORTED: &[&str] = &[
    "proxycommand",
    "localforward",
    "remoteforward",
    "dynamicforward",
    "certificatefile",
    "pkcs11provider",
    "hostkeyalias",
];

fn split_line(line: &str) -> Option<(String, String)> {
    let line = line.trim();
    if line.is_empty() || line.starts_with('#') {
        return None;
    }
    let idx = line.find(|c: char| c.is_whitespace() || c == '=')?;
    let key = line[..idx].to_ascii_lowercase();
    let rest = line[idx..].trim_start_matches(|c: char| c.is_whitespace() || c == '=');
    let value = rest.trim().trim_matches('"').to_owned();
    Some((key, value))
}

fn glob(pattern: &str, text: &str) -> bool {
    fn rec(p: &[u8], t: &[u8]) -> bool {
        match (p.first(), t.first()) {
            (None, None) => true,
            (Some(b'*'), _) => rec(&p[1..], t) || (!t.is_empty() && rec(p, &t[1..])),
            (Some(b'?'), Some(_)) => rec(&p[1..], &t[1..]),
            (Some(a), Some(b)) if a.eq_ignore_ascii_case(b) => rec(&p[1..], &t[1..]),
            _ => false,
        }
    }
    rec(pattern.as_bytes(), text.as_bytes())
}

fn block_matches(patterns: &[String], alias: &str) -> bool {
    let mut positive = false;
    for p in patterns {
        if let Some(neg) = p.strip_prefix('!') {
            if glob(neg, alias) {
                return false;
            }
        } else if glob(p, alias) {
            positive = true;
        }
    }
    positive
}

fn is_concrete(pattern: &str) -> bool {
    !pattern.contains(['*', '?', '!'])
}

/// Parses `text` and returns one candidate per concrete `Host` alias.
pub fn parse_ssh_config(text: &str, home: &Path, default_user: &str) -> Vec<ImportCandidate> {
    let mut blocks = vec![Block {
        patterns: vec!["*".into()],
        options: Vec::new(),
    }];
    let mut global_warnings = Vec::new();
    let mut in_match = false;
    for line in text.lines() {
        let Some((key, value)) = split_line(line) else {
            continue;
        };
        match key.as_str() {
            "host" => {
                in_match = false;
                blocks.push(Block {
                    patterns: value.split_whitespace().map(str::to_owned).collect(),
                    options: Vec::new(),
                });
            }
            "match" => {
                in_match = true;
                global_warnings.push("Match blocks are not supported and were ignored".to_owned());
            }
            "include" => global_warnings.push(format!("Include {value} was not followed")),
            _ if in_match => {}
            _ => blocks
                .last_mut()
                .expect("there is always a block")
                .options
                .push((key, value)),
        }
    }
    global_warnings.dedup();

    let mut aliases: Vec<String> = Vec::new();
    // Which blocks can match an alias: those that name it and those with a
    // wildcard. Trying every block for every alias takes seconds on files
    // with thousands of hosts.
    let mut naming: HashMap<String, Vec<usize>> = HashMap::new();
    let mut wildcard = Vec::new();
    for (i, b) in blocks.iter().enumerate() {
        for p in &b.patterns {
            if is_concrete(p) {
                let named = naming.entry(p.to_ascii_lowercase()).or_default();
                if named.is_empty() {
                    aliases.push(p.clone());
                }
                named.push(i);
            }
        }
        if !b.patterns.iter().all(|p| is_concrete(p)) {
            wildcard.push(i);
        }
    }

    aliases
        .into_iter()
        .map(|alias| {
            // First value wins, across all blocks that match, in file order.
            let mut opts: HashMap<String, String> = HashMap::new();
            let mut warnings = global_warnings.clone();
            let mut candidates = naming[&alias.to_ascii_lowercase()].clone();
            candidates.extend(&wildcard);
            candidates.sort_unstable();
            candidates.dedup();
            for b in candidates
                .into_iter()
                .map(|i| &blocks[i])
                .filter(|b| block_matches(&b.patterns, &alias))
            {
                for (k, v) in &b.options {
                    if UNSUPPORTED.contains(&k.as_str()) {
                        let w = format!("{k} is not supported yet and was not imported");
                        if !warnings.contains(&w) {
                            warnings.push(w);
                        }
                    }
                    opts.entry(k.clone()).or_insert_with(|| v.clone());
                }
            }
            let host = opts
                .get("hostname")
                .map(|h| h.replace("%h", &alias))
                .unwrap_or_else(|| alias.clone());
            let user = opts
                .get("user")
                .cloned()
                .unwrap_or_else(|| default_user.to_owned());
            let port = match opts.get("port").map(|p| p.parse::<u16>()) {
                None => 22,
                Some(Ok(p)) if p > 0 => p,
                Some(_) => {
                    warnings.push(format!("invalid Port {:?}; using 22", opts["port"]));
                    22
                }
            };
            // `ProxyJump name` (one hop, a session name) is linked; forms
            // with user@, :port, several hops or `none` are not.
            let jump_alias = match opts.get("proxyjump").map(String::as_str) {
                None | Some("none") => None,
                Some(j) if !j.contains(['@', ':', ',']) && !j.is_empty() => Some(j.to_owned()),
                Some(j) => {
                    warnings.push(format!(
                        "ProxyJump {j} (user@host:port or several hops) is not supported yet"
                    ));
                    None
                }
            };
            let forward_agent = match opts.get("forwardagent").map(|v| v.to_ascii_lowercase()) {
                None => false,
                Some(v) if v == "yes" => true,
                Some(v) if v == "no" => false,
                Some(_) => {
                    warnings.push(
                        "ForwardAgent with a socket path is not supported; not forwarding".into(),
                    );
                    false
                }
            };
            let x11_forward = opts
                .get("forwardx11")
                .is_some_and(|v| v.eq_ignore_ascii_case("yes"));
            let auth = match opts.get("identityfile") {
                Some(f) => {
                    let expanded = expand_path(f, home, &user, &alias);
                    if expanded.is_absolute() {
                        AuthMethod::KeyFile { path: expanded }
                    } else {
                        warnings.push(format!(
                            "IdentityFile {f} is not an absolute path; using ssh-agent"
                        ));
                        AuthMethod::Agent
                    }
                }
                None => AuthMethod::Agent,
            };
            ImportCandidate {
                input: SessionInput {
                    name: alias.clone(),
                    host,
                    port,
                    username: user,
                    auth,
                    folder: Some(IMPORT_FOLDER.into()),
                    jump_via: None,
                    protocol: SessionProtocol::Ssh,
                    domain: None,
                    tags: Vec::new(),
                    forward_agent,
                    x11_forward,
                    startup_command: None,
                    files_only: false,
                    mosh: false,
                    appearance: None,
                    icon: None,
                    s3: None,
                    legacy_ssh: false,
                    telnet_login: false,
                    implicit_tls: false,
                    credential_id: None,
                    serial: None,
                    keepalive_seconds: None,
                    direct: false,
                },
                alias,
                warnings,
                jump_alias,
            }
        })
        .collect()
}

fn expand_path(raw: &str, home: &Path, user: &str, alias: &str) -> std::path::PathBuf {
    let s = raw
        .replace("%d", &home.to_string_lossy())
        .replace("%u", user)
        .replace("%h", alias)
        .replace("%%", "%");
    if let Some(rest) = s.strip_prefix("~/") {
        home.join(rest)
    } else if s == "~" {
        home.to_path_buf()
    } else {
        s.into()
    }
}

/// Creates sessions for `selected` aliases (all if empty). Existing session
/// names are skipped, never overwritten.
pub fn import_candidates(
    store: &SessionStore,
    candidates: &[ImportCandidate],
    selected: &[String],
) -> Result<ImportReport, AppError> {
    // A session already there: same name in the same folder (the same
    // name in another folder is a different device).
    // Folders compare by their parts: "Prod / DB" (written by older
    // imports) and "Prod/DB" are the same folder.
    let key = |name: &str, folder: Option<&str>| {
        let folder = folder
            .unwrap_or("")
            .split('/')
            .map(|p| p.trim().to_lowercase())
            .filter(|p| !p.is_empty())
            .collect::<Vec<_>>()
            .join("/");
        (name.to_lowercase(), folder)
    };
    let selected: HashSet<&str> = selected.iter().map(String::as_str).collect();
    // One transaction: a problem leaves no half import, and thousands of
    // sessions are written to disk once instead of one by one.
    store.transaction(|conn| {
        let existing: HashSet<(String, String)> = SessionStore::list_on(conn)?
            .into_iter()
            .map(|s| key(&s.input.name, s.input.folder.as_deref()))
            .collect();
        let mut report = ImportReport::default();
        let mut created = Vec::new();
        for c in candidates {
            if !selected.is_empty() && !selected.contains(c.alias.as_str()) {
                continue;
            }
            if existing.contains(&key(&c.input.name, c.input.folder.as_deref())) {
                report.skipped.push(c.alias.clone());
                continue;
            }
            let id = SessionStore::create_on(conn, &c.input).map_err(|e| match e {
                AppError::Invalid { .. } => {
                    AppError::invalid("import", format!("{}: {e}", c.alias))
                }
                e => e,
            })?;
            report.created.push(c.alias.clone());
            created.push((id, c));
        }
        // Second pass: link jump hosts by session name (imported or existing).
        if created.iter().any(|(_, c)| c.jump_alias.is_some()) {
            let mut by_name = HashMap::new();
            for s in SessionStore::list_on(conn)? {
                by_name
                    .entry(s.input.name.to_ascii_lowercase())
                    .or_insert(s.id);
            }
            for (id, c) in created {
                let Some(jump) = &c.jump_alias else { continue };
                let found = by_name.get(&jump.to_ascii_lowercase());
                if !link_jump(conn, &id, found)? {
                    report
                        .unresolved_jumps
                        .push(format!("{} -> {jump}", c.alias));
                }
            }
        }
        Ok(report)
    })
}

/// Connects imported session `id` through `jump`. False when that is not
/// possible: no such session, not an SSH session, itself, or a loop. That is
/// reported; it does not undo the import.
pub(crate) fn link_jump(
    conn: &Connection,
    id: &SessionId,
    jump: Option<&SessionId>,
) -> Result<bool, AppError> {
    let Some(jump) = jump else { return Ok(false) };
    match SessionStore::link_jump_on(conn, id, jump) {
        Ok(()) => Ok(true),
        Err(AppError::Invalid { .. }) => Ok(false),
        Err(e) => Err(e),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    const CONFIG: &str = r#"
# Global defaults (top of file)
User root

Host web-01 web-02
    HostName %h.example.com
    Port 2222

Host db
    HostName=10.0.0.9
    User postgres
    IdentityFile ~/.ssh/id_db

Host bastion
    HostName bastion.example.com
    ProxyJump jump.example.com

Host *.internal !secret.internal
    User internal

Host *
    User fallback
    IdentityFile "~/.ssh/id_default"
    ServerAliveInterval 30

Match host foo
    User ignored
"#;

    /// An absolute home directory on the OS running the tests (a Unix path
    /// is not absolute on Windows).
    fn home() -> PathBuf {
        if cfg!(windows) {
            PathBuf::from(r"C:\Users\me")
        } else {
            PathBuf::from("/home/me")
        }
    }

    fn by_alias(c: &[ImportCandidate], a: &str) -> ImportCandidate {
        c.iter()
            .find(|x| x.alias == a)
            .cloned()
            .unwrap_or_else(|| panic!("no {a}"))
    }

    #[test]
    fn concrete_aliases_in_order_without_wildcards() {
        let c = parse_ssh_config(CONFIG, &home(), "me");
        let aliases: Vec<_> = c.iter().map(|x| x.alias.as_str()).collect();
        assert_eq!(aliases, ["web-01", "web-02", "db", "bastion"]);
    }

    #[test]
    fn first_value_wins_like_openssh() {
        let c = parse_ssh_config(CONFIG, &home(), "me");
        let web = by_alias(&c, "web-01");
        assert_eq!(web.input.host, "web-01.example.com");
        assert_eq!(web.input.port, 2222);
        // Top-level `User root` comes first, so `Host *`'s fallback loses.
        assert_eq!(web.input.username, "root");
        assert_eq!(
            web.input.auth,
            AuthMethod::KeyFile {
                path: home().join(".ssh/id_default")
            }
        );
        assert_eq!(web.input.folder.as_deref(), Some(IMPORT_FOLDER));

        let db = by_alias(&c, "db");
        assert_eq!((db.input.host.as_str(), db.input.port), ("10.0.0.9", 22));
        assert_eq!(db.input.username, "root"); // top-level still first
        assert_eq!(
            db.input.auth,
            AuthMethod::KeyFile {
                path: home().join(".ssh/id_db")
            }
        );
    }

    #[test]
    fn forward_agent_is_imported() {
        let c = parse_ssh_config(
            "Host a\n ForwardAgent yes\nHost b\n ForwardAgent /tmp/sock\nHost c\n",
            &home(),
            "me",
        );
        assert!(by_alias(&c, "a").input.forward_agent);
        let b = by_alias(&c, "b");
        assert!(!b.input.forward_agent);
        assert!(b.warnings.iter().any(|w| w.contains("ForwardAgent")));
        assert!(!by_alias(&c, "c").input.forward_agent);
        let x = parse_ssh_config("Host x\n ForwardX11 yes\n", &home(), "me");
        assert!(x[0].input.x11_forward);
        assert!(x[0].warnings.is_empty(), "{:?}", x[0].warnings);
    }

    #[test]
    fn unsupported_features_are_reported() {
        let c = parse_ssh_config(CONFIG, &home(), "me");
        let bastion = by_alias(&c, "bastion");
        // `ProxyJump jump.example.com` is a simple name: linked, not warned.
        assert_eq!(bastion.jump_alias.as_deref(), Some("jump.example.com"));
        assert!(bastion.warnings.iter().any(|w| w.contains("Match")));
        let c = parse_ssh_config(
            "Host x\n ProxyJump me@jump:2222\n ProxyCommand nc %h %p\n",
            &home(),
            "me",
        );
        assert!(c[0].jump_alias.is_none());
        assert!(
            c[0].warnings.iter().any(|w| w.contains("ProxyJump")),
            "{:?}",
            c[0].warnings
        );
        assert!(
            c[0].warnings.iter().any(|w| w.contains("proxycommand")),
            "{:?}",
            c[0].warnings
        );
    }

    #[test]
    fn proxy_jump_is_linked_to_the_named_session() {
        let store = SessionStore::open_in_memory().unwrap();
        let text = "Host jump\n HostName jump.example.com\nHost app\n HostName 10.1.1.5\n ProxyJump jump\nHost lost\n ProxyJump nowhere\n";
        let c = parse_ssh_config(text, &home(), "me");
        let r = import_candidates(&store, &c, &[]).unwrap();
        assert_eq!(r.created, ["jump", "app", "lost"]);
        assert_eq!(r.unresolved_jumps, ["lost -> nowhere"]);
        let all = store.list().unwrap();
        let jump = all.iter().find(|s| s.input.name == "jump").unwrap();
        let app = all.iter().find(|s| s.input.name == "app").unwrap();
        assert_eq!(app.input.jump_via.as_ref(), Some(&jump.id));
    }

    #[test]
    fn blocks_apply_in_file_order_whether_they_name_the_host_or_match_it() {
        let text = "Port 2001\nHost WEB\n User first\nHost w* !web2\n User second\n HostName %h.lan\n\
                    Host web web2 web\n User third\n HostName other\nHost *\n ForwardAgent yes\n";
        let c = parse_ssh_config(text, &home(), "me");
        let seen: Vec<_> = c
            .iter()
            .map(|c| {
                (
                    c.alias.as_str(),
                    c.input.username.as_str(),
                    c.input.host.as_str(),
                )
            })
            .collect();
        // First value wins; a repeated name in other case is one host.
        assert_eq!(
            seen,
            [("WEB", "first", "WEB.lan"), ("web2", "third", "other")]
        );
        assert!(
            c.iter()
                .all(|c| c.input.port == 2001 && c.input.forward_agent)
        );
    }

    #[test]
    fn a_jump_host_loop_is_reported_and_does_not_stop_the_import() {
        let store = SessionStore::open_in_memory().unwrap();
        let text = "Host a\n ProxyJump B\nHost b\n ProxyJump a\nHost self\n ProxyJump self\nHost last\n ProxyJump a\n";
        let c = parse_ssh_config(text, &home(), "me");
        let r = import_candidates(&store, &c, &[]).unwrap();
        assert_eq!(r.created, ["a", "b", "self", "last"]);
        assert_eq!(r.unresolved_jumps, ["b -> a", "self -> self"]);
        let all = store.list().unwrap();
        let of = |n: &str| all.iter().find(|s| s.input.name == n).unwrap();
        assert_eq!(of("a").input.jump_via.as_ref(), Some(&of("b").id));
        assert_eq!(of("last").input.jump_via.as_ref(), Some(&of("a").id));
        assert_eq!(of("b").input.jump_via, None);
    }

    #[test]
    fn an_entry_that_cannot_be_saved_is_named_and_leaves_no_half_import() {
        let store = SessionStore::open_in_memory().unwrap();
        let mut c = parse_ssh_config("Host good\nHost bad\nHost other\n", &home(), "me");
        c[1].input.host = "two words".into();
        let e = import_candidates(&store, &c, &[]).unwrap_err().to_string();
        assert!(e.contains("bad"), "{e}");
        assert!(store.list().unwrap().is_empty());
        // Without it the rest can be imported.
        let r = import_candidates(&store, &c, &["good".into(), "other".into()]).unwrap();
        assert_eq!(r.created, ["good", "other"]);
    }

    #[test]
    fn defaults_without_identity_use_agent_and_default_user() {
        let c = parse_ssh_config("Host plain\n  HostName plain.example.com\n", &home(), "me");
        assert_eq!(c.len(), 1);
        assert_eq!(c[0].input.username, "me");
        assert_eq!(c[0].input.auth, AuthMethod::Agent);
        assert!(c[0].warnings.is_empty());
    }

    #[test]
    fn negated_patterns_and_globs() {
        assert!(block_matches(
            &["*.internal".into(), "!secret.internal".into()],
            "a.internal"
        ));
        assert!(!block_matches(
            &["*.internal".into(), "!secret.internal".into()],
            "secret.internal"
        ));
        assert!(glob("web-??", "web-01"));
        assert!(!glob("web-??", "web-1"));
        assert!(glob("*", ""));
    }

    #[test]
    fn invalid_port_and_relative_identity_warn() {
        let c = parse_ssh_config("Host x\n Port 99999\n IdentityFile id_rsa\n", &home(), "me");
        assert_eq!(c[0].input.port, 22);
        assert_eq!(c[0].input.auth, AuthMethod::Agent);
        assert_eq!(c[0].warnings.len(), 2, "{:?}", c[0].warnings);
    }

    #[test]
    fn import_skips_existing_names_and_respects_selection() {
        let store = SessionStore::open_in_memory().unwrap();
        let c = parse_ssh_config(CONFIG, &home(), "me");
        let first = import_candidates(&store, &c, &["db".into()]).unwrap();
        assert_eq!(first.created, ["db"]);
        let all = import_candidates(&store, &c, &[]).unwrap();
        assert_eq!(all.created, ["web-01", "web-02", "bastion"]);
        assert_eq!(all.skipped, ["db"]);
        assert_eq!(store.list().unwrap().len(), 4);
    }
}
