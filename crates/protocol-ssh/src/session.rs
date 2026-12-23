//! Connection, authentication and channels.

use std::fmt;
use std::net::SocketAddr;
use std::path::PathBuf;
use std::pin::pin;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::task::{Context, Poll, Waker};
use std::time::Duration;

use russh::client::{self, Handle, Msg};
use russh::keys::{HashAlg, PrivateKeyWithHashAlg, PublicKeyOrCertificate, load_secret_key};
use russh::{Channel, ChannelMsg, ChannelReadHalf, ChannelWriteHalf, Disconnect};
use russh_sftp::client::SftpSession;
use tokio::io::{AsyncRead, AsyncWrite};
use tokio::net::TcpStream;
use tokio::time::Instant;
use tokio_util::sync::CancellationToken;
use zeroize::Zeroizing;

use crate::host_key::{HostKeyDecider, HostKeyDecision, HostKeyInfo, HostKeyStatus};
use crate::kbd::{KbdInteractive, offers_kbd};
use crate::known_hosts::KnownHostsStore;
use crate::sftp::sftp_config;
use crate::x11::X11Forward;
use crate::{SftpClient, SshError, algorithms};

/// Cap on output collected by [`SshSession::exec`]; longer output is
/// truncated, not buffered.
const MAX_EXEC_OUTPUT: usize = 4 * 1024 * 1024;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Target {
    pub host: String,
    pub port: u16,
    pub user: String,
}

/// Credentials. Secrets are zeroized on drop where this crate owns them;
/// russh copies the password into its own buffers during authentication.
pub enum Auth {
    Password(Zeroizing<String>),
    KeyFile {
        path: PathBuf,
        passphrase: Option<Zeroizing<String>>,
    },
    /// Keys held by an SSH agent; the private keys never enter this
    /// process. `socket` is the agent's Unix socket or, on Windows, its
    /// named pipe (OpenSSH agent: `\\.\pipe\openssh-ssh-agent`).
    Agent {
        socket: PathBuf,
    },
}

impl fmt::Debug for Auth {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Auth::Password(_) => f.write_str("Auth::Password(<redacted>)"),
            Auth::KeyFile { path, passphrase } => f
                .debug_struct("Auth::KeyFile")
                .field("path", path)
                .field("passphrase", &passphrase.as_ref().map(|_| "<redacted>"))
                .finish(),
            Auth::Agent { socket } => f
                .debug_struct("Auth::Agent")
                .field("socket", socket)
                .finish(),
        }
    }
}

#[derive(Clone)]
pub struct ConnectOptions {
    pub known_hosts: Arc<dyn KnownHostsStore>,
    pub decider: Arc<dyn HostKeyDecider>,
    /// Covers TCP connect, key exchange, host-key decision and
    /// authentication.
    pub timeout: Duration,
    /// Covers only reaching the server: address lookup, TCP connect, and
    /// the way there through a proxy or jump host. Nothing here waits for
    /// the user, so it can be much shorter than `timeout`; the system's own
    /// limit is over a minute per address.
    pub connect_timeout: Duration,
    /// Covers the time from there until the server showed its host key. A
    /// server that accepts connections but never says anything ends here.
    pub handshake_timeout: Duration,
    pub keepalive: Option<Duration>,
    /// Answers keyboard-interactive prompts (one-time codes etc.). Without
    /// one, only a plain password prompt can be answered.
    pub kbd: Option<Arc<dyn KbdInteractive>>,
    /// Forward this local agent (socket or pipe) to shells opened on the
    /// connection (`ssh -A`). Off by default: anyone with root on the
    /// server can use the agent's keys while the connection is open.
    pub agent_forward: Option<PathBuf>,
    /// Forward X11 to this local display (`ssh -X`).
    pub x11: Option<X11Forward>,
    /// Reach the server through this proxy (direct connections only; a
    /// jump host's tunnel does not use it).
    pub proxy: Option<crate::Proxy>,
    /// Also offer weak legacy algorithms (SHA-1 key exchange, CBC, HMAC-SHA1,
    /// `ssh-rsa`/`ssh-dss` host keys) and SHA-1 RSA user signatures to
    /// servers that know nothing newer. Only when the user allowed it
    /// (ADR-043).
    pub legacy_algorithms: bool,
}

impl ConnectOptions {
    pub fn new(known_hosts: Arc<dyn KnownHostsStore>, decider: Arc<dyn HostKeyDecider>) -> Self {
        Self {
            known_hosts,
            decider,
            timeout: Duration::from_secs(30),
            connect_timeout: Duration::from_secs(20),
            // Old devices need many seconds for the key exchange.
            handshake_timeout: Duration::from_secs(60),
            keepalive: Some(Duration::from_secs(30)),
            kbd: None,
            agent_forward: None,
            x11: None,
            proxy: None,
            legacy_algorithms: false,
        }
    }
}

