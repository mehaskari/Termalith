//! Integration tests against a real OpenSSH server (see `common`).

use test_sshd as common;

use std::future::Future;
use std::path::Path;
use std::pin::Pin;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, Instant};

use common::{SshdConfig, TestSshd};

fn target(s: &TestSshd) -> Target {
    Target {
        host: "127.0.0.1".into(),
        port: s.port,
        user: s.user.clone(),
    }
}

fn host_key(s: &TestSshd) -> russh::keys::PublicKey {
    russh::keys::PublicKey::from_openssh(s.host_pub.trim()).expect("host key")
}
use protocol_ssh::{
    Auth, CancellationToken, ConnectOptions, FileKnownHosts, HostKeyDecider, HostKeyDecision,
    HostKeyInfo, KnownHostsStore, RejectUnknown, ShellEvent, SshError, SshSession, Target,
    TransferOptions,
};
use sha2::{Digest, Sha256};
use zeroize::Zeroizing;

/// Decider that returns a fixed answer and counts how often it was asked.
struct Fixed {
    answer: HostKeyDecision,
    calls: AtomicUsize,
    last_fingerprint: std::sync::Mutex<Option<String>>,
}

impl Fixed {
    fn new(answer: HostKeyDecision) -> Arc<Self> {
        Arc::new(Self {
            answer,
            calls: AtomicUsize::new(0),
            last_fingerprint: Default::default(),
        })
    }
    fn calls(&self) -> usize {
        self.calls.load(Ordering::SeqCst)
    }
}

impl HostKeyDecider for Fixed {
    fn decide<'a>(
        &'a self,
        info: &'a HostKeyInfo,
    ) -> Pin<Box<dyn Future<Output = HostKeyDecision> + Send + 'a>> {
        self.calls.fetch_add(1, Ordering::SeqCst);
        *self.last_fingerprint.lock().unwrap() = Some(info.fingerprint.clone());
        Box::pin(async move { self.answer })
    }
}

fn key_auth(s: &TestSshd) -> Auth {
    Auth::KeyFile {
        path: s.user_key.clone(),
        passphrase: None,
    }
}

fn known_hosts(s: &TestSshd) -> Arc<FileKnownHosts> {
    Arc::new(FileKnownHosts::new(s.path("client_known_hosts")))
}

fn opts(kh: Arc<dyn KnownHostsStore>, decider: Arc<dyn HostKeyDecider>) -> ConnectOptions {
    let mut o = ConnectOptions::new(kh, decider);
    o.timeout = Duration::from_secs(20);
    o
}

fn fp(key: &russh::keys::PublicKey) -> String {
    key.fingerprint(russh::keys::HashAlg::Sha256).to_string()
}

/// Connects trusting the server's real host key (pre-recorded).
async fn connect_trusted(s: &TestSshd) -> SshSession {
    let kh = known_hosts(s);
    kh.add("127.0.0.1", s.port, &host_key(s)).unwrap();
    SshSession::connect(&target(s), &key_auth(s), &opts(kh, Arc::new(RejectUnknown)))
        .await
        .unwrap_or_else(|e| panic!("connect failed: {e}\nsshd log:\n{}", s.log()))
}

macro_rules! sshd_or_skip {
    ($cfg:expr) => {
        match common::start($cfg) {
            Some(s) => s,
            None => return,
        }
    };
}

// ---------------------------------------------------------------- host keys

#[tokio::test(flavor = "multi_thread")]
async fn unknown_host_key_is_rejected_by_default() {
    let s = sshd_or_skip!(SshdConfig::default());
    let kh = known_hosts(&s);
    let err = SshSession::connect(
        &target(&s),
        &key_auth(&s),
        &opts(kh.clone(), Arc::new(RejectUnknown)),
    )
    .await
    .err()
    .expect("must not connect");
    match err {
        SshError::HostKeyRejected { fingerprint, .. } => assert_eq!(fingerprint, fp(&host_key(&s))),
        other => panic!("expected HostKeyRejected, got {other:?}"),
    }
    assert!(!kh.path().exists(), "nothing may be recorded on rejection");
}

#[tokio::test(flavor = "multi_thread")]
async fn accept_and_save_persists_and_is_trusted_next_time() {
    let s = sshd_or_skip!(SshdConfig::default());
    let kh = known_hosts(&s);
    let decider = Fixed::new(HostKeyDecision::AcceptAndSave);
    let sess = SshSession::connect(
        &target(&s),
        &key_auth(&s),
        &opts(kh.clone(), decider.clone()),
    )
    .await
    .expect("connect");
    assert_eq!(decider.calls(), 1);
    assert_eq!(
        decider.last_fingerprint.lock().unwrap().as_deref(),
        Some(fp(&host_key(&s)).as_str()),
        "user must be shown the server's real fingerprint"
    );
    sess.disconnect().await.unwrap();

    // Second connection: trusted from the file, decider not consulted.
    let strict = Fixed::new(HostKeyDecision::Reject);
    let sess = SshSession::connect(&target(&s), &key_auth(&s), &opts(kh, strict.clone()))
        .await
        .expect("trusted reconnect");
    assert_eq!(strict.calls(), 0);
    sess.disconnect().await.unwrap();
}

#[tokio::test(flavor = "multi_thread")]
async fn accept_once_does_not_persist() {
    let s = sshd_or_skip!(SshdConfig::default());
    let kh = known_hosts(&s);
    let sess = SshSession::connect(
        &target(&s),
        &key_auth(&s),
        &opts(kh.clone(), Fixed::new(HostKeyDecision::AcceptOnce)),
    )
    .await
    .expect("connect");
    sess.disconnect().await.unwrap();
    assert!(!kh.path().exists());
    let again = SshSession::connect(
        &target(&s),
        &key_auth(&s),
        &opts(kh, Arc::new(RejectUnknown)),
    )
    .await;
    assert!(matches!(again, Err(SshError::HostKeyRejected { .. })));
}

#[tokio::test(flavor = "multi_thread")]
async fn changed_host_key_is_refused_without_asking() {
    let s = sshd_or_skip!(SshdConfig::default());
    let kh = known_hosts(&s);
    let impostor =
        russh::keys::PrivateKey::random(&mut rand::rng(), russh::keys::Algorithm::Ed25519)
            .unwrap()
            .public_key()
            .clone();
    kh.add("127.0.0.1", s.port, &impostor).unwrap();
    let decider = Fixed::new(HostKeyDecision::AcceptAndSave);
    let err = SshSession::connect(
        &target(&s),
        &key_auth(&s),
        &opts(kh.clone(), decider.clone()),
    )
    .await
    .err()
    .expect("must not connect");
    match err {
        SshError::HostKeyChanged {
            presented, known, ..
        } => {
            assert_eq!(presented, fp(&host_key(&s)));
            assert_eq!(known, vec![fp(&impostor)]);
        }
        other => panic!("expected HostKeyChanged, got {other:?}"),
    }
    assert_eq!(
        decider.calls(),
        0,
        "a changed key must never reach the accept prompt"
    );
    assert_eq!(kh.keys_for("127.0.0.1", s.port).unwrap(), vec![impostor]);
}

/// A store that trusts the server's key, next to a user file that revokes it
/// for `hosts`.
fn revoking(s: &TestSshd, name: &str, hosts: &str) -> Arc<FileKnownHosts> {
    let user_file = s.path(&format!("{name}_user"));
    std::fs::write(&user_file, format!("@revoked {hosts} {}", s.host_pub)).unwrap();
    let kh = FileKnownHosts::new(s.path(name)).with_read_only(user_file);
    for host in ["127.0.0.1", "localhost"] {
        kh.add(host, s.port, &host_key(s)).unwrap();
    }
    Arc::new(kh)
}

#[tokio::test(flavor = "multi_thread")]
async fn a_revoked_host_key_is_refused_without_asking() {
    let s = sshd_or_skip!(SshdConfig::default());
    let hosts = format!("[127.0.0.1]:{}", s.port);
    let decider = Fixed::new(HostKeyDecision::AcceptAndSave);
    let kh = revoking(&s, "revoked", &hosts);
    let r = SshSession::connect(&target(&s), &key_auth(&s), &opts(kh, decider.clone())).await;
    match r.err().expect("must not connect") {
        SshError::HostKeyRevoked { fingerprint, .. } => assert_eq!(fingerprint, fp(&host_key(&s))),
        other => panic!("expected HostKeyRevoked, got {other:?}"),
    }
    assert_eq!(decider.calls(), 0);
}

