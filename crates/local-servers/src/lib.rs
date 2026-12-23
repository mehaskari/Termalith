//! Built-in file servers that share one local folder for a while: TFTP
//! (firmware and configs for network devices), HTTP (a file a server can
//! `curl`) and FTP (older devices and file managers). See ADR-036.
//!
//! Every server is confined to its folder: request paths are checked
//! component by component, and the resolved file must still be inside the
//! folder after symbolic links are followed. Uploads are off unless the
//! caller turns them on, and an upload never replaces an existing file.

use std::net::{IpAddr, SocketAddr};
use std::path::{Component, Path, PathBuf};
use std::sync::Arc;

use serde::{Deserialize, Serialize};
use tokio::task::JoinHandle;
use tokio_util::sync::CancellationToken;

pub mod ftp;
mod guard;
mod hosts;
pub mod http;
pub mod tftp;

pub use ftp::FTP_USER;

/// Which protocol a server speaks.
#[cfg_attr(
    feature = "ts",
    derive(ts_rs::TS),
    ts(export, export_to = "../../../apps/desktop/src/generated/")
)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ServerKind {
    Tftp,
    Http,
    Ftp,
}

impl ServerKind {
    /// Unprivileged default port (69 and 80 need admin rights on Linux and
    /// macOS).
    pub fn default_port(self) -> u16 {
        match self {
            ServerKind::Tftp => 6969,
            ServerKind::Http => 8080,
            ServerKind::Ftp => 2121,
        }
    }
}

/// How to start a server (its `Debug` leaves the FTP password out).
#[derive(Clone)]
pub struct ServerConfig {
    /// The shared folder.
    pub root: PathBuf,
    /// Loopback unless the user allows other computers.
    pub bind: IpAddr,
    /// 0 picks a free port.
    pub port: u16,
    pub allow_uploads: bool,
    /// The user name and password clients must give, checked with
    /// [`check_login`]. FTP always asks for one: `None` uses [`FTP_USER`]
    /// and a random password. HTTP asks only when set. TFTP has no login
    /// in the protocol, so it must be `None`.
    pub login: Option<(String, String)>,
}

impl std::fmt::Debug for ServerConfig {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ServerConfig")
            .field("root", &self.root)
            .field("bind", &self.bind)
            .field("port", &self.port)
            .field("allow_uploads", &self.allow_uploads)
            .field("user", &self.login.as_ref().map(|(u, _)| u))
            .finish_non_exhaustive()
    }
}

/// Longest user name and password accepted.
const LOGIN_FIELD_MAX: usize = 64;
/// Shortest password accepted.
pub const PASSWORD_MIN: usize = 6;

/// Checks a user-chosen login: a user name of letters, digits, `.`, `_`
/// and `-`, and a password of at least [`PASSWORD_MIN`] printable
/// characters without spaces at either end.
pub fn check_login(user: &str, password: &str) -> Result<(), ServerError> {
    let user_ok = !user.is_empty()
        && user.len() <= LOGIN_FIELD_MAX
        && user
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-'));
    if !user_ok {
        return Err(ServerError::Login(
            "the user name may only use letters, digits, '.', '_' and '-' (up to 64)".into(),
        ));
    }
    let chars = password.chars().count();
    if !(PASSWORD_MIN..=LOGIN_FIELD_MAX).contains(&chars)
        || password.chars().any(char::is_control)
        || password.trim() != password
    {
        return Err(ServerError::Login(format!(
            "the password needs {PASSWORD_MIN} to {LOGIN_FIELD_MAX} characters, without control characters or spaces at either end"
        )));
    }
    Ok(())
}

/// What a client did, for the activity list.
#[cfg_attr(
    feature = "ts",
    derive(ts_rs::TS),
    ts(export, export_to = "../../../apps/desktop/src/generated/")
)]
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Activity {
    pub peer: String,
    pub action: Action,
    /// Path inside the shared folder, with `/` separators.
    pub path: String,
    #[cfg_attr(feature = "ts", ts(type = "number"))]
    pub bytes: u64,
    /// Why it failed; `None` when it succeeded.
    pub error: Option<String>,
}

