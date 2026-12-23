//! Measurements, not checks: run by hand with
//! `cargo test -p app-core --test perf -- --ignored --nocapture --test-threads 1`.
//! They need the local OpenSSH server (see `test-sshd`) and print numbers.
#![cfg(unix)]

use std::net::SocketAddr;
use std::path::Path;
use std::sync::Arc;
use std::time::{Duration, Instant};

use app_core::{Download, SessionStore, TerminalHub, TransferEvent, Transfers};
use protocol_ssh::{
    Auth, CancellationToken, ConnectOptions, FileKnownHosts, KnownHostsStore, PublicKey,
    RejectUnknown, SftpClient, SshSession, Target, TransferOptions,
};
use terminal_pty::{TerminalEvent, TerminalSize};
use test_sshd::{SshdConfig, TestSshd};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::mpsc;

/// A network between client and server: each byte arrives `delay` after it
/// was sent (a delay line, so many can be under way at once), at most
/// `rate` bytes per second in each direction. Like a router, a slow link
/// queues a quarter of a second of data; the rest waits at the sender.
#[derive(Clone, Copy)]
struct Link {
    delay: Duration,
    rate: Option<f64>,
}

const fn link(delay_ms: u64, rate: Option<f64>) -> Link {
    Link {
        delay: Duration::from_millis(delay_ms),
        rate,
    }
}

async fn pump(
    mut from: tokio::net::tcp::OwnedReadHalf,
    mut to: tokio::net::tcp::OwnedWriteHalf,
    link: Link,
) {
    let (tx, mut rx) = mpsc::unbounded_channel::<(tokio::time::Instant, Vec<u8>)>();
    tokio::spawn(async move {
        let mut free_at = tokio::time::Instant::now();
        let mut buf = vec![0u8; 16 * 1024];
        while let Ok(n) = from.read(&mut buf).await {
            if n == 0 {
                break;
            }
            let now = tokio::time::Instant::now();
            free_at = free_at.max(now);
            if let Some(rate) = link.rate {
                free_at += Duration::from_secs_f64(n as f64 / rate);
            }
            if tx.send((free_at + link.delay, buf[..n].to_vec())).is_err() {
                break;
            }
            tokio::time::sleep_until(free_at - Duration::from_millis(250)).await;
        }
    });
    while let Some((at, data)) = rx.recv().await {
        tokio::time::sleep_until(at).await;
        if to.write_all(&data).await.is_err() {
            break;
        }
    }
}

/// Listens on a free port and carries connections to `port` over `link`.
async fn network(port: u16, link: Link) -> SocketAddr {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move {
        while let Ok((client, _)) = listener.accept().await {
            let server = TcpStream::connect(("127.0.0.1", port)).await.unwrap();
            let _ = client.set_nodelay(true);
            let _ = server.set_nodelay(true);
            let (cr, cw) = client.into_split();
            let (sr, sw) = server.into_split();
            tokio::spawn(pump(cr, sw, link));
            tokio::spawn(pump(sr, cw, link));
        }
    });
    addr
}

async fn connect(s: &TestSshd, link: Link) -> SshSession {
    let addr = network(s.port, link).await;
    let known = Arc::new(FileKnownHosts::new(
        s.path(&format!("known_{}", addr.port())),
    ));
    let key = PublicKey::from_openssh(s.host_pub.trim()).unwrap();
    known.add("127.0.0.1", addr.port(), &key).unwrap();
    SshSession::connect(
        &Target {
            host: "127.0.0.1".into(),
            port: addr.port(),
            user: s.user.clone(),
        },
        &Auth::KeyFile {
            path: s.user_key.clone(),
            passphrase: None,
        },
        &ConnectOptions::new(known, Arc::new(RejectUnknown)),
    )
    .await
    .unwrap()
}

fn test_file(path: &Path, len: usize) {
    let data: Vec<u8> = (0..len).map(|i| (i * 31 + i / 251) as u8).collect();
    std::fs::write(path, data).unwrap();
}

fn mib_s(bytes: u64, t: Duration) -> f64 {
    bytes as f64 / 1048576.0 / t.as_secs_f64()
}

async fn up(sftp: &SftpClient, local: &Path, remote: &str) -> Result<(u64, Duration), String> {
    let t = Instant::now();
    sftp.upload(
        local,
        remote,
        TransferOptions {
            overwrite: true,
            ..Default::default()
        },
        &CancellationToken::new(),
        |_| {},
    )
    .await
    .map(|n| (n, t.elapsed()))
    .map_err(|e| format!("{e} after {:.1?}", t.elapsed()))
}

async fn down(sftp: &SftpClient, remote: &str, local: &Path) -> Result<(u64, Duration), String> {
    let t = Instant::now();
    sftp.download(
        remote,
        local,
        TransferOptions {
            overwrite: true,
            ..Default::default()
        },
        &CancellationToken::new(),
        |_| {},
    )
    .await
    .map(|n| (n, t.elapsed()))
    .map_err(|e| format!("{e} after {:.1?}", t.elapsed()))
}

