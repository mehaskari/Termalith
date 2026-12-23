//! Turns a saved session (or a quick-connect target) into an authenticated
//! SSH connection: resolves the secret, runs host-key verification through
//! the prompt broker, and saves a new password only after it worked.

use std::future::Future;
use std::path::PathBuf;
use std::pin::Pin;
use std::sync::Arc;
use std::time::Duration;

use credential_store::{CredentialRef, SecretStore};
use protocol_ftp::{FtpClient, FtpConfig, FtpError, read_certificate};
use protocol_ssh::{
    Auth, ConnectOptions, KbdInteractive, KnownHostsStore, SshError, SshSession, Target,
};
use remote_desktop::CertFingerprint;
use zeroize::Zeroizing;

use crate::remote_files::ftp_error;
use crate::sessions::{
    AuthMethod, MAX_JUMP_DEPTH, SessionId, SessionInput, SessionProtocol, SessionRecord,
    SessionStore,
};
use crate::{AppError, CertificateCheck, FTPS_CERT_ALGORITHM, PromptBroker};

/// A secret typed by the user for this connection.
pub enum PasswordInput {
    None,
    Provided {
        secret: Zeroizing<String>,
        /// Save to the OS credential store if the connection succeeds
        /// (saved sessions only).
        save: bool,
    },
}

/// Whether this connection may use legacy SSH algorithms (ADR-043).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum LegacyChoice {
    /// As the session says (`legacy_ssh`); a quick connection: no.
    #[default]
    AsSaved,
    /// Allowed for this connection only.
    Once,
    /// Allowed, and saved on the session after a successful login.
    Always,
}

/// A user name typed when connecting to a saved SSH session: for one saved
/// without a user name, or "Connect as…" another user.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LoginAs {
    pub username: String,
    /// Save it as the session's user name after a successful login. Only
    /// then may the session's saved password be used or a typed one saved.
    pub remember: bool,
}

pub enum ConnectRequest {
    Saved {
        id: SessionId,
        secret: PasswordInput,
        /// `None`: the session's own user name.
        login_as: Option<LoginAs>,
    },
    Quick {
        host: String,
        port: u16,
        username: String,
        auth: AuthMethod,
        secret: PasswordInput,
    },
}

/// The keepalive interval for a setting in seconds (0 = off).
pub fn keepalive_interval(seconds: u16) -> Option<Duration> {
    (seconds > 0).then(|| Duration::from_secs(u64::from(seconds)))
}

pub struct Connector {
    pub sessions: Arc<SessionStore>,
    pub secrets: Arc<dyn SecretStore>,
    pub known_hosts: Arc<dyn KnownHostsStore>,
    pub broker: Arc<PromptBroker>,
    pub timeout: Duration,
    /// SSH agent socket (Unix) or named pipe (Windows), if one is available.
    pub agent: Option<PathBuf>,
    /// Asks the user keyboard-interactive questions (one-time codes).
    pub kbd: Option<Arc<dyn KbdInteractive>>,
}

/// Result of a successful connection.
pub struct Connected {
    pub session: Arc<SshSession>,
    /// Tab title, e.g. the session name or `user@host`.
    pub label: String,
    /// Why a password that should be saved was not. The login still worked.
    pub save_error: Option<String>,
}

impl Connector {
    pub async fn connect(&self, req: ConnectRequest) -> Result<Connected, AppError> {
        self.connect_with(req, LegacyChoice::AsSaved).await
    }

    /// [`Connector::connect`] with the user's answer about legacy algorithms.
    pub async fn connect_with(
        &self,
        req: ConnectRequest,
        legacy: LegacyChoice,
    ) -> Result<Connected, AppError> {
        match req {
            ConnectRequest::Saved {
                id,
                secret,
                login_as,
            } => self.connect_saved(&id, secret, login_as, legacy).await,
            ConnectRequest::Quick {
                host,
                port,
                username,
                auth,
                secret,
            } => {
                let input = SessionInput {
                    name: format!("{username}@{host}"),
                    host,
                    port,
                    username,
                    auth,
                    folder: None,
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
                    legacy_ssh: legacy != LegacyChoice::AsSaved,
                    telnet_login: false,
                    implicit_tls: false,
                    credential_id: None,
                    serial: None,
                    keepalive_seconds: None,
                    direct: false,
                };
                input.validate()?;
                if input.username.is_empty() {
                    return Err(AppError::invalid("username", "must not be empty"));
                }
                let typed = match secret {
                    PasswordInput::Provided { secret, .. } => Some(secret),
                    PasswordInput::None => None,
                };
                if matches!(input.auth, AuthMethod::Password) && typed.is_none() {
                    return Err(AppError::PasswordRequired);
                }
                let session = self.dial(&input, typed, 0).await?;
                Ok(Connected {
                    session: Arc::new(session),
                    label: input.name,
                    save_error: None,
                })
            }
        }
    }

