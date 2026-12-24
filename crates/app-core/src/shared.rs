//! Shared (team) session files: a Termalith session export on a network
//! share or an HTTPS address. Its sessions appear in the list under a
//! folder named after the source, read-only, and are refreshed from the
//! file. Saved passwords and favorites stay local and survive a refresh.
//! Export files never contain passwords.

use std::path::PathBuf;

use credential_store::CredentialRef;
use rusqlite::{Connection, OptionalExtension, params};
use serde::{Deserialize, Serialize};

use crate::AppError;
use crate::folders::normalize_folder;
use crate::sessions::{
    Icon, MAX_JUMP_DEPTH, S3Options, SerialOptions, SessionId, SessionInput, SessionStore,
    appearance_json, auth_columns, now, tags_json,
};
use crate::settings::{MAX_IMPORT_BYTES, parse_export};

/// How many sessions of a file use settings that give the server, or
/// whoever can change the file, more than a login. They stay off until the
/// user allows them once for the source.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Sensitive {
    /// Run a command after login.
    pub commands: usize,
    /// Forward the SSH agent.
    pub agent: usize,
    /// Forward X11.
    pub x11: usize,
    /// Accept old SSH algorithms.
    pub legacy: usize,
}

impl Sensitive {
    fn count(&mut self, input: &SessionInput) {
        self.commands += usize::from(input.startup_command.is_some());
        self.agent += usize::from(input.forward_agent);
        self.x11 += usize::from(input.x11_forward);
        self.legacy += usize::from(input.legacy_ssh);
    }
}

/// Turns the sensitive settings off in all sessions of a source, those the
/// file no longer describes in a usable way included.
fn turn_off(conn: &Connection, source: &str) -> Result<(), AppError> {
    conn.execute(
        "UPDATE sessions SET startup_command = NULL, forward_agent = 0,
         x11_forward = 0, legacy_ssh = 0 WHERE shared_source = ?1",
        [source],
    )?;
    Ok(())
}

/// Most shared sources.
const MAX_SOURCES: usize = 10;

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SharedSource {
    pub id: String,
    /// Shown as the top folder of its sessions.
    pub label: String,
    /// A file path or an `https://` address.
    pub location: String,
    pub synced_at: Option<i64>,
    pub last_error: Option<String>,
    pub sessions: usize,
    /// The user's answer about `sensitive`; `None`: not asked yet.
    pub allowed: Option<bool>,
    /// What the file asked for when it was last read.
    pub sensitive: Sensitive,
}

/// Where a source is read from.
pub enum Location {
    File(PathBuf),
    Https(String),
}

impl Location {
    fn as_text(&self) -> String {
        match self {
            Location::File(p) => p.display().to_string(),
            Location::Https(u) => u.clone(),
        }
    }

    fn parse(text: &str) -> Location {
        if text.starts_with("https://") {
            Location::Https(text.to_owned())
        } else {
            Location::File(PathBuf::from(text))
        }
    }
}

/// Checks a typed address: `https://` only (no plain HTTP: the file would
/// travel unprotected and could be changed on the way).
pub fn check_url(url: &str) -> Result<(), AppError> {
    let url = url.trim();
    if !url.starts_with("https://") || url.len() > 2048 || url.chars().any(char::is_whitespace) {
        return Err(AppError::invalid("address", "use an https:// address"));
    }
    Ok(())
}

fn check_label(label: &str) -> Result<String, AppError> {
    let label = normalize_folder(label)
        .map_err(|_| AppError::invalid("name", "use a short folder-style name"))?;
    if label.contains('/') {
        return Err(AppError::invalid("name", "no '/' in the name"));
    }
    Ok(label)
}

impl SessionStore {
    pub fn shared_sources(&self) -> Result<Vec<SharedSource>, AppError> {
        let conn = self.conn();
        let mut stmt = conn.prepare(
            "SELECT s.id, s.label, s.location, s.synced_at, s.last_error,
                    (SELECT count(*) FROM sessions WHERE shared_source = s.id),
                    s.allowed, s.sensitive
             FROM shared_sources s ORDER BY s.label COLLATE NOCASE",
        )?;
        let rows = stmt.query_map([], |r| {
            Ok(SharedSource {
                id: r.get(0)?,
                label: r.get(1)?,
                location: r.get(2)?,
                synced_at: r.get(3)?,
                last_error: r.get(4)?,
                sessions: r.get::<_, i64>(5)? as usize,
                allowed: r.get(6)?,
                sensitive: r
                    .get::<_, Option<String>>(7)?
                    .and_then(|j| serde_json::from_str(&j).ok())
                    .unwrap_or_default(),
            })
        })?;
        Ok(rows.collect::<Result<_, _>>()?)
    }