/// Connects to `host:port` within `limit`.
async fn connect_tcp(host: &str, port: u16, limit: Duration) -> Result<TcpStream, SshError> {
    let end = Instant::now() + limit;
    let timeout = || SshError::Timeout {
        host: host.to_owned(),
        port,
    };
    let addresses: Vec<_> = tokio::time::timeout_at(end, tokio::net::lookup_host((host, port)))
        .await
        .map_err(|_| timeout())?
        .map_err(|e| SshError::Connect(e.to_string()))?
        .collect();
    let stream = match first_to_answer(&addresses, end, TcpStream::connect).await {
        Ok(stream) => stream,
        Err(None) => return Err(timeout()),
        Err(Some(e)) => return Err(SshError::Connect(e.to_string())),
    };
    // Every key press is a small packet. Without this, Nagle's algorithm
    // holds a key back until the server acknowledged the previous one, and
    // typing on slow devices (switches, delayed ACKs) lags. russh does it
    // only for connections it opens itself.
    let _ = stream.set_nodelay(true);
    Ok(stream)
}

/// Tries `addresses` in order. They share the time until `end`, so one that
/// never answers (often IPv6) leaves some for the next. The error is that of
/// the last address; `None` means it did not answer.
async fn first_to_answer<T, F>(
    addresses: &[SocketAddr],
    end: Instant,
    connect: impl Fn(SocketAddr) -> F,
) -> Result<T, Option<std::io::Error>>
where
    F: Future<Output = std::io::Result<T>>,
{
    let mut last = Some(std::io::Error::other("the name has no address"));
    for (i, address) in addresses.iter().enumerate() {
        let left = end.saturating_duration_since(Instant::now());
        let share = left / (addresses.len() - i) as u32;
        last = match tokio::time::timeout(share, connect(*address)).await {
            Ok(Ok(stream)) => return Ok(stream),
            Ok(Err(e)) => Some(e),
            Err(_) => None,
        };
    }
    Err(last)
}

pub(crate) struct ClientHandler {
    host: String,
    port: u16,
    known_hosts: Arc<dyn KnownHostsStore>,
    decider: Arc<dyn HostKeyDecider>,
    /// Why the host key was refused, so `connect` can return a typed error
    /// instead of russh's generic one.
    refusal: Arc<Mutex<Option<SshError>>>,
    /// Set once the server showed its host key.
    key_shown: CancellationToken,
    remote_forwards: RemoteForwards,
    /// Local agent that server-opened agent channels are bridged to; only
    /// set when the user enabled agent forwarding for this connection.
    agent_forward: Option<PathBuf>,
    /// X11 forwarding target and the fake cookie given to the server.
    x11: Option<Arc<(X11Forward, [u8; 16])>>,
}

/// Refuses a channel the server opened without this client asking for it.
async fn refuse(reply: russh::client::ChannelOpenHandle) {
    reply
        .reject(russh::ChannelOpenFailure::AdministrativelyProhibited)
        .await;
}

/// Server port -> local `host:port` for active remote (`-R`) forwards.
type RemoteForwards = Arc<Mutex<std::collections::HashMap<u32, (String, u16)>>>;

impl ClientHandler {
    fn refuse(&self, e: SshError) -> Result<bool, russh::Error> {
        *self.refusal.lock().unwrap_or_else(|p| p.into_inner()) = Some(e);
        Ok(false)
    }
}

impl client::Handler for ClientHandler {
    type Error = russh::Error;

    /// A connection arrived on a port the server listens on for us. Only
    /// ports we asked for are accepted; the local side connects on a task
    /// so the SSH loop is never blocked.
    async fn server_channel_open_forwarded_tcpip(
        &mut self,
        channel: Channel<Msg>,
        _connected_address: &str,
        connected_port: u32,
        _originator_address: &str,
        _originator_port: u32,
        reply: russh::client::ChannelOpenHandle,
        _session: &mut client::Session,
    ) -> Result<(), Self::Error> {
        let target = self
            .remote_forwards
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .get(&connected_port)
            .cloned();
        let Some((host, port)) = target else {
            reply
                .reject(russh::ChannelOpenFailure::AdministrativelyProhibited)
                .await;
            return Ok(());
        };
        reply.accept().await;
        tokio::spawn(async move {
            let mut remote = channel.into_stream();
            match tokio::net::TcpStream::connect((host.as_str(), port)).await {
                Ok(mut local) => {
                    let _ = local.set_nodelay(true);
                    let _ = tokio::io::copy_bidirectional(&mut local, &mut remote).await;
                }
                Err(_) => {
                    let _ = tokio::io::AsyncWriteExt::shutdown(&mut remote).await;
                }
            }
        });
        Ok(())
    }