    /// Logs in to a saved FTP session. Like SSH, a typed password is saved
    /// only after a successful login.
    pub async fn connect_ftp(
        &self,
        id: &SessionId,
        secret: PasswordInput,
    ) -> Result<(FtpClient, String, Option<String>), AppError> {
        let rec = self.sessions.get_for_connect(id)?;
        if !rec.input.protocol.is_ftp() {
            return Err(AppError::invalid("session", "not an FTP session"));
        }
        // The proxy setting promises that connections go through it, unless
        // the session says to connect directly.
        if !rec.input.direct && self.proxy().await?.is_some() {
            return Err(AppError::invalid(
                "proxy",
                "FTP cannot use the proxy yet; turn it off in Settings or tick Connect directly in the session",
            ));
        }
        let (typed, save) = match secret {
            PasswordInput::Provided { secret, save } => (Some(secret), save),
            PasswordInput::None => (None, false),
        };
        let used_saved = typed.is_none() && rec.credential.is_some();
        let password = match typed.clone() {
            Some(s) => Some(s),
            None => self.saved_secret(rec.credential.clone()).await,
        };
        // An empty user name logs in anonymously.
        if password.is_none() && !rec.input.username.is_empty() {
            return Err(AppError::PasswordRequired);
        }
        // Checked before anything secret is sent.
        let tls_pin = if rec.input.protocol == SessionProtocol::Ftps {
            let (host, port) = (rec.input.host.as_str(), rec.input.port);
            let fp = read_certificate(host, port, rec.input.implicit_tls)
                .await
                .map_err(ftp_error)?;
            let check = CertificateCheck {
                store: Arc::clone(&self.sessions),
                broker: Arc::clone(&self.broker),
            };
            check
                .verify_as(FTPS_CERT_ALGORITHM, host, port, CertFingerprint(fp))
                .await?;
            Some(fp)
        } else {
            None
        };
        let client = FtpClient::connect(FtpConfig {
            host: rec.input.host.clone(),
            port: rec.input.port,
            username: rec.input.username.clone(),
            password: password.unwrap_or_default(),
            tls_pin,
            implicit_tls: rec.input.implicit_tls,
        })
        .await;
        let client = match client {
            Ok(c) => c,
            Err(FtpError::AuthFailed) if used_saved => return Err(AppError::PasswordRequired),
            Err(e) => return Err(ftp_error(e).into()),
        };
        let save_error = self.remember(id, rec.credential.clone(), typed, save).await;
        Ok((client, rec.input.name, save_error))
    }

    /// Connects a saved S3 session (ADR-040): the user name is the access
    /// key id, the password the secret key (saved after a successful login).
    pub async fn connect_s3(
        &self,
        id: &SessionId,
        secret: PasswordInput,
    ) -> Result<(protocol_s3::S3Client, String, Option<String>), AppError> {
        let rec = self.sessions.get_for_connect(id)?;
        let Some(opts) = rec.input.s3.clone() else {
            return Err(AppError::invalid("session", "not an S3 session"));
        };
        if rec.input.protocol != SessionProtocol::S3 {
            return Err(AppError::invalid("session", "not an S3 session"));
        }
        if !rec.input.direct && self.proxy().await?.is_some() {
            return Err(AppError::invalid(
                "proxy",
                "S3 cannot use the proxy yet; turn it off in Settings or tick Connect directly in the session",
            ));
        }
        let (typed, save) = match secret {
            PasswordInput::Provided { secret, save } => (Some(secret), save),
            PasswordInput::None => (None, false),
        };
        let used_saved = typed.is_none() && rec.credential.is_some();
        let secret_key = match typed.clone() {
            Some(s) => s,
            None => match self.saved_secret(rec.credential.clone()).await {
                Some(s) => s,
                None => return Err(AppError::PasswordRequired),
            },
        };
        let config = protocol_s3::S3Config {
            endpoint_host: rec.input.host.clone(),
            port: rec.input.port,
            https: opts.https,
            region: opts.region.clone(),
            bucket: opts.bucket.clone(),
            path_style: opts.path_style,
            access_key: rec.input.username.clone(),
            secret_key,
        };
        let client = match protocol_s3::S3Client::connect(&config).await {
            Ok(c) => c,
            Err(protocol_s3::S3Error::Denied) if used_saved => {
                return Err(AppError::PasswordRequired);
            }
            Err(e) => return Err(crate::remote_files::s3_error(e).into()),
        };
        let save_error = self.remember(id, rec.credential.clone(), typed, save).await;
        Ok((client, rec.input.name, save_error))
    }