#[cfg_attr(
    feature = "ts",
    derive(ts_rs::TS),
    ts(export, export_to = "../../../apps/desktop/src/generated/")
)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Action {
    Download,
    Upload,
    List,
    /// FTP sign-in (the client's address is known only here).
    Login,
}

pub type ActivitySink = Arc<dyn Fn(Activity) + Send + Sync>;

#[derive(Debug, thiserror::Error)]
pub enum ServerError {
    #[error("the shared folder is not usable: {0}")]
    Folder(String),
    #[error("{0}")]
    Login(String),
    #[error("cannot listen on {addr}: {source}")]
    Listen {
        addr: SocketAddr,
        #[source]
        source: std::io::Error,
    },
}

/// A started server; dropping it does not stop it, [`Running::stop`] does.
pub struct Running {
    pub kind: ServerKind,
    pub local_addr: SocketAddr,
    /// FTP, and HTTP with a login: the user name and password of this start.
    pub credentials: Option<(String, String)>,
    stop: CancellationToken,
    task: JoinHandle<()>,
}

impl Running {
    /// Stops accepting and ends transfers in progress.
    pub async fn stop(self) {
        self.stop.cancel();
        let _ = self.task.await;
    }

    pub fn is_running(&self) -> bool {
        !self.task.is_finished()
    }
}

/// Starts a server of `kind` for `config`.
pub async fn start(
    kind: ServerKind,
    config: ServerConfig,
    activity: ActivitySink,
) -> Result<Running, ServerError> {
    let root = std::fs::canonicalize(&config.root)
        .map_err(|e| ServerError::Folder(format!("{}: {e}", config.root.display())))?;
    if !root.is_dir() {
        return Err(ServerError::Folder(format!(
            "{} is not a folder",
            root.display()
        )));
    }
    let shared = Arc::new(Shared {
        root,
        allow_uploads: config.allow_uploads,
        activity,
        logins: guard::LoginGuard::default(),
    });
    let addr = SocketAddr::new(config.bind, config.port);
    let stop = CancellationToken::new();
    let mut credentials = None;
    let (local_addr, task) = match kind {
        ServerKind::Tftp => {
            if config.login.is_some() {
                return Err(ServerError::Login(
                    "TFTP has no user name or password in the protocol".into(),
                ));
            }
            tftp::serve(addr, shared, stop.clone()).await?
        }
        ServerKind::Http => {
            if let Some((user, password)) = &config.login {
                check_login(user, password)?;
            }
            credentials.clone_from(&config.login);
            http::serve(addr, shared, stop.clone(), config.login).await?
        }
        ServerKind::Ftp => {
            let (user, password) = match config.login {
                Some((user, password)) => {
                    check_login(&user, &password)?;
                    (user, password)
                }
                None => (FTP_USER.to_owned(), ftp::random_password()),
            };
            credentials = Some((user.clone(), password.clone()));
            ftp::serve(addr, shared, stop.clone(), user, password).await?
        }
    };
    Ok(Running {
        kind,
        local_addr,
        credentials,
        stop,
        task,
    })
}

/// Pause after a failed accept or receive (out of file handles, for
/// example): the next try would fail at once, in a loop at full CPU.
pub(crate) const ACCEPT_RETRY: std::time::Duration = std::time::Duration::from_millis(50);

/// What every connection of one server shares.
pub(crate) struct Shared {
    /// Canonical path of the shared folder.
    pub root: PathBuf,
    pub allow_uploads: bool,
    pub activity: ActivitySink,
    /// Wrong logins so far, by address.
    pub logins: guard::LoginGuard,
}

/// Compares secrets in time that does not depend on where they differ.
pub(crate) fn constant_time_eq(a: &[u8], b: &[u8]) -> bool {
    a.len() == b.len() && a.iter().zip(b).fold(0u8, |acc, (x, y)| acc | (x ^ y)) == 0
}

impl Shared {
    pub fn report(
        &self,
        peer: SocketAddr,
        action: Action,
        path: &str,
        bytes: u64,
        error: Option<String>,
    ) {
        (self.activity)(Activity {
            peer: peer.ip().to_string(),
            action,
            path: path.to_owned(),
            bytes,
            error,
        });
    }
}

