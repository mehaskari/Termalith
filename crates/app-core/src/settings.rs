//! Application settings and portable session export/import.

use std::collections::{HashMap, HashSet};

use credential_store::CredentialRef;
use rusqlite::{OptionalExtension, params};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use zeroize::Zeroizing;

use crate::sessions::{AuthMethod, SessionId, SessionInput, SessionProtocol, SessionStore};
use crate::ssh_config::link_jump;
use crate::{AppError, ImportReport};

#[cfg_attr(
    feature = "ts",
    derive(ts_rs::TS),
    ts(export, export_to = "../../../apps/desktop/src/generated/")
)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub enum Theme {
    #[default]
    System,
    Dark,
    Light,
}

#[cfg_attr(
    feature = "ts",
    derive(ts_rs::TS),
    ts(export, export_to = "../../../apps/desktop/src/generated/")
)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub enum CursorStyle {
    #[default]
    Block,
    Bar,
    Underline,
}

#[cfg_attr(
    feature = "ts",
    derive(ts_rs::TS),
    ts(export, export_to = "../../../apps/desktop/src/generated/")
)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum ProxyType {
    Socks5,
    Http,
}

/// Proxy for outgoing SSH and Telnet connections (first hop only).
/// An option this version does not know is refused, not dropped: it may be
/// about how the login is protected.
#[cfg_attr(
    feature = "ts",
    derive(ts_rs::TS),
    ts(export, export_to = "../../../apps/desktop/src/generated/")
)]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ProxySetting {
    pub kind: ProxyType,
    pub host: String,
    pub port: u16,
    /// Login for proxies that require one; the password is kept in the OS
    /// credential store (see `Connector::set_proxy_password`).
    #[serde(default)]
    pub username: Option<String>,
}

impl ProxySetting {
    fn validate(&self) -> Result<(), AppError> {
        let h = self.host.trim();
        if h.is_empty()
            || h.len() > 253
            || h.starts_with('-')
            || h.chars().any(|c| c.is_whitespace() || c.is_control())
            || self.port == 0
        {
            return Err(AppError::invalid("proxy", "enter a host and a port"));
        }
        if let Some(u) = &self.username
            && (u.len() > 255 || u.chars().any(char::is_control))
        {
            return Err(AppError::invalid(
                "proxy user name",
                "too long or contains control characters",
            ));
        }
        Ok(())
    }

    /// The proxy with its login, when a user name is set.
    pub fn to_proxy(&self, password: Option<Zeroizing<String>>) -> protocol_ssh::Proxy {
        let username = self
            .username
            .as_deref()
            .map(str::trim)
            .filter(|u| !u.is_empty());
        protocol_ssh::Proxy {
            kind: match self.kind {
                ProxyType::Socks5 => protocol_ssh::ProxyKind::Socks5,
                ProxyType::Http => protocol_ssh::ProxyKind::HttpConnect,
            },
            host: self.host.trim().to_owned(),
            port: self.port,
            auth: username.map(|u| protocol_ssh::ProxyAuth {
                username: u.to_owned(),
                password: password.unwrap_or_default(),
            }),
        }
    }
}

#[cfg_attr(
    feature = "ts",
    derive(ts_rs::TS),
    ts(export, export_to = "../../../apps/desktop/src/generated/")
)]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Settings {
    pub theme: Theme,
    pub font_size: u8,
    pub font_family: String,
    pub cursor_style: CursorStyle,
    pub cursor_blink: bool,
    pub scrollback: u32,
    /// Start a session log for every new terminal.
    pub log_sessions: bool,
    /// Shell id (see `terminal_pty::available_shells`) for new local
    /// terminals; `None` uses the system default.
    pub default_shell: Option<String>,
    /// Copy terminal selections to the clipboard automatically.
    pub copy_on_select: bool,
    /// Right-click in a terminal pastes.
    pub right_click_paste: bool,
    /// Ask before pasting several lines, a download piped into a shell, or
    /// invisible/control characters into a terminal.
    pub paste_warning: bool,
    /// Reconnect SSH tabs whose connection was lost.
    pub auto_reconnect: bool,
    /// Terminal color scheme id; "app" follows the app theme.
    pub terminal_scheme: String,
    /// Proxy for outgoing connections; `None` connects directly.
    pub proxy: Option<ProxySetting>,
    /// Ask GitHub for a newer release at startup and show a small notice
    /// when there is one (on by default since 0.5.9; nothing is downloaded).
    /// Stored as `updateCheck`: the earlier opt-in `checkUpdates` key is
    /// ignored, so every install starts with it on once.
    pub update_check: bool,
    /// Show RDP sessions inside Termalith (experimental, ADR-030).
    pub embedded_rdp: bool,
    /// Show the server monitor bar under SSH terminals (runs a read-only
    /// command on the server every few seconds).
    pub server_monitor: bool,
    /// Color keywords such as error and warning in terminal output.
    pub highlight_output: bool,
    /// Extra words colored like errors, warnings and successes (e.g.
    /// `err-disabled`, `down`, `up`), on top of the built-in ones.
    pub highlight_bad: Vec<String>,
    pub highlight_warn: Vec<String>,
    pub highlight_good: Vec<String>,
    /// With a master password: lock saved passwords after this many minutes
    /// without keyboard or mouse use in Termalith (0 = never). Open
    /// connections stay open.
    pub auto_lock_minutes: u16,
    /// Terminal line height in percent of the font size (100-200).
    pub line_height: u8,
    /// Ask before closing a tab whose connection is open.
    pub confirm_close: bool,
    /// Windows: add installed Unix commands (Microsoft Coreutils, Git for
    /// Windows, MSYS2) to the PATH of local PowerShell and cmd terminals
    /// (M-015, ADR-046).
    pub unix_tools: bool,
    /// Seconds between SSH keepalive messages (0 = off). Keeps firewalls
    /// and NAT from dropping idle connections and notices a dead one after
    /// three unanswered messages.
    pub ssh_keepalive_seconds: u16,
    /// File transfers that run at the same time (1-10); the rest wait.
    pub max_transfers: u8,
}