/// Behind a jump host the target's key is checked the same way.
#[tokio::test(flavor = "multi_thread")]
async fn a_revoked_host_key_behind_a_jump_host_is_refused() {
    let s = sshd_or_skip!(SshdConfig::default());
    // The jump host is the one called "localhost": sshd on Windows may try
    // ::1 for it, where the test server does not listen, and hang up.
    let kh = revoking(&s, "revoked", &format!("[127.0.0.1]:{}", s.port));
    let decider = Fixed::new(HostKeyDecision::AcceptAndSave);
    let o = opts(kh, decider.clone());
    let named = Target {
        host: "localhost".into(),
        ..target(&s)
    };
    let jump = SshSession::connect(&named, &key_auth(&s), &o)
        .await
        .expect("the jump host's name is not revoked");
    let r = SshSession::connect_via(Arc::new(jump), &target(&s), &key_auth(&s), &o).await;
    assert!(
        matches!(r, Err(SshError::HostKeyRevoked { .. })),
        "got {:?}",
        r.err()
    );
    assert_eq!(decider.calls(), 0);
}

#[tokio::test(flavor = "multi_thread")]
async fn changed_host_key_of_other_algorithm_is_also_refused() {
    let s = sshd_or_skip!(SshdConfig::default()); // ed25519 host key
    let kh = known_hosts(&s);
    let ecdsa = russh::keys::PrivateKey::random(
        &mut rand::rng(),
        russh::keys::Algorithm::Ecdsa {
            curve: russh::keys::EcdsaCurve::NistP256,
        },
    )
    .unwrap()
    .public_key()
    .clone();
    kh.add("127.0.0.1", s.port, &ecdsa).unwrap();
    let decider = Fixed::new(HostKeyDecision::AcceptAndSave);
    let r = SshSession::connect(&target(&s), &key_auth(&s), &opts(kh, decider.clone())).await;
    assert!(
        matches!(r, Err(SshError::HostKeyChanged { .. })),
        "got {:?}",
        r.err()
    );
    assert_eq!(decider.calls(), 0);
}

#[tokio::test(flavor = "multi_thread")]
async fn rsa_host_key_negotiates_sha2() {
    let s = sshd_or_skip!(SshdConfig {
        host_key_type: Some("rsa"),
        extra: vec!["HostKeyAlgorithms rsa-sha2-512,rsa-sha2-256".into()],
    });
    let sess = connect_trusted(&s).await;
    sess.disconnect().await.unwrap();
}

#[tokio::test(flavor = "multi_thread")]
async fn sha1_rsa_host_key_needs_legacy_algorithms() {
    let s = sshd_or_skip!(SshdConfig {
        host_key_type: Some("rsa"),
        extra: vec!["HostKeyAlgorithms ssh-rsa".into()],
    });
    let kh = known_hosts(&s);
    kh.add("127.0.0.1", s.port, &host_key(&s)).unwrap();
    let r = SshSession::connect(
        &target(&s),
        &key_auth(&s),
        &opts(kh, Arc::new(RejectUnknown)),
    )
    .await;
    // Must fail in algorithm negotiation, not later (host-key trust or
    // auth), with the typed error the UI turns into a question (ADR-043).
    match r {
        Err(SshError::NoCommonAlgorithm {
            kind,
            theirs,
            legacy_would_help,
        }) => {
            assert_eq!(kind, "key");
            assert!(theirs.iter().any(|t| t == "ssh-rsa"), "{theirs:?}");
            assert!(legacy_would_help);
        }
        Err(other) => panic!("expected a negotiation failure, got {other:?}"),
        Ok(_) => panic!("client must not negotiate ssh-rsa (SHA-1) host keys"),
    }
    assert!(
        !s.log().contains("Accepted publickey"),
        "authentication must not have been reached"
    );

    // Allowed by the user: the same real OpenSSH server is reached, the
    // recorded host key is still checked.
    let mut legacy = opts(known_hosts(&s), Arc::new(RejectUnknown));
    legacy
        .known_hosts
        .add("127.0.0.1", s.port, &host_key(&s))
        .unwrap();
    legacy.legacy_algorithms = true;
    let sess = SshSession::connect(&target(&s), &key_auth(&s), &legacy)
        .await
        .expect("connects with legacy algorithms");
    sess.disconnect().await.unwrap();
}

// ---------------------------------------------------------------- auth

#[tokio::test(flavor = "multi_thread")]
async fn unauthorized_key_fails_authentication() {
    let s = sshd_or_skip!(SshdConfig::default());
    let other = s.path("other_key");
    common::keygen(&other, "ed25519", "").unwrap();
    let kh = known_hosts(&s);
    kh.add("127.0.0.1", s.port, &host_key(&s)).unwrap();
    let r = SshSession::connect(
        &target(&s),
        &Auth::KeyFile {
            path: other,
            passphrase: None,
        },
        &opts(kh, Arc::new(RejectUnknown)),
    )
    .await;
    assert!(matches!(r, Err(SshError::AuthFailed)), "got {:?}", r.err());
}

#[tokio::test(flavor = "multi_thread")]
async fn passphrase_protected_key() {
    let s = sshd_or_skip!(SshdConfig::default());
    let key = s.path("enc_key");
    common::keygen(&key, "ed25519", "correct horse").unwrap();
    s.authorize(&s.path("enc_key.pub"));
    let kh = known_hosts(&s);
    kh.add("127.0.0.1", s.port, &host_key(&s)).unwrap();
    let o = opts(kh, Arc::new(RejectUnknown));

    let wrong = Auth::KeyFile {
        path: key.clone(),
        passphrase: Some(Zeroizing::new("wrong".into())),
    };
    assert!(matches!(
        SshSession::connect(&target(&s), &wrong, &o).await,
        Err(SshError::Key(_))
    ));

    let right = Auth::KeyFile {
        path: key,
        passphrase: Some(Zeroizing::new("correct horse".into())),
    };
    SshSession::connect(&target(&s), &right, &o)
        .await
        .expect("connect with passphrase")
        .disconnect()
        .await
        .unwrap();
}

#[tokio::test(flavor = "multi_thread")]
async fn rsa_user_key_signs_with_sha2() {
    // Server refuses SHA-1 RSA signatures, so success proves rsa-sha2-*.
    let s = sshd_or_skip!(SshdConfig {
        host_key_type: None,
        extra: vec!["PubkeyAcceptedAlgorithms rsa-sha2-512,rsa-sha2-256,ssh-ed25519".into()],
    });
    let key = s.path("rsa_user");
    common::keygen(&key, "rsa", "").unwrap();
    s.authorize(&s.path("rsa_user.pub"));
    let kh = known_hosts(&s);
    kh.add("127.0.0.1", s.port, &host_key(&s)).unwrap();
    SshSession::connect(
        &target(&s),
        &Auth::KeyFile {
            path: key,
            passphrase: None,
        },
        &opts(kh, Arc::new(RejectUnknown)),
    )
    .await
    .unwrap_or_else(|e| panic!("{e}\n{}", s.log()))
    .disconnect()
    .await
    .unwrap();
}

#[test]
fn auth_debug_never_prints_secrets() {
    let a = Auth::Password(Zeroizing::new("hunter2".into()));
    assert!(!format!("{a:?}").contains("hunter2"));
    let k = Auth::KeyFile {
        path: "/k".into(),
        passphrase: Some(Zeroizing::new("s3cret".into())),
    };
    assert!(!format!("{k:?}").contains("s3cret"));
}

#[tokio::test(flavor = "multi_thread")]
async fn connect_times_out_on_silent_server() {
    // Accepts TCP but never sends an SSH banner.
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let _hold = tokio::spawn(async move {
        let _conn = listener.accept().await;
        tokio::time::sleep(Duration::from_secs(30)).await;
    });
    let dir = tempfile::tempdir().unwrap();
    let mut o = ConnectOptions::new(
        Arc::new(FileKnownHosts::new(dir.path().join("kh"))),
        Arc::new(RejectUnknown),
    );
    o.timeout = Duration::from_millis(500);
    let t = Target {
        host: "127.0.0.1".into(),
        port,
        user: "nobody".into(),
    };
    let start = Instant::now();
    let r = SshSession::connect(&t, &Auth::Password(Zeroizing::new("x".into())), &o).await;
    assert!(
        matches!(r, Err(SshError::Timeout { .. })),
        "got {:?}",
        r.err()
    );
    assert!(start.elapsed() < Duration::from_secs(3));
}