    async fn server_channel_open_agent_forward(
        &mut self,
        channel: Channel<Msg>,
        reply: russh::client::ChannelOpenHandle,
        _session: &mut client::Session,
    ) -> Result<(), Self::Error> {
        let Some(socket) = self.agent_forward.clone() else {
            refuse(reply).await;
            return Ok(());
        };
        reply.accept().await;
        tokio::spawn(async move {
            let mut remote = channel.into_stream();
            match agent::connect_raw(&socket).await {
                Ok(mut local) => {
                    let _ = tokio::io::copy_bidirectional(&mut local, &mut remote).await;
                }
                Err(_) => {
                    let _ = tokio::io::AsyncWriteExt::shutdown(&mut remote).await;
                }
            }
        });
        Ok(())
    }

    // Channels Termalith never requests. russh accepts these by default;
    // a client must not.
    async fn server_channel_open_session(
        &mut self,
        _channel: Channel<Msg>,
        reply: russh::client::ChannelOpenHandle,
        _session: &mut client::Session,
    ) -> Result<(), Self::Error> {
        refuse(reply).await;
        Ok(())
    }

    async fn server_channel_open_direct_tcpip(
        &mut self,
        _channel: Channel<Msg>,
        _host_to_connect: &str,
        _port_to_connect: u32,
        _originator_address: &str,
        _originator_port: u32,
        reply: russh::client::ChannelOpenHandle,
        _session: &mut client::Session,
    ) -> Result<(), Self::Error> {
        refuse(reply).await;
        Ok(())
    }

    async fn server_channel_open_direct_streamlocal(
        &mut self,
        _channel: Channel<Msg>,
        _socket_path: &str,
        reply: russh::client::ChannelOpenHandle,
        _session: &mut client::Session,
    ) -> Result<(), Self::Error> {
        refuse(reply).await;
        Ok(())
    }

    async fn server_channel_open_forwarded_streamlocal(
        &mut self,
        _channel: Channel<Msg>,
        _socket_path: &str,
        reply: russh::client::ChannelOpenHandle,
        _session: &mut client::Session,
    ) -> Result<(), Self::Error> {
        refuse(reply).await;
        Ok(())
    }

    async fn server_channel_open_x11(
        &mut self,
        channel: Channel<Msg>,
        _originator_address: &str,
        _originator_port: u32,
        reply: russh::client::ChannelOpenHandle,
        _session: &mut client::Session,
    ) -> Result<(), Self::Error> {
        let Some(x11) = self.x11.clone() else {
            refuse(reply).await;
            return Ok(());
        };
        reply.accept().await;
        tokio::spawn(async move {
            crate::x11::proxy(channel.into_stream(), &x11.0, &x11.1).await;
        });
        Ok(())
    }

    async fn check_server_key(
        &mut self,
        presented: &PublicKeyOrCertificate,
    ) -> Result<bool, Self::Error> {
        self.key_shown.cancel();
        let key = match presented {
            PublicKeyOrCertificate::PublicKey { key, .. } => key,
            PublicKeyOrCertificate::Certificate(_) => {
                return self.refuse(SshError::HostCertificateUnsupported);
            }
        };
        let info = HostKeyInfo::new(&self.host, self.port, key);
        match self.known_hosts.status(&self.host, self.port, key) {
            Err(e) => self.refuse(e),
            Ok(HostKeyStatus::Revoked) => self.refuse(SshError::HostKeyRevoked {
                host: info.host,
                port: info.port,
                fingerprint: info.fingerprint,
            }),
            Ok(HostKeyStatus::Trusted) => Ok(true),
            Ok(HostKeyStatus::Changed { known_fingerprints }) => {
                self.refuse(SshError::HostKeyChanged {
                    host: info.host,
                    port: info.port,
                    presented: info.fingerprint,
                    known: known_fingerprints,
                })
            }
            Ok(HostKeyStatus::Unknown) => match self.decider.decide(&info).await {
                HostKeyDecision::Reject => self.refuse(SshError::HostKeyRejected {
                    host: info.host,
                    port: info.port,
                    fingerprint: info.fingerprint,
                }),
                HostKeyDecision::AcceptOnce => Ok(true),
                HostKeyDecision::AcceptAndSave => {
                    match self.known_hosts.add(&self.host, self.port, key) {
                        Ok(()) => Ok(true),
                        Err(e) => self.refuse(e),
                    }
                }
            },
        }
    }
}

pub struct SshSession {
    handle: Handle<ClientHandler>,
    /// Jump host this connection is tunnelled through, kept alive for as
    /// long as this session exists.
    _via: Option<Arc<SshSession>>,
    remote_forwards: RemoteForwards,
    /// A shell was opened on this connection.
    has_shell: AtomicBool,
    agent_forward: bool,
    /// Fake cookie and screen sent with X11 requests.
    x11: Option<([u8; 16], u32)>,
}

#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct ExecOutput {
    pub stdout: Vec<u8>,
    pub stderr: Vec<u8>,
    pub exit_status: Option<u32>,
    pub truncated: bool,
}