/// Longest SSH keepalive interval: ten minutes.
pub const MAX_SSH_KEEPALIVE_SECONDS: u16 = 600;

/// Extra keywords per color.
pub const MAX_HIGHLIGHT_WORDS: usize = 50;

/// Longest idle time before saved passwords lock: a day.
pub const MAX_AUTO_LOCK_MINUTES: u16 = 24 * 60;

/// Used when another version stored an idle time this one cannot read.
const UNKNOWN_AUTO_LOCK_MINUTES: u16 = 15;

impl Default for Settings {
    fn default() -> Self {
        Self {
            theme: Theme::System,
            font_size: 13,
            font_family: String::new(),
            cursor_style: CursorStyle::Block,
            cursor_blink: true,
            scrollback: 5000,
            log_sessions: false,
            default_shell: None,
            copy_on_select: false,
            right_click_paste: false,
            paste_warning: true,
            auto_reconnect: true,
            terminal_scheme: "app".into(),
            proxy: None,
            update_check: true,
            embedded_rdp: false,
            server_monitor: false,
            highlight_output: false,
            highlight_bad: Vec::new(),
            highlight_warn: Vec::new(),
            highlight_good: Vec::new(),
            auto_lock_minutes: 0,
            line_height: 100,
            confirm_close: false,
            unix_tools: false,
            ssh_keepalive_seconds: 30,
            max_transfers: crate::transfers::MAX_CONCURRENT_TRANSFERS as u8,
        }
    }
}

impl Settings {
    pub fn validate(&self) -> Result<(), AppError> {
        if !(8..=32).contains(&self.font_size) {
            return Err(AppError::invalid("font size", "must be 8-32"));
        }
        for list in [
            &self.highlight_bad,
            &self.highlight_warn,
            &self.highlight_good,
        ] {
            if list.len() > MAX_HIGHLIGHT_WORDS
                || list.iter().any(|w| {
                    let w = w.trim();
                    w.is_empty() || w.chars().count() > 40 || w.chars().any(char::is_control)
                })
            {
                return Err(AppError::invalid(
                    "keyword colors",
                    "up to 50 words per color, each 1-40 characters",
                ));
            }
        }
        if !(100..=200).contains(&self.line_height) {
            return Err(AppError::invalid("line height", "must be 100-200 %"));
        }
        if self.ssh_keepalive_seconds != 0
            && !(5..=MAX_SSH_KEEPALIVE_SECONDS).contains(&self.ssh_keepalive_seconds)
        {
            return Err(AppError::invalid("keepalive", "off, or 5 to 600 seconds"));
        }
        if !(1..=crate::transfers::MAX_TRANSFER_LIMIT).contains(&self.max_transfers) {
            return Err(AppError::invalid("transfers at once", "must be 1-10"));
        }
        if self.auto_lock_minutes > MAX_AUTO_LOCK_MINUTES {
            return Err(AppError::invalid(
                "lock saved passwords",
                "at most 24 hours (1440 minutes)",
            ));
        }
        if self.font_family.chars().count() > 200 || self.font_family.chars().any(char::is_control)
        {
            return Err(AppError::invalid(
                "font family",
                "too long or contains control characters",
            ));
        }
        if let Some(s) = &self.default_shell
            && (s.is_empty() || s.chars().count() > 1024 || s.chars().any(char::is_control))
        {
            return Err(AppError::invalid("default shell", "not a valid shell id"));
        }
        if self.terminal_scheme.is_empty()
            || self.terminal_scheme.len() > 40
            || !self
                .terminal_scheme
                .chars()
                .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-')
        {
            return Err(AppError::invalid("terminal colors", "unknown scheme"));
        }
        if let Some(p) = &self.proxy {
            p.validate()?;
        }
        if !(100..=100_000).contains(&self.scrollback) {
            return Err(AppError::invalid("scrollback", "must be 100-100000 lines"));
        }
        Ok(())
    }
}