/// A port that accepts connections and never says anything.
async fn silent_port() -> u16 {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    tokio::spawn(async move {
        let mut open = Vec::new();
        while let Ok(conn) = listener.accept().await {
            open.push(conn);
        }
    });
    port
}

/// The overall limit leaves the user minutes for the host-key question; a
/// server or proxy that does not answer must not use them up.
#[tokio::test]
async fn silent_servers_and_proxies_fail_long_before_the_overall_limit() {
    let port = silent_port().await;
    let dir = tempfile::tempdir().unwrap();
    let mut o = opts(
        Arc::new(FileKnownHosts::new(dir.path().join("kh"))),
        Arc::new(RejectUnknown),
    );
    o.timeout = Duration::from_secs(300);
    o.handshake_timeout = Duration::from_millis(200);
    let t = Target {
        host: "127.0.0.1".into(),
        port,
        user: "nobody".into(),
    };
    let auth = Auth::Password(Zeroizing::new(String::new()));
    let within = Duration::from_secs(60);
    let r = tokio::time::timeout(within, SshSession::connect(&t, &auth, &o)).await;
    let e = r.expect("server given up").err().unwrap().to_string();
    assert!(e.contains("does not answer like an SSH server"), "{e}");

    o.connect_timeout = Duration::from_millis(200);
    o.proxy = Some(protocol_ssh::Proxy {
        kind: protocol_ssh::ProxyKind::Socks5,
        host: "127.0.0.1".into(),
        port,
        auth: None,
    });
    let r = tokio::time::timeout(within, SshSession::connect(&t, &auth, &o)).await;
    let e = r.expect("proxy given up").err().unwrap().to_string();
    assert!(e.contains("through the proxy"), "{e}");
}

/// Takes its time, like a user reading the host-key question.
struct Slow(Duration);

impl HostKeyDecider for Slow {
    fn decide<'a>(
        &'a self,
        _info: &'a HostKeyInfo,
    ) -> Pin<Box<dyn Future<Output = HostKeyDecision> + Send + 'a>> {
        Box::pin(async move {
            tokio::time::sleep(self.0).await;
            HostKeyDecision::AcceptOnce
        })
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn the_host_key_question_may_take_longer_than_connecting() {
    let s = sshd_or_skip!(SshdConfig::default());
    let limit = Duration::from_secs(4);
    let mut o = opts(known_hosts(&s), Arc::new(Slow(limit * 5 / 4)));
    o.connect_timeout = limit;
    o.handshake_timeout = limit;
    let sess = SshSession::connect(&target(&s), &key_auth(&s), &o)
        .await
        .unwrap_or_else(|e| panic!("{e}\n{}", s.log()));
    sess.disconnect().await.unwrap();
}

/// Behind a jump host the server is given up the same way, and the jump
/// connection stays usable.
#[tokio::test(flavor = "multi_thread")]
async fn a_silent_server_behind_a_jump_host_is_given_up() {
    let s = sshd_or_skip!(SshdConfig::default());
    let jump = Arc::new(connect_trusted(&s).await);
    let mut t = target(&s);
    t.port = silent_port().await;
    let mut o = opts(known_hosts(&s), Arc::new(RejectUnknown));
    o.timeout = Duration::from_secs(300);
    o.handshake_timeout = Duration::from_millis(300);
    let auth = key_auth(&s);
    let connecting = SshSession::connect_via(jump.clone(), &t, &auth, &o);
    let r = tokio::time::timeout(Duration::from_secs(60), connecting).await;
    let e = r.expect("given up").err().unwrap().to_string();
    assert!(e.contains("does not answer like an SSH server"), "{e}");
    assert_eq!(jump.exec("printf up").await.unwrap().stdout, b"up");
}

/// Real password authentication needs a root-run sshd and a real account, so
/// it runs only where CI provides one via environment variables.
#[tokio::test(flavor = "multi_thread")]
async fn password_auth_against_system_sshd() {
    let (Ok(host), Ok(port), Ok(user), Ok(pw)) = (
        std::env::var("TERMALITH_TEST_SSH_HOST"),
        std::env::var("TERMALITH_TEST_SSH_PORT"),
        std::env::var("TERMALITH_TEST_SSH_USER"),
        std::env::var("TERMALITH_TEST_SSH_PASSWORD"),
    ) else {
        eprintln!("SKIPPED: TERMALITH_TEST_SSH_* not set");
        return;
    };
    let dir = tempfile::tempdir().unwrap();
    let kh: Arc<dyn KnownHostsStore> = Arc::new(FileKnownHosts::new(dir.path().join("kh")));
    let o = opts(kh, Fixed::new(HostKeyDecision::AcceptOnce));
    let t = Target {
        host,
        port: port.parse().unwrap(),
        user,
    };

    let bad = SshSession::connect(
        &t,
        &Auth::Password(Zeroizing::new(format!("{pw}-wrong"))),
        &o,
    )
    .await;
    assert!(
        matches!(bad, Err(SshError::AuthFailed)),
        "got {:?}",
        bad.err()
    );

    let sess = SshSession::connect(&t, &Auth::Password(Zeroizing::new(pw)), &o)
        .await
        .expect("password auth");
    let out = sess.exec("id -un").await.unwrap();
    assert_eq!(String::from_utf8_lossy(&out.stdout).trim(), t.user);
    sess.disconnect().await.unwrap();
}

/// SFTP as root through sudo. CI gives the test account password-protected
/// sudo; elsewhere the test skips.
#[tokio::test(flavor = "multi_thread")]
async fn sftp_as_root_through_sudo() {
    let (Ok(host), Ok(port), Ok(user), Ok(pw)) = (
        std::env::var("TERMALITH_TEST_SSH_HOST"),
        std::env::var("TERMALITH_TEST_SSH_PORT"),
        std::env::var("TERMALITH_TEST_SSH_USER"),
        std::env::var("TERMALITH_TEST_SSH_PASSWORD"),
    ) else {
        eprintln!("SKIPPED: TERMALITH_TEST_SSH_* not set");
        return;
    };
    if std::env::var_os("TERMALITH_TEST_SUDO").is_none() {
        eprintln!("SKIPPED: TERMALITH_TEST_SUDO not set");
        return;
    }
    let dir = tempfile::tempdir().unwrap();
    let kh: Arc<dyn KnownHostsStore> = Arc::new(FileKnownHosts::new(dir.path().join("kh")));
    let o = opts(kh, Fixed::new(HostKeyDecision::AcceptOnce));
    let t = Target {
        host,
        port: port.parse().unwrap(),
        user,
    };
    let sess = SshSession::connect(&t, &Auth::Password(Zeroizing::new(pw.clone())), &o)
        .await
        .expect("password auth");
    // As the login user, /root cannot be listed.
    assert!(sess.sftp().await.unwrap().list("/root").await.is_err());
    assert!(matches!(
        sess.sftp_sudo(None).await,
        Err(SshError::SudoPasswordRequired)
    ));
    let wrong = format!("{pw}-wrong");
    assert!(matches!(
        sess.sftp_sudo(Some(&wrong)).await,
        Err(SshError::SudoRefused(_))
    ));
    let root = sess.sftp_sudo(Some(&pw)).await.expect("sudo SFTP");
    root.list("/root").await.expect("root can list /root");
    sess.disconnect().await.unwrap();
}

// ---------------------------------------------------------------- channels

#[tokio::test(flavor = "multi_thread")]
async fn exec_returns_output_and_exit_status() {
    let s = sshd_or_skip!(SshdConfig::default());
    let sess = connect_trusted(&s).await;
    let out = sess.exec(SH.exec).await.unwrap();
    // cmd.exe appends CRLF (and a space before redirection); compare trimmed.
    assert_eq!(String::from_utf8_lossy(&out.stdout).trim(), "hello");
    assert_eq!(String::from_utf8_lossy(&out.stderr).trim(), "oops");
    assert_eq!(out.exit_status, Some(3));
    assert!(!out.truncated);
    sess.disconnect().await.unwrap();
}