fn show(what: &str, r: Result<(u64, Duration), String>) {
    match r {
        Ok((n, t)) => println!("{what}: {:.1} MiB/s ({t:.2?})", mib_s(n, t)),
        Err(e) => println!("{what}: FAILED: {e}"),
    }
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "a measurement; prints numbers"]
async fn sftp_over_distance() {
    let Some(s) = test_sshd::start(SshdConfig::default()) else {
        return;
    };
    let len = 48 * 1024 * 1024;
    let src = s.path("src.bin");
    test_file(&src, len);
    for ms in [0, 25, 75] {
        let session = connect(&s, link(ms, None)).await;
        let sftp = session.sftp().await.unwrap();
        show(
            &format!("upload, RTT {} ms", ms * 2),
            up(&sftp, &src, &s.remote("up.bin")).await,
        );
        show(
            &format!("download, RTT {} ms", ms * 2),
            down(&sftp, &s.remote("src.bin"), &s.path("down.bin")).await,
        );
    }
    assert_eq!(
        std::fs::read(s.path("up.bin")).unwrap(),
        std::fs::read(&src).unwrap()
    );
    assert_eq!(
        std::fs::read(s.path("down.bin")).unwrap(),
        std::fs::read(&src).unwrap()
    );
}

/// A slow line must make transfers slow, not make them fail.
#[tokio::test(flavor = "multi_thread")]
#[ignore = "takes about a minute"]
async fn sftp_on_a_slow_line() {
    let Some(s) = test_sshd::start(SshdConfig::default()) else {
        return;
    };
    let src = s.path("src.bin");
    let rate = 200.0 * 1024.0;
    test_file(&src, 5 * 1024 * 1024);
    let session = connect(&s, link(25, Some(rate))).await;
    let sftp = session.sftp().await.unwrap();
    let d = down(&sftp, &s.remote("src.bin"), &s.path("down.bin")).await;
    show("download at 200 KiB/s", d.clone());
    // Three uploads sharing 100 KiB/s.
    let session = connect(&s, link(25, Some(rate / 2.0))).await;
    let sftp = session.sftp().await.unwrap();
    test_file(&s.path("small.bin"), 1024 * 1024);
    let (small, a, b, c) = (
        s.path("small.bin"),
        s.remote("u1"),
        s.remote("u2"),
        s.remote("u3"),
    );
    let (a, b, c) = tokio::join!(
        up(&sftp, &small, &a),
        up(&sftp, &small, &b),
        up(&sftp, &small, &c)
    );
    show("upload 1 of 3 at 100 KiB/s", a.clone());
    show("upload 2 of 3", b.clone());
    show("upload 3 of 3", c.clone());
    for r in [d, a, b, c] {
        r.unwrap();
    }
}