const SETTINGS_KEY: &str = "app";
/// Reference to the proxy password in the OS credential store.
const PROXY_CREDENTIAL_KEY: &str = "proxy_credential";

/// Reads stored settings. A value this version does not know (another
/// version wrote it) costs only that setting, which gets its default.
fn read_settings(json: &str) -> Settings {
    if let Ok(s) = serde_json::from_str::<Settings>(json)
        && s.validate().is_ok()
    {
        return s;
    }
    let stored: Map<String, Value> = serde_json::from_str(json).unwrap_or_default();
    let mut good = Settings::default();
    for (key, value) in stored {
        let Ok(Value::Object(mut next)) = serde_json::to_value(&good) else {
            continue;
        };
        let is_number = value.is_u64();
        next.insert(key.clone(), value);
        match serde_json::from_value::<Settings>(Value::Object(next)) {
            Ok(s) if s.validate().is_ok() => good = s,
            // The default is "never": keep locking instead.
            _ if key == "autoLockMinutes" => {
                good.auto_lock_minutes = if is_number {
                    MAX_AUTO_LOCK_MINUTES
                } else {
                    UNKNOWN_AUTO_LOCK_MINUTES
                };
            }
            _ => {}
        }
    }
    good
}

impl SessionStore {
    fn stored_settings(&self) -> Result<Option<String>, AppError> {
        Ok(self
            .conn()
            .query_row(
                "SELECT value FROM settings WHERE key = ?1",
                [SETTINGS_KEY],
                |r| r.get(0),
            )
            .optional()?)
    }

    /// Stored settings; defaults for anything missing or unreadable (for
    /// the proxy see [`Self::proxy_setting`]).
    pub fn settings(&self) -> Result<Settings, AppError> {
        Ok(self
            .stored_settings()?
            .map(|json| read_settings(&json))
            .unwrap_or_default())
    }

    /// The `proxy` value as stored, when there is one this version cannot
    /// use, and why.
    fn unreadable_proxy(&self) -> Result<Option<(Value, String)>, AppError> {
        let stored = self
            .stored_settings()?
            .and_then(|json| serde_json::from_str::<Map<String, Value>>(&json).ok())
            .and_then(|mut all| all.remove("proxy"));
        let Some(stored) = stored else {
            return Ok(None);
        };
        let why = match serde_json::from_value::<Option<ProxySetting>>(stored.clone()) {
            Ok(None) => return Ok(None),
            Ok(Some(p)) => match p.validate() {
                Ok(()) => return Ok(None),
                Err(e) => e.to_string(),
            },
            Err(e) => e.to_string(),
        };
        Ok(Some((stored, why)))
    }

    /// The proxy to connect through. One that is set but unreadable is an
    /// error: connecting without it would go around it unnoticed.
    pub fn proxy_setting(&self) -> Result<Option<ProxySetting>, AppError> {
        if let Some((_, why)) = self.unreadable_proxy()? {
            return Err(AppError::invalid(
                "proxy",
                format!(
                    "this version cannot use the saved one ({why}). Choose a proxy in Settings → Proxy and save; after that it can also be turned off"
                ),
            ));
        }
        Ok(self.settings()?.proxy)
    }

    pub fn save_settings(&self, s: &Settings) -> Result<(), AppError> {
        s.validate()?;
        let mut json = serde_json::to_value(s).map_err(|e| AppError::Db(e.to_string()))?;
        // The caller saw "no proxy": only choosing another one replaces it.
        if s.proxy.is_none()
            && let Some((stored, _)) = self.unreadable_proxy()?
        {
            json["proxy"] = stored;
        }
        self.conn().execute(
            "INSERT INTO settings (key, value) VALUES (?1, ?2)
             ON CONFLICT(key) DO UPDATE SET value = excluded.value",
            params![SETTINGS_KEY, json.to_string()],
        )?;
        Ok(())
    }

    pub fn proxy_credential(&self) -> Result<Option<CredentialRef>, AppError> {
        let raw: Option<String> = self
            .conn()
            .query_row(
                "SELECT value FROM settings WHERE key = ?1",
                [PROXY_CREDENTIAL_KEY],
                |r| r.get(0),
            )
            .optional()?;
        Ok(raw.and_then(|r| CredentialRef::parse(&r).ok()))
    }

