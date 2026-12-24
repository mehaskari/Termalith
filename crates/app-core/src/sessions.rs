//! Saved sessions in SQLite. Secrets are never stored here: a session holds
//! at most an opaque [`CredentialRef`] into the OS credential store.

use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::{SystemTime, UNIX_EPOCH};

use credential_store::CredentialRef;
use rusqlite::{Connection, OptionalExtension, params};
use serde::{Deserialize, Serialize};

use crate::AppError;
use crate::credentials::CredentialId;
#[cfg(test)]
use crate::migrations::MIGRATIONS;
use crate::migrations::migrate;

#[cfg_attr(
    feature = "ts",
    derive(ts_rs::TS),
    ts(export, export_to = "../../../apps/desktop/src/generated/")
)]
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(transparent)]
pub struct SessionId(String);

impl SessionId {
    pub(crate) fn generate() -> Result<Self, AppError> {
        let mut b = [0u8; 12];
        getrandom::fill(&mut b).map_err(|e| AppError::Db(e.to_string()))?;
        Ok(Self(format!(
            "ses-{}",
            b.iter().map(|x| format!("{x:02x}")).collect::<String>()
        )))
    }

    pub fn parse(s: &str) -> Result<Self, AppError> {
        let ok = s.strip_prefix("ses-").is_some_and(|h| {
            h.len() == 24
                && h.bytes()
                    .all(|c| c.is_ascii_digit() || (b'a'..=b'f').contains(&c))
        });
        if ok {
            Ok(Self(s.to_owned()))
        } else {
            Err(AppError::invalid("session id", "malformed"))
        }
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

#[cfg_attr(
    feature = "ts",
    derive(ts_rs::TS),
    ts(export, export_to = "../../../apps/desktop/src/generated/")
)]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum AuthMethod {
    Password,
    KeyFile {
        path: PathBuf,
    },
    /// Keys from the user's SSH agent.
    Agent,
}

/// What a saved session connects with.
#[cfg_attr(
    feature = "ts",
    derive(ts_rs::TS),
    ts(export, export_to = "../../../apps/desktop/src/generated/")
)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub enum SessionProtocol {
    #[default]
    Ssh,
    /// Remote desktop through an external client.
    Rdp,
    Vnc,
    /// Unencrypted Telnet (legacy network gear).
    Telnet,
    /// File browser over FTP, without a terminal.
    Ftp,
    /// The same over explicit TLS, with the certificate pinned.
    Ftps,
    /// S3 or S3-compatible object storage, as a file browser (ADR-040).
    S3,
    /// A serial console: the device is `host`, the line settings `serial`.
    Serial,
}

impl SessionProtocol {
    pub fn is_ftp(self) -> bool {
        matches!(self, SessionProtocol::Ftp | SessionProtocol::Ftps)
    }

    pub(crate) fn column(self) -> &'static str {
        match self {
            SessionProtocol::Ssh => "ssh",
            SessionProtocol::Rdp => "rdp",
            SessionProtocol::Vnc => "vnc",
            SessionProtocol::Telnet => "telnet",
            SessionProtocol::Ftp => "ftp",
            SessionProtocol::Ftps => "ftps",
            SessionProtocol::S3 => "s3",
            SessionProtocol::Serial => "serial",
        }
    }

    fn from_column(s: &str) -> Option<Self> {
        Some(match s {
            "ssh" => SessionProtocol::Ssh,
            "rdp" => SessionProtocol::Rdp,
            "vnc" => SessionProtocol::Vnc,
            "telnet" => SessionProtocol::Telnet,
            "ftp" => SessionProtocol::Ftp,
            "ftps" => SessionProtocol::Ftps,
            "serial" => SessionProtocol::Serial,
            "s3" => SessionProtocol::S3,
            _ => return None,
        })
    }
}

/// User-editable fields of a session.
#[cfg_attr(
    feature = "ts",
    derive(ts_rs::TS),
    ts(export, export_to = "../../../apps/desktop/src/generated/")
)]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SessionInput {
    pub name: String,
    pub host: String,
    pub port: u16,
    pub username: String,
    pub auth: AuthMethod,
    pub folder: Option<String>,
    /// Saved session to tunnel through (OpenSSH `ProxyJump`).
    #[serde(default)]
    pub jump_via: Option<SessionId>,
    #[serde(default)]
    pub protocol: SessionProtocol,
    /// Windows domain (RDP only).
    #[serde(default)]
    pub domain: Option<String>,
    /// Free-form labels for search and filtering; stored normalized
    /// (trimmed, case-insensitively unique).
    #[serde(default)]
    pub tags: Vec<String>,
    /// Forward the local SSH agent to this host (`ssh -A`). Never applied
    /// to jump hosts.
    #[serde(default)]
    pub forward_agent: bool,
    /// Forward X11 to the local X server (`ssh -X`). Final host only.
    #[serde(default)]
    pub x11_forward: bool,
    /// Typed into the shell once after login (SSH only).
    #[serde(default)]
    pub startup_command: Option<String>,
    /// Opens as a file browser over SFTP, without a terminal (SSH only).
    #[serde(default)]
    pub files_only: bool,
    /// Connects with the installed Mosh client instead (SSH only, ADR-034).
    #[serde(default)]
    pub mosh: bool,
    /// Terminal look for this session; unset fields follow the settings.
    #[serde(default)]
    pub appearance: Option<Appearance>,
    /// Icon in the session list and on tabs; `None` shows the protocol.
    #[serde(default)]
    pub icon: Option<Icon>,
    /// S3 sessions: bucket, region and connection options.
    #[serde(default)]
    pub s3: Option<S3Options>,
    /// Also offer old, weak SSH algorithms (SHA-1 key exchange, CBC,
    /// `ssh-rsa`/`ssh-dss` host keys) for devices that know nothing newer
    /// (SSH only, ADR-043).
    #[serde(default)]
    pub legacy_ssh: bool,
    /// Telnet only: send the user name and the saved password when the
    /// device asks for them (ADR-044).
    #[serde(default)]
    pub telnet_login: bool,
    /// FTPS only: TLS from the first byte (implicit FTPS, usually port 990)
    /// instead of `AUTH TLS` (ADR-045).
    #[serde(default)]
    pub implicit_tls: bool,
    /// A shared credential (ADR-048): its user name and password are used
    /// instead of this session's own.
    #[serde(default)]
    pub credential_id: Option<CredentialId>,
    /// Serial sessions: baud rate, data bits, parity, stop bits, flow.
    #[serde(default)]
    pub serial: Option<SerialOptions>,
    /// SSH keepalive for this session in seconds (0 = off); `None` uses
    /// Settings → Connections.
    #[serde(default)]
    pub keepalive_seconds: Option<u16>,
    /// Connect without the proxy set in Settings.
    #[serde(default)]
    pub direct: bool,
}

/// Line settings of a saved serial session.
#[cfg_attr(
    feature = "ts",
    derive(ts_rs::TS),
    ts(export, export_to = "../../../apps/desktop/src/generated/")
)]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SerialOptions {
    pub baud_rate: u32,
    pub data_bits: u8,
    pub parity: SerialParity,
    pub stop_bits: u8,
    pub flow_control: SerialFlow,
}

#[cfg_attr(
    feature = "ts",
    derive(ts_rs::TS),
    ts(export, export_to = "../../../apps/desktop/src/generated/")
)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum SerialParity {
    None,
    Odd,
    Even,
}

#[cfg_attr(
    feature = "ts",
    derive(ts_rs::TS),
    ts(export, export_to = "../../../apps/desktop/src/generated/")
)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum SerialFlow {
    None,
    Software,
    Hardware,
}

impl SerialOptions {
    /// The settings for device `path`, checked like the Serial dialog's.
    pub fn config(&self, path: &str) -> serial_console::SerialConfig {
        serial_console::SerialConfig {
            path: path.trim().to_owned(),
            baud_rate: self.baud_rate,
            data_bits: self.data_bits,
            parity: match self.parity {
                SerialParity::None => serial_console::Parity::None,
                SerialParity::Odd => serial_console::Parity::Odd,
                SerialParity::Even => serial_console::Parity::Even,
            },
            stop_bits: self.stop_bits,
            flow_control: match self.flow_control {
                SerialFlow::None => serial_console::FlowControl::None,
                SerialFlow::Software => serial_console::FlowControl::Software,
                SerialFlow::Hardware => serial_console::FlowControl::Hardware,
            },
        }
    }

    pub(crate) fn to_json(o: &Option<SerialOptions>) -> Option<String> {
        o.as_ref().and_then(|o| serde_json::to_string(o).ok())
    }

    pub(crate) fn from_json(json: Option<String>) -> Option<SerialOptions> {
        json.and_then(|j| serde_json::from_str(&j).ok())
    }
}