/// Why a request path was refused.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum PathError {
    /// `..`, a drive letter, a NUL or similar: never inside the folder.
    Outside,
    NotFound,
}

/// Splits a client path (`/` or `\` separated) into checked names.
pub(crate) fn components(request: &str) -> Result<Vec<String>, PathError> {
    let mut out = Vec::new();
    for part in request.split(['/', '\\']) {
        match part {
            "" | "." => continue,
            ".." => return Err(PathError::Outside),
            p if p.contains(['\0', ':']) => return Err(PathError::Outside),
            p => {
                // A single normal component, whatever the OS thinks of it.
                let mut c = Path::new(p).components();
                match (c.next(), c.next()) {
                    (Some(Component::Normal(_)), None) => out.push(p.to_owned()),
                    _ => return Err(PathError::Outside),
                }
            }
        }
    }
    Ok(out)
}

/// An existing file or folder for `request`, inside `root` after symbolic
/// links are followed.
pub(crate) fn resolve_existing(root: &Path, request: &str) -> Result<PathBuf, PathError> {
    let parts = components(request)?;
    let joined = parts.iter().fold(root.to_path_buf(), |p, c| p.join(c));
    let real = std::fs::canonicalize(&joined).map_err(|_| PathError::NotFound)?;
    if real.starts_with(root) {
        Ok(real)
    } else {
        Err(PathError::Outside)
    }
}

/// Where a new upload for `request` goes: its folder exists inside `root`
/// and the file itself does not exist yet.
pub(crate) fn resolve_new(root: &Path, request: &str) -> Result<PathBuf, PathError> {
    let mut parts = components(request)?;
    let name = parts.pop().ok_or(PathError::Outside)?;
    let dir = parts.iter().fold(root.to_path_buf(), |p, c| p.join(c));
    let real_dir = std::fs::canonicalize(&dir).map_err(|_| PathError::NotFound)?;
    if !real_dir.starts_with(root) || !real_dir.is_dir() {
        return Err(PathError::Outside);
    }
    Ok(real_dir.join(name))
}

/// The path shown in the activity list.
pub(crate) fn display_path(request: &str) -> String {
    match components(request) {
        Ok(parts) => format!("/{}", parts.join("/")),
        Err(_) => request
            .chars()
            .filter(|c| !c.is_control())
            .take(200)
            .collect(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn request_paths_stay_inside_the_folder() {
        assert_eq!(components("/a/./b//c").unwrap(), ["a", "b", "c"]);
        assert_eq!(components("a\\b").unwrap(), ["a", "b"]);
        for bad in ["../x", "a/../../x", "C:\\Windows", "a\0b", "/a/..", "c:x"] {
            assert_eq!(components(bad), Err(PathError::Outside), "{bad:?}");
        }
    }

    #[test]
    fn symbolic_links_out_of_the_folder_are_refused() {
        let outside = tempfile::tempdir().unwrap();
        std::fs::write(outside.path().join("secret"), b"x").unwrap();
        let shared = tempfile::tempdir().unwrap();
        let root = std::fs::canonicalize(shared.path()).unwrap();
        std::fs::write(root.join("ok.txt"), b"y").unwrap();
        assert_eq!(
            resolve_existing(&root, "/ok.txt").unwrap(),
            root.join("ok.txt")
        );
        assert_eq!(resolve_existing(&root, "/nope"), Err(PathError::NotFound));
        #[cfg(unix)]
        {
            std::os::unix::fs::symlink(outside.path().join("secret"), root.join("link")).unwrap();
            assert_eq!(resolve_existing(&root, "/link"), Err(PathError::Outside));
            std::os::unix::fs::symlink(outside.path(), root.join("dir")).unwrap();
            assert_eq!(resolve_new(&root, "/dir/new"), Err(PathError::Outside));
        }
        assert_eq!(
            resolve_new(&root, "/new.bin").unwrap(),
            root.join("new.bin")
        );
        assert_eq!(resolve_new(&root, "/"), Err(PathError::Outside));
    }
}