    pub fn set_proxy_credential(&self, cred: Option<&CredentialRef>) -> Result<(), AppError> {
        match cred {
            Some(c) => self.conn().execute(
                "INSERT INTO settings (key, value) VALUES (?1, ?2)
                 ON CONFLICT(key) DO UPDATE SET value = excluded.value",
                params![PROXY_CREDENTIAL_KEY, c.as_str()],
            )?,
            None => self.conn().execute(
                "DELETE FROM settings WHERE key = ?1",
                [PROXY_CREDENTIAL_KEY],
            )?,
        };
        Ok(())
    }
}

// ---------------------------------------------------------------- export

pub const EXPORT_FORMAT: &str = "termalith-sessions";
/// Readers ignore fields they do not know and refuse a higher version. So
/// raise it when a file must not be read without its new field (one that
/// protects the connection, or changes what another field means).
pub const EXPORT_VERSION: u32 = 1;
/// Refuse absurdly large imports (pasted text).
pub const MAX_IMPORT_BYTES: usize = 5 * 1024 * 1024;
pub const MAX_IMPORT_SESSIONS: usize = 10_000;

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct ExportFile {
    format: String,
    version: u32,
    sessions: Vec<ExportedSession>,
}

/// A session without secrets or credential references. The jump host is
/// referred to by name so the file is portable between machines.
#[derive(Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct ExportedSession {
    name: String,
    host: String,
    port: u16,
    username: String,
    auth: AuthMethod,
    folder: Option<String>,
    #[serde(default)]
    favorite: bool,
    #[serde(default)]
    jump_via: Option<String>,
    #[serde(default)]
    protocol: SessionProtocol,
    #[serde(default)]
    domain: Option<String>,
    #[serde(default)]
    tags: Vec<String>,
    #[serde(default)]
    forward_agent: bool,
    #[serde(default)]
    x11_forward: bool,
    #[serde(default)]
    startup_command: Option<String>,
    #[serde(default)]
    files_only: bool,
    #[serde(default)]
    mosh: bool,
    #[serde(default)]
    appearance: Option<crate::sessions::Appearance>,
    #[serde(default)]
    icon: Option<crate::sessions::Icon>,
    #[serde(default)]
    s3: Option<crate::sessions::S3Options>,
    /// Legacy SSH algorithms allowed (ADR-043).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    legacy_ssh: bool,
    /// Telnet automatic login (ADR-044); the password never travels.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    telnet_login: bool,
    /// Implicit FTPS (ADR-045).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    implicit_tls: bool,
    /// Serial sessions' line settings.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    serial: Option<crate::sessions::SerialOptions>,
    /// Per-session SSH keepalive; absent: as in Settings.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    keepalive_seconds: Option<u16>,
    /// Ignores the proxy in Settings.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    direct: bool,
}

/// Serializes every session as versioned JSON. Never includes secrets.
pub fn export_sessions(store: &SessionStore) -> Result<String, AppError> {
    export_sessions_in(store, None)
}

/// Whether `folder` is `root` or inside it (case-insensitive, by path
/// segments: "Lab" contains "lab/Switches" but not "Laboratory").
fn in_folder(folder: Option<&str>, root: &str) -> bool {
    let root = root.trim_matches('/').to_lowercase();
    let Some(f) = folder else { return false };
    let f = f.trim_matches('/').to_lowercase();
    f == root || f.starts_with(&format!("{root}/"))
}

/// [`export_sessions`] limited to folder `folder` and its subfolders, if
/// given. Folder paths are kept as they are.
pub fn export_sessions_in(store: &SessionStore, folder: Option<&str>) -> Result<String, AppError> {
    let mut all = store.list()?;
    let everyone = all.clone();
    if let Some(root) = folder {
        all.retain(|s| in_folder(s.input.folder.as_deref(), root));
    }
    let all = all;
    // Jump hosts outside the folder are named all the same; the importer
    // reports them if the other side does not have them.
    let name_of = |id: &crate::SessionId| {
        everyone
            .iter()
            .find(|s| &s.id == id)
            .map(|s| s.input.name.clone())
    };
    // S3 and Telnet logins are not valid without a user name. If theirs
    // comes from a shared credential, it is written out (ADR-048: nothing
    // else about credentials is).
    let users: std::collections::HashMap<_, _> = store
        .list_credentials()?
        .into_iter()
        .map(|c| (c.id, c.username))
        .collect();
    let user_of = |s: &crate::SessionRecord| {
        let needed = s.input.protocol == crate::SessionProtocol::S3 || s.input.telnet_login;
        match &s.input.credential_id {
            Some(id) if needed && s.input.username.trim().is_empty() => {
                users.get(id).cloned().unwrap_or_default()
            }
            _ => s.input.username.clone(),
        }
    };
    let file = ExportFile {
        format: EXPORT_FORMAT.into(),
        version: EXPORT_VERSION,
        sessions: all
            .iter()
            .map(|s| ExportedSession {
                name: s.input.name.clone(),
                host: s.input.host.clone(),
                port: s.input.port,
                username: user_of(s),
                auth: s.input.auth.clone(),
                folder: s.input.folder.clone(),
                favorite: s.favorite,
                jump_via: s.input.jump_via.as_ref().and_then(name_of),
                protocol: s.input.protocol,
                domain: s.input.domain.clone(),
                tags: s.input.tags.clone(),
                forward_agent: s.input.forward_agent,
                x11_forward: s.input.x11_forward,
                startup_command: s.input.startup_command.clone(),
                files_only: s.input.files_only,
                mosh: s.input.mosh,
                appearance: s.input.appearance.clone(),
                icon: s.input.icon.clone(),
                s3: s.input.s3.clone(),
                legacy_ssh: s.input.legacy_ssh,
                telnet_login: s.input.telnet_login,
                implicit_tls: s.input.implicit_tls,
                serial: s.input.serial.clone(),
                keepalive_seconds: s.input.keepalive_seconds,
                direct: s.input.direct,
            })
            .collect(),
    };
    serde_json::to_string_pretty(&file).map_err(|e| AppError::Db(e.to_string()))
}