    /// The saved secret. If the OS store cannot give it (it may refuse a
    /// rebuilt app), the user is asked instead of the login failing.
    pub async fn saved_secret(&self, cred: Option<CredentialRef>) -> Option<Zeroizing<String>> {
        self.load_secret(cred?).await.ok().flatten()
    }

    /// Saves a typed secret after a successful login. A failure here must
    /// not cost the user that login, so it is reported, not returned as an
    /// error.
    pub async fn remember(
        &self,
        id: &SessionId,
        existing: Option<CredentialRef>,
        typed: Option<Zeroizing<String>>,
        save: bool,
    ) -> Option<String> {
        let secret = typed.filter(|_| save)?;
        let result: Result<(), AppError> = async {
            let new = existing.is_none();
            let cred = match existing {
                Some(c) => c,
                None => CredentialRef::generate()?,
            };
            self.store_secret(cred.clone(), secret).await?;
            if new {
                self.sessions.set_credential(id, Some(&cred))?;
            } else {
                // A shared credential: every session using it now has it.
                self.sessions.mark_credential_password(&cred, true)?;
            }
            Ok(())
        }
        .await;
        result.err().map(|e| e.to_string())
    }

    async fn connect_saved(
        &self,
        id: &SessionId,
        secret: PasswordInput,
        login_as: Option<LoginAs>,
        legacy: LegacyChoice,
    ) -> Result<Connected, AppError> {
        let mut rec = self.sessions.get_for_connect(id)?;
        let saved_legacy = rec.input.legacy_ssh;
        if legacy != LegacyChoice::AsSaved {
            rec.input.legacy_ssh = true;
        }
        if rec.input.protocol != SessionProtocol::Ssh {
            return Err(AppError::invalid("session", "not an SSH session"));
        }
        // Another user than the saved one, and whether to keep the name.
        let mut other_user = None;
        if let Some(login) = login_as {
            let name = login.username.trim().to_owned();
            if name != rec.input.username {
                rec.input.username = name;
                rec.input.validate()?;
                other_user = Some(login.remember);
            }
        }
        if rec.input.username.is_empty() {
            return Err(AppError::UsernameRequired);
        }
        let (typed, save) = match secret {
            PasswordInput::Provided { secret, save } => {
                (Some(secret), save && other_user != Some(false))
            }
            PasswordInput::None => (None, false),
        };
        // A saved password (this session's or a shared credential's)
        // belongs to the saved user: never tried for another one. A key's
        // passphrase belongs to the key.
        let password_login = matches!(rec.input.auth, AuthMethod::Password);
        let credential = if password_login && other_user.is_some() {
            None
        } else {
            rec.credential.clone()
        };
        let used_saved = typed.is_none() && credential.is_some();
        let secret = match typed.clone() {
            Some(s) => Some(s),
            None => self.saved_secret(credential.clone()).await,
        };
        if matches!(rec.input.auth, AuthMethod::Password) && secret.is_none() {
            return Err(AppError::PasswordRequired);
        }

        let session = match self.dial(&rec.input, secret, 0).await {
            Ok(s) => s,
            // A saved password that no longer works: ask the user again.
            Err(AppError::Ssh(SshError::AuthFailed))
                if used_saved && matches!(rec.input.auth, AuthMethod::Password) =>
            {
                return Err(AppError::PasswordRequired);
            }
            Err(e) => return Err(e),
        };

        let mut save_error = None;
        // Like a password: kept only once a login worked, and first, so a
        // saved password belongs to the saved user.
        let mut credential = credential;
        if other_user == Some(true) {
            match self
                .keep_user(id, &rec.input.username, password_login)
                .await
            {
                Ok(()) if password_login => credential = None,
                Ok(()) => {}
                Err(e) => save_error = Some(format!("the user name was not saved: {e}")),
            }
        }
        if save_error.is_none() {
            save_error = self.remember(id, credential, typed, save).await;
        }
        if legacy == LegacyChoice::Always
            && !saved_legacy
            && let Err(e) = self.sessions.set_legacy_ssh(id, true)
        {
            save_error
                .get_or_insert_with(|| format!("the legacy algorithms choice was not saved: {e}"));
        }
        // Another user for this connection only: the tab says who.
        let label = if other_user == Some(false) {
            format!("{}@{}", rec.input.username, rec.input.name)
        } else {
            rec.input.name.clone()
        };
        Ok(Connected {
            session: Arc::new(session),
            label,
            save_error,
        })
    }