/// Commands for the test server's default shell: POSIX sh on macOS/Linux,
/// cmd.exe under Windows OpenSSH (which also renders through ConPTY).
struct ShellDialect {
    exec: &'static str,
    marker_cmd: &'static [u8],
    marker: &'static str,
    size_cmd: &'static [u8],
    size_80x24: &'static str,
    size_132x43: &'static str,
    exit_cmd: &'static [u8],
}

#[cfg(not(windows))]
const SH: ShellDialect = ShellDialect {
    exec: "printf hello; printf oops >&2; exit 3",
    marker_cmd: b"echo marker-$((6 * 7))\n",
    marker: "marker-42",
    size_cmd: b"stty size\n",
    size_80x24: "24 80",
    size_132x43: "43 132",
    exit_cmd: b"exit 5\n",
};

#[cfg(windows)]
const SH: ShellDialect = ShellDialect {
    exec: "echo hello& echo oops 1>&2& exit /b 3",
    marker_cmd: b"set /a 6*7+1000\r",
    marker: "1042",
    size_cmd: b"mode con\r",
    // Matched after removing escapes and whitespace (ConPTY repaints).
    size_80x24: "Columns:80",
    size_132x43: "Columns:132",
    exit_cmd: b"exit 5\r",
};

/// ConPTY output is compared without escape sequences and whitespace.
fn shell_matches(buf: &str, needle: &str) -> bool {
    if cfg!(windows) {
        let mut plain = String::new();
        let mut chars = buf.chars().peekable();
        while let Some(c) = chars.next() {
            match c {
                '\x1b' => match chars.next() {
                    Some('[') => {
                        for c in chars.by_ref() {
                            if ('\x40'..='\x7e').contains(&c) {
                                break;
                            }
                        }
                    }
                    Some(']') => {
                        for c in chars.by_ref() {
                            if c == '\x07' {
                                break;
                            }
                        }
                    }
                    _ => {}
                },
                c if c.is_whitespace() => {}
                c => plain.push(c),
            }
        }
        plain.contains(needle)
    } else {
        buf.contains(needle)
    }
}

async fn read_until(shell: &mut protocol_ssh::ShellChannel, buf: &mut String, needle: &str) {
    let deadline = Instant::now() + Duration::from_secs(10);
    while !shell_matches(buf, needle) {
        let left = deadline.saturating_duration_since(Instant::now());
        match tokio::time::timeout(left, shell.next_event()).await {
            Ok(ShellEvent::Output(b)) => buf.push_str(&String::from_utf8_lossy(&b)),
            Ok(other) => panic!("unexpected {other:?} while waiting for {needle:?}; got {buf:?}"),
            Err(_) => panic!("timed out waiting for {needle:?}; got {buf:?}"),
        }
    }
}

/// Like [`read_until`] but gives up after `wait`, returning whether the
/// text appeared.
async fn appears_within(
    shell: &mut protocol_ssh::ShellChannel,
    buf: &mut String,
    needle: &str,
    wait: Duration,
) -> bool {
    let deadline = Instant::now() + wait;
    while !shell_matches(buf, needle) {
        let left = deadline.saturating_duration_since(Instant::now());
        match tokio::time::timeout(left, shell.next_event()).await {
            Ok(ShellEvent::Output(b)) => buf.push_str(&String::from_utf8_lossy(&b)),
            Ok(other) => panic!("unexpected {other:?} while waiting for {needle:?}; got {buf:?}"),
            Err(_) => return false,
        }
    }
    true
}

#[tokio::test(flavor = "multi_thread")]
async fn interactive_shell_on_remote_pty() {
    let s = sshd_or_skip!(SshdConfig::default());
    let sess = connect_trusted(&s).await;
    let mut shell = sess.open_shell(80, 24).await.unwrap();
    let mut out = String::new();
    shell.write(SH.marker_cmd).await.unwrap();
    read_until(&mut shell, &mut out, SH.marker).await;
    shell.write(SH.size_cmd).await.unwrap();
    read_until(&mut shell, &mut out, SH.size_80x24).await;
    // window-change has no reply: the shell may run the next command
    // before it handles SIGWINCH, and on macOS CI the request has been seen
    // to get lost. Send it with every attempt and ask again until the new
    // size shows.
    out.clear();
    let mut resized = false;
    for _ in 0..10 {
        shell.resize(132, 43).await.unwrap();
        tokio::time::sleep(Duration::from_millis(100)).await;
        shell.write(SH.size_cmd).await.unwrap();
        if appears_within(&mut shell, &mut out, SH.size_132x43, Duration::from_secs(1)).await {
            resized = true;
            break;
        }
    }
    assert!(resized, "size never became 132x43; got {out:?}");
    shell.write(SH.exit_cmd).await.unwrap();
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        let left = deadline.saturating_duration_since(Instant::now());
        match tokio::time::timeout(left, shell.next_event())
            .await
            .expect("exit status")
        {
            ShellEvent::Exited(code) => {
                // Windows OpenSSH with a PTY reports its ConPTY wrapper's
                // exit code, not the shell's; only Unix servers pass it on.
                if cfg!(not(windows)) {
                    assert_eq!(code, 5);
                }
                break;
            }
            ShellEvent::Output(_) => {}
            ShellEvent::Closed => panic!("closed without exit status"),
        }
    }
    sess.disconnect().await.unwrap();
}

/// Queued output is handed on together: nothing may get lost or change its
/// place. sshd reports the exit status as soon as the shell has ended, so the
/// last output may follow it: a terminal is read until the channel closes.
#[cfg(unix)]
#[tokio::test(flavor = "multi_thread")]
async fn a_lot_of_output_arrives_complete() {
    let s = sshd_or_skip!(SshdConfig::default());
    let sess = connect_trusted(&s).await;
    let mut shell = sess.open_shell(80, 24).await.unwrap();
    shell.write(b"seq 1 30000; exit 5\n").await.unwrap();
    let mut out = Vec::new();
    let mut code = None;
    loop {
        match tokio::time::timeout(Duration::from_secs(30), shell.next_event())
            .await
            .expect("more output")
        {
            ShellEvent::Output(data) => {
                assert!(!data.is_empty() && data.len() < 128 * 1024);
                out.extend_from_slice(&data);
            }
            ShellEvent::Exited(status) => code = Some(status),
            ShellEvent::Closed => break,
        }
    }
    assert_eq!(code, Some(5));
    let expected: String = (1..=30_000).map(|i| format!("{i}\n")).collect();
    // Without \r: a terminal on macOS now and then sends two.
    let out = String::from_utf8_lossy(&out).replace('\r', "");
    if !out.contains(&expected) {
        // The numbers that do not follow the one before them say where.
        let lines: Vec<&str> = out.lines().collect();
        let breaks: Vec<_> = lines
            .windows(2)
            .filter(|w| match (w[0].parse::<u32>(), w[1].parse::<u32>()) {
                (Ok(a), Ok(b)) => b != a + 1,
                (a, b) => a.is_ok() || b.is_ok(),
            })
            .take(8)
            .collect();
        panic!(
            "output is not complete: {} bytes, {} lines; breaks at {breaks:?}; ends with {:?}",
            out.len(),
            lines.len(),
            lines.iter().rev().take(3).collect::<Vec<_>>()
        );
    }
    sess.disconnect().await.unwrap();
}

// ---------------------------------------------------------------- SFTP

fn write_test_file(path: &Path, len: usize) -> String {
    // Deterministic, non-repeating content (xorshift), so corruption shows.
    let mut x: u64 = 0x9E37_79B9_7F4A_7C15;
    let mut data = Vec::with_capacity(len);
    while data.len() < len {
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        data.extend_from_slice(&x.to_le_bytes());
    }
    data.truncate(len);
    std::fs::write(path, &data).unwrap();
    hex(&Sha256::digest(&data))
}

fn sha256_file(path: &Path) -> String {
    hex(&Sha256::digest(std::fs::read(path).unwrap()))
}

fn hex(b: &[u8]) -> String {
    b.iter().map(|x| format!("{x:02x}")).collect()
}

fn no_partials(dir: &Path) {
    let leftovers: Vec<_> = std::fs::read_dir(dir)
        .unwrap()
        .filter_map(|e| e.ok())
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .filter(|n| n.contains("termalith-part"))
        .collect();
    assert!(leftovers.is_empty(), "partial files left: {leftovers:?}");
}

const SIZE: usize = 5 * 1024 * 1024 + 123;

