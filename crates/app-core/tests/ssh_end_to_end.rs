//! Saved session → host-key prompt → SSH terminal in the hub, against a real
//! OpenSSH server (see the `test-sshd` crate).
// The shell-interaction tests are Unix-only (POSIX commands); their helpers
// are unused on Windows.
#![cfg_attr(not(unix), allow(dead_code, unused_imports))]

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use app_core::{
    AppError, AuthMethod, ConnectRequest, Connector, FLOW_HIGH_WATERMARK, HostKeyPrompt, LoginAs,
    PasswordInput, PromptBroker, SessionInput, SessionProtocol, SessionStore, TerminalHub,
};
use credential_store::{CredentialRef, MemorySecretStore, SecretError, SecretStore};
use protocol_ssh::{FileKnownHosts, HostKeyDecision, KnownHostsStore};
use terminal_pty::{TerminalEvent, TerminalSize};
use test_sshd::{SshdConfig, TestSshd};
use tokio::sync::mpsc;

struct Rig {
    sshd: TestSshd,
    connector: Arc<Connector>,
    broker: Arc<PromptBroker>,
    prompts: mpsc::UnboundedReceiver<HostKeyPrompt>,
    known_hosts: Arc<FileKnownHosts>,
    hub: TerminalHub,
}

fn rig() -> Option<Rig> {
    let sshd = test_sshd::start(SshdConfig::default())?;
    let (tx, prompts) = mpsc::unbounded_channel();
    let broker = Arc::new(PromptBroker::new(
        move |p| {
            let _ = tx.send(p);
        },
        Duration::from_secs(10),
    ));
    let known_hosts = Arc::new(FileKnownHosts::new(sshd.path("app_known_hosts")));
    let connector = Arc::new(Connector {
        sessions: Arc::new(SessionStore::open_in_memory().unwrap()),
        secrets: Arc::new(MemorySecretStore::default()),
        known_hosts: known_hosts.clone(),
        broker: broker.clone(),
        timeout: Duration::from_secs(20),
        agent: None,
        kbd: None,
    });
    Some(Rig {
        sshd,
        connector,
        broker,
        prompts,
        known_hosts,
        hub: TerminalHub::with_default_flow(),
    })
}

fn key_session(r: &Rig) -> app_core::SessionRecord {
    r.connector
        .sessions
        .create(&SessionInput {
            name: "test server".into(),
            host: "127.0.0.1".into(),
            port: r.sshd.port,
            username: r.sshd.user.clone(),
            auth: AuthMethod::KeyFile {
                path: r.sshd.user_key.clone(),
            },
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
            legacy_ssh: false,
            telnet_login: false,
            implicit_tls: false,
            credential_id: None,
            serial: None,
            keepalive_seconds: None,
            direct: false,
        })
        .unwrap()
}

fn host_fp(r: &Rig) -> String {
    protocol_ssh::PublicKey::from_openssh(r.sshd.host_pub.trim())
        .unwrap()
        .fingerprint(Default::default())
        .to_string()
}

#[tokio::test(flavor = "multi_thread")]
async fn saved_session_prompts_once_then_is_trusted() {
    let Some(mut r) = rig() else { return };
    let rec = key_session(&r);

    let c = r.connector.clone();
    let id = rec.id.clone();
    let connecting = tokio::spawn(async move {
        c.connect(ConnectRequest::Saved {
            id,
            secret: PasswordInput::None,
            login_as: None,
        })
        .await
    });
    let prompt = tokio::time::timeout(Duration::from_secs(10), r.prompts.recv())
        .await
        .expect("host-key prompt")
        .unwrap();
    assert_eq!(prompt.port, r.sshd.port);
    assert_eq!(prompt.fingerprint, host_fp(&r));
    assert!(
        r.broker
            .respond(prompt.request_id, HostKeyDecision::AcceptAndSave)
    );
    let connected = connecting.await.unwrap().expect("connected");
    assert_eq!(connected.label, "test server");
    connected.session.disconnect().await.unwrap();
    assert_eq!(
        r.known_hosts
            .keys_for("127.0.0.1", r.sshd.port)
            .unwrap()
            .len(),
        1
    );

    // Second time: trusted, no prompt.
    let again = r
        .connector
        .connect(ConnectRequest::Saved {
            id: rec.id.clone(),
            secret: PasswordInput::None,
            login_as: None,
        })
        .await
        .expect("trusted reconnect");
    assert!(r.prompts.try_recv().is_err(), "no prompt for a trusted key");
    again.session.disconnect().await.unwrap();
}