/// Where an S3 session's files are: the host and port are the endpoint,
/// the user name is the access key id, the password the secret key.
#[cfg_attr(
    feature = "ts",
    derive(ts_rs::TS),
    ts(export, export_to = "../../../apps/desktop/src/generated/")
)]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct S3Options {
    pub bucket: String,
    /// Empty: `us-east-1` (most S3-compatible servers ignore it).
    #[serde(default)]
    pub region: String,
    /// `host/bucket/key` addressing (MinIO, Ceph and most self-hosted ones).
    #[serde(default)]
    pub path_style: bool,
    /// Plain HTTP only when turned off on purpose (a local MinIO).
    #[serde(default = "yes")]
    pub https: bool,
}

fn yes() -> bool {
    true
}

impl S3Options {
    pub fn validate(&self) -> Result<(), AppError> {
        let b = &self.bucket;
        let bucket_ok = (3..=63).contains(&b.len())
            && b.chars()
                .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '.' || c == '-')
            && b.starts_with(|c: char| c.is_ascii_alphanumeric())
            && b.ends_with(|c: char| c.is_ascii_alphanumeric());
        if !bucket_ok {
            return Err(AppError::invalid(
                "bucket",
                "3 to 63 lowercase letters, digits, '.' or '-'",
            ));
        }
        if self.region.len() > 32
            || !self
                .region
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || c == '-')
        {
            return Err(AppError::invalid("region", "like eu-central-1"));
        }
        Ok(())
    }

    pub(crate) fn to_json(s3: &Option<S3Options>) -> Option<String> {
        s3.as_ref().and_then(|o| serde_json::to_string(o).ok())
    }

    pub(crate) fn from_json(json: Option<String>) -> Option<S3Options> {
        json.and_then(|j| serde_json::from_str(&j).ok())
    }
}

/// A session's or folder's icon: one of the app's built-in pictures and an
/// optional color. Unknown names show the default picture in the UI.
#[cfg_attr(
    feature = "ts",
    derive(ts_rs::TS),
    ts(export, export_to = "../../../apps/desktop/src/generated/")
)]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Icon {
    pub name: String,
    #[serde(default)]
    pub color: Option<String>,
}

impl Icon {
    pub fn validate(&self) -> Result<(), AppError> {
        let name_ok = (1..=32).contains(&self.name.len())
            && self.name.starts_with(|c: char| c.is_ascii_lowercase())
            && self
                .name
                .chars()
                .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-');
        if !name_ok {
            return Err(AppError::invalid("icon", "unknown icon"));
        }
        if let Some(c) = &self.color {
            let hex =
                c.len() == 7 && c.starts_with('#') && c[1..].chars().all(|x| x.is_ascii_hexdigit());
            if !hex {
                return Err(AppError::invalid("icon color", "use #rrggbb"));
            }
        }
        Ok(())
    }

    pub(crate) fn to_json(icon: &Option<Icon>) -> Option<String> {
        icon.as_ref().and_then(|i| serde_json::to_string(i).ok())
    }

    pub(crate) fn from_json(json: Option<String>) -> Option<Icon> {
        json.and_then(|j| serde_json::from_str::<Icon>(&j).ok())
            .filter(|i| i.validate().is_ok())
    }
}

/// A session's own terminal font and colors (M-012).
#[cfg_attr(
    feature = "ts",
    derive(ts_rs::TS),
    ts(export, export_to = "../../../apps/desktop/src/generated/")
)]
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Appearance {
    #[serde(default)]
    pub font_family: Option<String>,
    #[serde(default)]
    pub font_size: Option<u8>,
    #[serde(default)]
    pub terminal_scheme: Option<String>,
}

impl Appearance {
    fn validate(&self) -> Result<(), AppError> {
        if let Some(size) = self.font_size
            && !(8..=32).contains(&size)
        {
            return Err(AppError::invalid("font size", "must be 8-32"));
        }
        if let Some(f) = &self.font_family
            && (f.chars().count() > 200 || f.chars().any(char::is_control))
        {
            return Err(AppError::invalid(
                "font family",
                "too long or contains control characters",
            ));
        }
        if let Some(s) = &self.terminal_scheme
            && (s.is_empty()
                || s.len() > 40
                || !s
                    .chars()
                    .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-'))
        {
            return Err(AppError::invalid("terminal colors", "unknown scheme"));
        }
        Ok(())
    }

    fn is_empty(&self) -> bool {
        self.font_family.is_none() && self.font_size.is_none() && self.terminal_scheme.is_none()
    }
}

pub(crate) fn appearance_json(a: &Option<Appearance>) -> Option<String> {
    a.as_ref()
        .filter(|a| !a.is_empty())
        .and_then(|a| serde_json::to_string(a).ok())
}

pub const MAX_TAGS: usize = 20;
const MAX_TAG_LEN: usize = 40;

/// Trims, drops empties and case-insensitive duplicates (first spelling wins).
pub fn normalize_tags(tags: &[String]) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for t in tags {
        let t = t.trim().trim_start_matches('#').trim();
        let lower = t.to_lowercase();
        if !t.is_empty() && !out.iter().any(|o| o.to_lowercase() == lower) {
            out.push(t.to_owned());
        }
    }
    out
}

#[cfg_attr(
    feature = "ts",
    derive(ts_rs::TS),
    ts(export, export_to = "../../../apps/desktop/src/generated/")
)]
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SessionRecord {
    pub id: SessionId,
    #[serde(flatten)]
    pub input: SessionInput,
    /// Whether a password/passphrase is saved in the OS credential store.
    pub has_saved_secret: bool,
    pub favorite: bool,
    #[serde(skip)]
    pub credential: Option<CredentialRef>,
    /// Seconds since the Unix epoch (a JSON number).
    #[cfg_attr(feature = "ts", ts(type = "number"))]
    pub updated_at: i64,
    /// Comes from a shared session file (that source's id): read-only here,
    /// replaced on every sync.
    pub shared: Option<String>,
    /// Place in its folder when sorted by hand; `None` sorts by name after
    /// the placed ones.
    #[cfg_attr(feature = "ts", ts(type = "number | null"))]
    pub position: Option<i64>,
}

fn validate_text(field: &'static str, v: &str, max: usize) -> Result<(), AppError> {
    if v.trim().is_empty() {
        return Err(AppError::invalid(field, "must not be empty"));
    }
    if v.chars().count() > max {
        return Err(AppError::invalid(
            field,
            format!("longer than {max} characters"),
        ));
    }
    if v.chars().any(char::is_control) {
        return Err(AppError::invalid(field, "contains control characters"));
    }
    Ok(())
}