#[tokio::test(flavor = "multi_thread")]
async fn sftp_upload_download_round_trip() {
    let s = sshd_or_skip!(SshdConfig::default());
    let sess = connect_trusted(&s).await;
    let sftp = sess.sftp().await.unwrap();
    let local_dir = tempfile::tempdir().unwrap();
    let src = local_dir.path().join("src.bin");
    let digest = write_test_file(&src, SIZE);
    let remote = s.remote("uploaded.bin");
    let never = CancellationToken::new();

    let mut last = 0;
    let n = sftp
        .upload(&src, &remote, TransferOptions::default(), &never, |b| {
            last = b
        })
        .await
        .unwrap();
    assert_eq!(n as usize, SIZE);
    assert_eq!(last as usize, SIZE);
    assert_eq!(sha256_file(&s.path("uploaded.bin")), digest);

    let back = local_dir.path().join("back.bin");
    sftp.download(&remote, &back, TransferOptions::default(), &never, |_| {})
        .await
        .unwrap();
    assert_eq!(sha256_file(&back), digest);
    no_partials(s.dir.path());
    no_partials(local_dir.path());
    sftp.close().await.unwrap();
    sess.disconnect().await.unwrap();
}

#[tokio::test]
async fn sftp_folder_rename_and_delete() {
    let s = sshd_or_skip!(SshdConfig::default());
    let sess = connect_trusted(&s).await;
    let sftp = sess.sftp().await.unwrap();
    std::fs::write(s.path("a.txt"), b"a").unwrap();
    std::fs::write(s.path("b.txt"), b"b").unwrap();

    sftp.create_dir(&s.remote("logs")).await.unwrap();
    assert!(s.path("logs").is_dir());
    assert!(matches!(
        sftp.create_dir(&s.remote("logs")).await,
        Err(SshError::DestinationExists(_))
    ));

    sftp.rename(&s.remote("a.txt"), &s.remote("c.txt"))
        .await
        .unwrap();
    assert!(!s.path("a.txt").exists() && s.path("c.txt").exists());
    assert!(matches!(
        sftp.rename(&s.remote("c.txt"), &s.remote("b.txt")).await,
        Err(SshError::DestinationExists(_))
    ));
    assert_eq!(
        std::fs::read(s.path("b.txt")).unwrap(),
        b"b",
        "never replaced"
    );

    // Non-empty folders are refused; empty ones and files are deleted.
    std::fs::write(s.path("logs").join("x.log"), b"x").unwrap();
    assert!(sftp.delete(&s.remote("logs")).await.is_err());
    assert!(s.path("logs").join("x.log").exists());
    sftp.delete(&s.remote("logs/x.log")).await.unwrap();
    sftp.delete(&s.remote("logs")).await.unwrap();
    assert!(!s.path("logs").exists());
    sftp.delete(&s.remote("c.txt")).await.unwrap();
    assert!(!s.path("c.txt").exists());
    sftp.close().await.unwrap();
    sess.disconnect().await.unwrap();
}

#[tokio::test]
async fn sftp_edit_reads_replaces_and_detects_conflicts() {
    let s = sshd_or_skip!(SshdConfig::default());
    let sess = connect_trusted(&s).await;
    let sftp = sess.sftp().await.unwrap();
    let path = s.path("notes.conf");
    std::fs::write(&path, b"a = 1\n").unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o640)).unwrap();
    }
    let remote = s.remote("notes.conf");

    let (data, stat) = sftp.read_file(&remote, 1024).await.unwrap();
    assert_eq!(data, b"a = 1\n");
    assert!(matches!(
        sftp.read_file(&remote, 3).await,
        Err(SshError::TooLarge { limit: 3 })
    ));
    assert!(matches!(
        sftp.read_file(&s.remote(""), 1024).await,
        Err(SshError::NotAFile(_))
    ));

    let new = sftp
        .replace_file(&remote, b"a = 2\nb = 3\n", &stat)
        .await
        .unwrap();
    assert_eq!(std::fs::read(&path).unwrap(), b"a = 2\nb = 3\n");
    assert_eq!(new.size, Some(12));
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = std::fs::metadata(&path).unwrap().permissions().mode();
        assert_eq!(mode & 0o777, 0o640, "permissions are kept");
    }
    no_partials(s.dir.path());
    assert!(
        std::fs::read_dir(s.dir.path()).unwrap().all(|e| !e
            .unwrap()
            .file_name()
            .to_string_lossy()
            .ends_with("-old")),
        "backup removed"
    );

    // Someone else edits the file: saving with the old stat is refused.
    std::fs::write(&path, b"changed elsewhere, longer\n").unwrap();
    assert!(matches!(
        sftp.replace_file(&remote, b"mine\n", &new).await,
        Err(SshError::Modified(_))
    ));
    assert_eq!(
        std::fs::read(&path).unwrap(),
        b"changed elsewhere, longer\n"
    );
    sftp.close().await.unwrap();
    sess.disconnect().await.unwrap();
}

/// A new upload carries the local rwx bits; a replaced file keeps its own.
#[cfg(unix)]
#[tokio::test(flavor = "multi_thread")]
async fn sftp_upload_keeps_permissions() {
    use std::os::unix::fs::PermissionsExt;
    let s = sshd_or_skip!(SshdConfig::default());
    let sess = connect_trusted(&s).await;
    let sftp = sess.sftp().await.unwrap();
    let local_dir = tempfile::tempdir().unwrap();
    let never = CancellationToken::new();
    let mode = |p: std::path::PathBuf| std::fs::metadata(p).unwrap().permissions().mode() & 0o777;

    let script = local_dir.path().join("run.sh");
    std::fs::write(&script, b"#!/bin/sh\necho hi\n").unwrap();
    std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o750)).unwrap();
    sftp.upload(
        &script,
        &s.remote("run.sh"),
        TransferOptions::default(),
        &never,
        |_| {},
    )
    .await
    .unwrap();
    assert_eq!(
        mode(s.path("run.sh")),
        0o750,
        "a new file gets the local bits"
    );

    std::fs::write(s.path("app.conf"), b"old").unwrap();
    std::fs::set_permissions(s.path("app.conf"), std::fs::Permissions::from_mode(0o600)).unwrap();
    let local_conf = local_dir.path().join("app.conf");
    std::fs::write(&local_conf, b"new").unwrap();
    std::fs::set_permissions(&local_conf, std::fs::Permissions::from_mode(0o644)).unwrap();
    let overwrite = TransferOptions {
        overwrite: true,
        ..Default::default()
    };
    sftp.upload(
        &local_conf,
        &s.remote("app.conf"),
        overwrite,
        &never,
        |_| {},
    )
    .await
    .unwrap();
    assert_eq!(std::fs::read(s.path("app.conf")).unwrap(), b"new");
    assert_eq!(
        mode(s.path("app.conf")),
        0o600,
        "a replaced file keeps its own"
    );
}

/// The temporary file next to a private one must be private from the start,
/// not only once the upload is complete: other users of the server could
/// read the new content meanwhile.
#[cfg(unix)]
#[tokio::test(flavor = "multi_thread")]
async fn sftp_replacing_a_private_file_never_exposes_it() {
    use std::os::unix::fs::PermissionsExt;
    let s = sshd_or_skip!(SshdConfig::default());
    let sess = connect_trusted(&s).await;
    let sftp = sess.sftp().await.unwrap();
    let local_dir = tempfile::tempdir().unwrap();
    let local = local_dir.path().join("secrets.env");
    std::fs::write(&local, vec![b'x'; 300_000]).unwrap();
    std::fs::set_permissions(&local, std::fs::Permissions::from_mode(0o644)).unwrap();
    std::fs::write(s.path("secrets.env"), b"old").unwrap();
    std::fs::set_permissions(
        s.path("secrets.env"),
        std::fs::Permissions::from_mode(0o600),
    )
    .unwrap();

    let dir = s.dir.path().to_path_buf();
    let mut seen = Vec::new();
    let overwrite = TransferOptions {
        overwrite: true,
        ..Default::default()
    };
    sftp.upload(
        &local,
        &s.remote("secrets.env"),
        overwrite,
        &CancellationToken::new(),
        |_| {
            for e in std::fs::read_dir(&dir).unwrap().flatten() {
                if e.file_name().to_string_lossy().contains("termalith-part") {
                    seen.push(e.metadata().unwrap().permissions().mode() & 0o777);
                }
            }
        },
    )
    .await
    .unwrap();
    assert!(!seen.is_empty(), "the temporary file was seen");
    assert!(seen.iter().all(|m| *m == 0o600), "{seen:?}");
    sess.disconnect().await.unwrap();
}