fn client_config(legacy_algorithms: bool, keepalive: Option<Duration>) -> client::Config {
    client::Config {
        preferred: algorithms::preferred(legacy_algorithms),
        keepalive_interval: keepalive,
        ..Default::default()
    }
}

/// What an SSH connection can run over.
trait Stream: AsyncRead + AsyncWrite + Unpin + Send {}
impl<T: AsyncRead + AsyncWrite + Unpin + Send> Stream for T {}

impl SshSession {
    /// Asks this jump host for a tunnel to `host:port`.
    async fn open_tunnel(
        &self,
        host: &str,
        port: u16,
        limit: Duration,
    ) -> Result<russh::Channel<Msg>, SshError> {
        let opening = self
            .handle
            .channel_open_direct_tcpip(host, u32::from(port), "127.0.0.1", 0);
        let why = match tokio::time::timeout(limit, opening).await {
            Ok(Ok(channel)) => return Ok(channel),
            Ok(Err(e)) => e.to_string(),
            Err(_) => "no answer".to_owned(),
        };
        Err(SshError::Connect(format!(
            "the jump host could not open a tunnel to {host}:{port}: {why}"
        )))
    }

    pub async fn connect(
        target: &Target,
        auth: &Auth,
        opts: &ConnectOptions,
    ) -> Result<Self, SshError> {
        Self::connect_with(target, auth, opts, None).await
    }

    /// Connects to `target` through an `direct-tcpip` tunnel on an already
    /// authenticated jump host (OpenSSH `ProxyJump`). The target's host key
    /// and authentication are verified independently of the jump host's.
    pub async fn connect_via(
        jump: Arc<SshSession>,
        target: &Target,
        auth: &Auth,
        opts: &ConnectOptions,
    ) -> Result<Self, SshError> {
        Self::connect_with(target, auth, opts, Some(jump)).await
    }

    async fn connect_with(
        target: &Target,
        auth: &Auth,
        opts: &ConnectOptions,
        via: Option<Arc<SshSession>>,
    ) -> Result<Self, SshError> {
        match tokio::time::timeout(opts.timeout, Self::connect_inner(target, auth, opts, via)).await
        {
            Ok(r) => r,
            Err(_) => Err(SshError::Timeout {
                host: target.host.clone(),
                port: target.port,
            }),
        }
    }

    async fn connect_inner(
        target: &Target,
        auth: &Auth,
        opts: &ConnectOptions,
        via: Option<Arc<SshSession>>,
    ) -> Result<Self, SshError> {
        let config = Arc::new(client_config(opts.legacy_algorithms, opts.keepalive));
        let refusal = Arc::new(Mutex::new(None));
        let key_shown = CancellationToken::new();
        let remote_forwards: RemoteForwards = Arc::default();
        let x11_state = opts
            .x11
            .clone()
            .map(|f| Arc::new((f, crate::x11::fake_cookie())));
        let handler = ClientHandler {
            host: target.host.clone(),
            port: target.port,
            known_hosts: Arc::clone(&opts.known_hosts),
            decider: Arc::clone(&opts.decider),
            refusal: Arc::clone(&refusal),
            key_shown: key_shown.clone(),
            remote_forwards: Arc::clone(&remote_forwards),
            agent_forward: opts.agent_forward.clone(),
            x11: x11_state.clone(),
        };
        let limit = opts.connect_timeout;
        let stream: Box<dyn Stream> = match (&via, &opts.proxy) {
            (None, None) => Box::new(connect_tcp(&target.host, target.port, limit).await?),
            (None, Some(p)) => {
                let connecting = crate::proxy::connect(p, &target.host, target.port);
                let stream = tokio::time::timeout(limit, connecting)
                    .await
                    .map_err(|_| {
                        SshError::Connect(format!(
                            "no answer from {}:{} through the proxy {}:{}",
                            target.host, target.port, p.host, p.port
                        ))
                    })??;
                Box::new(stream)
            }
            (Some(jump), _) => Box::new(
                jump.open_tunnel(&target.host, target.port, limit)
                    .await?
                    .into_stream(),
            ),
        };
        let handshake = client::connect_stream(config, stream, handler);
        tokio::pin!(handshake);
        let connected = tokio::select! {
            r = &mut handshake => r,
            // From here on the user may be reading the host-key question.
            () = key_shown.cancelled() => handshake.await,
            () = tokio::time::sleep(opts.handshake_timeout) => {
                return Err(SshError::Connect(format!(
                    "{}:{} accepted the connection but does not answer like an SSH server",
                    target.host, target.port
                )));
            }
        };
        let mut handle = match connected {
            Ok(h) => h,
            Err(e) => {
                let typed = refusal.lock().unwrap_or_else(|p| p.into_inner()).take();
                return Err(typed.unwrap_or_else(|| match e {
                    russh::Error::NoCommonAlgo { kind, theirs, .. } => {
                        SshError::NoCommonAlgorithm {
                            kind: format!("{kind:?}").to_lowercase(),
                            legacy_would_help: !opts.legacy_algorithms
                                && theirs.iter().any(|t| algorithms::is_legacy(t)),
                            theirs,
                        }
                    }
                    other => SshError::Connect(other.to_string()),
                }));
            }
        };

        let mut result = match auth {
            Auth::Password(pw) => {
                handle
                    .authenticate_password(target.user.as_str(), pw.as_str())
                    .await?
            }
            Auth::KeyFile { path, passphrase } => {
                let key = load_secret_key(path, passphrase.as_ref().map(|p| p.as_str()))
                    .map_err(|e| SshError::Key(e.to_string()))?;
                let hash = if key.algorithm().is_rsa() {
                    rsa_hash(&mut handle, opts.legacy_algorithms).await?
                } else {
                    None
                };
                handle
                    .authenticate_publickey(
                        target.user.as_str(),
                        PrivateKeyWithHashAlg::new(Arc::new(key), hash),
                    )
                    .await?
            }
            Auth::Agent { socket } => {
                agent::authenticate(&mut handle, &target.user, socket, opts.legacy_algorithms)
                    .await?
            }
        };
        if kbd_follows(auth, &result) {
            let password = match auth {
                Auth::Password(pw) => Some(pw),
                _ => None,
            };
            let ok = crate::kbd::authenticate(
                &mut handle,
                &target.host,
                target.port,
                &target.user,
                password,
                opts.kbd.as_deref(),
            )
            .await?;
            if ok {
                result = client::AuthResult::Success;
            }
        }
        if !result.success() {
            return Err(SshError::AuthFailed);
        }
        Ok(Self {
            handle,
            _via: via,
            remote_forwards,
            has_shell: AtomicBool::new(false),
            agent_forward: opts.agent_forward.is_some(),
            x11: x11_state.map(|s| (s.1, s.0.screen)),
        })
    }

