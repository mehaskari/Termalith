//! What a hostile or broken client sends, over raw sockets: DNS rebinding,
//! password guessing, uploaded pages and stray TFTP packets.

use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use base64::Engine;
use local_servers::{Activity, Running, ServerConfig, ServerKind, start};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpStream, UdpSocket};

type Log = Arc<Mutex<Vec<Activity>>>;

async fn server(
    kind: ServerKind,
    uploads: bool,
    login: Option<(String, String)>,
) -> (tempfile::TempDir, Running, Log) {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("small.txt"), b"hello\n").unwrap();
    std::fs::write(dir.path().join("page.html"), b"<script>1</script>").unwrap();
    let log: Log = Arc::default();
    let l = Arc::clone(&log);
    let running = start(
        kind,
        ServerConfig {
            root: dir.path().to_path_buf(),
            bind: IpAddr::V4(Ipv4Addr::LOCALHOST),
            port: 0,
            allow_uploads: uploads,
            login,
        },
        Arc::new(move |a| l.lock().unwrap().push(a)),
    )
    .await
    .unwrap();
    (dir, running, log)
}

/// Sends `request` as it is and returns the whole answer.
async fn raw(addr: SocketAddr, request: &str) -> String {
    let mut s = TcpStream::connect(addr).await.unwrap();
    s.write_all(request.as_bytes()).await.unwrap();
    let mut out = Vec::new();
    tokio::time::timeout(Duration::from_secs(10), s.read_to_end(&mut out))
        .await
        .expect("the server answers and closes")
        .unwrap();
    String::from_utf8_lossy(&out).into_owned()
}

fn get(path: &str, headers: &str) -> String {
    format!("GET {path} HTTP/1.1\r\nConnection: close\r\n{headers}\r\n")
}

fn status(answer: &str) -> u16 {
    answer.split(' ').nth(1).unwrap().parse().unwrap()
}

#[tokio::test]
async fn a_rebound_web_page_cannot_read_or_write_a_share() {
    let (dir, srv, log) = server(ServerKind::Http, true, None).await;
    let addr = srv.local_addr;
    // What a browser sends after evil.example was pointed at 127.0.0.1.
    let r = raw(addr, &get("/small.txt", "Host: evil.example:8080\r\n")).await;
    assert_eq!(status(&r), 421, "{r}");
    assert!(!r.contains("hello"));
    let put = "PUT /new.txt HTTP/1.1\r\nHost: evil.example\r\nConnection: close\r\nContent-Length: 1\r\n\r\nx";
    assert_eq!(status(&raw(addr, put).await), 421);
    assert!(!dir.path().join("new.txt").exists());
    assert!(
        log.lock().unwrap().iter().any(|a| a
            .error
            .as_deref()
            .is_some_and(|e| e.contains("evil.example"))),
        "the owner sees why"
    );
    // A second Host header does not hide the first.
    let two = get("/small.txt", "Host: 127.0.0.1\r\nHost: evil.example\r\n");
    assert_ne!(status(&raw(addr, &two).await), 200);
    srv.stop().await;
}

#[tokio::test]
async fn clients_on_the_network_reach_the_server_by_address_or_name() {
    let (_dir, srv, _log) = server(ServerKind::Http, false, None).await;
    let addr = srv.local_addr;
    for host in [
        "127.0.0.1:8080",
        "192.168.1.20:8080",
        "[fe80::1]:8080",
        "localhost:8080",
        "MY-LAPTOP:8080",
        "my-laptop.local:8080",
        "my-laptop.local.",
        "host.docker.internal:8080",
    ] {
        let r = raw(addr, &get("/small.txt", &format!("Host: {host}\r\n"))).await;
        assert!(r.contains("hello"), "{host}: {r}");
    }
    // Old devices: HTTP/1.0 without a Host header.
    let r = raw(addr, "GET /small.txt HTTP/1.0\r\n\r\n").await;
    assert!(r.contains("hello"), "{r}");
    srv.stop().await;
}

fn basic(user: &str, password: &str) -> String {
    let t = base64::engine::general_purpose::STANDARD.encode(format!("{user}:{password}"));
    format!("Authorization: Basic {t}\r\n")
}

#[tokio::test]
async fn with_a_login_any_name_works() {
    let password = local_servers::ftp::random_password();
    let login = Some(("fw".to_owned(), password.clone()));
    let (_dir, srv, _log) = server(ServerKind::Http, false, login).await;
    // A page on a rebound name has no password: nothing to protect with names.
    let host = "Host: files.example.com\r\n";
    let r = raw(srv.local_addr, &get("/small.txt", host)).await;
    assert_eq!(status(&r), 401);
    let auth = format!("{host}{}", basic("fw", &password));
    let r = raw(srv.local_addr, &get("/small.txt", &auth)).await;
    assert!(r.contains("hello"), "{r}");
    srv.stop().await;
}