    /// Makes `user` the session's own user name. The password saved for the
    /// user before is deleted (`password_login`); a shared credential the
    /// session used stays as it is, for the other sessions.
    async fn keep_user(
        &self,
        id: &SessionId,
        user: &str,
        password_login: bool,
    ) -> Result<(), AppError> {
        let old = self.sessions.get(id)?.credential;
        self.sessions.set_username(id, user)?;
        if let Some(old) = old
            && password_login
        {
            // Unlinked first: even if deleting fails, the old user's
            // password must not be tried for the new one.
            self.sessions.set_credential(id, None)?;
            let _ = self.delete_secret(old).await;
        }
        Ok(())
    }

    async fn dial(
        &self,
        input: &SessionInput,
        secret: Option<Zeroizing<String>>,
        depth: usize,
    ) -> Result<SshSession, AppError> {
        let via = match &input.jump_via {
            Some(jump) => Some(Arc::new(self.jump(jump, depth + 1).await?)),
            None => None,
        };
        let auth = match &input.auth {
            AuthMethod::Password => Auth::Password(secret.ok_or(AppError::PasswordRequired)?),
            AuthMethod::KeyFile { path } => Auth::KeyFile {
                path: crate::sessions::usable_key(path)?.to_owned(),
                passphrase: secret,
            },
            AuthMethod::Agent => Auth::Agent {
                socket: self.agent.clone().ok_or_else(|| {
                    AppError::invalid(
                        "ssh-agent",
                        "no SSH agent is available (SSH_AUTH_SOCK is not set)",
                    )
                })?,
            },
        };
        let target = Target {
            host: input.host.trim().to_owned(),
            port: input.port,
            user: input.username.clone(),
        };
        let mut opts = ConnectOptions::new(Arc::clone(&self.known_hosts), self.broker.clone());
        opts.timeout = self.timeout;
        opts.kbd = self.kbd.clone();
        // Settings → Connections → SSH keepalive (also for jump hosts).
        let keepalive = match input.keepalive_seconds {
            Some(k) => k,
            None => self.sessions.settings()?.ssh_keepalive_seconds,
        };
        opts.keepalive = keepalive_interval(keepalive);
        // Each hop by its own session's choice (a jump host has its own).
        opts.legacy_algorithms = input.legacy_ssh;
        // Only the host the user connects to, never a jump host.
        if depth == 0 && input.forward_agent {
            opts.agent_forward = Some(self.agent.clone().ok_or_else(|| {
                AppError::invalid(
                    "agent forwarding",
                    "no SSH agent is available (SSH_AUTH_SOCK is not set)",
                )
            })?);
        }
        // The proxy carries only the first hop; later hops run inside it.
        if via.is_none() && !input.direct {
            opts.proxy = self.proxy().await?;
        }
        if depth == 0 && input.x11_forward {
            opts.x11 = Some(local_x11().await?);
        }
        Ok(match via {
            Some(jump) => SshSession::connect_via(jump, &target, &auth, &opts).await?,
            None => SshSession::connect(&target, &auth, &opts).await?,
        })
    }

    /// Connects saved SSH session `id` non-interactively, for use as a
    /// tunnel (e.g. RDP through a bastion).
    pub async fn connect_tunnel(&self, id: &SessionId) -> Result<Arc<SshSession>, AppError> {
        Ok(Arc::new(self.jump(id, 1).await?))
    }