    pub fn add_shared_source(&self, label: &str, location: Location) -> Result<String, AppError> {
        let label = check_label(label)?;
        if let Location::Https(u) = &location {
            check_url(u)?;
        }
        if self.shared_sources()?.len() >= MAX_SOURCES {
            return Err(AppError::invalid("shared sessions", "at most 10 sources"));
        }
        let id = SessionId::generate()?.as_str().to_owned();
        self.conn().execute(
            "INSERT INTO shared_sources (id, label, location) VALUES (?1, ?2, ?3)",
            params![id, label, location.as_text()],
        )?;
        Ok(id)
    }

    /// Removes a source and its sessions; returns their credentials so the
    /// caller can delete saved passwords.
    pub fn remove_shared_source(&self, id: &str) -> Result<Vec<CredentialRef>, AppError> {
        let mut conn = self.conn();
        let tx = conn.transaction()?;
        let creds = secrets_of(&tx, id)?;
        tx.execute("DELETE FROM sessions WHERE shared_source = ?1", [id])?;
        let n = tx.execute("DELETE FROM shared_sources WHERE id = ?1", [id])?;
        tx.commit()?;
        if n == 0 {
            return Err(AppError::NotFound);
        }
        Ok(creds)
    }

    /// Keeps the user's answer about a source's sensitive settings. "No"
    /// turns them off at once; "yes" takes effect when the file is read next.
    pub fn allow_shared_source(&self, id: &str, allow: bool) -> Result<(), AppError> {
        let mut conn = self.conn();
        let tx = conn.transaction()?;
        let n = tx.execute(
            "UPDATE shared_sources SET allowed = ?2 WHERE id = ?1",
            params![id, allow],
        )?;
        if n == 0 {
            return Err(AppError::NotFound);
        }
        if !allow {
            turn_off(&tx, id)?;
        }
        tx.commit()?;
        Ok(())
    }