/// The sessions of an export file. The version is looked at first, so a
/// newer file is refused for what it is, whatever else changed in it.
fn read_export(json: &str) -> Result<Vec<ExportedSession>, AppError> {
    #[derive(Deserialize)]
    struct Header {
        format: String,
        version: u64,
    }
    #[derive(Deserialize)]
    struct Body {
        sessions: Vec<Value>,
    }
    let refuse = |reason: String| AppError::invalid("session file", reason);
    let foreign = |e: serde_json::Error| refuse(format!("not a Termalith session export: {e}"));
    if json.len() > MAX_IMPORT_BYTES {
        return Err(refuse("file is too large".into()));
    }
    let header: Header = serde_json::from_str(json).map_err(foreign)?;
    if header.format != EXPORT_FORMAT {
        return Err(refuse("not a Termalith session export".into()));
    }
    if header.version > u64::from(EXPORT_VERSION) {
        return Err(refuse(format!(
            "made by a newer version of Termalith (format {}, this version reads {EXPORT_VERSION}); update Termalith to use it",
            header.version
        )));
    }
    let body: Body = serde_json::from_str(json).map_err(foreign)?;
    if body.sessions.len() > MAX_IMPORT_SESSIONS {
        return Err(refuse("too many sessions".into()));
    }
    body.sessions
        .into_iter()
        .enumerate()
        .map(|(i, entry)| {
            let name = match entry.get("name").and_then(Value::as_str) {
                Some(name) => format!("\"{name}\""),
                None => format!("session {}", i + 1),
            };
            serde_json::from_value(entry).map_err(|e| {
                refuse(format!(
                    "{name} needs a newer version of Termalith or is damaged ({e})"
                ))
            })
        })
        .collect()
}

/// The sessions of an export file as inputs, with each one's jump host by
/// name (for shared session files).
pub(crate) fn parse_export(json: &str) -> Result<Vec<(SessionInput, Option<String>)>, AppError> {
    Ok(read_export(json)?
        .iter()
        .map(|s| (to_input(s), s.jump_via.clone()))
        .collect())
}

/// Imports sessions from [`export_sessions`] output. Existing names are
/// skipped; every entry is validated like a manually created session.
pub fn import_sessions(store: &SessionStore, json: &str) -> Result<ImportReport, AppError> {
    let sessions = read_export(json)?;
    // Exports of 0.8 left the access key out if it came from a shared
    // credential: such an entry is skipped, not the whole file refused.
    let no_key =
        |s: &ExportedSession| s.protocol == crate::SessionProtocol::S3 && s.username.is_empty();
    // Validate everything first so a bad entry doesn't leave a half import.
    for s in sessions.iter().filter(|s| !no_key(s)) {
        to_input(s)
            .validate()
            .map_err(|e| AppError::invalid("import", format!("{}: {e}", s.name)))?;
    }
    // The same name in another folder is another session.
    let place = |folder: Option<&str>, name: &str| {
        let folder = folder.unwrap_or("").trim_matches('/').to_lowercase();
        (folder, name.to_lowercase())
    };
    // One transaction: all of the file or nothing, and one write to disk.
    store.transaction(|conn| {
        let mut taken: HashSet<_> = SessionStore::list_on(conn)?
            .iter()
            .map(|s| place(s.input.folder.as_deref(), &s.input.name))
            .collect();
        let mut report = ImportReport::default();
        let mut created = Vec::new();
        for s in &sessions {
            if no_key(s) {
                report.skipped.push(format!("{} (no access key)", s.name));
                continue;
            }
            if !taken.insert(place(s.folder.as_deref(), &s.name)) {
                report.skipped.push(s.name.clone());
                continue;
            }
            let id = SessionStore::create_on(conn, &to_input(s))?;
            if s.favorite {
                SessionStore::set_favorite_on(conn, &id, true)?;
            }
            report.created.push(s.name.clone());
            created.push((id, s));
        }
        if created.iter().any(|(_, s)| s.jump_via.is_some()) {
            // Name -> (folder, id), in list order.
            let mut by_name: HashMap<String, Vec<(Option<String>, SessionId)>> = HashMap::new();
            for s in SessionStore::list_on(conn)? {
                by_name
                    .entry(s.input.name.to_lowercase())
                    .or_default()
                    .push((s.input.folder, s.id));
            }
            for (id, s) in created {
                let Some(jump) = &s.jump_via else { continue };
                // Jump hosts are named without their folder: one in the
                // session's own folder is the likeliest.
                let named = by_name
                    .get(&jump.to_lowercase())
                    .map(Vec::as_slice)
                    .unwrap_or_default();
                let mut others = named.iter().filter(|(_, x)| *x != id);
                let found = others
                    .clone()
                    .find(|(folder, _)| *folder == s.folder)
                    .or_else(|| others.next())
                    .map(|(_, x)| x);
                if !link_jump(conn, &id, found)? {
                    report
                        .unresolved_jumps
                        .push(format!("{} -> {jump}", s.name));
                }
            }
        }
        Ok(report)
    })
}