    /// Connects a jump host non-interactively: it must have a saved
    /// password, a key file or use the agent. Host-key prompts still apply.
    fn jump<'a>(
        &'a self,
        id: &'a SessionId,
        depth: usize,
    ) -> Pin<Box<dyn Future<Output = Result<SshSession, AppError>> + Send + 'a>> {
        Box::pin(async move {
            if depth > MAX_JUMP_DEPTH {
                return Err(AppError::invalid("jump host", "chain is too long"));
            }
            let rec = self.sessions.get_for_connect(id).map_err(|e| match e {
                AppError::NotFound => {
                    AppError::invalid("jump host", "the jump session no longer exists")
                }
                other => other,
            })?;
            let name = rec.input.name.clone();
            if rec.input.username.is_empty() {
                return Err(AppError::invalid(
                    "jump host",
                    format!("{name} needs a saved user name"),
                ));
            }
            let secret = match &rec.credential {
                Some(c) => self.load_secret(c.clone()).await?,
                None => None,
            };
            if matches!(rec.input.auth, AuthMethod::Password) && secret.is_none() {
                return Err(AppError::invalid(
                    "jump host",
                    format!("{name} needs a saved password, a key file or the SSH agent"),
                ));
            }
            self.dial(&rec.input, secret, depth)
                .await
                .map_err(|e| match e {
                    AppError::Ssh(SshError::AuthFailed) => {
                        AppError::invalid("jump host", format!("authentication to {name} failed"))
                    }
                    other => other,
                })
        })
    }

    async fn load_secret(
        &self,
        cred: CredentialRef,
    ) -> Result<Option<Zeroizing<String>>, AppError> {
        let secrets = Arc::clone(&self.secrets);
        // The OS store may block (e.g. a Keychain access prompt).
        let bytes = tokio::task::spawn_blocking(move || secrets.get(&cred))
            .await
            .map_err(|e| AppError::Db(e.to_string()))??;
        Ok(bytes.map(|b| Zeroizing::new(String::from_utf8_lossy(&b).into_owned())))
    }

    /// Creates (`id` is `None`) or changes a shared credential. An empty
    /// or missing `password` keeps the saved one, unless `clear_password`.
    /// A new credential whose password cannot be saved is not kept, so
    /// saving again does not fail on its own name.
    pub async fn save_credential(
        &self,
        id: Option<crate::CredentialId>,
        name: &str,
        username: &str,
        password: Option<Zeroizing<String>>,
        clear_password: bool,
    ) -> Result<crate::CredentialId, AppError> {
        let password = password.filter(|p| !p.is_empty());
        let change = password.is_some() || clear_password;
        match id {
            Some(id) => {
                self.sessions.update_credential(&id, name, username)?;
                if change {
                    self.set_credential_password(&id, password).await?;
                }
                Ok(id)
            }
            None => {
                let (id, _) = self.sessions.create_credential(name, username)?;
                if password.is_some()
                    && let Err(e) = self.set_credential_password(&id, password).await
                {
                    self.delete_credential(&id).await?;
                    return Err(e);
                }
                Ok(id)
            }
        }
    }

    /// Saves (or with `None` removes) the password of shared credential
    /// `id` (ADR-048). The user typed it for that purpose in the
    /// Credentials dialog, so it is saved at once.
    pub async fn set_credential_password(
        &self,
        id: &crate::CredentialId,
        password: Option<Zeroizing<String>>,
    ) -> Result<(), AppError> {
        let cred = self.sessions.credential_ref(id)?;
        match password {
            Some(p) => {
                self.store_secret(cred.clone(), p).await?;
                self.sessions.mark_credential_password(&cred, true)
            }
            None => {
                self.delete_secret(cred.clone()).await?;
                self.sessions.mark_credential_password(&cred, false)
            }
        }
    }

    /// Deletes shared credential `id` and its password.
    pub async fn delete_credential(&self, id: &crate::CredentialId) -> Result<(), AppError> {
        let cred = self.sessions.delete_credential(id)?;
        // The rows are gone; a secret left behind is only clutter.
        let _ = self.delete_secret(cred).await;
        Ok(())
    }

    async fn delete_secret(&self, cred: CredentialRef) -> Result<(), AppError> {
        let secrets = Arc::clone(&self.secrets);
        tokio::task::spawn_blocking(move || secrets.delete(&cred))
            .await
            .map_err(|e| AppError::Db(e.to_string()))??;
        Ok(())
    }

    async fn store_secret(
        &self,
        cred: CredentialRef,
        secret: Zeroizing<String>,
    ) -> Result<(), AppError> {
        let secrets = Arc::clone(&self.secrets);
        tokio::task::spawn_blocking(move || secrets.put(&cred, secret.as_bytes()))
            .await
            .map_err(|e| AppError::Db(e.to_string()))??;
        Ok(())
    }

    /// The configured proxy with its login (password from the OS store),
    /// or `None` for direct connections.
    pub async fn proxy(&self) -> Result<Option<protocol_ssh::Proxy>, AppError> {
        let Some(p) = self.sessions.proxy_setting()? else {
            return Ok(None);
        };
        let password = match self.sessions.proxy_credential()? {
            Some(cred) if p.username.is_some() => self.load_secret(cred).await?,
            _ => None,
        };
        Ok(Some(p.to_proxy(password)))
    }

    /// Whether a proxy password is saved.
    pub fn has_proxy_password(&self) -> Result<bool, AppError> {
        Ok(self.sessions.proxy_credential()?.is_some())
    }

    /// Saves (or with `None` removes) the proxy password in the OS store.
    pub async fn set_proxy_password(
        &self,
        password: Option<Zeroizing<String>>,
    ) -> Result<(), AppError> {
        let old = self.sessions.proxy_credential()?;
        match password {
            Some(pw) => {
                let cred = match old {
                    Some(c) => c,
                    None => CredentialRef::generate()?,
                };
                self.store_secret(cred.clone(), pw).await?;
                self.sessions.set_proxy_credential(Some(&cred))?;
            }
            None => {
                if let Some(cred) = old {
                    let secrets = Arc::clone(&self.secrets);
                    tokio::task::spawn_blocking(move || secrets.delete(&cred))
                        .await
                        .map_err(|e| AppError::Db(e.to_string()))??;
                }
                self.sessions.set_proxy_credential(None)?;
            }
        }
        Ok(())
    }

    /// Deletes a session and its saved secret.
    pub async fn delete_session(&self, id: &SessionId) -> Result<(), AppError> {
        if let Some(cred) = self.sessions.delete(id)? {
            let secrets = Arc::clone(&self.secrets);
            tokio::task::spawn_blocking(move || secrets.delete(&cred))
                .await
                .map_err(|e| AppError::Db(e.to_string()))??;
        }
        Ok(())
    }

    /// Reads every shared session file; the passwords of sessions that are
    /// gone or lead elsewhere now are deleted. Per source: its label, and
    /// the number of sessions or why it could not be read.
    pub async fn sync_shared(
        &self,
        user_agent: String,
    ) -> Result<Vec<(String, Result<usize, String>)>, AppError> {
        let (store, secrets) = (Arc::clone(&self.sessions), Arc::clone(&self.secrets));
        tokio::task::spawn_blocking(move || {
            store
                .sync_shared(&user_agent)
                .into_iter()
                .map(|(label, result)| {
                    let sessions = result.map(|applied| {
                        for c in &applied.unused {
                            let _ = secrets.delete(c);
                        }
                        applied.sessions
                    });
                    (label, sessions)
                })
                .collect()
        })
        .await
        .map_err(|e| AppError::Db(e.to_string()))
    }

    /// Removes a shared session source, its sessions and their saved
    /// passwords.
    pub async fn remove_shared_source(&self, id: &str) -> Result<(), AppError> {
        let creds = self.sessions.remove_shared_source(id)?;
        let secrets = Arc::clone(&self.secrets);
        tokio::task::spawn_blocking(move || {
            for c in creds {
                let _ = secrets.delete(&c);
            }
        })
        .await
        .map_err(|e| AppError::Db(e.to_string()))?;
        Ok(())
    }

    /// Removes the recorded host key(s) for `host:port` from the app's
    /// known-hosts file, after the user verified a changed key out of band.
    pub fn forget_host_key(
        &self,
        host: &str,
        port: u16,
    ) -> Result<protocol_ssh::RemovedHostKeys, AppError> {
        Ok(self.known_hosts.remove(host.trim(), port)?)
    }

    /// Forgets the session's own saved secret. A shared credential's
    /// password is changed or removed in the Credentials dialog only.
    pub async fn forget_secret(&self, id: &SessionId) -> Result<(), AppError> {
        if let Some(cred) = self.sessions.get(id)?.credential {
            self.delete_secret(cred).await?;
            self.sessions.set_credential(id, None)?;
        }
        Ok(())
    }

    /// Saves changes to a session. After a change of the login method its
    /// old saved secret no longer applies and is deleted.
    pub async fn update_session(
        &self,
        id: &SessionId,
        input: &SessionInput,
    ) -> Result<SessionRecord, AppError> {
        let (record, stale) = self.sessions.update(id, input)?;
        if let Some(cred) = stale {
            // The session no longer refers to it: a leftover is clutter.
            let _ = self.delete_secret(cred).await;
        }
        Ok(record)
    }
}