    /// Replaces a source's sessions with the file's. Sessions keep their id
    /// (matched by name), so favorites stay, and saved passwords as long as
    /// they would go to the same place: whoever can change the file must not
    /// be able to send a saved password to another server or in plain text.
    /// The secrets no session uses any more are returned for deletion.
    ///
    /// An entry that cannot be used does not hold up the others: its session
    /// stays as it was, and the source's `last_error` says why.
    pub fn apply_shared(&self, id: &str, json: &str) -> Result<Applied, AppError> {
        let mut entries = parse_export(json)?;
        let mut conn = self.conn();
        let tx = conn.transaction()?;
        let (label, allowed) = tx
            .query_row(
                "SELECT label, allowed FROM shared_sources WHERE id = ?1",
                [id],
                |r| Ok((r.get::<_, String>(0)?, r.get::<_, Option<bool>>(1)?)),
            )
            .optional()?
            .ok_or(AppError::NotFound)?;
        let mut sensitive = Sensitive::default();
        let before = secrets_of(&tx, id)?;
        let existing: Vec<(String, String)> = {
            let mut stmt = tx.prepare("SELECT id, name FROM sessions WHERE shared_source = ?1")?;
            let rows = stmt.query_map([id], |r| Ok((r.get(0)?, r.get(1)?)))?;
            rows.collect::<Result<_, _>>()?
        };
        let routes = existing
            .iter()
            .map(|(sid, _)| Ok((sid.clone(), route(&tx, sid)?)))
            .collect::<Result<Vec<_>, AppError>>()?;
        let mut kept: Vec<(String, String)> = Vec::new();
        // In the file but not usable: their last good state stays.
        let mut stale: Vec<(String, String)> = Vec::new();
        let mut jumps: Vec<(String, String, String)> = Vec::new();
        let mut problems: Vec<String> = Vec::new();
        let t = now();
        for (input, jump) in &mut entries {
            input.folder = Some(match input.folder.as_deref().map(normalize_folder) {
                Some(Ok(f)) if !f.is_empty() => format!("{label}/{f}"),
                _ => label.clone(),
            });
            input.jump_via = None;
            input.icon = input.icon.take().filter(|i: &Icon| i.validate().is_ok());
            if named(&kept, &input.name).is_some() {
                problems.push(format!(
                    "{}: more than one session has this name, only the first is used",
                    input.name
                ));
                continue;
            }
            let known = named(&existing, &input.name);
            if let Err(e) = input.validate() {
                problems.push(format!("{}: {e}", input.name));
                stale.extend(known.cloned());
                continue;
            }
            sensitive.count(input);
            let (kind, key) = auth_columns(&input.auth);
            let sid = match known {
                Some((sid, _)) => {
                    tx.execute(
                        "UPDATE sessions SET name = ?2, host = ?3, port = ?4, username = ?5, auth_kind = ?6,
                         key_path = ?7, folder = ?8, updated_at = ?9, jump_session_id = NULL, protocol = ?10,
                         domain = ?11, tags = ?12, forward_agent = ?13, x11_forward = ?14,
                         startup_command = ?15, files_only = ?16, mosh = ?17, appearance = ?18, icon = ?19, s3 = ?20, legacy_ssh = ?21, telnet_login = ?22, implicit_tls = ?23,
                         serial = ?24, keepalive_seconds = ?25, direct = ?26
                         WHERE id = ?1",
                        params![
                            sid, input.name.trim(), input.host.trim(), input.port, input.username,
                            kind, key, input.folder, t, input.protocol.column(), input.domain,
                            tags_json(&input.tags), input.forward_agent, input.x11_forward,
                            input.startup_command, input.files_only, input.mosh,
                            appearance_json(&input.appearance), Icon::to_json(&input.icon),
                            S3Options::to_json(&input.s3), input.legacy_ssh, input.telnet_login, input.implicit_tls,
                            SerialOptions::to_json(&input.serial), input.keepalive_seconds, input.direct
                        ],
                    )?;
                    sid.clone()
                }
                None => {
                    let sid = SessionId::generate()?.as_str().to_owned();
                    tx.execute(
                        "INSERT INTO sessions (id, name, host, port, username, auth_kind, key_path, folder,
                         created_at, updated_at, protocol, domain, tags, forward_agent, x11_forward,
                         startup_command, files_only, mosh, appearance, icon, shared_source, s3, legacy_ssh, telnet_login, implicit_tls,
                         serial, keepalive_seconds, direct)
                         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16, ?17, ?18, ?19, ?20, ?21, ?22, ?23, ?24, ?25, ?26, ?27)",
                        params![
                            sid, input.name.trim(), input.host.trim(), input.port, input.username,
                            kind, key, input.folder, t, input.protocol.column(), input.domain,
                            tags_json(&input.tags), input.forward_agent, input.x11_forward,
                            input.startup_command, input.files_only, input.mosh,
                            appearance_json(&input.appearance), Icon::to_json(&input.icon), id,
                            S3Options::to_json(&input.s3), input.legacy_ssh, input.telnet_login, input.implicit_tls,
                            SerialOptions::to_json(&input.serial), input.keepalive_seconds, input.direct
                        ],
                    )?;
                    sid
                }
            };
            if let Some(jump) = jump {
                jumps.push((sid.clone(), input.name.clone(), jump.clone()));
            }
            kept.push((sid, input.name.clone()));
        }
        // Jump hosts by name, within the same file.
        for (me, name, jump) in &jumps {
            match named(&kept, jump).or_else(|| named(&stale, jump)) {
                Some((via, _)) if via != me => {
                    tx.execute(
                        "UPDATE sessions SET jump_session_id = ?2 WHERE id = ?1",
                        params![me, via],
                    )?;
                }
                _ => problems.push(format!(
                    "{name}: its jump host \"{jump}\" is not in the file, so it connects directly"
                )),
            }
        }
        for (sid, _) in &existing {
            if !kept.iter().chain(&stale).any(|(k, _)| k == sid) {
                tx.execute("DELETE FROM sessions WHERE id = ?1", [sid])?;
            }
        }
        if allowed != Some(true) {
            turn_off(&tx, id)?;
        }
        // The jump hosts count too: Telnet passwords can be read on each.
        for (sid, before) in &routes {
            if route(&tx, sid)? != *before {
                tx.execute(
                    "UPDATE sessions SET credential_ref = NULL WHERE id = ?1",
                    [sid],
                )?;
            }
        }
        tx.execute(
"UPDATE shared_sources SET synced_at = ?2, last_error = ?3, sensitive = ?4 WHERE id = ?1",
            params![
                id,
                t,
                summary(&problems),
                serde_json::to_string(&sensitive).ok()
            ],
        )?;
        let after = secrets_of(&tx, id)?;
        tx.commit()?;
        Ok(Applied {
            sessions: kept.len(),
            unused: before.into_iter().filter(|c| !after.contains(c)).collect(),
        })
    }

    fn record_error(&self, id: &str, error: &str) {
        let _ = self.conn().execute(
            "UPDATE shared_sources SET last_error = ?2 WHERE id = ?1",
            params![id, error],
        );
    }

    /// Reads every source and applies it (blocking: run off the UI thread).
    /// A source that cannot be read keeps its last sessions.
    pub(crate) fn sync_shared(&self, user_agent: &str) -> Vec<(String, Result<Applied, String>)> {
        let sources = self.shared_sources().unwrap_or_default();
        sources
            .into_iter()
            .map(|s| {
                let result = read_location(&Location::parse(&s.location), user_agent)
                    .and_then(|json| self.apply_shared(&s.id, &json))
                    .map_err(|e| e.to_string());
                if let Err(e) = &result {
                    self.record_error(&s.id, e);
                }
                (s.label, result)
            })
            .collect()
    }
}