impl SessionInput {
    pub fn validate(&self) -> Result<(), AppError> {
        validate_text("name", &self.name, 200)?;
        validate_text("host", &self.host, 253)?;
        if self.host.chars().any(char::is_whitespace) || self.host.starts_with('-') {
            return Err(AppError::invalid(
                "host",
                "not a valid host name or address",
            ));
        }
        // Left empty, remote desktop clients ask for the user name
        // themselves and Termalith asks for an SSH one when connecting.
        if !self.username.is_empty() {
            validate_text("username", &self.username, 128)?;
        }
        if self.username.chars().any(char::is_whitespace) {
            return Err(AppError::invalid("username", "must not contain spaces"));
        }
        if self.username.starts_with('-') || self.username.starts_with('/') {
            return Err(AppError::invalid(
                "username",
                "must not start with '-' or '/'",
            ));
        }
        if self.protocol != SessionProtocol::Ssh && self.auth != AuthMethod::Password {
            return Err(AppError::invalid(
                "authentication",
                "only SSH sessions use keys or the agent",
            ));
        }
        if normalize_tags(&self.tags).len() > MAX_TAGS {
            return Err(AppError::invalid("tags", format!("at most {MAX_TAGS}")));
        }
        for t in &self.tags {
            if t.chars().count() > MAX_TAG_LEN || t.chars().any(|c| c.is_control() || c == ',') {
                return Err(AppError::invalid(
                    "tags",
                    format!("each tag must be at most {MAX_TAG_LEN} characters, without commas"),
                ));
            }
        }
        if self.forward_agent && self.protocol != SessionProtocol::Ssh {
            return Err(AppError::invalid(
                "agent forwarding",
                "only for SSH sessions",
            ));
        }
        if let Some(c) = &self.startup_command {
            if self.protocol != SessionProtocol::Ssh {
                return Err(AppError::invalid(
                    "startup command",
                    "only for SSH sessions",
                ));
            }
            // One line, no control characters: it is typed, then Enter.
            if c.trim().is_empty() || c.chars().count() > 1000 || c.chars().any(char::is_control) {
                return Err(AppError::invalid(
                    "startup command",
                    "must be one line of at most 1000 characters",
                ));
            }
        }
        if self.x11_forward && self.protocol != SessionProtocol::Ssh {
            return Err(AppError::invalid("X11 forwarding", "only for SSH sessions"));
        }
        if self.protocol.is_ftp() && self.jump_via.is_some() {
            return Err(AppError::invalid(
                "jump host",
                "FTP sessions connect directly",
            ));
        }
        match (&self.protocol, &self.s3) {
            (SessionProtocol::S3, Some(o)) => {
                o.validate()?;
                // With a shared credential, its user name is the access key.
                if self.credential_id.is_none() {
                    validate_text("access key", &self.username, 128)?;
                }
                if self.jump_via.is_some() {
                    return Err(AppError::invalid(
                        "jump host",
                        "S3 sessions connect directly",
                    ));
                }
            }
            (SessionProtocol::S3, None) => {
                return Err(AppError::invalid("bucket", "an S3 session needs a bucket"));
            }
            (_, Some(_)) => {
                return Err(AppError::invalid("S3 options", "only for S3 sessions"));
            }
            _ => {}
        }
        match (&self.protocol, &self.serial) {
            (SessionProtocol::Serial, Some(o)) => {
                o.config(&self.host)
                    .validate()
                    .map_err(|e| AppError::invalid("serial settings", e.to_string()))?;
                if self.jump_via.is_some() || self.credential_id.is_some() {
                    return Err(AppError::invalid(
                        "serial session",
                        "opens a local port: no jump host or credential",
                    ));
                }
            }
            (SessionProtocol::Serial, None) => {
                return Err(AppError::invalid("serial settings", "missing"));
            }
            (_, Some(_)) => {
                return Err(AppError::invalid(
                    "serial settings",
                    "only for serial sessions",
                ));
            }
            _ => {}
        }
        if let Some(k) = self.keepalive_seconds {
            if self.protocol != SessionProtocol::Ssh {
                return Err(AppError::invalid("keepalive", "only for SSH sessions"));
            }
            if k != 0 && !(5..=crate::settings::MAX_SSH_KEEPALIVE_SECONDS).contains(&k) {
                return Err(AppError::invalid("keepalive", "off, or 5 to 600 seconds"));
            }
        }
        if self.direct && self.protocol == SessionProtocol::Serial {
            return Err(AppError::invalid(
                "connect directly",
                "not for serial sessions",
            ));
        }
        if self.implicit_tls && self.protocol != SessionProtocol::Ftps {
            return Err(AppError::invalid("implicit TLS", "only for FTPS sessions"));
        }
        if self.telnet_login {
            if self.protocol != SessionProtocol::Telnet {
                return Err(AppError::invalid(
                    "automatic login",
                    "only for Telnet sessions",
                ));
            }
            if self.username.trim().is_empty() && self.credential_id.is_none() {
                return Err(AppError::invalid("automatic login", "needs a user name"));
            }
        }
        if self.legacy_ssh && self.protocol != SessionProtocol::Ssh {
            return Err(AppError::invalid(
                "legacy SSH algorithms",
                "only for SSH sessions",
            ));
        }
        if self.files_only {
            if self.protocol != SessionProtocol::Ssh {
                return Err(AppError::invalid("files only", "only for SSH sessions"));
            }
            if self.forward_agent || self.x11_forward || self.startup_command.is_some() {
                return Err(AppError::invalid(
                    "files only",
                    "has no shell, so no forwarding or startup command",
                ));
            }
        }
        if let Some(a) = &self.appearance {
            a.validate()?;
        }
        if let Some(i) = &self.icon {
            i.validate()?;
        }
        if self.mosh {
            if self.protocol != SessionProtocol::Ssh || self.files_only {
                return Err(AppError::invalid("Mosh", "only for SSH terminal sessions"));
            }
            if self.jump_via.is_some() || self.forward_agent || self.x11_forward {
                return Err(AppError::invalid(
                    "Mosh",
                    "connects directly, without jump host or forwarding",
                ));
            }
        }
        match (&self.domain, self.protocol) {
            (None, _) => {}
            (Some(d), SessionProtocol::Rdp) => {
                validate_text("domain", d, 128)?;
                if d.chars().any(char::is_whitespace) || d.starts_with('-') || d.starts_with('/') {
                    return Err(AppError::invalid("domain", "not a valid domain name"));
                }
            }
            (Some(_), _) => return Err(AppError::invalid("domain", "only used for RDP")),
        }
        if self.port == 0 {
            return Err(AppError::invalid("port", "must be 1-65535"));
        }
        if let Some(f) = &self.folder {
            validate_text("folder", f, 200)?;
        }
        if let AuthMethod::KeyFile { path } = &self.auth
            && !absolute_somewhere(path)
        {
            return Err(AppError::invalid("key file", "must be an absolute path"));
        }
        Ok(())
    }
}

/// Whether `path` is absolute on this or another system: exported and shared
/// session files move between Windows, macOS and Linux.
fn absolute_somewhere(path: &Path) -> bool {
    if path.is_absolute() {
        return true;
    }
    let p = path.to_string_lossy();
    let b = p.as_bytes();
    let drive = b.len() > 2 && b[0].is_ascii_alphabetic() && b[1] == b':' && b"\\/".contains(&b[2]);
    drive || p.starts_with('/') || p.starts_with(r"\\")
}

/// The key file to log in with; an error when its path is from another
/// system (it must not be looked up relative to some folder here).
pub(crate) fn usable_key(path: &Path) -> Result<&Path, AppError> {
    if path.is_absolute() {
        return Ok(path);
    }
    Err(AppError::invalid(
        "key file",
        format!(
            "\"{}\" is a path from another system; choose the key on this computer in the session",
            path.display()
        ),
    ))
}

/// Longest allowed ProxyJump chain.
pub const MAX_JUMP_DEPTH: usize = 4;

pub struct SessionStore {
    conn: Mutex<Connection>,
}

pub(crate) fn now() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