/// The local X server from `DISPLAY` and its cookie from `xauth`. On
/// Windows without `DISPLAY`, a server on :0 is used or an installed VcXsrv
/// or Xming is started with a per-run cookie (M-014).
async fn local_x11() -> Result<protocol_ssh::X11Forward, AppError> {
    let set = std::env::var("DISPLAY")
        .ok()
        .filter(|d| !d.trim().is_empty());
    if cfg!(windows) && set.is_none() {
        let dir = std::env::temp_dir().join("termalith");
        let target =
            tokio::task::spawn_blocking(move || crate::xserver::LOCAL_X_SERVER.ensure(&dir))
                .await
                .map_err(|e| AppError::Db(e.to_string()))??;
        return Ok(protocol_ssh::X11Forward {
            display: protocol_ssh::X11Display::Tcp {
                host: "127.0.0.1".into(),
                port: crate::xserver::DISPLAY_PORT,
            },
            screen: 0,
            cookie: match target {
                crate::xserver::XTarget::Started { cookie } => Some(cookie),
                crate::xserver::XTarget::Running => None,
            },
        });
    }
    let display = set.ok_or_else(|| {
        AppError::invalid(
            "X11 forwarding",
            "no local X server found (DISPLAY is not set); install XQuartz on macOS and log in again",
        )
    })?;
    let (target, screen) = protocol_ssh::parse_display(&display).ok_or_else(|| {
        AppError::invalid("X11 forwarding", format!("cannot use DISPLAY={display}"))
    })?;
    let d = display.clone();
    let cookie = tokio::task::spawn_blocking(move || protocol_ssh::local_cookie(&d))
        .await
        .map_err(|e| AppError::Db(e.to_string()))?;
    Ok(protocol_ssh::X11Forward {
        display: target,
        screen,
        cookie,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use credential_store::{MemorySecretStore, SecretError};

    /// Deleting fails, like in a keychain that is locked meanwhile.
    #[derive(Default)]
    struct NoDelete(MemorySecretStore);

    impl SecretStore for NoDelete {
        fn put(&self, r: &CredentialRef, secret: &[u8]) -> Result<(), SecretError> {
            self.0.put(r, secret)
        }
        fn get(&self, r: &CredentialRef) -> Result<Option<Zeroizing<Vec<u8>>>, SecretError> {
            self.0.get(r)
        }
        fn delete(&self, _: &CredentialRef) -> Result<(), SecretError> {
            Err(SecretError::Unavailable("locked".into()))
        }
    }

    /// A server that accepts passwords is not available to the tests, so
    /// this checks the step after such a login ("Save as this session's
    /// user name") on its own.
    #[tokio::test]
    async fn the_old_users_password_is_not_kept_for_the_new_user() {
        for secrets in [
            Arc::new(MemorySecretStore::default()) as Arc<dyn SecretStore>,
            Arc::new(NoDelete::default()),
        ] {
            let dir = tempfile::tempdir().unwrap();
            let c = Connector {
                sessions: Arc::new(SessionStore::open_in_memory().unwrap()),
                secrets,
                known_hosts: Arc::new(protocol_ssh::FileKnownHosts::new(dir.path().join("k"))),
                broker: Arc::new(PromptBroker::new(|_| {}, Duration::from_secs(1))),
                timeout: Duration::from_secs(1),
                agent: None,
                kbd: None,
            };
            let input: SessionInput = serde_json::from_value(serde_json::json!({
                "name": "sw", "host": "127.0.0.1", "port": 9, "username": "old",
                "auth": { "kind": "password" }, "folder": null,
            }))
            .unwrap();
            let id = c.sessions.create(&input).unwrap().id;
            let typed = Zeroizing::new(format!("p-{}", std::process::id()));
            assert_eq!(c.remember(&id, None, Some(typed), true).await, None);

            c.keep_user(&id, "new", true).await.unwrap();
            let rec = c.sessions.get(&id).unwrap();
            assert_eq!(rec.input.username, "new");
            assert!(rec.credential.is_none(), "the old password is unlinked");
        }
    }
}