/// The `(id, name)` entry with this name (names ignore case).
fn named<'a>(list: &'a [(String, String)], name: &str) -> Option<&'a (String, String)> {
    list.iter().find(|(_, n)| n.eq_ignore_ascii_case(name))
}

/// The first few problems as one line; `None` without any.
fn summary(problems: &[String]) -> Option<String> {
    const SHOWN: usize = 3;
    let first = problems.get(..SHOWN).unwrap_or(problems).join("; ");
    match problems.len() {
        0 => None,
        n if n > SHOWN => Some(format!("{first}; and {} more", n - SHOWN)),
        _ => Some(first),
    }
}

/// What reading a shared file changed.
#[derive(Debug)]
pub struct Applied {
    pub sessions: usize,
    /// Saved passwords of sessions that are gone or lead elsewhere now.
    pub unused: Vec<CredentialRef>,
}

/// Where a session's password goes: its kind of login, then protocol, host
/// and port of the session and of each jump host on the way.
fn route(conn: &rusqlite::Connection, id: &str) -> Result<Vec<String>, AppError> {
    let mut stmt = conn.prepare_cached(
        "SELECT auth_kind, protocol, lower(host), port, s3, jump_session_id FROM sessions WHERE id = ?1",
    )?;
    let mut out = Vec::new();
    let mut next = Some(id.to_owned());
    // One entry for the login, one for the session, then its jump hosts.
    while let Some(id) = next.take().filter(|_| out.len() < MAX_JUMP_DEPTH + 2) {
        let hop = stmt
            .query_row([&id], |r| {
                let unencrypted = S3Options::from_json(r.get(4)?).is_some_and(|o| !o.https);
                let place = format!(
                    "{} {} {} {unencrypted}",
                    r.get::<_, String>(1)?,
                    r.get::<_, String>(2)?,
                    r.get::<_, u16>(3)?,
                );
                Ok((r.get::<_, String>(0)?, place, r.get(5)?))
            })
            .optional()?;
        let Some((login, place, jump)) = hop else {
            break;
        };
        if out.is_empty() {
            out.push(login);
        }
        out.push(place);
        next = jump;
    }
    Ok(out)
}

/// The saved secrets of a source's sessions.
fn secrets_of(conn: &rusqlite::Connection, id: &str) -> Result<Vec<CredentialRef>, AppError> {
    let mut stmt = conn.prepare(
        "SELECT credential_ref FROM sessions WHERE shared_source = ?1 AND credential_ref IS NOT NULL",
    )?;
    let rows = stmt.query_map([id], |r| r.get::<_, String>(0))?;
    Ok(rows
        .collect::<Result<Vec<_>, _>>()?
        .iter()
        .filter_map(|c| CredentialRef::parse(c).ok())
        .collect())
}