    /// Asks the server to listen on `bind_address:port` (0 = any free port)
    /// and forward connections to `local_host:local_port` on this machine
    /// (`ssh -R`). Returns the port the server listens on.
    pub async fn forward_remote(
        &self,
        bind_address: &str,
        port: u16,
        local_host: &str,
        local_port: u16,
    ) -> Result<u16, SshError> {
        let assigned = self
            .handle
            .tcpip_forward(bind_address, u32::from(port))
            .await
            .map_err(|e| {
                SshError::Connect(format!(
                    "the server refused to listen on {bind_address}:{port}: {e}"
                ))
            })?;
        let server_port = if port == 0 { assigned } else { u32::from(port) };
        self.remote_forwards
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .insert(server_port, (local_host.to_owned(), local_port));
        u16::try_from(server_port)
            .map_err(|_| SshError::Protocol("server returned an invalid port".into()))
    }

    /// Stops a remote forward started with [`forward_remote`](Self::forward_remote).
    pub async fn cancel_remote_forward(
        &self,
        bind_address: &str,
        port: u16,
    ) -> Result<(), SshError> {
        self.remote_forwards
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .remove(&u32::from(port));
        self.handle
            .cancel_tcpip_forward(bind_address, u32::from(port))
            .await?;
        Ok(())
    }

    /// Runs a command and collects its output (bounded).
    pub async fn exec(&self, command: &str) -> Result<ExecOutput, SshError> {
        let mut ch = self.handle.channel_open_session().await?;
        if self.agent_forward {
            let _ = ch.agent_forward(false).await;
        }
        ch.exec(true, command).await?;
        let mut out = ExecOutput::default();
        while let Some(msg) = ch.wait().await {
            match msg {
                ChannelMsg::Data { data } => append(&mut out.stdout, &data, &mut out.truncated),
                ChannelMsg::ExtendedData { data, ext: 1 } => {
                    append(&mut out.stderr, &data, &mut out.truncated)
                }
                ChannelMsg::ExitStatus { exit_status } => out.exit_status = Some(exit_status),
                _ => {}
            }
        }
        Ok(out)
    }

    /// Opens an interactive shell on a remote PTY.
    pub async fn open_shell(&self, cols: u32, rows: u32) -> Result<ShellChannel, SshError> {
        self.has_shell.store(true, Ordering::Relaxed);
        let ch = self.handle.channel_open_session().await?;
        ch.request_pty(true, "xterm-256color", cols, rows, 0, 0, &[])
            .await?;
        if self.agent_forward {
            // Best effort: a server that disallows forwarding still gets a shell.
            let _ = ch.agent_forward(false).await;
        }
        if let Some((fake, screen)) = &self.x11 {
            let _ = ch
                .request_x11(
                    false,
                    false,
                    "MIT-MAGIC-COOKIE-1",
                    crate::x11::to_hex(fake),
                    *screen,
                )
                .await;
        }
        ch.request_shell(true).await?;
        let (reader, writer) = ch.split();
        Ok(ShellChannel {
            reader: ShellReader {
                inner: reader,
                waiting: None,
            },
            writer: ShellWriter { inner: writer },
        })
    }