#[tokio::test(flavor = "multi_thread")]
async fn sftp_refuses_to_overwrite_unless_asked() {
    let s = sshd_or_skip!(SshdConfig::default());
    let sess = connect_trusted(&s).await;
    let sftp = sess.sftp().await.unwrap();
    let local_dir = tempfile::tempdir().unwrap();
    let src = local_dir.path().join("a.txt");
    std::fs::write(&src, b"new").unwrap();
    std::fs::write(s.path("existing.txt"), b"old").unwrap();
    let never = CancellationToken::new();

    let r = sftp
        .upload(
            &src,
            &s.remote("existing.txt"),
            TransferOptions::default(),
            &never,
            |_| {},
        )
        .await;
    assert!(matches!(r, Err(SshError::DestinationExists(_))));
    assert_eq!(std::fs::read(s.path("existing.txt")).unwrap(), b"old");

    let overwrite = TransferOptions {
        overwrite: true,
        ..Default::default()
    };
    sftp.upload(&src, &s.remote("existing.txt"), overwrite, &never, |_| {})
        .await
        .unwrap();
    assert_eq!(std::fs::read(s.path("existing.txt")).unwrap(), b"new");

    let local_existing = local_dir.path().join("local.txt");
    std::fs::write(&local_existing, b"keep").unwrap();
    let r = sftp
        .download(
            &s.remote("existing.txt"),
            &local_existing,
            TransferOptions::default(),
            &never,
            |_| {},
        )
        .await;
    assert!(matches!(r, Err(SshError::DestinationExists(_))));
    assert_eq!(std::fs::read(&local_existing).unwrap(), b"keep");
    no_partials(s.dir.path());
    sess.disconnect().await.unwrap();
}

#[tokio::test(flavor = "multi_thread")]
async fn sftp_cancelled_upload_leaves_nothing() {
    let s = sshd_or_skip!(SshdConfig::default());
    let sess = connect_trusted(&s).await;
    let sftp = sess.sftp().await.unwrap();
    let local_dir = tempfile::tempdir().unwrap();
    let src = local_dir.path().join("big.bin");
    write_test_file(&src, SIZE);
    let cancel = CancellationToken::new();
    let c = cancel.clone();
    let r = sftp
        .upload(
            &src,
            &s.remote("cancelled.bin"),
            TransferOptions::default(),
            &cancel,
            |b| {
                if b >= 512 * 1024 {
                    c.cancel();
                }
            },
        )
        .await;
    assert!(matches!(r, Err(SshError::Cancelled)), "got {:?}", r.err());
    assert!(!s.path("cancelled.bin").exists());
    no_partials(s.dir.path());
    // The session is still usable afterwards.
    assert!(!sftp.exists(&s.remote("cancelled.bin")).await.unwrap());
    sess.disconnect().await.unwrap();
}

#[tokio::test(flavor = "multi_thread")]
async fn sftp_cancelled_download_leaves_nothing() {
    let s = sshd_or_skip!(SshdConfig::default());
    let sess = connect_trusted(&s).await;
    let sftp = sess.sftp().await.unwrap();
    write_test_file(&s.path("remote.bin"), SIZE);
    let local_dir = tempfile::tempdir().unwrap();
    let dst = local_dir.path().join("dl.bin");
    let cancel = CancellationToken::new();
    let c = cancel.clone();
    let r = sftp
        .download(
            &s.remote("remote.bin"),
            &dst,
            TransferOptions::default(),
            &cancel,
            |b| {
                if b >= 512 * 1024 {
                    c.cancel();
                }
            },
        )
        .await;
    assert!(matches!(r, Err(SshError::Cancelled)), "got {:?}", r.err());
    assert!(!dst.exists());
    no_partials(local_dir.path());
    sess.disconnect().await.unwrap();
}

#[tokio::test(flavor = "multi_thread")]
async fn sftp_lists_directories_first_and_resolves_home() {
    let s = sshd_or_skip!(SshdConfig::default());
    let root = s.path("listing");
    std::fs::create_dir_all(root.join("zeta-dir")).unwrap();
    std::fs::create_dir_all(root.join("Alpha-dir")).unwrap();
    std::fs::write(root.join("b.txt"), b"12345").unwrap();
    std::fs::write(root.join("A.log"), b"").unwrap();
    let sess = connect_trusted(&s).await;
    let sftp = sess.sftp().await.unwrap();

    let entries = sftp.list(&s.remote("listing")).await.unwrap();
    let names: Vec<_> = entries.iter().map(|e| e.name.as_str()).collect();
    assert_eq!(names, ["Alpha-dir", "zeta-dir", "A.log", "b.txt"]);
    assert_eq!(entries[0].kind, protocol_ssh::RemoteKind::Dir);
    let b = entries.iter().find(|e| e.name == "b.txt").unwrap();
    assert_eq!((b.kind, b.size), (protocol_ssh::RemoteKind::File, Some(5)));
    assert!(b.modified.is_some());

    let home = sftp.canonicalize(".").await.unwrap();
    assert!(home.starts_with('/'), "home should be absolute: {home}");
    sess.disconnect().await.unwrap();
}

/// A private ssh-agent on its own socket, killed on drop.
#[cfg(unix)]
struct TestAgent {
    socket: std::path::PathBuf,
    child: std::process::Child,
}

#[cfg(unix)]
impl TestAgent {
    fn start(dir: &Path) -> Self {
        let socket = dir.join("agent.sock");
        let child = std::process::Command::new("ssh-agent")
            .args(["-D", "-a"])
            .arg(&socket)
            .stdout(std::process::Stdio::null())
            .spawn()
            .expect("ssh-agent");
        let start = Instant::now();
        while !socket.exists() {
            assert!(
                start.elapsed() < Duration::from_secs(5),
                "agent socket never appeared"
            );
            std::thread::sleep(Duration::from_millis(20));
        }
        Self { socket, child }
    }

    fn add(&self, key: &Path) {
        let ok = std::process::Command::new("ssh-add")
            .arg(key)
            .env("SSH_AUTH_SOCK", &self.socket)
            .stdin(std::process::Stdio::null())
            .output()
            .expect("ssh-add")
            .status
            .success();
        assert!(ok, "ssh-add failed");
    }
}