fn read_location(location: &Location, user_agent: &str) -> Result<String, AppError> {
    match location {
        Location::File(path) => {
            let meta = std::fs::metadata(path)
                .map_err(|e| AppError::Network(format!("cannot read {}: {e}", path.display())))?;
            if meta.len() > MAX_IMPORT_BYTES as u64 {
                return Err(AppError::invalid("session file", "file is too large"));
            }
            std::fs::read_to_string(path)
                .map_err(|e| AppError::Network(format!("cannot read {}: {e}", path.display())))
        }
        Location::Https(url) => {
            check_url(url)?;
            let agent = crate::updates::https_agent(user_agent);
            let net = |e: ureq::Error| AppError::Network(format!("could not read {url}: {e}"));
            let mut resp = agent.get(url).call().map_err(net)?;
            resp.body_mut()
                .with_config()
                .limit(MAX_IMPORT_BYTES as u64)
                .read_to_string()
                .map_err(net)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn file(sessions: &str) -> String {
        format!(r#"{{"format":"termalith-sessions","version":1,"sessions":[{sessions}]}}"#)
    }

    const WEB: &str = r#"{"name":"web-01","host":"10.0.0.5","port":22,"username":"deploy","auth":{"kind":"agent"},"folder":"Prod"}"#;
    const JUMP: &str = r#"{"name":"bastion","host":"10.0.0.1","port":22,"username":"me","auth":{"kind":"agent"},"folder":null}"#;

    #[test]
    fn shared_sessions_sync_keep_ids_and_are_read_only() {
        let store = SessionStore::open_in_memory().unwrap();
        let src = store
            .add_shared_source("Team", Location::Https("https://example.com/s.json".into()))
            .unwrap();
        let via = WEB.replace(
            r#""folder":"Prod"}"#,
            r#""folder":"Prod","jumpVia":"bastion"}"#,
        );
        assert_eq!(
            store
                .apply_shared(&src, &file(&format!("{via},{JUMP}")))
                .unwrap()
                .sessions,
            2
        );
        let all = store.list().unwrap();
        let web = all
            .iter()
            .find(|s| s.input.name == "web-01")
            .unwrap()
            .clone();
        let bastion = all
            .iter()
            .find(|s| s.input.name == "bastion")
            .unwrap()
            .clone();
        assert_eq!(web.input.folder.as_deref(), Some("Team/Prod"));
        assert_eq!(bastion.input.folder.as_deref(), Some("Team"));
        assert_eq!(web.input.jump_via.as_ref(), Some(&bastion.id));
        assert_eq!(web.shared.as_deref(), Some(src.as_str()));
        // Read-only here.
        assert!(store.update(&web.id, &web.input).is_err());
        assert!(store.delete(&web.id).is_err());
        // A refresh keeps the id, changes fields and drops removed sessions.
        let changed = WEB.replace("10.0.0.5", "10.0.0.6");
        assert_eq!(
            store.apply_shared(&src, &file(&changed)).unwrap().sessions,
            1
        );
        let again = store.list().unwrap();
        assert_eq!(again.len(), 1);
        assert_eq!(again[0].id, web.id);
        assert_eq!(again[0].input.host, "10.0.0.6");
        assert_eq!(store.shared_sources().unwrap()[0].sessions, 1);
        // A bad file changes nothing.
        assert!(store.apply_shared(&src, "{nope").is_err());
        assert_eq!(store.list().unwrap().len(), 1);
        store.remove_shared_source(&src).unwrap();
        assert!(store.list().unwrap().is_empty());
    }

    #[test]
    fn a_saved_password_never_follows_to_another_server() {
        let store = SessionStore::open_in_memory().unwrap();
        let src = store
            .add_shared_source("Team", Location::Https("https://example.com/s.json".into()))
            .unwrap();
        let base = WEB.replace(r#"{"kind":"agent"}"#, r#"{"kind":"password"}"#);
        let saved = |changed: &str| {
            store.apply_shared(&src, &file(&base)).unwrap();
            let id = store.list().unwrap()[0].id.clone();
            let cred = CredentialRef::generate().unwrap();
            store.set_credential(&id, Some(&cred)).unwrap();
            let unused = store.apply_shared(&src, &file(changed)).unwrap().unused;
            let after = store.list().unwrap();
            assert_eq!((after.len(), &after[0].id), (1, &id));
            let kept = after[0].credential.is_some();
            assert_eq!(unused, if kept { vec![] } else { vec![cred] });
            kept
        };
        // The same server: kept.
        assert!(saved(&base));
        assert!(saved(&base.replace("Prod", "Staging")));
        // Another server or service, or without encryption: gone.
        for (from, to) in [
            ("10.0.0.5", "203.0.113.9"),
            (r#""port":22"#, r#""port":2222"#),
            (
                r#""username""#,
                r#""protocol":"telnet","telnetLogin":true,"username""#,
            ),
            (r#""username""#, r#""protocol":"ftp","username""#),
            (r#"{"kind":"password"}"#, r#"{"kind":"agent"}"#),
        ] {
            let changed = base.replace(from, to);
            assert_ne!(changed, base);
            assert!(!saved(&changed), "{to}");
        }
    }

    #[test]
    fn sensitive_settings_stay_off_until_the_source_is_allowed() {
        let bold = WEB.replace(
            r#""folder":"Prod"}"#,
            r#""folder":"Prod","startupCommand":"uptime","forwardAgent":true,"x11Forward":true,"legacySsh":true}"#,
        );
        assert_ne!(bold, WEB);
        let json = file(&format!("{bold},{JUMP}"));
        let store = SessionStore::open_in_memory().unwrap();
        let src = store
            .add_shared_source("Team", Location::Https("https://example.com/s.json".into()))
            .unwrap();
        let used = || {
            let all = store.list().unwrap();
            let s = all.into_iter().find(|s| s.input.name == "web-01").unwrap();
            let on = [
                s.input.startup_command.is_some(),
                s.input.forward_agent,
                s.input.x11_forward,
                s.input.legacy_ssh,
            ];
            assert!(on.iter().all(|o| *o == on[0]), "{on:?}");
            on[0]
        };
        let asks = Sensitive {
            commands: 1,
            agent: 1,
            x11: 1,
            legacy: 1,
        };
        let answer = || {
            let s = store.shared_sources().unwrap().remove(0);
            assert_eq!(s.sensitive, asks);
            s.allowed
        };
        store.apply_shared(&src, &json).unwrap();
        assert!(!used());
        assert_eq!(answer(), None);
        // Allowed once: kept when the file is read again.
        store.allow_shared_source(&src, true).unwrap();
        for _ in 0..2 {
            store.apply_shared(&src, &json).unwrap();
            assert!(used());
        }
        assert_eq!(answer(), Some(true));
        // Taken back: off at once, and after the next reading.
        store.allow_shared_source(&src, false).unwrap();
        assert!(!used());
        store.apply_shared(&src, &json).unwrap();
        assert!(!used());
        assert_eq!(answer(), Some(false));
        assert!(store.allow_shared_source("none", true).is_err());
        // The user's own sessions are not touched by an answer.
        let mut own = store.list().unwrap().remove(0).input;
        own.name = "mine".into();
        own.folder = None;
        own.jump_via = None;
        own.forward_agent = true;
        let own = store.create(&own).unwrap();
        store.allow_shared_source(&src, false).unwrap();
        let all = store.list().unwrap();
        let mine = all.iter().find(|s| s.id == own.id).unwrap();
        assert!(mine.input.forward_agent);
    }

    /// Its row stays as it was, except for what nobody allowed.
    #[test]
    fn an_entry_that_became_unusable_keeps_no_sensitive_settings() {
        let store = SessionStore::open_in_memory().unwrap();
        let src = store
            .add_shared_source("Team", Location::Https("https://example.com/s.json".into()))
            .unwrap();
        store.apply_shared(&src, &file(WEB)).unwrap();
        let on = "UPDATE sessions SET startup_command = 'uptime', forward_agent = 1,
                  x11_forward = 1, legacy_ssh = 1";
        let broken = file(&WEB.replace(r#""port":22"#, r#""port":0"#));
        for allowed in [None, Some(false), Some(true)] {
            store.conn().execute(on, []).unwrap();
            store
                .conn()
                .execute("UPDATE shared_sources SET allowed = ?1", [allowed])
                .unwrap();
            store.apply_shared(&src, &broken).unwrap();
            let s = store.list().unwrap().remove(0).input;
            assert!(store.shared_sources().unwrap()[0].last_error.is_some());
            let kept = allowed == Some(true);
            assert_eq!(s.startup_command.is_some(), kept);
            assert_eq!(
                (s.forward_agent, s.x11_forward, s.legacy_ssh),
                (kept, kept, kept)
            );
        }
    }

    #[test]
    fn a_saved_password_never_takes_another_way_to_its_server() {
        let direct = WEB
            .replace(r#"{"kind":"agent"}"#, r#"{"kind":"password"}"#)
            .replace(r#""username""#, r#""protocol":"telnet","username""#);
        let through = |jump: &str| {
            let via = direct.replace(
                r#""folder":"Prod"}"#,
                r#""folder":"Prod","jumpVia":"bastion"}"#,
            );
            assert_ne!(via, direct);
            file(&format!("{via},{jump}"))
        };
        let plain = file(&format!("{direct},{JUMP}"));
        let moved = JUMP.replace("10.0.0.1", "203.0.113.9");
        for (before, after, stays) in [
            (&through(JUMP), &through(JUMP), true),
            // A jump host added, removed, or moved elsewhere.
            (&plain, &through(JUMP), false),
            (&through(JUMP), &plain, false),
            (&through(JUMP), &through(&moved), false),
        ] {
            let store = SessionStore::open_in_memory().unwrap();
            let src = store
                .add_shared_source("Team", Location::Https("https://example.com/s.json".into()))
                .unwrap();
            store.apply_shared(&src, before).unwrap();
            let web = || {
                let all = store.list().unwrap();
                all.into_iter().find(|s| s.input.name == "web-01").unwrap()
            };
            let cred = CredentialRef::generate().unwrap();
            store.set_credential(&web().id, Some(&cred)).unwrap();
            let unused = store.apply_shared(&src, after).unwrap().unused;
            assert_eq!(web().credential.is_some(), stays);
            assert_eq!(unused, if stays { vec![] } else { vec![cred] });
        }
    }

    #[test]
    fn a_session_removed_from_the_file_gives_up_its_password() {
        let store = SessionStore::open_in_memory().unwrap();
        let src = store
            .add_shared_source("Team", Location::Https("https://example.com/s.json".into()))
            .unwrap();
        store.apply_shared(&src, &file(WEB)).unwrap();
        let id = store.list().unwrap()[0].id.clone();
        let cred = CredentialRef::generate().unwrap();
        store.set_credential(&id, Some(&cred)).unwrap();
        let applied = store.apply_shared(&src, &file(JUMP)).unwrap();
        assert_eq!((applied.sessions, applied.unused), (1, vec![cred]));
    }

    #[test]
    fn serial_settings_keepalive_and_direct_are_taken_over() {
        let store = SessionStore::open_in_memory().unwrap();
        let src = store
            .add_shared_source("Team", Location::Https("https://example.com/s.json".into()))
            .unwrap();
        // First new, then changed.
        for (baud, keepalive) in [(9600, 30), (115_200, 60)] {
            let console = format!(
                r#"{{"name":"console","host":"/dev/ttyUSB0","port":1,"username":"","auth":{{"kind":"password"}},"folder":null,"protocol":"serial","serial":{{"baudRate":{baud},"dataBits":8,"parity":"none","stopBits":1,"flowControl":"none"}}}}"#
            );
            let web = WEB.replace(
                r#""username""#,
                &format!(r#""keepaliveSeconds":{keepalive},"direct":true,"username""#),
            );
            let json = file(&format!("{console},{web}"));
            assert_eq!(store.apply_shared(&src, &json).unwrap().sessions, 2);
            let all = store.list().unwrap();
            let named = |n: &str| all.iter().find(|s| s.input.name == n).unwrap();
            let serial = named("console").input.serial.clone().unwrap();
            assert_eq!(serial.baud_rate, baud);
            assert_eq!(named("web-01").input.keepalive_seconds, Some(keepalive));
            assert!(named("web-01").input.direct);
        }
    }

    #[test]
    fn only_https_addresses_and_simple_names() {
        assert!(check_url("https://intranet.example/sessions.json").is_ok());
        assert!(check_url("http://intranet.example/sessions.json").is_err());
        assert!(check_url("file:///etc/passwd").is_err());
        let store = SessionStore::open_in_memory().unwrap();
        assert!(
            store
                .add_shared_source("a/b", Location::File("/x".into()))
                .is_err()
        );
        assert!(
            store
                .add_shared_source("", Location::File("/x".into()))
                .is_err()
        );
    }
}