    /// Opens a `direct-tcpip` channel from the server to `host:port` and
    /// returns it as a byte stream (used for port forwarding).
    pub async fn open_direct_tcpip(
        &self,
        host: &str,
        port: u16,
        originator: std::net::SocketAddr,
    ) -> Result<russh::ChannelStream<Msg>, SshError> {
        let ch = self
            .handle
            .channel_open_direct_tcpip(
                host,
                u32::from(port),
                originator.ip().to_string(),
                u32::from(originator.port()),
            )
            .await
            .map_err(|e| {
                SshError::Connect(format!("server refused a connection to {host}:{port}: {e}"))
            })?;
        Ok(ch.into_stream())
    }

    /// Starts the SFTP subsystem on a new channel of this connection. If a
    /// shell was opened before, uploads leave room for typing.
    pub async fn sftp(&self) -> Result<SftpClient, SshError> {
        let ch = self.handle.channel_open_session().await?;
        ch.request_subsystem(true, "sftp").await?;
        let config = sftp_config(!self.has_shell.load(Ordering::Relaxed));
        let session = SftpSession::new_with_config(ch.into_stream(), config).await?;
        Ok(SftpClient::new(session))
    }

    /// Starts SFTP as root through `sudo` on a new channel, for files the
    /// login user may not read or change. Without a password this works
    /// only with passwordless sudo ([`SshError::SudoPasswordRequired`]
    /// otherwise). The password is written once to sudo's standard input
    /// and never kept; `-k` makes sudo always read it, so it can never
    /// reach the SFTP server instead.
    pub async fn sftp_sudo(&self, password: Option<&str>) -> Result<SftpClient, SshError> {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};

        // Passwordless sudo (NOPASSWD), ignoring any cached credentials.
        let passwordless = self
            .exec("sudo -n -k true")
            .await
            .is_ok_and(|o| o.exit_status == Some(0));
        let command = match (passwordless, password) {
            (true, _) => format!("sudo -n -- sh -c {}", shell_quote(SUDO_SFTP_SCRIPT)),
            (false, Some(_)) => format!(
                "sudo -k -S -p '' -- sh -c {}",
                shell_quote(SUDO_SFTP_SCRIPT)
            ),
            (false, None) => return Err(SshError::SudoPasswordRequired),
        };
        let ch = self.handle.channel_open_session().await?;
        ch.exec(true, command).await?;
        let mut stream = ch.into_stream();
        if !passwordless && let Some(pw) = password {
            let mut line = Zeroizing::new(Vec::with_capacity(pw.len() + 1));
            line.extend_from_slice(pw.as_bytes());
            line.push(b'\n');
            stream
                .write_all(&line)
                .await
                .map_err(|e| SshError::SudoRefused(e.to_string()))?;
            stream
                .flush()
                .await
                .map_err(|e| SshError::SudoRefused(e.to_string()))?;
        }
        // The script prints a marker right before it starts the SFTP server;
        // until then nothing else is read, so the SFTP stream starts clean.
        let marker = SUDO_SFTP_MARKER.as_bytes();
        let mut seen = Vec::with_capacity(marker.len());
        let waited = tokio::time::timeout(SUDO_TIMEOUT, async {
            let mut byte = [0u8; 1];
            while !seen.ends_with(marker) {
                match stream.read(&mut byte).await {
                    Ok(0) | Err(_) => return false,
                    Ok(_) => {
                        seen.push(byte[0]);
                        if seen.len() > 4096 {
                            return false;
                        }
                    }
                }
            }
            true
        })
        .await;
        match waited {
            Ok(true) => {}
            Ok(false) => {
                return Err(SshError::SudoRefused(
                    "wrong password, no sudo rights, or no SFTP server on the host".into(),
                ));
            }
            Err(_) => {
                return Err(SshError::SudoRefused(
                    "no answer from sudo (wrong password?)".into(),
                ));
            }
        }
        let session = SftpSession::new_with_config(stream, sftp_config(false)).await?;
        Ok(SftpClient::new(session))
    }

    pub async fn disconnect(&self) -> Result<(), SshError> {
        self.handle
            .disconnect(Disconnect::ByApplication, "", "en")
            .await?;
        Ok(())
    }
}