/// How long a key's echo takes while the file browser uploads over the same
/// connection: everything the upload has queued goes first.
#[tokio::test(flavor = "multi_thread")]
#[ignore = "a measurement; prints numbers"]
async fn typing_during_an_upload() {
    let Some(s) = test_sshd::start(SshdConfig::default()) else {
        return;
    };
    for mib in [1.0, 4.0] {
        let session = connect(&s, link(25, Some(mib * 1048576.0))).await;
        let mut shell = session.open_shell(80, 24).await.unwrap();
        // After the shell: this one leaves room for typing.
        let sftp = Arc::new(session.sftp().await.unwrap());
        shell.write(b"stty -echo; exec cat\n").await.unwrap();
        tokio::time::sleep(Duration::from_secs(3)).await;
        while tokio::time::timeout(Duration::from_millis(300), shell.next_event())
            .await
            .is_ok()
        {}
        let src = s.path("up.src");
        test_file(&src, (mib * 12.0) as usize * 1024 * 1024);
        let remote = s.remote("typing.bin");
        let upload = tokio::spawn(async move { up(&sftp, &src, &remote).await });
        tokio::time::sleep(Duration::from_secs(3)).await;
        let mut waits = Vec::new();
        for i in 0..5 {
            let t = Instant::now();
            shell.write(format!("k{i}\n").as_bytes()).await.unwrap();
            shell.next_event().await;
            waits.push(t.elapsed().as_millis());
            tokio::time::sleep(Duration::from_millis(200)).await;
        }
        let still = !upload.is_finished();
        waits.sort_unstable();
        println!("echo during an upload at {mib} MiB/s: {waits:?} ms (uploading: {still})");
        show("  that upload", upload.await.unwrap());
    }
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "a measurement; prints numbers"]
async fn folder_with_many_small_files() {
    let Some(s) = test_sshd::start(SshdConfig::default()) else {
        return;
    };
    const FILES: usize = 100;
    let src = s.path("many");
    std::fs::create_dir(&src).unwrap();
    for i in 0..FILES {
        test_file(&src.join(format!("f{i:03}")), 2000);
    }
    let session = connect(&s, link(25, None)).await;
    let hub = TerminalHub::with_default_flow();
    let id = hub.open_files(Arc::new(session));
    let files = hub.files(id).await.unwrap();
    let transfers = Arc::new(Transfers::default());
    let dest = tempfile::tempdir().unwrap();
    let wait = |mut rx: mpsc::UnboundedReceiver<TransferEvent>| async move {
        loop {
            match rx.recv().await.unwrap() {
                TransferEvent::Done { destination } => return destination,
                TransferEvent::Failed { message, .. } => panic!("{message}"),
                _ => {}
            }
        }
    };
    let (tx, rx) = mpsc::unbounded_channel();
    let t = Instant::now();
    transfers
        .start_folder_download(
            files.clone(),
            Download {
                remote_dir: &s.remote(""),
                name: "many",
                size: None,
                dest_dir: dest.path().to_owned(),
                connection: "t",
            },
            move |e| {
                let _ = tx.send(e);
            },
        )
        .unwrap();
    let got = wait(rx).await;
    println!(
        "download folder, {FILES} files, RTT 50 ms: {:.2?}",
        t.elapsed()
    );
    assert_eq!(std::fs::read_dir(&got).unwrap().count(), FILES);
    std::fs::create_dir(s.path("into")).unwrap();
    let (tx, rx) = mpsc::unbounded_channel();
    let t = Instant::now();
    transfers
        .start_upload(files, src, &s.remote("into"), "t", move |e| {
            let _ = tx.send(e);
        })
        .unwrap();
    wait(rx).await;
    println!(
        "upload folder, {FILES} files, RTT 50 ms: {:.2?}",
        t.elapsed()
    );
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "a measurement; prints numbers"]
async fn ssh_output_events() {
    let Some(s) = test_sshd::start(SshdConfig::default()) else {
        return;
    };
    let session = connect(&s, link(0, None)).await;
    let hub = Arc::new(TerminalHub::with_default_flow());
    let (tx, mut rx) = mpsc::unbounded_channel::<Option<usize>>();
    let id = hub
        .open_ssh(
            Arc::new(session),
            TerminalSize::new(120, 40).unwrap(),
            move |e| {
                tx.send(match e {
                    TerminalEvent::Output(b) => Some(b.len()),
                    TerminalEvent::Exited(_) => None,
                })
                .is_ok()
            },
        )
        .await
        .unwrap();
    let t = Instant::now();
    hub.write(id, b"seq 1 1000000; exit\n").await.unwrap();
    let (mut events, mut bytes) = (0usize, 0usize);
    while let Some(Some(n)) = rx.recv().await {
        events += 1;
        bytes += n;
        let _ = hub.ack(id, n);
    }
    println!(
        "ssh output: {bytes} bytes in {events} events ({} bytes each) in {:.2?}",
        bytes / events.max(1),
        t.elapsed()
    );
}

/// An OpenSSH config with `n` hosts, every tenth one behind a jump host.
fn ssh_config(n: usize) -> String {
    (0..n)
        .map(|i| {
            let jump = if i % 10 == 1 {
                format!(" ProxyJump host{}\n", i - 1)
            } else {
                String::new()
            };
            format!(
                "Host host{i}\n HostName 10.0.{}.{}\n{jump}",
                i / 250,
                i % 250
            )
        })
        .collect()
}

#[test]
#[ignore = "a measurement; prints numbers"]
fn session_import_and_single_writes() {
    let dir = tempfile::tempdir().unwrap();
    let store = SessionStore::open(&dir.path().join("a.db")).unwrap();
    let t = Instant::now();
    let c = app_core::parse_ssh_config(&ssh_config(3000), Path::new("/home/me"), "me");
    println!("parse 3000 hosts: {:.2?}", t.elapsed());
    let t = Instant::now();
    let r = app_core::import_candidates(&store, &c, &[]).unwrap();
    println!("import_candidates, 3000 new: {:.2?}", t.elapsed());
    assert_eq!((r.created.len(), r.unresolved_jumps.len()), (3000, 0));
    let t = Instant::now();
    let r = app_core::import_candidates(&store, &c, &[]).unwrap();
    println!("import_candidates, 3000 known: {:.2?}", t.elapsed());
    assert_eq!(r.skipped.len(), 3000);
    let t = Instant::now();
    let json = app_core::export_sessions(&store).unwrap();
    println!("export 3000: {:.2?}", t.elapsed());
    let other = SessionStore::open(&dir.path().join("b.db")).unwrap();
    let t = Instant::now();
    let r = app_core::import_sessions(&other, &json).unwrap();
    println!("import_sessions, 3000 new: {:.2?}", t.elapsed());
    assert_eq!((r.created.len(), r.unresolved_jumps.len()), (3000, 0));
    let t = Instant::now();
    let all = other.list().unwrap();
    println!("list 3000: {:.2?}", t.elapsed());
    let t = Instant::now();
    for s in all.iter().take(200) {
        other.set_favorite(&s.id, true).unwrap();
    }
    println!("one single write: {:.2?}", t.elapsed() / 200);
    let t = Instant::now();
    for s in all.iter().take(1000) {
        other.get(&s.id).unwrap();
    }
    println!("one get: {:.2?}", t.elapsed() / 1000);
    let t = Instant::now();
    drop(other);
    let again = SessionStore::open(&dir.path().join("b.db")).unwrap();
    println!("open: {:.2?}", t.elapsed());
    drop(again);
}