#[tokio::test]
async fn http_password_guessing_is_slowed_down() {
    let password = local_servers::ftp::random_password();
    let login = Some(("fw".to_owned(), password.clone()));
    let (_dir, srv, _log) = server(ServerKind::Http, false, login).await;
    let mut seen = Vec::new();
    for i in 0..20 {
        let wrong = basic("fw", &format!("{password}{i}"));
        seen.push(status(
            &raw(srv.local_addr, &get("/small.txt", &wrong)).await,
        ));
    }
    assert_eq!(seen[0], 401);
    assert!(seen[8..].contains(&429), "{seen:?}");
    // While waiting, even the right password is not confirmed: otherwise a
    // quick answer would tell a guesser that it is the right one.
    let r = raw(srv.local_addr, &get("/", &basic("fw", &password))).await;
    assert_eq!(status(&r), 429, "{r}");
    assert!(r.to_ascii_lowercase().contains("retry-after:"), "{r}");
    srv.stop().await;
}

#[tokio::test]
async fn a_few_wrong_logins_do_not_lock_anyone_out() {
    let password = local_servers::ftp::random_password();
    let login = Some(("fw".to_owned(), password.clone()));
    let (_dir, srv, _log) = server(ServerKind::Http, false, login).await;
    for _ in 0..3 {
        for i in 0..4 {
            let wrong = basic("fw", &format!("{password}{i}"));
            let r = raw(srv.local_addr, &get("/small.txt", &wrong)).await;
            assert_eq!(status(&r), 401);
        }
        // The right one works and starts the count again.
        let r = raw(srv.local_addr, &get("/small.txt", &basic("fw", &password))).await;
        assert_eq!(status(&r), 200);
    }
    srv.stop().await;
}

/// One FTP login attempt; returns the answer to PASS.
async fn ftp_login(addr: SocketAddr, user: &str, password: &str) -> String {
    async fn line(s: &mut TcpStream) -> String {
        let mut buf = [0u8; 512];
        let n = tokio::time::timeout(Duration::from_secs(10), s.read(&mut buf))
            .await
            .unwrap()
            .unwrap();
        String::from_utf8_lossy(&buf[..n]).into_owned()
    }
    let mut s = TcpStream::connect(addr).await.unwrap();
    line(&mut s).await;
    s.write_all(format!("USER {user}\r\n").as_bytes())
        .await
        .unwrap();
    line(&mut s).await;
    s.write_all(format!("PASS {password}\r\n").as_bytes())
        .await
        .unwrap();
    line(&mut s).await
}

#[tokio::test(flavor = "multi_thread")]
async fn ftp_password_guessing_is_slowed_down() {
    let (_dir, srv, log) = server(ServerKind::Ftp, false, None).await;
    let (user, password) = srv.credentials.clone().unwrap();
    assert!(
        ftp_login(srv.local_addr, &user, &password)
            .await
            .starts_with("230")
    );
    for i in 0..8 {
        let r = ftp_login(srv.local_addr, &user, &format!("{password}{i}")).await;
        assert!(r.starts_with("530"), "{r}");
    }
    let r = ftp_login(srv.local_addr, &user, &password).await;
    assert!(r.starts_with("530"), "must wait first: {r}");
    assert!(
        log.lock()
            .unwrap()
            .iter()
            .any(|a| a.error.as_deref().is_some_and(|e| e.contains("too many"))),
        "the owner sees why"
    );
    srv.stop().await;
}

#[tokio::test]
async fn uploaded_pages_are_kept_apart_from_the_share() {
    let host = "Host: 127.0.0.1\r\n";
    let (_dir, srv, _log) = server(ServerKind::Http, true, None).await;
    let r = raw(srv.local_addr, &get("/page.html", host)).await;
    let head = r.to_ascii_lowercase();
    assert!(head.contains("x-content-type-options: nosniff"), "{r}");
    assert!(head.contains("content-security-policy: sandbox"), "{r}");
    assert!(!head.contains("allow-same-origin"), "{r}");
    srv.stop().await;
    // Only the owner's own files: a small web site keeps working.
    let (_dir, srv, _log) = server(ServerKind::Http, false, None).await;
    let r = raw(srv.local_addr, &get("/page.html", host)).await;
    let head = r.to_ascii_lowercase();
    assert!(head.contains("x-content-type-options: nosniff"), "{r}");
    assert!(!head.contains("content-security-policy"), "{r}");
    srv.stop().await;
}

/// Two servers must never keep answering each other's errors (the TFTP loop
/// of CVE-2024-2169: one packet with a forged sender would start it).
#[tokio::test]
async fn tftp_errors_are_never_answered() {
    let (_dir, srv, _log) = server(ServerKind::Tftp, false, None).await;
    let s = UdpSocket::bind("127.0.0.1:0").await.unwrap();
    s.connect(srv.local_addr).await.unwrap();
    let mut buf = [0u8; 600];
    s.send(b"\0\x05\0\x04not a TFTP request\0").await.unwrap();
    let r = tokio::time::timeout(Duration::from_millis(500), s.recv(&mut buf)).await;
    assert!(r.is_err(), "an error must not be answered");
    // Other nonsense still gets one.
    s.send(b"\0\x09x").await.unwrap();
    let n = tokio::time::timeout(Duration::from_secs(5), s.recv(&mut buf))
        .await
        .unwrap()
        .unwrap();
    assert_eq!(&buf[..2], b"\0\x05");
    assert!(n > 4);
    srv.stop().await;
}