/// Printed by [`SUDO_SFTP_SCRIPT`] right before the SFTP server starts.
const SUDO_SFTP_MARKER: &str = "\u{1}TERMALITH-SUDO-SFTP\u{1}";
/// How long sudo may take to accept the password and start the server.
const SUDO_TIMEOUT: Duration = Duration::from_secs(15);
/// Finds the SFTP server in the usual places (Debian, RHEL, Arch, BSD,
/// macOS) and starts it after printing the marker.
const SUDO_SFTP_SCRIPT: &str = "for p in /usr/lib/openssh/sftp-server /usr/libexec/openssh/sftp-server \
/usr/lib/ssh/sftp-server /usr/libexec/sftp-server /usr/lib/sftp-server /usr/local/libexec/sftp-server; \
do if [ -x \"$p\" ]; then printf '\\001TERMALITH-SUDO-SFTP\\001'; exec \"$p\"; fi; done; \
echo 'sftp-server not found' >&2; exit 127";

/// Single-quotes a string for a POSIX shell.
fn shell_quote(s: &str) -> String {
    format!("'{}'", s.replace('\'', "'\\''"))
}

/// The hash for an RSA user key signature. SHA-2 unless legacy algorithms
/// are allowed and the server does not say it supports SHA-2 (old servers
/// send no `server-sig-algs`, or list only `ssh-rsa`); then SHA-1.
async fn rsa_hash(
    handle: &mut Handle<ClientHandler>,
    legacy: bool,
) -> Result<Option<HashAlg>, SshError> {
    let supported = handle.best_supported_rsa_hash().await?;
    Ok(match supported {
        Some(Some(hash)) => Some(hash),
        _ if legacy => None,
        _ => Some(HashAlg::Sha256),
    })
}

mod agent {
    use std::path::Path;

    use russh::client::{AuthResult, Handle};
    use russh::keys::agent::AgentIdentity;
    use russh::keys::agent::client::AgentClient;
    use tokio::io::{AsyncRead, AsyncWrite};

    use super::ClientHandler;
    use crate::SshError;

    /// A raw byte stream to the local agent, for forwarding.
    #[cfg(unix)]
    pub(super) async fn connect_raw(socket: &Path) -> std::io::Result<tokio::net::UnixStream> {
        tokio::net::UnixStream::connect(socket).await
    }

    #[cfg(windows)]
    pub(super) async fn connect_raw(
        socket: &Path,
    ) -> std::io::Result<tokio::net::windows::named_pipe::NamedPipeClient> {
        tokio::net::windows::named_pipe::ClientOptions::new().open(socket)
    }

    /// Tries each identity the agent offers until one is accepted.
    pub(super) async fn authenticate(
        handle: &mut Handle<ClientHandler>,
        user: &str,
        socket: &Path,
        legacy: bool,
    ) -> Result<AuthResult, SshError> {
        #[cfg(unix)]
        let agent = AgentClient::connect_uds(socket).await;
        #[cfg(windows)]
        let agent = AgentClient::connect_named_pipe(socket).await;
        let agent = agent.map_err(|e| SshError::Agent(format!("cannot connect: {e}")))?;
        with_agent(handle, user, agent, legacy).await
    }

    async fn with_agent<R>(
        handle: &mut Handle<ClientHandler>,
        user: &str,
        mut agent: AgentClient<R>,
        legacy: bool,
    ) -> Result<AuthResult, SshError>
    where
        R: AsyncRead + AsyncWrite + Unpin + Send + 'static,
    {
        let identities = agent
            .request_identities()
            .await
            .map_err(|e| SshError::Agent(e.to_string()))?;
        let keys: Vec<_> = identities
            .iter()
            .filter_map(|i| match i {
                AgentIdentity::PublicKey { key, .. } => Some(key.clone()),
                _ => None,
            })
            .collect();
        if keys.is_empty() {
            return Err(SshError::Agent("the agent holds no keys".into()));
        }
        let mut last = None;
        for key in keys {
            let hash = if key.algorithm().is_rsa() {
                super::rsa_hash(handle, legacy).await?
            } else {
                None
            };
            let r = handle
                .authenticate_publickey_with(user, key, hash, &mut agent)
                .await
                .map_err(|e| SshError::Agent(e.to_string()))?;
            if r.success() {
                return Ok(r);
            }
            last = Some(r);
        }
        Ok(last.expect("at least one key was tried"))
    }
}