impl SessionStore {
    pub fn open(path: &Path) -> Result<Self, AppError> {
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir).map_err(|e| AppError::Db(e.to_string()))?;
        }
        let mut conn = Connection::open(path)?;
        // Before anything is written: WAL mode changes the file, too.
        crate::migrations::refuse_newer(&conn)?;
        conn.pragma_update(None, "journal_mode", "WAL")?;
        // A copy of the old database first, in case a migration goes wrong.
        crate::migrations::backup_before_migration(&conn, path)?;
        migrate(&mut conn)?;
        Ok(Self {
            conn: Mutex::new(conn),
        })
    }

    pub fn open_in_memory() -> Result<Self, AppError> {
        let mut conn = Connection::open_in_memory()?;
        migrate(&mut conn)?;
        Ok(Self {
            conn: Mutex::new(conn),
        })
    }

    pub(crate) fn conn(&self) -> std::sync::MutexGuard<'_, Connection> {
        self.conn.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Runs `f` in one transaction: everything it wrote is kept, or, when
    /// it fails, nothing. `f` holds the store's lock, so it must use the
    /// connection it is given and not call the store.
    pub(crate) fn transaction<T>(
        &self,
        f: impl FnOnce(&Connection) -> Result<T, AppError>,
    ) -> Result<T, AppError> {
        let mut conn = self.conn();
        let tx = conn.transaction()?;
        let out = f(&tx)?;
        tx.commit()?;
        Ok(out)
    }

    pub fn list(&self) -> Result<Vec<SessionRecord>, AppError> {
        Self::list_on(&self.conn())
    }

    pub(crate) fn list_on(conn: &Connection) -> Result<Vec<SessionRecord>, AppError> {
        let mut stmt = conn.prepare(
            "SELECT id, name, host, port, username, auth_kind, key_path, credential_ref, folder, updated_at, jump_session_id, favorite, protocol, domain, tags, forward_agent, x11_forward, startup_command, files_only, mosh, appearance, icon, shared_source, s3, legacy_ssh, telnet_login, implicit_tls, credential_id, serial, keepalive_seconds, direct, position
             FROM sessions ORDER BY folder IS NOT NULL, folder COLLATE NOCASE, name COLLATE NOCASE",
        )?;
        let rows = stmt.query_map([], row_to_record)?;
        rows.map(|r| r.map_err(AppError::from).and_then(|x| x))
            .collect()
    }

    pub fn get(&self, id: &SessionId) -> Result<SessionRecord, AppError> {
        Self::get_on(&self.conn(), id)
    }

    fn get_on(conn: &Connection, id: &SessionId) -> Result<SessionRecord, AppError> {
        conn.prepare_cached(
            "SELECT id, name, host, port, username, auth_kind, key_path, credential_ref, folder, updated_at, jump_session_id, favorite, protocol, domain, tags, forward_agent, x11_forward, startup_command, files_only, mosh, appearance, icon, shared_source, s3, legacy_ssh, telnet_login, implicit_tls, credential_id, serial, keepalive_seconds, direct, position
             FROM sessions WHERE id = ?1",
        )?
        .query_row([id.as_str()], row_to_record)
        .optional()?
        .ok_or(AppError::NotFound)?
    }

    pub fn create(&self, input: &SessionInput) -> Result<SessionRecord, AppError> {
        input.validate()?;
        self.check_credential(input.credential_id.as_ref())?;
        let conn = self.conn();
        let id = Self::create_on(&conn, input)?;
        Self::get_on(&conn, &id)
    }

    /// [`Self::create`] on a connection the caller holds (a transaction).
    /// A shared credential is not looked up; imports have none.
    pub(crate) fn create_on(
        conn: &Connection,
        input: &SessionInput,
    ) -> Result<SessionId, AppError> {
        input.validate()?;
        let id = SessionId::generate()?;
        Self::check_jump(conn, &id, input.jump_via.as_ref())?;
        let (kind, key) = auth_columns(&input.auth);
        let t = now();
        conn.prepare_cached(
            "INSERT INTO sessions (id, name, host, port, username, auth_kind, key_path, folder, created_at, updated_at, jump_session_id, protocol, domain, tags, forward_agent, x11_forward, startup_command, files_only, mosh, appearance, icon, s3, legacy_ssh, telnet_login, implicit_tls, credential_id, serial, keepalive_seconds, direct)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16, ?17, ?18, ?19, ?20, ?21, ?22, ?23, ?24, ?25, ?26, ?27, ?28)",
        )?
        .execute(params![
                id.as_str(),
                input.name.trim(),
                input.host.trim(),
                input.port,
                input.username,
                kind,
                key,
                input.folder,
                t,
                input.jump_via.as_ref().map(SessionId::as_str),
                input.protocol.column(),
                input.domain,
                tags_json(&input.tags),
                input.forward_agent,
                input.x11_forward,
                input.startup_command,
                input.files_only,
                input.mosh,
                appearance_json(&input.appearance),
                Icon::to_json(&input.icon),
                S3Options::to_json(&input.s3),
                input.legacy_ssh,
                input.telnet_login,
                input.implicit_tls,
                input.credential_id.as_ref().map(CredentialId::as_str),
                SerialOptions::to_json(&input.serial),
                input.keepalive_seconds,
                input.direct
            ])?;
        Ok(id)
    }

    fn check_credential(&self, id: Option<&CredentialId>) -> Result<(), AppError> {
        match id {
            Some(c) if !self.credential_exists(c)? => Err(AppError::invalid(
                "credential",
                "the selected credential does not exist",
            )),
            _ => Ok(()),
        }
    }

    /// A jump host must exist, must not be the session itself, and the chain
    /// must not loop (or get absurdly long).
    fn check_jump(
        conn: &Connection,
        id: &SessionId,
        jump: Option<&SessionId>,
    ) -> Result<(), AppError> {
        let mut next = jump.cloned();
        let mut depth = 0;
        while let Some(j) = next {
            if &j == id {
                return Err(AppError::invalid("jump host", "would create a loop"));
            }
            depth += 1;
            if depth > MAX_JUMP_DEPTH {
                return Err(AppError::invalid("jump host", "chain is too long"));
            }
            next = match Self::get_on(conn, &j) {
                Ok(r) if r.input.protocol != SessionProtocol::Ssh => {
                    return Err(AppError::invalid("jump host", "must be an SSH session"));
                }
                Ok(r) => r.input.jump_via,
                Err(AppError::NotFound) => {
                    return Err(AppError::invalid(
                        "jump host",
                        "the selected session does not exist",
                    ));
                }
                Err(e) => return Err(e),
            };
        }
        Ok(())
    }

    /// Connects session `id` through `jump`, with the same checks as
    /// [`Self::update`]. For imports, inside their transaction.
    pub(crate) fn link_jump_on(
        conn: &Connection,
        id: &SessionId,
        jump: &SessionId,
    ) -> Result<(), AppError> {
        let mut input = Self::get_on(conn, id)?.input;
        input.jump_via = Some(jump.clone());
        input.validate()?;
        Self::check_jump(conn, id, Some(jump))?;
        conn.prepare_cached("UPDATE sessions SET jump_session_id = ?2 WHERE id = ?1")?
            .execute(params![id.as_str(), jump.as_str()])?;
        Ok(())
    }

    /// Updates editable fields. Returns the credential that is no longer
    /// applicable (auth method changed), which the caller should delete.
    pub fn update(
        &self,
        id: &SessionId,
        input: &SessionInput,
    ) -> Result<(SessionRecord, Option<CredentialRef>), AppError> {
        input.validate()?;
        let old = self.get(id)?;
        if old.shared.is_some() {
            return Err(shared_read_only());
        }
        Self::check_jump(&self.conn(), id, input.jump_via.as_ref())?;
        self.check_credential(input.credential_id.as_ref())?;
        let auth_changed =
            std::mem::discriminant(&old.input.auth) != std::mem::discriminant(&input.auth);
        let (kind, key) = auth_columns(&input.auth);
        let stale = if auth_changed {
            old.credential.clone()
        } else {
            None
        };
        let cred = if auth_changed {
            None
        } else {
            old.credential.as_ref().map(|c| c.as_str().to_owned())
        };
        self.conn().execute(
            "UPDATE sessions SET name = ?2, host = ?3, port = ?4, username = ?5, auth_kind = ?6,
             key_path = ?7, folder = ?8, credential_ref = ?9, updated_at = ?10, jump_session_id = ?11,
             protocol = ?12, domain = ?13, tags = ?14, forward_agent = ?15,
             x11_forward = ?16, startup_command = ?17, files_only = ?18, mosh = ?19, appearance = ?20, icon = ?21, s3 = ?22, legacy_ssh = ?23, telnet_login = ?24, implicit_tls = ?25, credential_id = ?26, serial = ?27, keepalive_seconds = ?28, direct = ?29
             WHERE id = ?1",
            params![
                id.as_str(),
                input.name.trim(),
                input.host.trim(),
                input.port,
                input.username,
                kind,
                key,
                input.folder,
                cred,
                now(),
                input.jump_via.as_ref().map(SessionId::as_str),
                input.protocol.column(),
                input.domain,
                tags_json(&input.tags),
                input.forward_agent,
                input.x11_forward,
                input.startup_command,
                input.files_only,
                input.mosh,
                appearance_json(&input.appearance),
                Icon::to_json(&input.icon),
                S3Options::to_json(&input.s3),
                input.legacy_ssh,
                input.telnet_login,
                input.implicit_tls,
                input.credential_id.as_ref().map(CredentialId::as_str),
                SerialOptions::to_json(&input.serial),
                input.keepalive_seconds,
                input.direct
            ],
        )?;
        Ok((self.get(id)?, stale))
    }

    pub fn set_credential(
        &self,
        id: &SessionId,
        cred: Option<&CredentialRef>,
    ) -> Result<(), AppError> {
        let n = self.conn().execute(
            "UPDATE sessions SET credential_ref = ?2, updated_at = ?3 WHERE id = ?1",
            params![id.as_str(), cred.map(|c| c.as_str()), now()],
        )?;
        if n == 0 {
            return Err(AppError::NotFound);
        }
        Ok(())
    }

    /// Allows legacy SSH algorithms for session `id` (the user chose
    /// "always" after a refused connection).
    pub fn set_legacy_ssh(&self, id: &SessionId, legacy: bool) -> Result<(), AppError> {
        let n = self.conn().execute(
            "UPDATE sessions SET legacy_ssh = ?2, updated_at = ?3 WHERE id = ?1",
            params![id.as_str(), i64::from(legacy), now()],
        )?;
        if n == 0 {
            return Err(AppError::NotFound);
        }
        Ok(())
    }

    /// Saves the user name typed when connecting (after a successful
    /// login). The session logs in on its own from then on: a shared
    /// credential would bring its user name back.
    pub fn set_username(&self, id: &SessionId, username: &str) -> Result<(), AppError> {
        let n = self.conn().execute(
            "UPDATE sessions SET username = ?2, credential_id = NULL, updated_at = ?3 WHERE id = ?1",
            params![id.as_str(), username, now()],
        )?;
        if n == 0 {
            return Err(AppError::NotFound);
        }
        Ok(())
    }

    /// Puts sessions `ids` into `folder` in this order (manual sorting);
    /// with no ids, the sessions of `folder` go back to sorting by name.
    pub fn reorder(&self, folder: Option<&str>, ids: &[SessionId]) -> Result<(), AppError> {
        let folder = folder
            .filter(|f| !f.trim().is_empty())
            .map(crate::folders::normalize_folder)
            .transpose()?;
        let mut conn = self.conn();
        let tx = conn.transaction()?;
        if ids.is_empty() {
            tx.execute(
                "UPDATE sessions SET position = NULL
                 WHERE (folder IS NULL AND ?1 IS NULL) OR folder = ?1 COLLATE NOCASE",
                params![folder],
            )?;
        }
        for (i, id) in ids.iter().enumerate() {
            let n = tx.execute(
                "UPDATE sessions SET position = ?2, folder = ?3 WHERE id = ?1 AND shared_source IS NULL",
                params![id.as_str(), i64::try_from(i).unwrap_or(i64::MAX), folder],
            )?;
            if n == 0 {
                return Err(AppError::invalid(
                    "order",
                    "a session does not exist or is read-only",
                ));
            }
        }
        tx.commit()?;
        Ok(())
    }

    pub fn set_favorite(&self, id: &SessionId, favorite: bool) -> Result<(), AppError> {
        Self::set_favorite_on(&self.conn(), id, favorite)
    }

    pub(crate) fn set_favorite_on(
        conn: &Connection,
        id: &SessionId,
        favorite: bool,
    ) -> Result<(), AppError> {
        let n = conn
            .prepare_cached("UPDATE sessions SET favorite = ?2 WHERE id = ?1")?
            .execute(params![id.as_str(), i64::from(favorite)])?;
        if n == 0 {
            return Err(AppError::NotFound);
        }
        Ok(())
    }

    /// Deletes the session and returns its credential reference (if any) so
    /// the caller can remove the secret.
    pub fn delete(&self, id: &SessionId) -> Result<Option<CredentialRef>, AppError> {
        let old = self.get(id)?;
        if old.shared.is_some() {
            return Err(shared_read_only());
        }
        self.conn()
            .execute("DELETE FROM sessions WHERE id = ?1", [id.as_str()])?;
        Ok(old.credential)
    }
}