fn to_input(s: &ExportedSession) -> SessionInput {
    SessionInput {
        name: s.name.clone(),
        host: s.host.clone(),
        port: s.port,
        username: s.username.clone(),
        auth: s.auth.clone(),
        folder: s.folder.clone(),
        jump_via: None,
        protocol: s.protocol,
        domain: s.domain.clone(),
        tags: s.tags.clone(),
        forward_agent: s.forward_agent,
        x11_forward: s.x11_forward,
        startup_command: s.startup_command.clone(),
        files_only: s.files_only,
        mosh: s.mosh,
        appearance: s.appearance.clone(),
        // A damaged icon in the file must not refuse the session.
        icon: s.icon.clone().filter(|i| i.validate().is_ok()),
        s3: s.s3.clone(),
        legacy_ssh: s.legacy_ssh,
        // Needs a user name, which a shared credential may have supplied.
        telnet_login: s.telnet_login && !s.username.trim().is_empty(),
        implicit_tls: s.implicit_tls,
        // Credentials are not exported (ADR-048).
        credential_id: None,
        serial: s.serial.clone(),
        keepalive_seconds: s.keepalive_seconds,
        direct: s.direct,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn folder_export_keeps_the_folder_and_its_subfolders_only() {
        assert!(in_folder(Some("Lab"), "lab"));
        assert!(in_folder(Some("Lab/Switches"), "Lab/"));
        assert!(!in_folder(Some("Laboratory"), "Lab"));
        assert!(!in_folder(None, "Lab"));
        let store = SessionStore::open_in_memory().unwrap();
        for (name, folder) in [
            ("a", Some("Lab")),
            ("b", Some("Lab/Switches")),
            ("c", Some("Laboratory")),
            ("d", None),
        ] {
            let mut i = input(name);
            i.folder = folder.map(str::to_owned);
            store.create(&i).unwrap();
        }
        let json = export_sessions_in(&store, Some("lab")).unwrap();
        let other = SessionStore::open_in_memory().unwrap();
        import_sessions(&other, &json).unwrap();
        let mut names: Vec<String> = other
            .list()
            .unwrap()
            .into_iter()
            .map(|r| r.input.name)
            .collect();
        names.sort();
        assert_eq!(names, ["a", "b"]);
    }
    use credential_store::CredentialRef;

    #[test]
    fn update_check_is_on_even_after_the_old_opt_out() {
        assert!(Settings::default().update_check);
        let old: Settings = serde_json::from_str(r#"{"checkUpdates":false}"#).unwrap();
        assert!(old.update_check);
        let off: Settings = serde_json::from_str(r#"{"updateCheck":false}"#).unwrap();
        assert!(!off.update_check);
    }

    #[test]
    fn settings_saved_before_line_height_get_the_defaults() {
        let old: Settings = serde_json::from_str(r#"{"fontSize":14}"#).unwrap();
        assert_eq!((old.line_height, old.confirm_close), (100, false));
        assert!(!old.unix_tools, "off until the user turns it on");
        assert_eq!(old.ssh_keepalive_seconds, 30, "as before the setting");
        assert_eq!(crate::connect::keepalive_interval(0), None);
        assert_eq!(
            crate::connect::keepalive_interval(45),
            Some(std::time::Duration::from_secs(45))
        );
        old.validate().unwrap();
    }

    #[test]
    fn settings_default_round_trip_and_validation() {
        let s = SessionStore::open_in_memory().unwrap();
        assert_eq!(s.settings().unwrap(), Settings::default());
        let mut custom = Settings {
            theme: Theme::Light,
            font_size: 15,
            ..Settings::default()
        };
        s.save_settings(&custom).unwrap();
        assert_eq!(s.settings().unwrap(), custom);
        custom.font_size = 99;
        assert!(s.save_settings(&custom).is_err());
        custom.font_size = 15;
        custom.auto_lock_minutes = 15;
        s.save_settings(&custom).unwrap();
        assert_eq!(s.settings().unwrap().auto_lock_minutes, 15);
        custom.auto_lock_minutes = MAX_AUTO_LOCK_MINUTES + 1;
        assert!(s.save_settings(&custom).is_err(), "at most a day");
        custom.auto_lock_minutes = 0;
        custom.line_height = 130;
        custom.confirm_close = true;
        s.save_settings(&custom).unwrap();
        let back = s.settings().unwrap();
        assert_eq!((back.line_height, back.confirm_close), (130, true));
        for bad in [99, 201] {
            custom.line_height = bad;
            assert!(s.save_settings(&custom).is_err(), "line height {bad}");
        }
        custom.line_height = 100;
        for (secs, ok) in [(0, true), (5, true), (600, true), (4, false), (601, false)] {
            custom.ssh_keepalive_seconds = secs;
            assert_eq!(s.save_settings(&custom).is_ok(), ok, "keepalive {secs}");
        }
        custom.ssh_keepalive_seconds = 30;
        custom.highlight_bad = vec!["err-disabled".into(), "down".into()];
        s.save_settings(&custom).unwrap();
        assert_eq!(
            s.settings().unwrap().highlight_bad,
            ["err-disabled", "down"]
        );
        custom.highlight_warn = vec![" ".into()];
        assert!(s.save_settings(&custom).is_err(), "no empty words");
        custom.highlight_warn = vec!["x".repeat(41)];
        assert!(s.save_settings(&custom).is_err(), "words are short");
        custom.highlight_warn = (0..51).map(|i| format!("w{i}")).collect();
        assert!(s.save_settings(&custom).is_err(), "at most 50 per color");
        custom.highlight_warn = Vec::new();
        custom.scrollback = 10;
        assert!(s.save_settings(&custom).is_err());
        custom.scrollback = 5000;
        custom.proxy = Some(ProxySetting {
            kind: ProxyType::Socks5,
            host: "".into(),
            port: 1080,
            username: None,
        });
        assert!(s.save_settings(&custom).is_err(), "proxy needs a host");
        custom.proxy = Some(ProxySetting {
            kind: ProxyType::Http,
            host: "proxy.corp".into(),
            port: 3128,
            username: Some("alice".into()),
        });
        s.save_settings(&custom).unwrap();
        assert_eq!(s.settings().unwrap().proxy, custom.proxy);
        let mut bad = custom.clone();
        bad.proxy.as_mut().unwrap().username = Some("a\nb".into());
        assert!(
            s.save_settings(&bad).is_err(),
            "control characters in the user name"
        );
        // A saved proxy from before user names existed still loads.
        let old: ProxySetting =
            serde_json::from_str(r#"{"kind":"socks5","host":"p","port":1080}"#).unwrap();
        assert_eq!(old.username, None);
        assert!(old.to_proxy(None).auth.is_none());
        // Partial JSON (older version) fills defaults.
        let parsed: Settings = serde_json::from_str(r#"{"theme":"dark"}"#).unwrap();
        assert_eq!(parsed.font_size, 13);
    }

    fn input(name: &str) -> SessionInput {
        SessionInput {
            name: name.into(),
            host: "h.example.com".into(),
            port: 22,
            username: "u".into(),
            auth: AuthMethod::Password,
            folder: Some("F".into()),
            jump_via: None,
            protocol: SessionProtocol::Ssh,
            domain: None,
            tags: Vec::new(),
            forward_agent: false,
            x11_forward: false,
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
        }
    }

    #[test]
    fn import_keeps_sessions_with_the_same_name_in_other_folders() {
        let src = SessionStore::open_in_memory().unwrap();
        for folder in ["Paris", "Berlin"] {
            let mut gw = input("gateway");
            gw.folder = Some(folder.into());
            let gw = src.create(&gw).unwrap();
            let mut sw = input("switch");
            sw.folder = Some(folder.into());
            sw.jump_via = Some(gw.id);
            src.create(&sw).unwrap();
        }
        let json = export_sessions(&src).unwrap();
        let dst = SessionStore::open_in_memory().unwrap();
        let report = import_sessions(&dst, &json).unwrap();
        assert_eq!((report.created.len(), report.skipped.len()), (4, 0));
        let all = dst.list().unwrap();
        for s in all.iter().filter(|s| s.input.name == "switch") {
            let jump = s.input.jump_via.as_ref().unwrap();
            let jump = all.iter().find(|x| &x.id == jump).unwrap();
            assert_eq!(jump.input.folder, s.input.folder, "its own gateway");
        }
        // Once more: everything is there already.
        let again = import_sessions(&dst, &json).unwrap();
        assert_eq!((again.created.len(), again.skipped.len()), (0, 4));
    }

    #[test]
    fn sessions_with_a_shared_login_can_be_exported_and_imported() {
        let src = SessionStore::open_in_memory().unwrap();
        let (cred, _) = src.create_credential("bucket keys", "ACCESSKEYID").unwrap();
        let mut s3 = input("backups");
        s3.protocol = crate::SessionProtocol::S3;
        s3.s3 = Some(serde_json::from_value(serde_json::json!({ "bucket": "backups" })).unwrap());
        let mut telnet = input("old switch");
        telnet.protocol = crate::SessionProtocol::Telnet;
        telnet.telnet_login = true;
        for mut s in [s3, telnet] {
            s.username = String::new();
            s.credential_id = Some(cred.clone());
            src.create(&s).unwrap();
        }
        let json = export_sessions(&src).unwrap();
        assert!(!json.contains("bucket keys") && !json.contains(cred.as_str()));
        let dst = SessionStore::open_in_memory().unwrap();
        assert_eq!(import_sessions(&dst, &json).unwrap().created.len(), 2);
        assert!(
            dst.list()
                .unwrap()
                .iter()
                .all(|s| s.input.username == "ACCESSKEYID" && s.input.credential_id.is_none())
        );

        // A file written by 0.8.0: only the entry without a key is left out.
        let old = json.replace("ACCESSKEYID", "");
        let dst = SessionStore::open_in_memory().unwrap();
        let report = import_sessions(&dst, &old).unwrap();
        assert_eq!(report.created, ["old switch"]);
        assert_eq!(report.skipped, ["backups (no access key)"]);
    }

    #[test]
    fn export_has_no_secrets_and_round_trips_with_jumps() {
        let src = SessionStore::open_in_memory().unwrap();
        let bastion = src.create(&input("bastion")).unwrap();
        let cred = CredentialRef::generate().unwrap();
        src.set_credential(&bastion.id, Some(&cred)).unwrap();
        src.set_favorite(&bastion.id, true).unwrap();
        let mut tagged = bastion.input.clone();
        tagged.tags = vec!["edge".into()];
        tagged.startup_command = Some("cd /srv".into());
        let mut files = input("files");
        files.files_only = true;
        src.create(&files).unwrap();
        src.update(&bastion.id, &tagged).unwrap();
        let mut app = input("app");
        app.jump_via = Some(bastion.id.clone());
        app.legacy_ssh = true;
        src.create(&app).unwrap();

        let json = export_sessions(&src).unwrap();
        assert!(!json.contains(cred.as_str()), "credential reference leaked");
        assert!(!json.contains("ses-"), "internal ids leaked");
        assert!(json.contains("\"jumpVia\": \"bastion\""));

        let dst = SessionStore::open_in_memory().unwrap();
        let report = import_sessions(&dst, &json).unwrap();
        assert_eq!(report.created.len(), 3);
        let all = dst.list().unwrap();
        assert!(
            all.iter()
                .any(|s| s.input.name == "files" && s.input.files_only)
        );
        let b = all.iter().find(|s| s.input.name == "bastion").unwrap();
        let a = all.iter().find(|s| s.input.name == "app").unwrap();
        assert!(b.favorite);
        assert_eq!(b.input.tags, ["edge"]);
        assert_eq!(b.input.startup_command.as_deref(), Some("cd /srv"));
        assert!(!b.has_saved_secret, "secrets are never imported");
        assert_eq!(a.input.jump_via.as_ref(), Some(&b.id));
        assert!(a.input.legacy_ssh, "the legacy algorithms choice travels");
        assert!(!b.input.legacy_ssh);
        assert_eq!(json.matches("legacySsh").count(), 1, "written only when on");

        // Importing again skips everything.
        let again = import_sessions(&dst, &json).unwrap();
        assert!(again.created.is_empty());
        assert_eq!(again.skipped.len(), 3);
    }

    #[test]
    fn import_rejects_bad_files_without_partial_writes() {
        let s = SessionStore::open_in_memory().unwrap();
        assert!(import_sessions(&s, "not json").is_err());
        assert!(import_sessions(&s, r#"{"format":"other","version":1,"sessions":[]}"#).is_err());
        assert!(
            import_sessions(
                &s,
                r#"{"format":"termalith-sessions","version":99,"sessions":[]}"#
            )
            .is_err()
        );
        let one_bad = r#"{"format":"termalith-sessions","version":1,"sessions":[
            {"name":"ok","host":"h","port":22,"username":"u","auth":{"kind":"password"},"folder":null},
            {"name":"bad","host":"-oProxyCommand=x","port":22,"username":"u","auth":{"kind":"password"},"folder":null}
        ]}"#;
        assert!(import_sessions(&s, one_bad).is_err());
        assert!(
            s.list().unwrap().is_empty(),
            "nothing may be imported when any entry is invalid"
        );
    }
}