fn append(buf: &mut Vec<u8>, data: &[u8], truncated: &mut bool) {
    let room = MAX_EXEC_OUTPUT.saturating_sub(buf.len());
    if data.len() > room {
        *truncated = true;
    }
    buf.extend_from_slice(&data[..data.len().min(room)]);
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ShellEvent {
    Output(Vec<u8>),
    Exited(u32),
    Closed,
}

/// An interactive remote shell with a PTY. Use [`split`](Self::split) to
/// read and write from different tasks.
pub struct ShellChannel {
    reader: ShellReader,
    writer: ShellWriter,
}

impl ShellChannel {
    pub async fn write(&self, data: &[u8]) -> Result<(), SshError> {
        self.writer.write(data).await
    }

    pub async fn resize(&self, cols: u32, rows: u32) -> Result<(), SshError> {
        self.writer.resize(cols, rows).await
    }

    /// Next event; `Closed` once the channel is gone.
    pub async fn next_event(&mut self) -> ShellEvent {
        self.reader.next_event().await
    }

    pub async fn close(&self) -> Result<(), SshError> {
        self.writer.close().await
    }

    pub fn split(self) -> (ShellReader, ShellWriter) {
        (self.reader, self.writer)
    }
}

/// Output is handed on in pieces of about this size at most.
const MAX_OUTPUT: usize = 64 * 1024;

pub struct ShellReader {
    inner: ChannelReadHalf,
    /// Taken from the channel while collecting output, but not output.
    waiting: Option<Option<ChannelMsg>>,
}

impl ShellReader {
    /// `output` and what already arrived after it. Servers send a packet per
    /// line or less, and each event costs a trip to the window. Never waits:
    /// a single key's echo is passed on at once.
    fn with_queued(&mut self, mut output: Vec<u8>) -> Vec<u8> {
        let mut cx = Context::from_waker(Waker::noop());
        while output.len() < MAX_OUTPUT {
            // Dropping `wait()` loses nothing: it only receives.
            match pin!(self.inner.wait()).poll(&mut cx) {
                Poll::Ready(Some(
                    ChannelMsg::Data { data } | ChannelMsg::ExtendedData { data, .. },
                )) => output.extend_from_slice(&data),
                Poll::Ready(other) => {
                    self.waiting = Some(other);
                    break;
                }
                Poll::Pending => break,
            }
        }
        output
    }

    /// Next event; `Closed` once the channel is gone.
    pub async fn next_event(&mut self) -> ShellEvent {
        loop {
            let msg = match self.waiting.take() {
                Some(msg) => msg,
                None => self.inner.wait().await,
            };
            match msg {
                None | Some(ChannelMsg::Close) => return ShellEvent::Closed,
                Some(ChannelMsg::Data { data } | ChannelMsg::ExtendedData { data, .. }) => {
                    return ShellEvent::Output(self.with_queued(data.to_vec()));
                }
                Some(ChannelMsg::ExitStatus { exit_status }) => {
                    return ShellEvent::Exited(exit_status);
                }
                Some(_) => {}
            }
        }
    }
}

pub struct ShellWriter {
    inner: ChannelWriteHalf<Msg>,
}

impl ShellWriter {
    pub async fn write(&self, data: &[u8]) -> Result<(), SshError> {
        self.inner.data(data).await?;
        Ok(())
    }

    pub async fn resize(&self, cols: u32, rows: u32) -> Result<(), SshError> {
        self.inner.window_change(cols, rows, 0, 0).await?;
        Ok(())
    }

    pub async fn close(&self) -> Result<(), SshError> {
        self.inner.close().await?;
        Ok(())
    }
}

/// Whether to continue with keyboard-interactive after the first method:
/// a second factor was requested (partial success), or the server takes
/// passwords only through keyboard-interactive. A password the server
/// rejected outright is not retried this way.
fn kbd_follows(auth: &Auth, result: &client::AuthResult) -> bool {
    let client::AuthResult::Failure {
        remaining_methods,
        partial_success,
    } = result
    else {
        return false;
    };
    offers_kbd(result)
        && (*partial_success
            || (matches!(auth, Auth::Password(_))
                && !remaining_methods.contains(&russh::MethodKind::Password)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn key_presses_are_sent_at_once() {
        let server = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = server.local_addr().unwrap().port();
        let stream = connect_tcp("127.0.0.1", port, Duration::from_secs(20))
            .await
            .unwrap();
        assert!(
            stream.nodelay().unwrap(),
            "Nagle's algorithm makes typing lag"
        );
        let config = client_config(false, Some(Duration::from_secs(30)));
        assert_eq!(config.keepalive_interval, Some(Duration::from_secs(30)));
    }

    #[tokio::test(start_paused = true)]
    async fn an_address_that_never_answers_leaves_time_for_the_next() {
        let dead: SocketAddr = "[2001:db8::1]:22".parse().unwrap();
        let good: SocketAddr = "192.0.2.1:22".parse().unwrap();
        let connect = async |to: SocketAddr| {
            if to == dead {
                std::future::pending::<()>().await;
            }
            tokio::time::sleep(Duration::from_secs(3)).await;
            Ok(to)
        };
        let start = Instant::now();
        let limit = Duration::from_secs(20);
        let r = first_to_answer(&[dead, good], start + limit, connect).await;
        assert_eq!(r.unwrap(), good);
        assert_eq!(start.elapsed().as_secs(), 13);

        let start = Instant::now();
        let r = first_to_answer(&[dead, dead], start + limit, connect).await;
        assert!(matches!(r, Err(None)), "a timeout: {r:?}");
        assert_eq!(start.elapsed().as_secs(), 20);
    }
}