#[tokio::test(flavor = "multi_thread")]
async fn rejected_prompt_fails_and_records_nothing() {
    let Some(mut r) = rig() else { return };
    let rec = key_session(&r);
    let c = r.connector.clone();
    let connecting = tokio::spawn(async move {
        c.connect(ConnectRequest::Saved {
            id: rec.id,
            secret: PasswordInput::None,
            login_as: None,
        })
        .await
    });
    let prompt = r.prompts.recv().await.unwrap();
    r.broker.respond(prompt.request_id, HostKeyDecision::Reject);
    let res = connecting.await.unwrap();
    assert!(
        matches!(
            res,
            Err(AppError::Ssh(
                protocol_ssh::SshError::HostKeyRejected { .. }
            ))
        ),
        "got {:?}",
        res.err()
    );
    assert!(
        r.known_hosts
            .keys_for("127.0.0.1", r.sshd.port)
            .unwrap()
            .is_empty()
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn password_sessions_without_secret_ask_for_one() {
    let Some(r) = rig() else { return };
    let rec = r
        .connector
        .sessions
        .create(&SessionInput {
            name: "pw".into(),
            host: "127.0.0.1".into(),
            port: r.sshd.port,
            username: r.sshd.user.clone(),
            auth: AuthMethod::Password,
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
            legacy_ssh: false,
            telnet_login: false,
            implicit_tls: false,
            credential_id: None,
            serial: None,
            keepalive_seconds: None,
            direct: false,
        })
        .unwrap();
    let res = r
        .connector
        .connect(ConnectRequest::Saved {
            id: rec.id,
            secret: PasswordInput::None,
            login_as: None,
        })
        .await;
    assert!(
        matches!(res, Err(AppError::PasswordRequired)),
        "got {:?}",
        res.err()
    );

    let quick = r
        .connector
        .connect(ConnectRequest::Quick {
            host: "127.0.0.1".into(),
            port: r.sshd.port,
            username: r.sshd.user.clone(),
            auth: AuthMethod::Password,
            secret: PasswordInput::None,
        })
        .await;
    assert!(matches!(quick, Err(AppError::PasswordRequired)));
}

async fn trusted_connection(r: &Rig) -> Arc<protocol_ssh::SshSession> {
    let key = protocol_ssh::PublicKey::from_openssh(r.sshd.host_pub.trim()).unwrap();
    r.known_hosts.add("127.0.0.1", r.sshd.port, &key).unwrap();
    let rec = key_session(r);
    r.connector
        .connect(ConnectRequest::Saved {
            id: rec.id,
            secret: PasswordInput::None,
            login_as: None,
        })
        .await
        .expect("connect")
        .session
}

type Collected = (
    Arc<Mutex<Vec<u8>>>,
    Arc<AtomicUsize>,
    std::sync::mpsc::Receiver<()>,
);

fn collector() -> (
    impl FnMut(TerminalEvent) -> bool + Send + 'static,
    Collected,
) {
    let out = Arc::new(Mutex::new(Vec::new()));
    let exits = Arc::new(AtomicUsize::new(0));
    let (tx, rx) = std::sync::mpsc::channel();
    let (o, e) = (out.clone(), exits.clone());
    let sink = move |ev| {
        match ev {
            TerminalEvent::Output(b) => o.lock().unwrap().extend_from_slice(&b),
            TerminalEvent::Exited(_) => {
                e.fetch_add(1, Ordering::SeqCst);
                let _ = tx.send(());
            }
        }
        true
    };
    (sink, (out, exits, rx))
}

async fn wait_for(out: &Mutex<Vec<u8>>, needle: &str) {
    let start = Instant::now();
    while !String::from_utf8_lossy(&out.lock().unwrap()).contains(needle) {
        assert!(
            start.elapsed() < Duration::from_secs(10),
            "timed out waiting for {needle:?}: {:?}",
            String::from_utf8_lossy(&out.lock().unwrap())
        );
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
}

#[cfg(unix)]
#[tokio::test(flavor = "multi_thread")]
async fn ssh_terminal_through_hub() {
    let Some(r) = rig() else { return };
    let session = trusted_connection(&r).await;
    let (sink, (out, exits, exited)) = collector();
    let id = r
        .hub
        .open_ssh(session, TerminalSize::new(80, 24).unwrap(), sink)
        .await
        .unwrap();

    r.hub.write(id, b"echo e2e-$((6 * 7))\n").await.unwrap();
    wait_for(&out, "e2e-42").await;
    r.hub
        .resize(id, TerminalSize::new(120, 40).unwrap())
        .await
        .unwrap();
    r.hub.write(id, b"stty size\n").await.unwrap();
    wait_for(&out, "40 120").await;

    // Remote exit ends the terminal and removes it from the hub.
    r.hub.write(id, b"exit\n").await.unwrap();
    exited
        .recv_timeout(Duration::from_secs(10))
        .expect("Exited");
    let start = Instant::now();
    while !r.hub.is_empty() {
        assert!(start.elapsed() < Duration::from_secs(5));
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    assert_eq!(exits.load(Ordering::SeqCst), 1);
}

#[cfg(unix)]
#[tokio::test(flavor = "multi_thread")]
async fn ssh_output_is_flow_controlled() {
    let Some(r) = rig() else { return };
    let session = trusted_connection(&r).await;
    let (sink, (out, _exits, _exited)) = collector();
    let id = r
        .hub
        .open_ssh(session, TerminalSize::new(80, 24).unwrap(), sink)
        .await
        .unwrap();
    r.hub.write(id, b"yes flow-control-test\n").await.unwrap();

    let start = Instant::now();
    while out.lock().unwrap().len() < FLOW_HIGH_WATERMARK {
        assert!(
            start.elapsed() < Duration::from_secs(10),
            "output never reached the window"
        );
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    tokio::time::sleep(Duration::from_millis(500)).await;
    let first = out.lock().unwrap().len();
    // One SSH data message may overshoot the window.
    assert!(
        first <= FLOW_HIGH_WATERMARK + 256 * 1024,
        "{first} bytes without acks"
    );
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert_eq!(
        out.lock().unwrap().len(),
        first,
        "kept reading without acks"
    );

    r.hub.ack(id, first).unwrap();
    let start = Instant::now();
    while out.lock().unwrap().len() == first {
        assert!(
            start.elapsed() < Duration::from_secs(10),
            "ack did not resume"
        );
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    r.hub.close(id).await.unwrap();
    assert!(r.hub.is_empty());
}

/// An OS credential store that refuses everything.
struct BrokenStore;

impl SecretStore for BrokenStore {
    fn put(&self, _: &CredentialRef, _: &[u8]) -> Result<(), SecretError> {
        Err(SecretError::Platform("refused".into()))
    }
    fn get(&self, _: &CredentialRef) -> Result<Option<zeroize::Zeroizing<Vec<u8>>>, SecretError> {
        Err(SecretError::Platform("refused".into()))
    }
    fn delete(&self, _: &CredentialRef) -> Result<(), SecretError> {
        Ok(())
    }
}

/// A login that worked is kept when saving fails, and a saved secret that
/// cannot be read leads to a password prompt, not to a failed connection.
#[tokio::test(flavor = "multi_thread")]
async fn a_broken_credential_store_does_not_cost_the_login() {
    let Some(r) = rig() else { return };
    let key = protocol_ssh::PublicKey::from_openssh(r.sshd.host_pub.trim()).unwrap();
    r.known_hosts.add("127.0.0.1", r.sshd.port, &key).unwrap();
    let enc = r.sshd.path("enc_key");
    test_sshd::keygen(&enc, "ed25519", "open sesame").unwrap();
    r.sshd.authorize(&r.sshd.path("enc_key.pub"));
    let connector = Connector {
        sessions: Arc::clone(&r.connector.sessions),
        secrets: Arc::new(BrokenStore),
        known_hosts: r.known_hosts.clone(),
        broker: r.broker.clone(),
        timeout: Duration::from_secs(20),
        agent: None,
        kbd: None,
    };
    let mut input = key_session(&r).input;
    input.name = "broken store".into();
    input.auth = AuthMethod::KeyFile { path: enc };
    let rec = connector.sessions.create(&input).unwrap();

    let connected = connector
        .connect(ConnectRequest::Saved {
            id: rec.id.clone(),
            secret: PasswordInput::Provided {
                secret: zeroize::Zeroizing::new("open sesame".to_owned()),
                save: true,
            },
            login_as: None,
        })
        .await
        .expect("the login still counts");
    assert!(connected.save_error.is_some());
    assert!(!connector.sessions.get(&rec.id).unwrap().has_saved_secret);
    connected.session.disconnect().await.unwrap();

    let password = connector
        .sessions
        .create(&SessionInput {
            name: "saved password".into(),
            auth: AuthMethod::Password,
            ..input
        })
        .unwrap();
    let cred = CredentialRef::generate().unwrap();
    connector
        .sessions
        .set_credential(&password.id, Some(&cred))
        .unwrap();
    assert!(matches!(
        connector
            .connect(ConnectRequest::Saved {
                id: password.id,
                secret: PasswordInput::None,
                login_as: None,
            })
            .await,
        Err(AppError::PasswordRequired)
    ));
}

#[tokio::test(flavor = "multi_thread")]
async fn secret_is_saved_only_after_a_successful_connection() {
    let Some(r) = rig() else { return };
    let key = protocol_ssh::PublicKey::from_openssh(r.sshd.host_pub.trim()).unwrap();
    r.known_hosts.add("127.0.0.1", r.sshd.port, &key).unwrap();
    let enc = r.sshd.path("enc_key");
    test_sshd::keygen(&enc, "ed25519", "open sesame").unwrap();
    r.sshd.authorize(&r.sshd.path("enc_key.pub"));
    let rec = r
        .connector
        .sessions
        .create(&SessionInput {
            name: "encrypted key".into(),
            host: "127.0.0.1".into(),
            port: r.sshd.port,
            username: r.sshd.user.clone(),
            auth: AuthMethod::KeyFile { path: enc },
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
            legacy_ssh: false,
            telnet_login: false,
            implicit_tls: false,
            credential_id: None,
            serial: None,
            keepalive_seconds: None,
            direct: false,
        })
        .unwrap();
    let provided = |s: &str| PasswordInput::Provided {
        secret: zeroize::Zeroizing::new(s.to_owned()),
        save: true,
    };

    // Wrong passphrase: fails and nothing is saved.
    let bad = r
        .connector
        .connect(ConnectRequest::Saved {
            id: rec.id.clone(),
            secret: provided("wrong"),
            login_as: None,
        })
        .await;
    assert!(bad.is_err());
    assert!(!r.connector.sessions.get(&rec.id).unwrap().has_saved_secret);

    // Right passphrase with "save": succeeds and is stored.
    r.connector
        .connect(ConnectRequest::Saved {
            id: rec.id.clone(),
            secret: provided("open sesame"),
            login_as: None,
        })
        .await
        .expect("connect")
        .session
        .disconnect()
        .await
        .unwrap();
    let saved = r.connector.sessions.get(&rec.id).unwrap();
    assert!(saved.has_saved_secret);
    let stored = r
        .connector
        .secrets
        .get(saved.credential.as_ref().unwrap())
        .unwrap()
        .unwrap();
    assert_eq!(stored.as_slice(), b"open sesame");

    // Next time no secret is typed: the saved one is used.
    r.connector
        .connect(ConnectRequest::Saved {
            id: rec.id.clone(),
            secret: PasswordInput::None,
            login_as: None,
        })
        .await
        .expect("connect with saved passphrase")
        .session
        .disconnect()
        .await
        .unwrap();

    // Deleting the session removes the secret too.
    let cred = saved.credential.unwrap();
    r.connector.delete_session(&rec.id).await.unwrap();
    assert!(r.connector.secrets.get(&cred).unwrap().is_none());
}

async fn wait_event(
    rx: &mut mpsc::UnboundedReceiver<app_core::TransferEvent>,
) -> app_core::TransferEvent {
    loop {
        let ev = tokio::time::timeout(Duration::from_secs(20), rx.recv())
            .await
            .expect("transfer event")
            .expect("channel open");
        if !matches!(
            ev,
            app_core::TransferEvent::Progress { .. }
                | app_core::TransferEvent::Queued
                | app_core::TransferEvent::Retrying { .. }
        ) {
            return ev;
        }
    }
}

fn event_sink() -> (
    impl FnMut(app_core::TransferEvent) + Send + 'static,
    mpsc::UnboundedReceiver<app_core::TransferEvent>,
) {
    let (tx, rx) = mpsc::unbounded_channel();
    (
        move |e| {
            let _ = tx.send(e);
        },
        rx,
    )
}

/// The protocol-neutral file layer over a real SFTP connection.
#[tokio::test(flavor = "multi_thread")]
async fn remote_files_list_and_change_a_real_server() {
    let Some(r) = rig() else { return };
    let session = trusted_connection(&r).await;
    let (sink, _c) = collector();
    let id = r
        .hub
        .open_ssh(session, TerminalSize::new(80, 24).unwrap(), sink)
        .await
        .unwrap();
    std::fs::create_dir_all(r.sshd.path("layer")).unwrap();
    let dir = r.sshd.remote("layer");
    let files = r.hub.files(id).await.unwrap();
    assert!(!files.home().await.unwrap().is_empty());
    let (a, b) = (format!("{dir}/a"), format!("{dir}/b"));
    files.create_dir(&a).await.unwrap();
    files.rename(&a, &b).await.unwrap();
    let names: Vec<_> = files
        .list(&dir)
        .await
        .unwrap()
        .into_iter()
        .map(|e| e.name)
        .collect();
    assert_eq!(names, ["b"]);
    // Permissions: set, read back, and nonsense refused. Windows' OpenSSH
    // server accepts the request but its files have no Unix bits, so the
    // value is only read back from a Unix server.
    files.set_mode(&b, 0o750).await.unwrap();
    let mode = |entries: Vec<protocol_ssh::RemoteEntry>| {
        entries
            .into_iter()
            .find(|e| e.name == "b")
            .and_then(|e| e.permissions)
            .map(|m| m & 0o7777)
    };
    if cfg!(unix) {
        assert_eq!(mode(files.list(&dir).await.unwrap()), Some(0o750));
    }
    files.set_mode(&b, 0o700).await.unwrap();
    if cfg!(unix) {
        assert_eq!(mode(files.list(&dir).await.unwrap()), Some(0o700));
    }
    assert!(files.set_mode(&b, 0o10000).await.is_err());
    files.delete(&b).await.unwrap();
    assert!(files.list(&dir).await.unwrap().is_empty());
}

/// The monitor's fixed command against a real server: values on Linux,
/// `None` on systems without `/proc`.
#[tokio::test(flavor = "multi_thread")]
async fn server_monitor_reads_a_real_server() {
    use app_core::ServerMonitor;
    let Some(r) = rig() else { return };
    let session = trusted_connection(&r).await;
    let monitor = ServerMonitor::default();
    // A busy CI machine (tests run in parallel) sometimes answers late;
    // the app just shows the next sample, so the test tries again too.
    let sample = || async {
        let mut last = None;
        for _ in 0..3 {
            match monitor.sample(1, &session).await {
                Ok(s) => return s,
                Err(e) => last = Some(e),
            }
        }
        panic!("no sample in three tries: {last:?}");
    };
    let first = sample().await;
    if !cfg!(any(target_os = "linux", target_os = "macos")) {
        assert_eq!(first, None);
        return;
    }
    let first = first.expect("Linux or macOS server");
    if cfg!(target_os = "linux") {
        assert_eq!(first.cpu_percent, None, "needs two samples");
    } else {
        let cpu = first.cpu_percent.expect("macOS reports CPU from ps");
        assert!((0.0..=100.0).contains(&cpu));
    }
    assert!(first.mem_total > 0 && first.mem_used <= first.mem_total);
    assert!(first.disk_total > 0 && first.disk_used <= first.disk_total);
    tokio::time::sleep(Duration::from_millis(1200)).await;
    let second = sample().await.unwrap();
    assert!(second.rx_per_sec.is_some() && second.tx_per_sec.is_some());
    monitor.forget(1);
}

/// SFTP upload and download rate over the test sshd (loopback). Prints
/// MB/s; the floor only catches a broken transfer loop.
#[tokio::test(flavor = "multi_thread")]
async fn sftp_transfer_rate() {
    use app_core::{TransferEvent, Transfers};
    const SIZE: usize = 32 * 1024 * 1024;
    let Some(r) = rig() else { return };
    let session = trusted_connection(&r).await;
    let (sink, _c) = collector();
    let id = r
        .hub
        .open_ssh(session, TerminalSize::new(80, 24).unwrap(), sink)
        .await
        .unwrap();
    std::fs::create_dir_all(r.sshd.path("rate")).unwrap();
    let remote_dir = r.sshd.remote("rate");
    let sftp = r.hub.sftp(id).await.unwrap();
    let local = tempfile::tempdir().unwrap();
    let src = local.path().join("rate.bin");
    std::fs::write(&src, vec![0x5au8; SIZE]).unwrap();
    let transfers = Arc::new(Transfers::default());

    let rate = |secs: f64| SIZE as f64 / 1_000_000.0 / secs;
    let start = Instant::now();
    let (sink, mut rx) = event_sink();
    transfers
        .start_upload(sftp.clone(), src, &remote_dir, "c", sink)
        .unwrap();
    assert!(matches!(
        wait_event(&mut rx).await,
        TransferEvent::Done { .. }
    ));
    let up = rate(start.elapsed().as_secs_f64());

    let dest = local.path().join("down");
    std::fs::create_dir(&dest).unwrap();
    let start = Instant::now();
    let (sink, mut rx) = event_sink();
    transfers
        .start_download(
            sftp.clone(),
            app_core::Download {
                remote_dir: &remote_dir,
                name: "rate.bin",
                size: Some(SIZE as u64),
                dest_dir: dest.clone(),
                connection: "c",
            },
            sink,
        )
        .unwrap();
    assert!(matches!(
        wait_event(&mut rx).await,
        TransferEvent::Done { .. }
    ));
    let down = rate(start.elapsed().as_secs_f64());
    assert_eq!(
        std::fs::metadata(dest.join("rate.bin")).unwrap().len(),
        SIZE as u64
    );
    eprintln!("sftp rate: upload {up:.1} MB/s, download {down:.1} MB/s ({SIZE} bytes, loopback)");
    assert!(
        up > 1.0 && down > 1.0,
        "upload {up:.1} / download {down:.1} MB/s"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn dropped_folder_uploads_with_its_subfolders() {
    use app_core::{DroppedFiles, TransferEvent, Transfers};
    let Some(r) = rig() else { return };
    let session = trusted_connection(&r).await;
    let (sink, _c) = collector();
    let id = r
        .hub
        .open_ssh(session, TerminalSize::new(80, 24).unwrap(), sink)
        .await
        .unwrap();
    let remote_dir = r.sshd.remote("up");
    std::fs::create_dir_all(r.sshd.path("up")).unwrap();
    let sftp = r.hub.sftp(id).await.unwrap();

    let local = tempfile::tempdir().unwrap();
    let root = local.path().join("site");
    std::fs::create_dir_all(root.join("assets/img")).unwrap();
    std::fs::create_dir(root.join("empty")).unwrap();
    std::fs::write(root.join("index.html"), b"<p>hi</p>").unwrap();
    std::fs::write(root.join("assets/img/logo.bin"), vec![3u8; 200_000]).unwrap();

    // Dropped like from the window: a folder token with the total size.
    let dropped = DroppedFiles::default();
    let got = dropped.register(std::slice::from_ref(&root));
    assert_eq!((got[0].folder, got[0].size), (true, 200_009));
    let path = dropped.take(got[0].token).unwrap();

    let transfers = Arc::new(Transfers::default());
    let (sink, mut rx) = event_sink();
    transfers
        .start_upload(sftp.clone(), path.clone(), &remote_dir, "c", sink)
        .unwrap();
    match wait_event(&mut rx).await {
        TransferEvent::Done { destination } => assert!(destination.ends_with("/site")),
        other => panic!("{other:?}"),
    }
    let up = r.sshd.path("up").join("site");
    assert_eq!(std::fs::read(up.join("index.html")).unwrap(), b"<p>hi</p>");
    assert_eq!(
        std::fs::read(up.join("assets/img/logo.bin")).unwrap().len(),
        200_000
    );
    assert!(up.join("empty").is_dir());

    // The same folder again is refused rather than merged.
    let (sink, mut rx) = event_sink();
    transfers
        .start_upload(sftp.clone(), path, &remote_dir, "c", sink)
        .unwrap();
    match wait_event(&mut rx).await {
        TransferEvent::Failed { message, .. } => {
            assert!(message.contains("already exists"), "{message}")
        }
        other => panic!("{other:?}"),
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_cancelled_download_tried_again_replaces_no_other_file() {
    use app_core::{Download, TransferEvent, Transfers};
    let Some(r) = rig() else { return };
    let session = trusted_connection(&r).await;
    let (sink, _c) = collector();
    let id = r
        .hub
        .open_ssh(session, TerminalSize::new(80, 24).unwrap(), sink)
        .await
        .unwrap();
    let size = 48 * 1024 * 1024usize;
    for (dir, byte) in [("a", 1u8), ("b", 2)] {
        std::fs::create_dir_all(r.sshd.path(dir)).unwrap();
        std::fs::write(r.sshd.path(dir).join("app.log"), vec![byte; size]).unwrap();
    }
    let sftp = r.hub.sftp(id).await.unwrap();
    let dest = tempfile::tempdir().unwrap();
    let transfers = Arc::new(Transfers::default());
    let (from_a, from_b) = (r.sshd.remote("a"), r.sshd.remote("b"));
    let request = |remote_dir| Download {
        remote_dir,
        name: "app.log",
        size: Some(size as u64),
        dest_dir: dest.path().to_path_buf(),
        connection: "c",
    };

    // The first download is cancelled on its way…
    let (sink, mut rx) = event_sink();
    let first = transfers
        .start_download(sftp.clone(), request(&from_a), sink)
        .unwrap();
    loop {
        match tokio::time::timeout(Duration::from_secs(20), rx.recv())
            .await
            .unwrap()
            .unwrap()
        {
            TransferEvent::Progress { .. } => {
                transfers.cancel(first);
            }
            TransferEvent::Queued => {}
            TransferEvent::Cancelled => break,
            other => panic!("{other:?}"),
        }
    }
    while transfers.active_count() > 0 {
        tokio::task::yield_now().await;
    }
    // …another file takes its name, and then it is tried again.
    let (sink, mut rx) = event_sink();
    transfers
        .start_download(sftp.clone(), request(&from_b), sink)
        .unwrap();
    assert!(matches!(
        wait_event(&mut rx).await,
        TransferEvent::Done { .. }
    ));
    let (sink, mut rx) = event_sink();
    transfers.retry(first, sink).unwrap();
    assert!(matches!(
        wait_event(&mut rx).await,
        TransferEvent::Done { .. }
    ));
    let first_byte = |name: &str| std::fs::read(dest.path().join(name)).unwrap()[0];
    assert_eq!(first_byte("app.log"), 2);
    assert_eq!(first_byte("app (1).log"), 1);
}

#[tokio::test(flavor = "multi_thread")]
async fn paused_download_continues_where_it_stopped() {
    use app_core::{Download, TransferEvent, Transfers};
    let Some(r) = rig() else { return };
    let session = trusted_connection(&r).await;
    let (sink, _c) = collector();
    let id = r
        .hub
        .open_ssh(session, TerminalSize::new(80, 24).unwrap(), sink)
        .await
        .unwrap();
    // Large enough that the pause lands in the middle.
    let size = 48 * 1024 * 1024u32;
    let data: Vec<u8> = (0..size).map(|i| (i % 251) as u8).collect();
    std::fs::create_dir_all(r.sshd.path("res")).unwrap();
    std::fs::write(r.sshd.path("res").join("big.bin"), &data).unwrap();
    let sftp = r.hub.sftp(id).await.unwrap();
    let dest = tempfile::tempdir().unwrap();
    let transfers = Arc::new(Transfers::default());

    let (sink, mut rx) = event_sink();
    let first = transfers
        .start_download(
            sftp.clone(),
            Download {
                remote_dir: &r.sshd.remote("res"),
                name: "big.bin",
                size: Some(u64::from(size)),
                dest_dir: dest.path().to_path_buf(),
                connection: "c",
            },
            sink,
        )
        .unwrap();
    // Pause at the first progress report.
    let mut paused_at = 0;
    loop {
        match tokio::time::timeout(Duration::from_secs(20), rx.recv())
            .await
            .unwrap()
            .unwrap()
        {
            TransferEvent::Progress { transferred, .. } => {
                paused_at = transferred;
                transfers.pause(first);
            }
            TransferEvent::Queued => {}
            TransferEvent::Paused => break,
            other => panic!("{other:?}"),
        }
    }
    let partial = dest.path().join(".big.bin.termalith-partial");
    let kept = std::fs::metadata(&partial).unwrap().len();
    assert!(
        kept >= paused_at && kept < u64::from(size),
        "kept {kept} of {size}"
    );
    while transfers.active_count() > 0 {
        tokio::task::yield_now().await;
    }

    // Resume: the first report already counts the kept bytes.
    let (sink, mut rx) = event_sink();
    transfers.retry(first, sink).unwrap();
    let mut resumed_from = None;
    let done = loop {
        match tokio::time::timeout(Duration::from_secs(30), rx.recv())
            .await
            .unwrap()
            .unwrap()
        {
            TransferEvent::Progress { transferred, .. } => {
                resumed_from.get_or_insert(transferred);
            }
            TransferEvent::Done { destination } => break destination,
            TransferEvent::Queued => {}
            other => panic!("{other:?}"),
        }
    };
    assert_eq!(done, dest.path().join("big.bin").to_string_lossy());
    if let Some(from) = resumed_from {
        assert!(from > kept, "resumed at {from}, kept {kept}");
    }
    assert!(std::fs::read(dest.path().join("big.bin")).unwrap() == data);
    assert!(!partial.exists(), "partial file renamed");
}

#[tokio::test(flavor = "multi_thread")]
async fn remote_folder_downloads_with_its_subfolders() {
    use app_core::{Download, TransferEvent, Transfers};
    let Some(r) = rig() else { return };
    let session = trusted_connection(&r).await;
    let (sink, _c) = collector();
    let id = r
        .hub
        .open_ssh(session, TerminalSize::new(80, 24).unwrap(), sink)
        .await
        .unwrap();
    let site = r.sshd.path("down").join("site");
    std::fs::create_dir_all(site.join("assets/img")).unwrap();
    std::fs::create_dir(site.join("empty")).unwrap();
    std::fs::write(site.join("index.html"), b"<p>hi</p>").unwrap();
    std::fs::write(site.join("assets/img/logo.bin"), vec![3u8; 200_000]).unwrap();
    let sftp = r.hub.sftp(id).await.unwrap();

    let dest = tempfile::tempdir().unwrap();
    let transfers = Arc::new(Transfers::default());
    for expected in ["site", "site (1)"] {
        let (sink, mut rx) = event_sink();
        transfers
            .start_folder_download(
                sftp.clone(),
                Download {
                    remote_dir: &r.sshd.remote("down"),
                    name: "site",
                    size: None,
                    dest_dir: dest.path().to_path_buf(),
                    connection: "c",
                },
                sink,
            )
            .unwrap();
        let got = loop {
            match wait_event(&mut rx).await {
                TransferEvent::Done { destination } => break std::path::PathBuf::from(destination),
                TransferEvent::Progress { .. } | TransferEvent::Queued => {}
                other => panic!("{other:?}"),
            }
        };
        // A second download lands next to the first instead of merging.
        assert_eq!(got, dest.path().join(expected));
        assert_eq!(std::fs::read(got.join("index.html")).unwrap(), b"<p>hi</p>");
        assert_eq!(
            std::fs::read(got.join("assets/img/logo.bin"))
                .unwrap()
                .len(),
            200_000
        );
        assert!(got.join("empty").is_dir());
    }
}

/// Everything below `dir`: relative path and content.
fn tree(dir: &std::path::Path) -> std::collections::BTreeMap<std::path::PathBuf, Vec<u8>> {
    let mut out = std::collections::BTreeMap::new();
    let mut dirs = vec![dir.to_path_buf()];
    while let Some(d) = dirs.pop() {
        for e in std::fs::read_dir(d).unwrap() {
            let path = e.unwrap().path();
            if path.is_dir() {
                dirs.push(path);
            } else {
                let rel = path.strip_prefix(dir).unwrap().to_path_buf();
                out.insert(rel, std::fs::read(&path).unwrap());
            }
        }
    }
    out
}

/// Small files travel several at a time: each must still get its own content,
/// up and down, with nothing left over and all bytes counted once.
#[tokio::test(flavor = "multi_thread")]
async fn a_folder_with_many_small_files_arrives_complete() {
    use app_core::{Download, TransferEvent, Transfers};
    let Some(r) = rig() else { return };
    let session = trusted_connection(&r).await;
    let (sink, _c) = collector();
    let id = r
        .hub
        .open_ssh(session, TerminalSize::new(80, 24).unwrap(), sink)
        .await
        .unwrap();
    let sftp = r.hub.sftp(id).await.unwrap();

    let here = tempfile::tempdir().unwrap();
    let many = here.path().join("many");
    std::fs::create_dir_all(many.join("sub/deep")).unwrap();
    for i in 0..60usize {
        let dir = ["", "sub", "sub/deep"][i % 3];
        let data = format!("file {i} ").repeat(i * 37);
        std::fs::write(many.join(dir).join(format!("f{i}.txt")), data).unwrap();
    }
    // Large ones between the small ones.
    std::fs::write(many.join("f30.bin"), vec![7u8; 700_000]).unwrap();
    std::fs::write(many.join("sub/f31.bin"), vec![8u8; 400_000]).unwrap();
    let sent = tree(&many);

    let transfers = Arc::new(Transfers::default());
    let up = r.sshd.path("small");
    std::fs::create_dir(&up).unwrap();
    let (sink, mut rx) = event_sink();
    transfers
        .start_upload(
            sftp.clone(),
            many.clone(),
            &r.sshd.remote("small"),
            "c",
            sink,
        )
        .unwrap();
    let ev = wait_event(&mut rx).await;
    assert!(matches!(ev, TransferEvent::Done { .. }), "{ev:?}");
    assert!(tree(&up.join("many")) == sent, "uploaded files differ");

    let dest = here.path().join("back");
    std::fs::create_dir(&dest).unwrap();
    let (sink, mut rx) = event_sink();
    transfers
        .start_folder_download(
            sftp.clone(),
            Download {
                remote_dir: &r.sshd.remote("small"),
                name: "many",
                size: None,
                dest_dir: dest.clone(),
                connection: "c",
            },
            sink,
        )
        .unwrap();
    let (mut seen, all) = (0, sent.values().map(|d| d.len() as u64).sum());
    loop {
        match rx.recv().await.unwrap() {
            TransferEvent::Progress { transferred, .. } => {
                assert!(transferred > seen && transferred <= all);
                seen = transferred;
            }
            TransferEvent::Queued => {}
            TransferEvent::Done { .. } => break,
            other => panic!("{other:?}"),
        }
    }
    assert!(tree(&dest.join("many")) == sent, "downloaded files differ");
}

/// Several files are half done when a folder download is stopped: cancelling
/// removes them all, and after a pause each one is continued correctly.
#[tokio::test(flavor = "multi_thread")]
async fn a_folder_download_with_several_files_under_way_can_be_stopped() {
    use app_core::{Download, TransferEvent, Transfers};
    let Some(r) = rig() else { return };
    let session = trusted_connection(&r).await;
    let sftp = r.hub.sftp(r.hub.open_files(session)).await.unwrap();
    let many = r.sshd.path("stop").join("many");
    std::fs::create_dir_all(&many).unwrap();
    for i in 0..600usize {
        let data: Vec<u8> = (0..60_000).map(|b| (b * 7 + i) as u8).collect();
        std::fs::write(many.join(format!("f{i}")), data).unwrap();
    }
    let sent = tree(&many);
    let transfers = Arc::new(Transfers::default());
    let dest = tempfile::tempdir().unwrap();

    for pause in [false, true] {
        let (sink, mut rx) = event_sink();
        let id = transfers
            .start_folder_download(
                sftp.clone(),
                Download {
                    remote_dir: &r.sshd.remote("stop"),
                    name: "many",
                    size: None,
                    dest_dir: dest.path().to_path_buf(),
                    connection: "c",
                },
                sink,
            )
            .unwrap();
        // Stopped as soon as something arrived.
        while !matches!(rx.recv().await, Some(TransferEvent::Progress { .. })) {}
        if pause {
            assert!(transfers.pause(id));
        } else {
            assert!(transfers.cancel(id));
        }
        let ev = wait_event(&mut rx).await;
        let name = if pause { "many (1)" } else { "many" };
        let got = dest.path().join(name);
        if !pause {
            assert!(matches!(ev, TransferEvent::Cancelled), "{ev:?}");
            // Only finished files are left, and those are complete.
            let left = tree(&got);
            assert!(left.len() < sent.len());
            for (file, data) in left {
                assert!(sent.get(&file) == Some(&data), "{file:?} is not complete");
            }
            continue;
        }
        assert!(matches!(ev, TransferEvent::Paused), "{ev:?}");
        assert!(tree(&got).len() < sent.len());
        let (sink, mut rx) = event_sink();
        transfers.retry(id, sink).unwrap();
        let ev = wait_event(&mut rx).await;
        assert!(matches!(ev, TransferEvent::Done { .. }), "{ev:?}");
        assert!(tree(&got) == sent, "the files differ after a pause");
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn file_browser_transfers_over_the_terminal_connection() {
    use app_core::{TransferEvent, Transfers};
    let Some(r) = rig() else { return };
    let session = trusted_connection(&r).await;
    let (sink, _c) = collector();
    let id = r
        .hub
        .open_ssh(session, TerminalSize::new(80, 24).unwrap(), sink)
        .await
        .unwrap();
    let remote_dir = r.sshd.remote("files");
    std::fs::create_dir_all(r.sshd.path("files")).unwrap();
    std::fs::write(r.sshd.path("files").join("remote.txt"), b"from the server").unwrap();

    let sftp = r.hub.sftp(id).await.unwrap();
    // Same client is reused for the same terminal.
    assert!(Arc::ptr_eq(&sftp, &r.hub.sftp(id).await.unwrap()));
    let listing = sftp.list(&remote_dir).await.unwrap();
    assert_eq!(
        listing.iter().map(|e| e.name.as_str()).collect::<Vec<_>>(),
        ["remote.txt"]
    );

    let history = Arc::new(SessionStore::open_in_memory().unwrap());
    let transfers = Arc::new(Transfers::with_recorder(app_core::history_recorder(
        history.clone(),
    )));
    let local = tempfile::tempdir().unwrap();

    // Download into a backend-chosen directory; a second download gets a
    // unique name instead of overwriting.
    for expected in ["remote.txt", "remote (1).txt"] {
        let (sink, mut rx) = event_sink();
        transfers
            .start_download(
                sftp.clone(),
                app_core::Download {
                    remote_dir: &remote_dir,
                    name: "remote.txt",
                    size: Some(15),
                    dest_dir: local.path().into(),
                    connection: "test-conn",
                },
                sink,
            )
            .unwrap();
        match wait_event(&mut rx).await {
            TransferEvent::Done { destination } => {
                assert_eq!(destination, local.path().join(expected).to_string_lossy());
                assert_eq!(std::fs::read(&destination).unwrap(), b"from the server");
            }
            other => panic!("{other:?}"),
        }
    }

    // Untrusted remote names cannot escape the destination directory.
    let (sink, _rx) = event_sink();
    assert!(
        transfers
            .start_download(
                sftp.clone(),
                app_core::Download {
                    remote_dir: &remote_dir,
                    name: "../escape.txt",
                    size: None,
                    dest_dir: local.path().into(),
                    connection: "test-conn",
                },
                sink,
            )
            .is_err()
    );

    // Upload keeps the name and refuses to overwrite.
    let up = local.path().join("upload.bin");
    std::fs::write(&up, vec![7u8; 300_000]).unwrap();
    let (sink, mut rx) = event_sink();
    transfers
        .start_upload(sftp.clone(), up.clone(), &remote_dir, "test-conn", sink)
        .unwrap();
    assert!(matches!(
        wait_event(&mut rx).await,
        TransferEvent::Done { .. }
    ));
    assert_eq!(
        std::fs::read(r.sshd.path("files").join("upload.bin"))
            .unwrap()
            .len(),
        300_000
    );
    let (sink, mut rx) = event_sink();
    transfers
        .start_upload(sftp.clone(), up, &remote_dir, "test-conn", sink)
        .unwrap();
    match wait_event(&mut rx).await {
        TransferEvent::Failed { message, .. } => {
            assert!(message.contains("already exists"), "{message}")
        }
        other => panic!("{other:?}"),
    }

    // Cancelling a large download leaves nothing behind.
    std::fs::write(
        r.sshd.path("files").join("big.bin"),
        vec![1u8; 20 * 1024 * 1024],
    )
    .unwrap();
    let (sink, mut rx) = event_sink();
    let tid = transfers
        .start_download(
            sftp.clone(),
            app_core::Download {
                remote_dir: &remote_dir,
                name: "big.bin",
                size: None,
                dest_dir: local.path().into(),
                connection: "test-conn",
            },
            sink,
        )
        .unwrap();
    assert!(transfers.cancel(tid));
    assert_eq!(wait_event(&mut rx).await, TransferEvent::Cancelled);
    assert!(!local.path().join("big.bin").exists());
    assert!(std::fs::read_dir(local.path()).unwrap().all(|e| {
        !e.unwrap()
            .file_name()
            .to_string_lossy()
            .contains("termalith-part")
    }));
    let start = Instant::now();
    while transfers.active_count() > 0 {
        assert!(start.elapsed() < Duration::from_secs(5));
        tokio::time::sleep(Duration::from_millis(10)).await;
    }

    // Every finished transfer was recorded (newest first), retries too.
    let h = history.transfer_history(50).unwrap();
    let outcomes: Vec<_> = h.iter().map(|r| (r.name.as_str(), r.outcome)).collect();
    use app_core::TransferOutcome as O;
    assert_eq!(
        outcomes,
        [
            ("big.bin", O::Cancelled),
            ("upload.bin", O::Failed),
            ("upload.bin", O::Done),
            ("remote.txt", O::Done),
            ("remote.txt", O::Done),
        ],
        "{h:?}"
    );
    assert!(h.iter().all(|r| r.connection == "test-conn"));
    assert!(
        h[3].local_path
            .as_deref()
            .is_some_and(|p| p.ends_with("remote (1).txt"))
    );

    // SFTP is not available on local terminals.
    let local_term = r
        .hub
        .open_local(
            &terminal_pty::default_shell().unwrap(),
            TerminalSize::new(80, 24).unwrap(),
            |_| true,
        )
        .unwrap();
    assert!(matches!(
        r.hub.sftp(local_term).await,
        Err(AppError::Invalid { .. })
    ));
    r.hub.close_all();
}

#[tokio::test(flavor = "multi_thread")]
async fn forgetting_a_changed_key_allows_a_fresh_prompt() {
    let Some(mut r) = rig() else { return };
    let impostor = protocol_ssh::PublicKey::from_openssh(
        "ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAIM2lES7/sb57Bd3YUeuSm4Hzfn0koMxFvyrAdqlrzQwa old",
    )
    .unwrap();
    r.known_hosts
        .add("127.0.0.1", r.sshd.port, &impostor)
        .unwrap();
    let rec = key_session(&r);
    let changed = r
        .connector
        .connect(ConnectRequest::Saved {
            id: rec.id.clone(),
            secret: PasswordInput::None,
            login_as: None,
        })
        .await;
    assert!(matches!(
        changed,
        Err(AppError::Ssh(protocol_ssh::SshError::HostKeyChanged { .. }))
    ));

    let removed = r
        .connector
        .forget_host_key("127.0.0.1", r.sshd.port)
        .unwrap();
    assert_eq!(removed.removed, 1);

    let c = r.connector.clone();
    let connecting = tokio::spawn(async move {
        c.connect(ConnectRequest::Saved {
            id: rec.id,
            secret: PasswordInput::None,
            login_as: None,
        })
        .await
    });
    let prompt = r.prompts.recv().await.unwrap();
    assert_eq!(prompt.fingerprint, host_fp(&r));
    r.broker
        .respond(prompt.request_id, HostKeyDecision::AcceptAndSave);
    connecting
        .await
        .unwrap()
        .expect("connect after re-trust")
        .session
        .disconnect()
        .await
        .unwrap();
}

#[tokio::test(flavor = "multi_thread")]
async fn agent_session_without_an_agent_explains_why() {
    let Some(r) = rig() else { return };
    let rec = r
        .connector
        .sessions
        .create(&SessionInput {
            name: "via agent".into(),
            host: "127.0.0.1".into(),
            port: r.sshd.port,
            username: r.sshd.user.clone(),
            auth: AuthMethod::Agent,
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
            legacy_ssh: false,
            telnet_login: false,
            implicit_tls: false,
            credential_id: None,
            serial: None,
            keepalive_seconds: None,
            direct: false,
        })
        .unwrap();
    // The rig's connector has `agent: None`.
    match r
        .connector
        .connect(ConnectRequest::Saved {
            id: rec.id,
            secret: PasswordInput::None,
            login_as: None,
        })
        .await
    {
        Err(AppError::Invalid { field, reason }) => {
            assert_eq!(field, "ssh-agent");
            assert!(reason.contains("SSH_AUTH_SOCK"), "{reason}");
        }
        other => panic!("expected an explanation, got {:?}", other.err()),
    }
}

/// A revoked key is refused without a question: directly, as a jump host,
/// and after the recorded key was removed.
#[tokio::test(flavor = "multi_thread")]
async fn a_revoked_host_key_is_refused_everywhere() {
    let Some(mut r) = rig() else { return };
    let bastion = key_session(&r);
    let mut behind = bastion.input.clone();
    behind.name = "behind bastion".into();
    behind.host = "localhost".into();
    behind.jump_via = Some(bastion.id.clone());
    let behind = r.connector.sessions.create(&behind).unwrap();
    std::fs::write(
        r.known_hosts.path(),
        format!(
            "@revoked [127.0.0.1]:{} {}",
            r.sshd.port,
            r.sshd.host_pub.trim()
        ),
    )
    .unwrap();
    let key = protocol_ssh::PublicKey::from_openssh(r.sshd.host_pub.trim()).unwrap();
    r.known_hosts.add("127.0.0.1", r.sshd.port, &key).unwrap();
    for id in [&bastion.id, &behind.id, &bastion.id] {
        let refused = r
            .connector
            .connect(ConnectRequest::Saved {
                id: id.clone(),
                secret: PasswordInput::None,
                login_as: None,
            })
            .await;
        assert!(
            matches!(
                refused,
                Err(AppError::Ssh(protocol_ssh::SshError::HostKeyRevoked { .. }))
            ),
            "got {:?}",
            refused.err()
        );
        r.connector
            .forget_host_key("127.0.0.1", r.sshd.port)
            .unwrap();
    }
    assert!(r.prompts.try_recv().is_err(), "nobody was asked");
}

#[tokio::test(flavor = "multi_thread")]
async fn saved_session_behind_a_jump_host() {
    let Some(mut r) = rig() else { return };
    let bastion = key_session(&r);
    let mut behind = SessionInput {
        name: "behind bastion".into(),
        host: "127.0.0.1".into(),
        port: r.sshd.port,
        username: r.sshd.user.clone(),
        auth: AuthMethod::KeyFile {
            path: r.sshd.user_key.clone(),
        },
        folder: None,
        jump_via: Some(bastion.id.clone()),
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
    };
    let target = r.connector.sessions.create(&behind).unwrap();

    // Answer every host-key prompt (the jump host first, then the target).
    let broker = r.broker.clone();
    let mut prompts = std::mem::replace(&mut r.prompts, mpsc::unbounded_channel().1);
    let answered = Arc::new(AtomicUsize::new(0));
    let a = answered.clone();
    let answering = tokio::spawn(async move {
        while let Some(p) = prompts.recv().await {
            a.fetch_add(1, Ordering::SeqCst);
            broker.respond(p.request_id, HostKeyDecision::AcceptAndSave);
        }
    });

    let connected = r
        .connector
        .connect(ConnectRequest::Saved {
            id: target.id.clone(),
            secret: PasswordInput::None,
            login_as: None,
        })
        .await
        .unwrap_or_else(|e| panic!("connect via jump: {e}\n{}", r.sshd.log()));
    let out = connected
        .session
        .exec("printf hello-through-bastion")
        .await
        .unwrap();
    assert_eq!(out.stdout, b"hello-through-bastion");
    // Same server for both hops: the key is trusted after the first prompt.
    assert_eq!(answered.load(Ordering::SeqCst), 1);
    connected.session.disconnect().await.unwrap();
    answering.abort();

    // A password jump host without a saved password is explained.
    let pw_bastion = r
        .connector
        .sessions
        .create(&SessionInput {
            name: "pw bastion".into(),
            host: "127.0.0.1".into(),
            port: r.sshd.port,
            username: r.sshd.user.clone(),
            auth: AuthMethod::Password,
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
            legacy_ssh: false,
            telnet_login: false,
            implicit_tls: false,
            credential_id: None,
            serial: None,
            keepalive_seconds: None,
            direct: false,
        })
        .unwrap();
    behind.jump_via = Some(pw_bastion.id);
    r.connector.sessions.update(&target.id, &behind).unwrap();
    match r
        .connector
        .connect(ConnectRequest::Saved {
            id: target.id,
            secret: PasswordInput::None,
            login_as: None,
        })
        .await
    {
        Err(AppError::Invalid { field, reason }) => {
            assert_eq!(field, "jump host");
            assert!(reason.contains("pw bastion"), "{reason}");
        }
        other => panic!("expected jump host explanation, got {:?}", other.err()),
    }
}

#[cfg(unix)]
#[tokio::test(flavor = "multi_thread")]
async fn split_panes_share_one_connection() {
    let Some(r) = rig() else { return };
    let session = trusted_connection(&r).await;
    let probe = Arc::clone(&session);
    let size = TerminalSize::new(80, 24).unwrap();
    let (sink_a, (out_a, _, _)) = collector();
    let a = r.hub.open_ssh(session, size, sink_a).await.unwrap();
    let (sink_b, (out_b, _, exited_b)) = collector();
    let b = r.hub.open_ssh_sibling(a, size, sink_b).await.unwrap();
    assert_eq!(r.hub.connection_users(a).unwrap(), 2);
    // File browser state is per connection, not per pane.
    assert!(Arc::ptr_eq(
        &r.hub.sftp(a).await.unwrap(),
        &r.hub.sftp(b).await.unwrap()
    ));

    // Independent shells.
    r.hub.write(a, b"echo pane-a-$((1+1))\n").await.unwrap();
    r.hub.write(b, b"echo pane-b-$((2+2))\n").await.unwrap();
    wait_for(&out_a, "pane-a-2").await;
    wait_for(&out_b, "pane-b-4").await;
    assert!(!String::from_utf8_lossy(&out_a.lock().unwrap()).contains("pane-b-4"));

    // Closing one pane keeps the connection for the other.
    r.hub.close(a).await.unwrap();
    assert_eq!(r.hub.connection_users(b).unwrap(), 1);
    r.hub.write(b, b"echo still-$((3+3))\n").await.unwrap();
    wait_for(&out_b, "still-6").await;
    assert_eq!(probe.exec("printf alive").await.unwrap().stdout, b"alive");

    // The last pane ending disconnects the connection.
    r.hub.write(b, b"exit\n").await.unwrap();
    exited_b
        .recv_timeout(Duration::from_secs(10))
        .expect("Exited");
    let start = Instant::now();
    while probe.exec("true").await.is_ok() {
        assert!(
            start.elapsed() < Duration::from_secs(5),
            "connection was not closed"
        );
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    assert!(r.hub.is_empty());
}

/// A reconnected tab: its tunnel ends with the old terminal and starts at
/// once on the new connection, on the same port, although it was in use.
#[tokio::test(flavor = "multi_thread")]
async fn a_tunnel_starts_again_on_its_port_after_a_reconnect() {
    use app_core::{TunnelKind, TunnelSpec, Tunnels};
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    let Some(r) = rig() else { return };
    let echo = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let remote_port = echo.local_addr().unwrap().port();
    tokio::spawn(async move {
        while let Ok((mut s, _)) = echo.accept().await {
            tokio::spawn(async move {
                let (mut rd, mut wr) = s.split();
                let _ = tokio::io::copy(&mut rd, &mut wr).await;
            });
        }
    });
    let tunnels = Tunnels::default();
    let mut local_port = 0;
    let mut clients = Vec::new();
    for _ in 0..4 {
        let session = trusted_connection(&r).await;
        let (sink, _c) = collector();
        let size = TerminalSize::new(80, 24).unwrap();
        let term = r.hub.open_ssh(session, size, sink).await.unwrap();
        for old in tunnels.list(None) {
            assert_eq!(tunnels.stop_for_terminal(old.terminal_id), 1);
        }
        let kind = TunnelKind::Local {
            remote_host: "127.0.0.1".into(),
            remote_port,
        };
        let spec = TunnelSpec {
            kind,
            local_port,
            allow_remote_clients: false,
        };
        let info = tunnels.start(&r.hub, term, spec).await.unwrap();
        let addr: std::net::SocketAddr = info.local_address.parse().unwrap();
        assert!(local_port == 0 || local_port == addr.port());
        local_port = addr.port();
        let mut c = tokio::net::TcpStream::connect(addr).await.unwrap();
        c.write_all(b"again").await.unwrap();
        let mut buf = [0u8; 5];
        c.read_exact(&mut buf).await.unwrap();
        assert_eq!(&buf, b"again");
        clients.push(c);
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn tunnels_on_a_terminal_connection() {
    use app_core::{TunnelKind, TunnelSpec, Tunnels};
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    let Some(r) = rig() else { return };
    let session = trusted_connection(&r).await;
    let (sink, _c) = collector();
    let term = r
        .hub
        .open_ssh(session, TerminalSize::new(80, 24).unwrap(), sink)
        .await
        .unwrap();

    let echo = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let echo_port = echo.local_addr().unwrap().port();
    tokio::spawn(async move {
        while let Ok((mut s, _)) = echo.accept().await {
            tokio::spawn(async move {
                let (mut rd, mut wr) = s.split();
                let _ = tokio::io::copy(&mut rd, &mut wr).await;
            });
        }
    });

    let tunnels = Tunnels::default();
    let info = tunnels
        .start(
            &r.hub,
            term,
            TunnelSpec {
                kind: TunnelKind::Local {
                    remote_host: "127.0.0.1".into(),
                    remote_port: echo_port,
                },
                local_port: 0,
                allow_remote_clients: false,
            },
        )
        .await
        .unwrap();
    assert!(!info.exposed);
    let mut c = tokio::net::TcpStream::connect(&info.local_address)
        .await
        .unwrap();
    c.write_all(b"tunnel ok").await.unwrap();
    let mut buf = [0u8; 9];
    c.read_exact(&mut buf).await.unwrap();
    assert_eq!(&buf, b"tunnel ok");
    assert_eq!(tunnels.list(Some(term)).len(), 1);
    assert_eq!(tunnels.list(Some(term + 999)).len(), 0);

    // Same local port twice is reported clearly.
    let port = info
        .local_address
        .rsplit(':')
        .next()
        .unwrap()
        .parse::<u16>()
        .unwrap();
    let dup = tunnels
        .start(
            &r.hub,
            term,
            TunnelSpec {
                kind: TunnelKind::Socks,
                local_port: port,
                allow_remote_clients: false,
            },
        )
        .await;
    assert!(
        matches!(
            dup,
            Err(AppError::Invalid {
                field: "local port",
                ..
            })
        ),
        "got {:?}",
        dup.err()
    );

    // Tunnels need an SSH terminal.
    let local = r
        .hub
        .open_local(
            &terminal_pty::default_shell().unwrap(),
            TerminalSize::new(80, 24).unwrap(),
            |_| true,
        )
        .unwrap();
    assert!(
        tunnels
            .start(
                &r.hub,
                local,
                TunnelSpec {
                    kind: TunnelKind::Socks,
                    local_port: 0,
                    allow_remote_clients: false
                }
            )
            .await
            .is_err()
    );

    assert_eq!(tunnels.stop_for_terminal(term), 1);
    assert!(tunnels.list(None).is_empty());
    r.hub.close_all();
}

#[tokio::test(flavor = "multi_thread")]
async fn remote_tunnel_through_the_manager() {
    use app_core::{TunnelKind, TunnelSpec, Tunnels};
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    let Some(r) = rig() else { return };
    let session = trusted_connection(&r).await;
    let (sink, _c) = collector();
    let term = r
        .hub
        .open_ssh(session, TerminalSize::new(80, 24).unwrap(), sink)
        .await
        .unwrap();
    let echo = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let echo_port = echo.local_addr().unwrap().port();
    tokio::spawn(async move {
        while let Ok((mut s, _)) = echo.accept().await {
            tokio::spawn(async move {
                let (mut rd, mut wr) = s.split();
                let _ = tokio::io::copy(&mut rd, &mut wr).await;
            });
        }
    });
    let tunnels = Tunnels::default();
    let info = tunnels
        .start(
            &r.hub,
            term,
            TunnelSpec {
                kind: TunnelKind::Remote {
                    target_host: "127.0.0.1".into(),
                    target_port: echo_port,
                },
                local_port: 0,
                allow_remote_clients: false,
            },
        )
        .await
        .unwrap();
    assert!(
        info.local_address.starts_with("server:127.0.0.1:"),
        "{}",
        info.local_address
    );
    assert!(!info.exposed);
    let port: u16 = info
        .local_address
        .rsplit(':')
        .next()
        .unwrap()
        .parse()
        .unwrap();
    let mut c = tokio::net::TcpStream::connect(("127.0.0.1", port))
        .await
        .unwrap();
    c.write_all(b"R ok").await.unwrap();
    let mut buf = [0u8; 4];
    c.read_exact(&mut buf).await.unwrap();
    assert_eq!(&buf, b"R ok");
    assert!(tunnels.stop(info.id));
    r.hub.close_all();
}

#[tokio::test(flavor = "multi_thread")]
async fn public_key_is_installed_once_with_safe_permissions() {
    use app_core::{KeyInstall, install_public_key};
    let Some(r) = rig() else { return };
    let session = trusted_connection(&r).await;
    let (sink, _c) = collector();
    let id = r
        .hub
        .open_ssh(session, TerminalSize::new(80, 24).unwrap(), sink)
        .await
        .unwrap();
    let sftp = r.hub.sftp(id).await.unwrap();
    // A stand-in home under the test server's directory (never the real ~).
    std::fs::create_dir_all(r.sshd.path("home")).unwrap();
    let home = r.sshd.remote("home");
    let keys = tempfile::tempdir().unwrap();
    let k = protocol_ssh::generate_ed25519(keys.path(), "id_test", "tester", None).unwrap();
    let line = std::fs::read_to_string(&k.public_path).unwrap();

    let first = install_public_key(&sftp, &home, &line).await.unwrap();
    assert!(matches!(first, KeyInstall::Added { .. }), "{first:?}");
    let ak = r.sshd.path("home").join(".ssh").join("authorized_keys");
    assert_eq!(std::fs::read_to_string(&ak).unwrap(), line);
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = |p: &std::path::Path| std::fs::metadata(p).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode(&ak), 0o600);
        assert_eq!(mode(ak.parent().unwrap()), 0o700);
    }
    assert!(matches!(
        install_public_key(&sftp, &home, &line).await.unwrap(),
        KeyInstall::AlreadyPresent { .. }
    ));

    // Existing content without a trailing newline is kept.
    let other = protocol_ssh::generate_ed25519(keys.path(), "id_other", "", None).unwrap();
    std::fs::write(&ak, "# managed by hand").unwrap();
    let other_line = std::fs::read_to_string(&other.public_path).unwrap();
    install_public_key(&sftp, &home, &other_line).await.unwrap();
    assert_eq!(
        std::fs::read_to_string(&ak).unwrap(),
        format!("# managed by hand\n{other_line}")
    );
    assert!(install_public_key(&sftp, &home, "not a key").await.is_err());
}

#[tokio::test(flavor = "multi_thread")]
async fn telnet_through_an_ssh_jump_host() {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    let Some(r) = rig() else { return };
    let session = trusted_connection(&r).await;
    // A "device" reachable from the SSH server.
    let device = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = device.local_addr().unwrap().port();
    let server = tokio::spawn(async move {
        let (mut s, _) = device.accept().await.unwrap();
        s.write_all(b"Switch> ").await.unwrap();
        let mut buf = [0u8; 6];
        s.read_exact(&mut buf).await.unwrap();
        assert_eq!(&buf, b"show\r\n");
        s.write_all(b"ok\r\n").await.unwrap();
    });
    let (tx, mut rx) = mpsc::unbounded_channel::<TerminalEvent>();
    let id = r
        .hub
        .open_telnet(
            "127.0.0.1",
            port,
            Some(session),
            None,
            TerminalSize::new(80, 24).unwrap(),
            None,
            move |ev: TerminalEvent| tx.send(ev).is_ok(),
        )
        .await
        .unwrap();
    let mut text = Vec::new();
    let mut typed = false;
    while let Some(TerminalEvent::Output(b)) =
        tokio::time::timeout(Duration::from_secs(10), rx.recv())
            .await
            .expect("telnet output")
    {
        r.hub.ack(id, b.len()).ok();
        text.extend_from_slice(&b);
        if !typed && text.ends_with(b"Switch> ") {
            typed = true;
            r.hub.write(id, b"show\r").await.unwrap();
        }
    }
    server.await.unwrap();
    assert_eq!(String::from_utf8_lossy(&text), "Switch> ok\r\n");
}

#[tokio::test(flavor = "multi_thread")]
async fn file_browser_without_a_shell_and_a_shell_on_its_connection() {
    let Some(r) = rig() else { return };
    let session = trusted_connection(&r).await;
    let files = r.hub.open_files(session);
    assert!(r.hub.is_ssh(files).unwrap());
    std::fs::write(r.sshd.path("only-files.txt"), b"x").unwrap();
    let sftp = r.hub.sftp(files).await.unwrap();
    let names: Vec<String> = sftp
        .list(&r.sshd.remote(""))
        .await
        .unwrap()
        .into_iter()
        .map(|e| e.name)
        .collect();
    assert!(names.iter().any(|n| n == "only-files.txt"), "{names:?}");
    // No terminal operations on a file browser.
    assert!(r.hub.write(files, b"ls\r").await.is_err());

    // A shell on the same connection (no second login).
    let (sink, out) = collector();
    let shell = r
        .hub
        .open_ssh_sibling(files, TerminalSize::new(80, 24).unwrap(), sink)
        .await
        .unwrap();
    assert_eq!(r.hub.connection_users(files).unwrap(), 2);
    // From now on uploads must leave room for typing: a new SFTP channel.
    let after = r.hub.sftp(files).await.unwrap();
    assert!(!Arc::ptr_eq(&sftp, &after));
    assert!(!after.list(&r.sshd.remote("")).await.unwrap().is_empty());
    // Output the shell computes (not just the echoed input).
    let (cmd, expect): (&[u8], &str) = if cfg!(windows) {
        (b"set /a 6*7+1000\r", "1042")
    } else {
        (b"echo files-$((40+2))\r", "files-42")
    };
    r.hub.write(shell, cmd).await.unwrap();
    let deadline = Instant::now() + Duration::from_secs(10);
    while !String::from_utf8_lossy(&out.0.lock().unwrap()).contains(expect) {
        assert!(Instant::now() < deadline, "no shell output");
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    // Closing the browser keeps the shell's connection alive.
    r.hub.close(files).await.unwrap();
    assert_eq!(r.hub.connection_users(shell).unwrap(), 1);
    r.hub.close(shell).await.unwrap();
}

#[tokio::test(flavor = "multi_thread")]
async fn missing_user_name_is_asked_and_kept_on_request() {
    let Some(mut r) = rig() else { return };
    let rec = key_session(&r);
    let mut input = rec.input.clone();
    input.username = String::new();
    r.connector.sessions.update(&rec.id, &input).unwrap();

    let res = r
        .connector
        .connect(ConnectRequest::Saved {
            id: rec.id.clone(),
            secret: PasswordInput::None,
            login_as: None,
        })
        .await;
    assert!(matches!(res, Err(AppError::UsernameRequired)));

    // "Connect as…" once: works, the session keeps no user name.
    let c = r.connector.clone();
    let (id, user) = (rec.id.clone(), r.sshd.user.clone());
    let connecting = tokio::spawn(async move {
        c.connect(ConnectRequest::Saved {
            id,
            secret: PasswordInput::None,
            login_as: Some(LoginAs {
                username: user,
                remember: false,
            }),
        })
        .await
    });
    let prompt = r.prompts.recv().await.unwrap();
    r.broker
        .respond(prompt.request_id, HostKeyDecision::AcceptAndSave);
    let once = connecting.await.unwrap().expect("connected as typed user");
    once.session.disconnect().await.unwrap();
    assert_eq!(
        r.connector.sessions.get(&rec.id).unwrap().input.username,
        ""
    );

    // Remembered: saved on the session after the login.
    let kept = r
        .connector
        .connect(ConnectRequest::Saved {
            id: rec.id.clone(),
            secret: PasswordInput::None,
            login_as: Some(LoginAs {
                username: r.sshd.user.clone(),
                remember: true,
            }),
        })
        .await
        .expect("connected");
    kept.session.disconnect().await.unwrap();
    assert_eq!(
        r.connector.sessions.get(&rec.id).unwrap().input.username,
        r.sshd.user
    );

    // A wrong user fails and changes nothing.
    let res = r
        .connector
        .connect(ConnectRequest::Saved {
            id: rec.id.clone(),
            secret: PasswordInput::None,
            login_as: Some(LoginAs {
                username: "nobody-here".into(),
                remember: true,
            }),
        })
        .await;
    assert!(res.is_err());
    assert_eq!(
        r.connector.sessions.get(&rec.id).unwrap().input.username,
        r.sshd.user
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn shared_credential_supplies_user_and_password() {
    let Some(mut r) = rig() else { return };
    let rec = key_session(&r);
    let (cid, cref) = r
        .connector
        .sessions
        .create_credential("lab", &r.sshd.user)
        .unwrap();
    let mut input = rec.input.clone();
    input.username = "someone-else".into();
    input.credential_id = Some(cid.clone());
    r.connector.sessions.update(&rec.id, &input).unwrap();

    let c = r.connector.clone();
    let id = rec.id.clone();
    let connecting = tokio::spawn(async move {
        c.connect(ConnectRequest::Saved {
            id,
            secret: PasswordInput::None,
            login_as: None,
        })
        .await
    });
    let prompt = r.prompts.recv().await.unwrap();
    r.broker
        .respond(prompt.request_id, HostKeyDecision::AcceptAndSave);
    let ok = connecting.await.unwrap().expect("credential user logs in");
    ok.session.disconnect().await.unwrap();

    // A password saved after a login goes to the credential, for every
    // session that uses it.
    let typed = zeroize::Zeroizing::new(format!("p-{}", std::process::id()));
    assert!(
        r.connector
            .remember(&rec.id, Some(cref.clone()), Some(typed.clone()), true)
            .await
            .is_none()
    );
    let list = r.connector.sessions.list_credentials().unwrap();
    assert!(list[0].has_password);
    assert_eq!(
        r.connector
            .saved_secret(Some(cref.clone()))
            .await
            .map(|s| s.to_string()),
        Some(typed.to_string())
    );
    assert!(!r.connector.sessions.get(&rec.id).unwrap().has_saved_secret);

    r.connector.delete_credential(&cid).await.unwrap();
    assert_eq!(r.connector.saved_secret(Some(cref)).await, None);
    assert_eq!(
        r.connector
            .sessions
            .get(&rec.id)
            .unwrap()
            .input
            .credential_id,
        None
    );
}

/// "Connect as…" with "Save as this session's user name" on a session with
/// a shared credential: the session logs in on its own from then on.
#[tokio::test(flavor = "multi_thread")]
async fn keeping_another_user_leaves_the_shared_credential_alone() {
    let Some(mut r) = rig() else { return };
    let rec = key_session(&r);
    let (cid, cref) = r
        .connector
        .sessions
        .create_credential("lab", "someone-else")
        .unwrap();
    let shared = format!("p-{}", std::process::id());
    r.connector
        .set_credential_password(&cid, Some(zeroize::Zeroizing::new(shared.clone())))
        .await
        .unwrap();
    let mut input = rec.input.clone();
    input.credential_id = Some(cid.clone());
    r.connector.sessions.update(&rec.id, &input).unwrap();

    let c = r.connector.clone();
    let (id, user) = (rec.id.clone(), r.sshd.user.clone());
    let connecting = tokio::spawn(async move {
        c.connect(ConnectRequest::Saved {
            id,
            secret: PasswordInput::None,
            login_as: Some(LoginAs {
                username: user,
                remember: true,
            }),
        })
        .await
    });
    let prompt = r.prompts.recv().await.unwrap();
    r.broker
        .respond(prompt.request_id, HostKeyDecision::AcceptAndSave);
    let ok = connecting
        .await
        .unwrap()
        .expect("logs in as the typed user");
    assert_eq!(ok.save_error, None);
    ok.session.disconnect().await.unwrap();

    let kept = r.connector.sessions.get_for_connect(&rec.id).unwrap();
    assert_eq!(
        kept.input.username, r.sshd.user,
        "the typed name counts now"
    );
    assert_eq!(kept.input.credential_id, None);
    let saved = r.connector.saved_secret(Some(cref)).await;
    assert_eq!(saved.map(|s| s.to_string()), Some(shared));
}