#[cfg(unix)]
impl Drop for TestAgent {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

#[cfg(unix)]
#[tokio::test(flavor = "multi_thread")]
async fn agent_authentication() {
    let s = sshd_or_skip!(SshdConfig::default());
    let kh = known_hosts(&s);
    kh.add("127.0.0.1", s.port, &host_key(&s)).unwrap();
    let o = opts(kh, Arc::new(RejectUnknown));
    let agent = TestAgent::start(s.dir.path());
    let auth = Auth::Agent {
        socket: agent.socket.clone(),
    };

    // Empty agent: a clear agent error, not a generic failure.
    match SshSession::connect(&target(&s), &auth, &o).await {
        Err(SshError::Agent(msg)) => assert!(msg.contains("no keys"), "{msg}"),
        other => panic!("expected agent error, got {:?}", other.err()),
    }

    // An unrelated key first, then the authorized one: the client tries
    // each identity until the server accepts one.
    let other = s.path("unrelated");
    common::keygen(&other, "ed25519", "").unwrap();
    agent.add(&other);
    agent.add(&s.user_key);
    let sess = SshSession::connect(&target(&s), &auth, &o)
        .await
        .unwrap_or_else(|e| panic!("agent auth failed: {e}\n{}", s.log()));
    assert_eq!(sess.exec("printf ok").await.unwrap().stdout, b"ok");
    sess.disconnect().await.unwrap();

    // No agent at that path.
    let missing = Auth::Agent {
        socket: s.path("no-such.sock"),
    };
    assert!(matches!(
        SshSession::connect(&target(&s), &missing, &o).await,
        Err(SshError::Agent(_))
    ));
}

#[tokio::test(flavor = "multi_thread")]
async fn proxy_jump_through_a_bastion() {
    // One server plays both roles: the client tunnels through it to itself.
    let s = sshd_or_skip!(SshdConfig::default());
    let jump = Arc::new(connect_trusted(&s).await);

    // The target's host key is checked separately: unknown -> asked.
    let kh = Arc::new(FileKnownHosts::new(s.path("target_known_hosts")));
    let decider = Fixed::new(HostKeyDecision::AcceptOnce);
    let target = Target {
        host: "127.0.0.1".into(),
        port: s.port,
        user: s.user.clone(),
    };
    let via = SshSession::connect_via(
        jump.clone(),
        &target,
        &key_auth(&s),
        &opts(kh, decider.clone()),
    )
    .await
    .unwrap_or_else(|e| panic!("jump failed: {e}\n{}", s.log()));
    assert_eq!(
        decider.calls(),
        1,
        "target host key must be verified on its own"
    );
    assert_eq!(
        via.exec("printf via-jump").await.unwrap().stdout,
        b"via-jump"
    );
    via.disconnect().await.unwrap();

    // The jump connection stays usable on its own.
    assert_eq!(
        jump.exec("printf still-up").await.unwrap().stdout,
        b"still-up"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn proxy_jump_refused_by_server_policy() {
    let s = sshd_or_skip!(SshdConfig {
        host_key_type: None,
        extra: vec!["AllowTcpForwarding no".into()],
    });
    let jump = Arc::new(connect_trusted(&s).await);
    let kh = known_hosts(&s);
    let target = Target {
        host: "127.0.0.1".into(),
        port: s.port,
        user: s.user.clone(),
    };
    match SshSession::connect_via(
        jump,
        &target,
        &key_auth(&s),
        &opts(kh, Arc::new(RejectUnknown)),
    )
    .await
    {
        Err(SshError::Connect(msg)) => assert!(msg.contains("tunnel"), "{msg}"),
        other => panic!("expected a tunnel error, got {:?}", other.err()),
    }
}

/// TCP echo server on loopback (IPv4 and, where available, IPv6 on the
/// same port, since "localhost" may resolve to ::1 first, e.g. on
/// Windows); returns its port.
async fn echo_server() -> u16 {
    let v4 = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = v4.local_addr().unwrap().port();
    let v6 = tokio::net::TcpListener::bind(("::1", port)).await.ok();
    for l in std::iter::once(v4).chain(v6) {
        tokio::spawn(async move {
            while let Ok((mut s, _)) = l.accept().await {
                tokio::spawn(async move {
                    let (mut r, mut w) = s.split();
                    let _ = tokio::io::copy(&mut r, &mut w).await;
                });
            }
        });
    }
    port
}

async fn round_trip(stream: &mut tokio::net::TcpStream, msg: &[u8]) -> Vec<u8> {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    stream.write_all(msg).await.unwrap();
    let mut buf = vec![0u8; msg.len()];
    tokio::time::timeout(Duration::from_secs(5), stream.read_exact(&mut buf))
        .await
        .expect("echo timed out")
        .unwrap();
    buf
}

#[tokio::test(flavor = "multi_thread")]
async fn local_forward_tunnels_to_a_service_behind_the_server() {
    use protocol_ssh::{ForwardKind, start_forward};
    let s = sshd_or_skip!(SshdConfig::default());
    let sess = Arc::new(connect_trusted(&s).await);
    let echo = echo_server().await;
    let fwd = start_forward(
        sess.clone(),
        "127.0.0.1:0".parse().unwrap(),
        ForwardKind::Local {
            host: "127.0.0.1".into(),
            port: echo,
        },
    )
    .await
    .unwrap();
    assert!(fwd.local_addr().ip().is_loopback());

    // Two concurrent clients through the same forward.
    let mut a = tokio::net::TcpStream::connect(fwd.local_addr())
        .await
        .unwrap();
    let mut b = tokio::net::TcpStream::connect(fwd.local_addr())
        .await
        .unwrap();
    assert_eq!(
        round_trip(&mut a, b"hello through -L").await,
        b"hello through -L"
    );
    assert_eq!(
        round_trip(&mut b, &[7u8; 100_000]).await,
        vec![7u8; 100_000]
    );
    assert_eq!(fwd.total_connections(), 2);

    // Stopping closes the listener.
    let addr = fwd.local_addr();
    fwd.stop();
    drop(fwd);
    let start = Instant::now();
    while tokio::net::TcpStream::connect(addr).await.is_ok() {
        assert!(
            start.elapsed() < Duration::from_secs(5),
            "listener still open"
        );
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn socks5_dynamic_forward() {
    use protocol_ssh::{ForwardKind, start_forward};
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    let s = sshd_or_skip!(SshdConfig::default());
    let sess = Arc::new(connect_trusted(&s).await);
    let echo = echo_server().await;
    let fwd = start_forward(sess, "127.0.0.1:0".parse().unwrap(), ForwardKind::Socks)
        .await
        .unwrap();

    async fn socks_connect(
        proxy: std::net::SocketAddr,
        addr: &[u8],
        port: u16,
    ) -> (tokio::net::TcpStream, u8) {
        let mut c = tokio::net::TcpStream::connect(proxy).await.unwrap();
        c.write_all(&[5, 1, 0]).await.unwrap();
        let mut m = [0u8; 2];
        c.read_exact(&mut m).await.unwrap();
        assert_eq!(m, [5, 0]);
        let mut req = vec![5, 1, 0];
        req.extend_from_slice(addr);
        req.extend_from_slice(&port.to_be_bytes());
        c.write_all(&req).await.unwrap();
        let mut rep = [0u8; 10];
        c.read_exact(&mut rep).await.unwrap();
        (c, rep[1])
    }

    // IPv4 target.
    let (mut c, code) = socks_connect(fwd.local_addr(), &[1, 127, 0, 0, 1], echo).await;
    assert_eq!(code, 0);
    assert_eq!(
        round_trip(&mut c, b"via socks ipv4").await,
        b"via socks ipv4"
    );

    // Domain-name target, resolved on the server.
    let mut domain = vec![3, 9];
    domain.extend_from_slice(b"localhost");
    let (mut c, code) = socks_connect(fwd.local_addr(), &domain, echo).await;
    assert_eq!(code, 0);
    assert_eq!(
        round_trip(&mut c, b"via socks name").await,
        b"via socks name"
    );

    // Nothing listening there: "connection refused" reply.
    let closed = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let dead_port = closed.local_addr().unwrap().port();
    drop(closed);
    let (mut c, code) = socks_connect(fwd.local_addr(), &[1, 127, 0, 0, 1], dead_port).await;
    if cfg!(windows) {
        // Windows OpenSSH confirms the direct-tcpip channel before its own
        // connect fails, then closes it; Unix OpenSSH connects first and
        // rejects the open. Either way the client must not get data.
        assert!(
            code == 0x05 || code == 0x00,
            "unexpected SOCKS reply {code}"
        );
        if code == 0x00 {
            let mut b = [0u8; 1];
            let n = tokio::time::timeout(Duration::from_secs(5), c.read(&mut b))
                .await
                .expect("closed");
            assert!(matches!(n, Ok(0) | Err(_)), "expected the tunnel to close");
        }
    } else {
        assert_eq!(code, 0x05);
    }

    // A client that insists on authentication is turned away.
    let mut c = tokio::net::TcpStream::connect(fwd.local_addr())
        .await
        .unwrap();
    c.write_all(&[5, 1, 2]).await.unwrap();
    let mut m = [0u8; 2];
    c.read_exact(&mut m).await.unwrap();
    assert_eq!(m, [5, 0xFF]);
}

#[tokio::test(flavor = "multi_thread")]
async fn remote_forward_reaches_a_local_service() {
    let s = sshd_or_skip!(SshdConfig::default());
    let sess = connect_trusted(&s).await;
    let local_echo = echo_server().await;
    // The server listens (on its loopback) and forwards back to us.
    let server_port = sess
        .forward_remote("127.0.0.1", 0, "127.0.0.1", local_echo)
        .await
        .unwrap_or_else(|e| panic!("forward_remote: {e}\n{}", s.log()));
    assert_ne!(server_port, 0);

    let mut c = tokio::net::TcpStream::connect(("127.0.0.1", server_port))
        .await
        .unwrap();
    assert_eq!(round_trip(&mut c, b"hello via -R").await, b"hello via -R");

    sess.cancel_remote_forward("127.0.0.1", server_port)
        .await
        .unwrap();
    let start = Instant::now();
    while tokio::net::TcpStream::connect(("127.0.0.1", server_port))
        .await
        .is_ok()
    {
        assert!(
            start.elapsed() < Duration::from_secs(5),
            "server still listening after cancel"
        );
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    sess.disconnect().await.unwrap();
}

#[cfg(unix)]
#[tokio::test(flavor = "multi_thread")]
async fn agent_forwarding_is_opt_in() {
    let s = sshd_or_skip!(SshdConfig::default());
    let kh = known_hosts(&s);
    kh.add("127.0.0.1", s.port, &host_key(&s)).unwrap();
    let agent = TestAgent::start(s.dir.path());
    agent.add(&s.user_key);

    // Off by default: the remote shell has no agent.
    let o = opts(kh.clone(), Arc::new(RejectUnknown));
    let sess = SshSession::connect(&target(&s), &key_auth(&s), &o)
        .await
        .unwrap();
    let out = sess.exec("printf '%s' \"$SSH_AUTH_SOCK\"").await.unwrap();
    assert!(out.stdout.is_empty(), "no agent without opting in");
    sess.disconnect().await.unwrap();

    // On: the remote side reaches the local agent and sees its key.
    let mut o = opts(kh, Arc::new(RejectUnknown));
    o.agent_forward = Some(agent.socket.clone());
    let sess = SshSession::connect(&target(&s), &key_auth(&s), &o)
        .await
        .unwrap();
    let out = sess.exec("ssh-add -l").await.unwrap();
    let listed = String::from_utf8_lossy(&out.stdout);
    assert_eq!(
        out.exit_status,
        Some(0),
        "{listed} {}\n{}",
        String::from_utf8_lossy(&out.stderr),
        s.log()
    );
    assert!(
        listed.contains("ED25519") || listed.contains("SHA256:"),
        "{listed}"
    );
    sess.disconnect().await.unwrap();
}

/// X11 forwarding end to end: sshd (with a stand-in xauth that records the
/// fake cookie) forwards a remote X client to a fake local X server, which
/// must receive the real cookie, never the fake one.
#[cfg(unix)]
#[tokio::test(flavor = "multi_thread")]
async fn x11_forwarding_swaps_in_the_real_cookie() {
    use std::os::unix::fs::PermissionsExt;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};

    if std::process::Command::new("python3")
        .arg("-V")
        .output()
        .is_err()
    {
        eprintln!("skipping: python3 not available");
        return;
    }
    let dir = tempfile::tempdir().unwrap();
    let recorded = dir.path().join("xauth-input");
    let xauth = dir.path().join("xauth");
    std::fs::write(
        &xauth,
        format!("#!/bin/sh\ncat > '{}'\n", recorded.display()),
    )
    .unwrap();
    std::fs::set_permissions(&xauth, std::fs::Permissions::from_mode(0o755)).unwrap();
    let s = sshd_or_skip!(SshdConfig {
        extra: vec![
            "X11Forwarding yes".into(),
            "X11UseLocalhost yes".into(),
            format!("XAuthLocation {}", xauth.display()),
        ],
        ..SshdConfig::default()
    });

    // Fake local X server: checks the cookie and answers.
    let sock = dir.path().join("X.sock");
    let listener = tokio::net::UnixListener::bind(&sock).unwrap();
    const REAL: &[u8] = b"real-cookie-1234";
    let server = tokio::spawn(async move {
        let (mut c, _) = listener.accept().await.unwrap();
        let mut head = [0u8; 12];
        c.read_exact(&mut head).await.unwrap();
        let n = u16::from_le_bytes([head[6], head[7]]) as usize;
        let d = u16::from_le_bytes([head[8], head[9]]) as usize;
        let mut rest = vec![0u8; n + (4 - n % 4) % 4 + d + (4 - d % 4) % 4];
        c.read_exact(&mut rest).await.unwrap();
        let data_at = n + (4 - n % 4) % 4;
        let got = rest[data_at..data_at + d].to_vec();
        c.write_all(if got == REAL { b"X11-OK" } else { b"X11-BAD" })
            .await
            .unwrap();
        got
    });

    let client = dir.path().join("client.py");
    std::fs::write(
        &client,
        format!(
            r#"import os, socket
d = os.environ["DISPLAY"]
n = int(d.split(":")[1].split(".")[0])
cookie = bytes.fromhex(open("{}").read().split()[-1])
s = socket.create_connection(("127.0.0.1", 6000 + n))
name = b"MIT-MAGIC-COOKIE-1"
s.sendall(b"l\x00\x0b\x00\x00\x00" + len(name).to_bytes(2, "little") + len(cookie).to_bytes(2, "little") + b"\x00\x00" + name + b"\x00\x00" + cookie)
print("reply:" + s.recv(100).decode())
"#,
            recorded.display()
        ),
    )
    .unwrap();

    let kh = known_hosts(&s);
    kh.add("127.0.0.1", s.port, &host_key(&s)).unwrap();
    let mut o = opts(kh, Arc::new(RejectUnknown));
    o.x11 = Some(protocol_ssh::X11Forward {
        display: protocol_ssh::X11Display::Unix(sock.clone()),
        screen: 0,
        cookie: Some(REAL.to_vec()),
    });
    let sess = SshSession::connect(&target(&s), &key_auth(&s), &o)
        .await
        .unwrap();
    let mut shell = sess.open_shell(80, 24).await.unwrap();
    let mut out = String::new();
    shell
        .write(format!("python3 '{}'\r", client.display()).as_bytes())
        .await
        .unwrap();
    let found = appears_within(&mut shell, &mut out, "reply:X11-", Duration::from_secs(15)).await;
    assert!(
        found,
        "no reply; shell output {out:?}\nsshd log:\n{}",
        s.log()
    );
    let got = tokio::time::timeout(Duration::from_secs(5), server)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(got, REAL, "the local server must get the real cookie");
    assert!(out.contains("reply:X11-OK"), "{out:?}");
    // The fake cookie the server knows is not the real one.
    let fake = std::fs::read_to_string(&recorded).unwrap();
    assert!(!fake.contains(&protocol_ssh_hex(REAL)));
    sess.disconnect().await.unwrap();
}

#[cfg(unix)]
fn protocol_ssh_hex(b: &[u8]) -> String {
    b.iter().map(|x| format!("{x:02x}")).collect()
}

/// SSH through a SOCKS5 proxy (a minimal relay that records the target).
#[tokio::test(flavor = "multi_thread")]
async fn connects_through_a_socks5_proxy() {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    let s = sshd_or_skip!(SshdConfig::default());
    let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let proxy_port = l.local_addr().unwrap().port();
    let relay = tokio::spawn(async move {
        let (mut c, _) = l.accept().await.unwrap();
        let mut g = [0u8; 3];
        c.read_exact(&mut g).await.unwrap();
        c.write_all(&[5, 0]).await.unwrap();
        let mut h = [0u8; 5];
        c.read_exact(&mut h).await.unwrap();
        let mut rest = vec![0u8; usize::from(h[4]) + 2];
        c.read_exact(&mut rest).await.unwrap();
        let name = String::from_utf8_lossy(&rest[..rest.len() - 2]).to_string();
        let port = u16::from_be_bytes([rest[rest.len() - 2], rest[rest.len() - 1]]);
        c.write_all(&[5, 0, 0, 1, 127, 0, 0, 1, 0, 0])
            .await
            .unwrap();
        let mut up = tokio::net::TcpStream::connect((name.as_str(), port))
            .await
            .unwrap();
        let _ = tokio::io::copy_bidirectional(&mut c, &mut up).await;
        (name, port)
    });
    let kh = known_hosts(&s);
    kh.add("127.0.0.1", s.port, &host_key(&s)).unwrap();
    let mut o = opts(kh, Arc::new(RejectUnknown));
    o.proxy = Some(protocol_ssh::Proxy {
        kind: protocol_ssh::ProxyKind::Socks5,
        host: "127.0.0.1".into(),
        port: proxy_port,
        auth: None,
    });
    let sess = SshSession::connect(&target(&s), &key_auth(&s), &o)
        .await
        .unwrap();
    assert_eq!(
        sess.exec("printf via-proxy").await.unwrap().stdout,
        b"via-proxy"
    );
    sess.disconnect().await.unwrap();
    let (name, port) = relay.await.unwrap();
    assert_eq!((name.as_str(), port), ("127.0.0.1", s.port));
}