pub(crate) fn shared_read_only() -> AppError {
    AppError::invalid(
        "session",
        "it comes from a shared session file; duplicate it to change it",
    )
}

pub(crate) fn tags_json(tags: &[String]) -> String {
    serde_json::to_string(&normalize_tags(tags)).unwrap_or_else(|_| "[]".into())
}

pub(crate) fn auth_columns(a: &AuthMethod) -> (&'static str, Option<String>) {
    match a {
        AuthMethod::Password => ("password", None),
        AuthMethod::KeyFile { path } => ("key_file", Some(path.to_string_lossy().into_owned())),
        AuthMethod::Agent => ("agent", None),
    }
}

fn row_to_record(r: &rusqlite::Row<'_>) -> rusqlite::Result<Result<SessionRecord, AppError>> {
    let id: String = r.get(0)?;
    let kind: String = r.get(5)?;
    let key: Option<String> = r.get(6)?;
    let cred: Option<String> = r.get(7)?;
    let auth = match (kind.as_str(), key) {
        ("password", _) => AuthMethod::Password,
        ("key_file", Some(p)) => AuthMethod::KeyFile { path: p.into() },
        ("agent", _) => AuthMethod::Agent,
        _ => return Ok(Err(AppError::Db(format!("session {id}: bad auth columns")))),
    };
    let protocol: String = r.get(12)?;
    let Some(protocol) = SessionProtocol::from_column(&protocol) else {
        return Ok(Err(AppError::Db(format!("session {id}: bad protocol"))));
    };
    let credential = match cred.as_deref().map(CredentialRef::parse).transpose() {
        Ok(c) => c,
        Err(_) => {
            return Ok(Err(AppError::Db(format!(
                "session {id}: bad credential ref"
            ))));
        }
    };
    Ok(Ok(SessionRecord {
        has_saved_secret: credential.is_some(),
        favorite: r.get::<_, i64>(11)? != 0,
        credential,
        id: SessionId(id),
        input: SessionInput {
            name: r.get(1)?,
            host: r.get(2)?,
            port: r.get(3)?,
            username: r.get(4)?,
            auth,
            folder: r.get(8)?,
            jump_via: r.get::<_, Option<String>>(10)?.map(SessionId),
            protocol,
            domain: r.get(13)?,
            // Unreadable tags must not hide the session.
            tags: serde_json::from_str(&r.get::<_, String>(14)?).unwrap_or_default(),
            forward_agent: r.get::<_, i64>(15)? != 0,
            x11_forward: r.get::<_, i64>(16)? != 0,
            startup_command: r.get(17)?,
            files_only: r.get::<_, i64>(18)? != 0,
            mosh: r.get::<_, i64>(19)? != 0,
            // An unreadable look must not hide the session.
            appearance: r
                .get::<_, Option<String>>(20)?
                .and_then(|j| serde_json::from_str(&j).ok()),
            // An unreadable icon shows the protocol instead.
            icon: Icon::from_json(r.get(21)?),
            s3: S3Options::from_json(r.get(23)?),
            legacy_ssh: r.get::<_, i64>(24)? != 0,
            telnet_login: r.get::<_, i64>(25)? != 0,
            implicit_tls: r.get::<_, i64>(26)? != 0,
            credential_id: r.get::<_, Option<String>>(27)?.map(CredentialId),
            serial: SerialOptions::from_json(r.get(28)?),
            keepalive_seconds: r.get(29)?,
            direct: r.get::<_, i64>(30)? != 0,
        },
        updated_at: r.get(9)?,
        shared: r.get(22)?,
        position: r.get(31)?,
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn input() -> SessionInput {
        SessionInput {
            name: "web-01".into(),
            host: "10.0.0.5".into(),
            port: 22,
            username: "admin".into(),
            auth: AuthMethod::Password,
            folder: Some("Production".into()),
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
    fn crud_round_trip() {
        let s = SessionStore::open_in_memory().unwrap();
        let rec = s.create(&input()).unwrap();
        assert_eq!(s.list().unwrap(), vec![rec.clone()]);
        assert!(!rec.has_saved_secret);

        let mut changed = input();
        changed.name = "web-01 (renamed)".into();
        let (upd, stale) = s.update(&rec.id, &changed).unwrap();
        assert_eq!(upd.input.name, "web-01 (renamed)");
        assert!(stale.is_none());

        assert!(s.delete(&rec.id).unwrap().is_none());
        assert!(matches!(s.get(&rec.id), Err(AppError::NotFound)));
    }

    #[test]
    fn a_failed_transaction_keeps_nothing() {
        let store = SessionStore::open_in_memory().unwrap();
        let r: Result<(), AppError> = store.transaction(|conn| {
            SessionStore::create_on(conn, &input())?;
            Err(AppError::NotFound)
        });
        assert!(r.is_err());
        assert!(store.list().unwrap().is_empty());
        store
            .transaction(|conn| SessionStore::create_on(conn, &input()))
            .unwrap();
        assert_eq!(store.list().unwrap().len(), 1);
    }

    #[test]
    fn credential_ref_is_stored_not_the_secret() {
        let s = SessionStore::open_in_memory().unwrap();
        let rec = s.create(&input()).unwrap();
        let cred = CredentialRef::generate().unwrap();
        s.set_credential(&rec.id, Some(&cred)).unwrap();
        let got = s.get(&rec.id).unwrap();
        assert!(got.has_saved_secret);
        assert_eq!(got.credential.as_ref(), Some(&cred));
        // Serialized form (what the UI sees) never exposes the reference.
        let json = serde_json::to_string(&got).unwrap();
        assert!(!json.contains(cred.as_str()), "{json}");
        assert!(json.contains("\"hasSavedSecret\":true"), "{json}");
        assert_eq!(s.delete(&rec.id).unwrap(), Some(cred));
    }

    #[test]
    fn changing_auth_method_returns_stale_credential() {
        let s = SessionStore::open_in_memory().unwrap();
        let rec = s.create(&input()).unwrap();
        let cred = CredentialRef::generate().unwrap();
        s.set_credential(&rec.id, Some(&cred)).unwrap();
        let mut k = input();
        k.auth = AuthMethod::KeyFile {
            path: abs("id_ed25519"),
        };
        let (upd, stale) = s.update(&rec.id, &k).unwrap();
        assert_eq!(stale, Some(cred));
        assert!(!upd.has_saved_secret);
    }

    fn abs(name: &str) -> PathBuf {
        std::env::temp_dir().join(name)
    }

    #[test]
    fn validation_rejects_bad_input() {
        let s = SessionStore::open_in_memory().unwrap();
        type Mutation = fn(&mut SessionInput);
        let cases: Vec<(Mutation, &str)> = vec![
            (|i| i.name = "  ".into(), "name"),
            (|i| i.host = "bad host".into(), "host"),
            (|i| i.host = "-oProxyCommand=x".into(), "host"),
            (|i| i.username = "a b".into(), "username"),
            (|i| i.port = 0, "port"),
            (
                |i| {
                    i.auth = AuthMethod::KeyFile {
                        path: "relative/key".into(),
                    }
                },
                "key file",
            ),
            (|i| i.name = "x\u{7}".into(), "name"),
        ];
        for (mutate, field) in cases {
            let mut i = input();
            mutate(&mut i);
            match s.create(&i) {
                Err(AppError::Invalid { field: f, .. }) => assert_eq!(f, field),
                other => panic!("expected invalid {field}, got {other:?}"),
            }
        }
        assert!(s.list().unwrap().is_empty());
    }

    #[test]
    fn persists_across_reopen_and_rejects_newer_schema() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("termalith.db");
        let id = SessionStore::open(&path)
            .unwrap()
            .create(&input())
            .unwrap()
            .id;
        let reopened = SessionStore::open(&path).unwrap();
        assert_eq!(reopened.get(&id).unwrap().input, input());
        drop(reopened);

        let conn = Connection::open(&path).unwrap();
        conn.pragma_update(None, "user_version", 99).unwrap();
        drop(conn);
        assert!(matches!(SessionStore::open(&path), Err(AppError::Db(_))));
    }

    #[test]
    fn v1_database_is_migrated_and_keeps_data() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("old.db");
        {
            let conn = Connection::open(&path).unwrap();
            conn.execute_batch(MIGRATIONS[0]).unwrap();
            conn.pragma_update(None, "user_version", 1).unwrap();
            conn.execute(
                "INSERT INTO sessions (id, name, host, port, username, auth_kind, created_at, updated_at)
                 VALUES ('ses-0123456789abcdef01234567', 'old', 'h', 22, 'u', 'password', 1, 1)",
                [],
            )
            .unwrap();
        }
        let s = SessionStore::open(&path).unwrap();
        let old = s
            .get(&SessionId::parse("ses-0123456789abcdef01234567").unwrap())
            .unwrap();
        assert_eq!(old.input.name, "old");
        let mut i = input();
        i.auth = AuthMethod::Agent;
        let rec = s.create(&i).unwrap();
        assert_eq!(s.get(&rec.id).unwrap().input.auth, AuthMethod::Agent);
    }

    #[test]
    fn serial_sessions_are_saved_validated_and_exported() {
        let store = SessionStore::open_in_memory().unwrap();
        let mut s = input();
        s.name = "console".into();
        s.host = "/dev/ttyUSB0".into();
        s.port = 1;
        s.username = String::new();
        s.protocol = SessionProtocol::Serial;
        assert!(s.validate().is_err(), "needs line settings");
        s.serial = Some(SerialOptions {
            baud_rate: 115_200,
            data_bits: 8,
            parity: SerialParity::None,
            stop_bits: 1,
            flow_control: SerialFlow::Hardware,
        });
        let rec = store.create(&s).unwrap();
        let back = store.get(&rec.id).unwrap().input;
        assert_eq!(back.protocol, SessionProtocol::Serial);
        assert_eq!(back.serial, s.serial);
        let cfg = back.serial.as_ref().unwrap().config(&back.host);
        assert_eq!(cfg.summary(), "115200 8N1");
        assert_eq!(cfg.flow_control, serial_console::FlowControl::Hardware);

        let mut bad = s.clone();
        bad.serial.as_mut().unwrap().baud_rate = 10;
        assert!(bad.validate().is_err());
        let mut ssh = input();
        ssh.serial = s.serial.clone();
        assert!(
            ssh.validate().is_err(),
            "serial settings only on serial sessions"
        );

        let json = crate::export_sessions(&store).unwrap();
        let other = SessionStore::open_in_memory().unwrap();
        crate::import_sessions(&other, &json).unwrap();
        assert_eq!(other.list().unwrap()[0].input.serial, s.serial);
    }

    #[test]
    fn sessions_are_sorted_by_hand_and_back_by_name() {
        let store = SessionStore::open_in_memory().unwrap();
        let mut ids = Vec::new();
        for n in ["a", "b", "c"] {
            let mut s = input();
            s.name = n.into();
            s.folder = Some("Lab".into());
            ids.push(store.create(&s).unwrap().id);
        }
        let mut other = input();
        other.name = "elsewhere".into();
        let moved = store.create(&other).unwrap().id;
        store
            .reorder(
                Some("lab"),
                &[ids[2].clone(), moved.clone(), ids[0].clone()],
            )
            .unwrap();
        let pos = |id: &SessionId| store.get(id).unwrap().position;
        assert_eq!(
            (pos(&ids[2]), pos(&moved), pos(&ids[0]), pos(&ids[1])),
            (Some(0), Some(1), Some(2), None)
        );
        assert_eq!(
            store.get(&moved).unwrap().input.folder.as_deref(),
            Some("lab")
        );

        store.move_session(&ids[2], Some("Other")).unwrap();
        assert_eq!(pos(&ids[2]), None, "a moved session is sorted by name");
        store.reorder(Some("Lab"), &[]).unwrap();
        assert_eq!(pos(&moved), None);
        assert!(
            store
                .reorder(
                    None,
                    &[SessionId::parse("ses-000000000000000000000000").unwrap()]
                )
                .is_err()
        );
    }

    #[test]
    fn keepalive_and_direct_are_per_session() {
        let store = SessionStore::open_in_memory().unwrap();
        let mut s = input();
        s.keepalive_seconds = Some(15);
        s.direct = true;
        let rec = store.create(&s).unwrap();
        let back = store.get(&rec.id).unwrap().input;
        assert_eq!((back.keepalive_seconds, back.direct), (Some(15), true));
        s.keepalive_seconds = None;
        s.direct = false;
        let (upd, _) = store.update(&rec.id, &s).unwrap();
        assert_eq!(
            (upd.input.keepalive_seconds, upd.input.direct),
            (None, false)
        );

        let mut t = input();
        t.protocol = SessionProtocol::Telnet;
        t.auth = AuthMethod::Password;
        t.keepalive_seconds = Some(30);
        assert!(t.validate().is_err(), "keepalive is SSH only");
        let mut long = input();
        long.keepalive_seconds = Some(4000);
        assert!(long.validate().is_err());

        let mut e = input();
        e.keepalive_seconds = Some(0);
        e.direct = true;
        e.name = "exported".into();
        store.create(&e).unwrap();
        let json = crate::export_sessions(&store).unwrap();
        let other = SessionStore::open_in_memory().unwrap();
        crate::import_sessions(&other, &json).unwrap();
        let got = other
            .list()
            .unwrap()
            .into_iter()
            .find(|r| r.input.name == "exported")
            .unwrap();
        assert_eq!(
            (got.input.keepalive_seconds, got.input.direct),
            (Some(0), true)
        );
    }

    /// Also while the shared file cannot be read, so before any question.
    #[test]
    fn v30_database_loses_the_sensitive_settings_of_shared_sessions_only() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("v30.db");
        {
            let conn = Connection::open(&path).unwrap();
            for m in &MIGRATIONS[..30] {
                conn.execute_batch(m).unwrap();
            }
            conn.pragma_update(None, "user_version", 30).unwrap();
            conn.execute_batch(
                "INSERT INTO shared_sources (id, label, location) VALUES ('src', 'Team', '/gone.json');
                 INSERT INTO sessions (id, name, host, port, username, auth_kind, created_at, updated_at,
                    startup_command, forward_agent, x11_forward, legacy_ssh, shared_source) VALUES
                 ('ses-0123456789abcdef01234567', 'mine', 'h', 22, 'u', 'agent', 1, 1, 'uptime', 1, 1, 1, NULL),
                 ('ses-0123456789abcdef01234568', 'theirs', 'h', 22, 'u', 'agent', 1, 1, 'uptime', 1, 1, 1, 'src');",
            )
            .unwrap();
        }
        let store = SessionStore::open(&path).unwrap();
        for s in store.list().unwrap() {
            let (mine, s) = (s.input.name == "mine", s.input);
            assert_eq!(s.startup_command.is_some(), mine);
            assert_eq!(
                (s.forward_agent, s.x11_forward, s.legacy_ssh),
                (mine, mine, mine)
            );
        }
        assert_eq!(store.shared_sources().unwrap()[0].allowed, None);
    }

    #[test]
    fn v27_database_allows_serial_sessions_and_keeps_data() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("v27.db");
        {
            let conn = Connection::open(&path).unwrap();
            for m in &MIGRATIONS[..27] {
                conn.execute_batch(m).unwrap();
            }
            conn.pragma_update(None, "user_version", 27).unwrap();
            conn.execute(
                "INSERT INTO sessions (id, name, host, port, username, auth_kind, created_at, updated_at, legacy_ssh)
                 VALUES ('ses-0123456789abcdef01234567', 'old', 'h', 22, 'u', 'password', 1, 1, 1)",
                [],
            )
            .unwrap();
        }
        let s = SessionStore::open(&path).unwrap();
        let old = s
            .get(&SessionId::parse("ses-0123456789abcdef01234567").unwrap())
            .unwrap();
        assert!(old.input.legacy_ssh, "columns kept");
        assert_eq!(old.input.serial, None);
    }

    #[test]
    fn v26_database_gets_credentials_and_keeps_sessions() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("v26.db");
        {
            let conn = Connection::open(&path).unwrap();
            for m in &MIGRATIONS[..26] {
                conn.execute_batch(m).unwrap();
            }
            conn.pragma_update(None, "user_version", 26).unwrap();
            conn.execute(
                "INSERT INTO sessions (id, name, host, port, username, auth_kind, created_at, updated_at)
                 VALUES ('ses-0123456789abcdef01234567', 'old', 'h', 22, 'u', 'password', 1, 1)",
                [],
            )
            .unwrap();
        }
        let s = SessionStore::open(&path).unwrap();
        let old = s
            .get(&SessionId::parse("ses-0123456789abcdef01234567").unwrap())
            .unwrap();
        assert_eq!(old.input.credential_id, None);
        assert!(s.list_credentials().unwrap().is_empty());
        s.create_credential("Switches", "netops").unwrap();
    }

    #[test]
    fn jump_host_links_are_validated_and_cleared_on_delete() {
        let s = SessionStore::open_in_memory().unwrap();
        let bastion = s.create(&input()).unwrap();
        let mut target = input();
        target.name = "behind bastion".into();
        target.jump_via = Some(bastion.id.clone());
        let t = s.create(&target).unwrap();
        assert_eq!(
            s.get(&t.id).unwrap().input.jump_via,
            Some(bastion.id.clone())
        );

        // Loop: bastion -> target -> bastion.
        let mut looping = input();
        looping.jump_via = Some(t.id.clone());
        assert!(matches!(
            s.update(&bastion.id, &looping),
            Err(AppError::Invalid {
                field: "jump host",
                ..
            })
        ));
        // Self reference.
        let mut own = target.clone();
        own.jump_via = Some(t.id.clone());
        assert!(matches!(
            s.update(&t.id, &own),
            Err(AppError::Invalid { .. })
        ));
        // Unknown session.
        let mut ghost = input();
        ghost.jump_via = Some(SessionId::parse("ses-000000000000000000000000").unwrap());
        assert!(matches!(s.create(&ghost), Err(AppError::Invalid { .. })));

        // Deleting the bastion clears the link (ON DELETE SET NULL).
        s.delete(&bastion.id).unwrap();
        assert_eq!(s.get(&t.id).unwrap().input.jump_via, None);
    }

    #[test]
    fn remote_desktop_sessions() {
        let store = SessionStore::open_in_memory().unwrap();
        let bastion = store.create(&input()).unwrap();
        let mut rdp = SessionInput {
            name: "win".into(),
            host: "win.example.com".into(),
            port: 3389,
            username: String::new(),
            auth: AuthMethod::Password,
            folder: None,
            jump_via: Some(bastion.id.clone()),
            protocol: SessionProtocol::Rdp,
            domain: Some("CORP".into()),
            tags: vec!["windows".into()],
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
        };
        let rec = store.create(&rdp).unwrap();
        assert_eq!(store.get(&rec.id).unwrap().input, rdp);

        // A remote desktop session can't be a jump host.
        let mut ssh = input();
        ssh.name = "behind".into();
        ssh.jump_via = Some(rec.id.clone());
        assert!(store.create(&ssh).is_err());

        rdp.auth = AuthMethod::Agent;
        assert!(rdp.validate().is_err());
        rdp.auth = AuthMethod::Password;
        rdp.username = "/p:x".into();
        assert!(rdp.validate().is_err());
        rdp.username = String::new();
        rdp.protocol = SessionProtocol::Vnc;
        assert!(rdp.validate().is_err(), "domain is RDP only");
        rdp.domain = None;
        assert!(rdp.validate().is_ok());
        let mut s = input();
        s.username = String::new();
        assert!(s.validate().is_ok(), "asked when connecting");
        s.username = "  ".into();
        assert!(s.validate().is_err());
    }

    #[test]
    fn set_username_saves_the_typed_user() {
        let store = SessionStore::open_in_memory().unwrap();
        let mut s = input();
        s.username = String::new();
        let rec = store.create(&s).unwrap();
        store.set_username(&rec.id, "ops").unwrap();
        assert_eq!(store.get(&rec.id).unwrap().input.username, "ops");
        let missing = SessionId::parse("ses-000000000000000000000000").unwrap();
        assert!(matches!(
            store.set_username(&missing, "x"),
            Err(AppError::NotFound)
        ));
    }

    #[test]
    fn tags_are_normalized_validated_and_persisted() {
        assert_eq!(
            normalize_tags(&[
                " prod ".into(),
                "#web".into(),
                "PROD".into(),
                "".into(),
                "Ünï".into(),
                "ünï".into()
            ]),
            ["prod", "web", "Ünï"]
        );
        let store = SessionStore::open_in_memory().unwrap();
        let mut s = input();
        s.tags = vec!["prod".into(), " Prod".into(), "db".into()];
        let rec = store.create(&s).unwrap();
        assert_eq!(store.get(&rec.id).unwrap().input.tags, ["prod", "db"]);
        s.tags = vec!["a,b".into()];
        assert!(s.validate().is_err());
        s.tags = (0..=MAX_TAGS).map(|i| format!("t{i}")).collect();
        assert!(s.validate().is_err());
        s.tags = vec!["x".repeat(41)];
        assert!(s.validate().is_err());
        // A corrupt value doesn't hide the session.
        store
            .conn()
            .execute(
                "UPDATE sessions SET tags = 'nope' WHERE id = ?1",
                [rec.id.as_str()],
            )
            .unwrap();
        assert!(store.get(&rec.id).unwrap().input.tags.is_empty());
    }

    #[test]
    fn icons_round_trip_are_checked_and_never_hide_a_session() {
        let store = SessionStore::open_in_memory().unwrap();
        let mut s = input();
        s.icon = Some(Icon {
            name: "database".into(),
            color: Some("#1971c2".into()),
        });
        let rec = store.create(&s).unwrap();
        assert_eq!(store.get(&rec.id).unwrap().input.icon, s.icon);
        s.icon = Some(Icon {
            name: "../x".into(),
            color: None,
        });
        assert!(s.validate().is_err());
        s.icon = Some(Icon {
            name: "router".into(),
            color: Some("red".into()),
        });
        assert!(s.validate().is_err());
        store
            .conn()
            .execute(
                "UPDATE sessions SET icon = '{bad' WHERE id = ?1",
                [rec.id.as_str()],
            )
            .unwrap();
        assert_eq!(store.get(&rec.id).unwrap().input.icon, None);
    }

    #[test]
    fn legacy_ssh_is_saved_for_ssh_sessions_only_and_survives_v23() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("v23.db");
        {
            // A database from before v24 keeps its sessions, legacy off.
            let mut conn = Connection::open(&path).unwrap();
            conn.execute_batch(MIGRATIONS[0]).unwrap();
            conn.pragma_update(None, "user_version", 1).unwrap();
            conn.execute(
                "INSERT INTO sessions (id, name, host, port, username, auth_kind, created_at, updated_at)
                 VALUES ('ses-0123456789abcdef01234567', 'switch', 'h', 22, 'u', 'password', 1, 1)",
                [],
            )
            .unwrap();
            let tx = conn.transaction().unwrap();
            for sql in &MIGRATIONS[1..23] {
                tx.execute_batch(sql).unwrap();
            }
            tx.pragma_update(None, "user_version", 23).unwrap();
            tx.commit().unwrap();
        }
        let store = SessionStore::open(&path).unwrap();
        let id = SessionId::parse("ses-0123456789abcdef01234567").unwrap();
        assert!(!store.get(&id).unwrap().input.legacy_ssh);
        store.set_legacy_ssh(&id, true).unwrap();
        assert!(store.get(&id).unwrap().input.legacy_ssh);

        let mut s = input();
        s.legacy_ssh = true;
        let rec = store.create(&s).unwrap();
        assert!(rec.input.legacy_ssh);
        s.legacy_ssh = false;
        assert!(!store.update(&rec.id, &s).unwrap().0.input.legacy_ssh);
        s.protocol = SessionProtocol::Telnet;
        s.port = 23;
        s.legacy_ssh = true;
        assert!(s.validate().is_err(), "SSH only");
        assert!(matches!(
            store.set_legacy_ssh(
                &SessionId::parse("ses-ffffffffffffffffffffffff").unwrap(),
                true
            ),
            Err(AppError::NotFound)
        ));
    }

    #[test]
    fn an_old_database_is_backed_up_before_migrating_and_only_three_are_kept() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("termalith.db");
        let old = |version: usize| {
            let _ = std::fs::remove_file(&path);
            let mut conn = Connection::open(&path).unwrap();
            conn.execute_batch(MIGRATIONS[0]).unwrap();
            conn.execute(
                "INSERT INTO sessions (id, name, host, port, username, auth_kind, created_at, updated_at)
                 VALUES ('ses-0123456789abcdef01234567', 'switch', 'h', 22, 'u', 'password', 1, 1)",
                [],
            )
            .unwrap();
            let tx = conn.transaction().unwrap();
            for sql in &MIGRATIONS[1..version] {
                tx.execute_batch(sql).unwrap();
            }
            tx.pragma_update(None, "user_version", version as i64)
                .unwrap();
            tx.commit().unwrap();
        };
        old(24);
        SessionStore::open(&path).unwrap();
        let backup = dir.path().join("termalith.db.v24.bak");
        assert!(backup.is_file(), "backup of v24 written");
        let copy = Connection::open(&backup).unwrap();
        let v: i64 = copy
            .pragma_query_value(None, "user_version", |r| r.get(0))
            .unwrap();
        assert_eq!(v, 24, "the backup is the old database");
        let name: String = copy
            .query_row("SELECT name FROM sessions", [], |r| r.get(0))
            .unwrap();
        assert_eq!(name, "switch");
        // Opening the migrated database again makes no new backup.
        SessionStore::open(&path).unwrap();
        let count = || {
            std::fs::read_dir(dir.path())
                .unwrap()
                .filter(|e| {
                    e.as_ref()
                        .unwrap()
                        .file_name()
                        .to_string_lossy()
                        .ends_with(".bak")
                })
                .count()
        };
        assert_eq!(count(), 1);
        for v in [20, 21, 22, 23] {
            old(v);
            SessionStore::open(&path).unwrap();
        }
        assert_eq!(count(), crate::migrations::MAX_DB_BACKUPS);
        assert!(
            !dir.path().join("termalith.db.v20.bak").exists(),
            "oldest removed"
        );
        assert!(
            dir.path().join("termalith.db.v24.bak").exists(),
            "newest kept"
        );
        // A new database needs no backup.
        let fresh = tempfile::tempdir().unwrap();
        SessionStore::open(&fresh.path().join("new.db")).unwrap();
        assert!(!fresh.path().join("new.db.v0.bak").exists());
    }

    #[test]
    fn telnet_login_is_saved_for_telnet_sessions_with_a_user_and_survives_v24() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("v24.db");
        {
            // A database from before v25 keeps its sessions, auto login off.
            let mut conn = Connection::open(&path).unwrap();
            conn.execute_batch(MIGRATIONS[0]).unwrap();
            conn.pragma_update(None, "user_version", 1).unwrap();
            conn.execute(
                "INSERT INTO sessions (id, name, host, port, username, auth_kind, created_at, updated_at)
                 VALUES ('ses-0123456789abcdef01234567', 'switch', 'h', 22, 'u', 'password', 1, 1)",
                [],
            )
            .unwrap();
            let tx = conn.transaction().unwrap();
            for sql in &MIGRATIONS[1..24] {
                tx.execute_batch(sql).unwrap();
            }
            tx.pragma_update(None, "user_version", 24).unwrap();
            tx.commit().unwrap();
        }
        let store = SessionStore::open(&path).unwrap();
        let id = SessionId::parse("ses-0123456789abcdef01234567").unwrap();
        assert!(!store.get(&id).unwrap().input.telnet_login);

        let mut s = input();
        s.protocol = SessionProtocol::Telnet;
        s.port = 23;
        s.telnet_login = true;
        let rec = store.create(&s).unwrap();
        assert!(rec.input.telnet_login);
        s.telnet_login = false;
        assert!(!store.update(&rec.id, &s).unwrap().0.input.telnet_login);

        s.telnet_login = true;
        s.username = "  ".into();
        assert!(s.validate().is_err(), "needs a user name");
        s.username = "admin".into();
        s.protocol = SessionProtocol::Ssh;
        assert!(s.validate().is_err(), "Telnet only");
    }

    #[test]
    fn implicit_tls_is_saved_for_ftps_sessions_only() {
        let store = SessionStore::open_in_memory().unwrap();
        let mut s = input();
        s.protocol = SessionProtocol::Ftps;
        s.port = 990;
        s.implicit_tls = true;
        let rec = store.create(&s).unwrap();
        assert!(rec.input.implicit_tls);
        s.implicit_tls = false;
        assert!(!store.update(&rec.id, &s).unwrap().0.input.implicit_tls);
        s.implicit_tls = true;
        s.protocol = SessionProtocol::Ftp;
        assert!(s.validate().is_err(), "FTPS only");
    }

    #[test]
    fn s3_sessions_need_a_valid_bucket_and_round_trip() {
        let store = SessionStore::open_in_memory().unwrap();
        let mut s = input();
        s.protocol = SessionProtocol::S3;
        s.port = 443;
        assert!(s.validate().is_err(), "needs a bucket");
        s.s3 = Some(S3Options {
            bucket: "team-logs".into(),
            region: "eu-central-1".into(),
            path_style: false,
            https: true,
        });
        let rec = store.create(&s).unwrap();
        assert_eq!(store.get(&rec.id).unwrap().input.s3, s.s3);
        for bad in ["ab", "Upper", "-start", "end-", "has space"] {
            s.s3.as_mut().unwrap().bucket = bad.into();
            assert!(s.validate().is_err(), "{bad}");
        }
        s.s3.as_mut().unwrap().bucket = "ok-bucket".into();
        s.s3.as_mut().unwrap().region = "eu central".into();
        assert!(s.validate().is_err());
        // S3 options belong to S3 sessions only.
        let mut ssh = input();
        ssh.s3 = Some(S3Options {
            bucket: "team-logs".into(),
            region: String::new(),
            path_style: true,
            https: true,
        });
        assert!(ssh.validate().is_err());
    }

    #[test]
    fn agent_forwarding_round_trips_and_is_ssh_only() {
        let store = SessionStore::open_in_memory().unwrap();
        let mut s = input();
        s.forward_agent = true;
        s.x11_forward = true;
        let rec = store.create(&s).unwrap();
        assert!(store.get(&rec.id).unwrap().input.forward_agent);
        assert!(store.get(&rec.id).unwrap().input.x11_forward);
        let mut c = input();
        c.name = "with-cmd".into();
        c.startup_command = Some("tmux attach || tmux".into());
        let rec = store.create(&c).unwrap();
        assert_eq!(
            store.get(&rec.id).unwrap().input.startup_command.as_deref(),
            Some("tmux attach || tmux")
        );
        c.startup_command = Some("rm -rf /tmp/x\nreboot".into());
        assert!(c.validate().is_err(), "one line only");
        s.protocol = SessionProtocol::Vnc;
        assert!(s.validate().is_err());
    }

    #[test]
    fn ftp_sessions_connect_directly() {
        let store = SessionStore::open_in_memory().unwrap();
        let jump = store.create(&input()).unwrap();
        let mut ftp = input();
        ftp.protocol = SessionProtocol::Ftp;
        let rec = store.create(&ftp).unwrap();
        assert_eq!(
            store.get(&rec.id).unwrap().input.protocol,
            SessionProtocol::Ftp
        );
        ftp.jump_via = Some(jump.id);
        assert!(store.create(&ftp).is_err());
    }

    #[test]
    fn appearance_is_stored_and_checked() {
        let store = SessionStore::open_in_memory().unwrap();
        let mut s = input();
        s.appearance = Some(Appearance {
            font_family: Some("Menlo".into()),
            font_size: Some(16),
            terminal_scheme: Some("solarized-dark".into()),
        });
        let rec = store.create(&s).unwrap();
        assert_eq!(store.get(&rec.id).unwrap().input.appearance, s.appearance);
        // Nothing set is stored as no appearance.
        s.appearance = Some(Appearance::default());
        store.update(&rec.id, &s).unwrap();
        assert_eq!(store.get(&rec.id).unwrap().input.appearance, None);
        s.appearance = Some(Appearance {
            font_size: Some(99),
            ..Appearance::default()
        });
        assert!(store.create(&s).is_err());
        s.appearance = Some(Appearance {
            terminal_scheme: Some("../x".into()),
            ..Appearance::default()
        });
        assert!(store.create(&s).is_err());
    }

    #[test]
    fn files_only_is_stored_and_excludes_shell_options() {
        let store = SessionStore::open_in_memory().unwrap();
        let mut s = input();
        s.files_only = true;
        let rec = store.create(&s).unwrap();
        assert!(store.get(&rec.id).unwrap().input.files_only);
        let mut shell = s.clone();
        shell.startup_command = Some("ls".into());
        assert!(store.create(&shell).is_err());
        let mut telnet = s.clone();
        telnet.protocol = SessionProtocol::Telnet;
        assert!(store.create(&telnet).is_err());
    }

    #[test]
    fn telnet_sessions_and_v10_migration_keep_jump_links() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("db.sqlite");
        let (bastion, app) = {
            let mut conn = Connection::open(&path).unwrap();
            for sql in &MIGRATIONS[..10] {
                conn.execute_batch(sql).unwrap();
            }
            conn.pragma_update(None, "user_version", 10).unwrap();
            let tx = conn.transaction().unwrap();
            tx.execute_batch(
                "INSERT INTO sessions (id, name, host, port, username, auth_kind, created_at, updated_at)
                 VALUES ('ses-a', 'bastion', 'b', 22, 'u', 'password', 0, 0);
                 INSERT INTO sessions (id, name, host, port, username, auth_kind, created_at, updated_at, jump_session_id, tags)
                 VALUES ('ses-b', 'app', 'a', 22, 'u', 'agent', 0, 0, 'ses-a', '[\"x\"]');",
            )
            .unwrap();
            tx.commit().unwrap();
            ("ses-a", "ses-b")
        };
        let store = SessionStore::open(&path).unwrap();
        let all = store.list().unwrap();
        let a = all.iter().find(|s| s.id.as_str() == app).unwrap();
        assert_eq!(
            a.input.jump_via.as_ref().map(SessionId::as_str),
            Some(bastion)
        );
        assert_eq!(a.input.tags, ["x"]);
        assert_eq!(a.input.auth, AuthMethod::Agent);

        let mut t = input();
        t.name = "switch".into();
        t.protocol = SessionProtocol::Telnet;
        t.port = 23;
        t.username = String::new();
        let rec = store.create(&t).unwrap();
        assert_eq!(
            store.get(&rec.id).unwrap().input.protocol,
            SessionProtocol::Telnet
        );
        // Foreign keys are enforced again after migrating.
        store.delete(&SessionId(bastion.into())).unwrap();
        assert!(store.get(&a.id).unwrap().input.jump_via.is_none());
    }

    #[test]
    fn session_id_parse() {
        assert!(SessionId::parse("ses-0123456789abcdef01234567").is_ok());
        for bad in [
            "",
            "ses-",
            "ses-XYZ",
            "abc-0123456789abcdef01234567",
            "ses-0123456789ABCDEF01234567",
        ] {
            assert!(SessionId::parse(bad).is_err(), "{bad}");
        }
    }
}
