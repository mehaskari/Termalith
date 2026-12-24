//! HTTP file server: GET/HEAD with directory listings and single byte
//! ranges (so downloads can resume), and PUT uploads when allowed (`curl -T
//! file http://host:port/`), optionally behind a Basic login. Plain HTTP:
//! the guide says so.

use std::convert::Infallible;
use std::net::SocketAddr;
use std::path::Path;
use std::pin::Pin;
use std::sync::Arc;
use std::task::{Context, Poll};
use std::time::Duration;

use bytes::Bytes;
use futures_util::TryStreamExt;
use http_body_util::{BodyExt, Full, StreamBody, combinators::BoxBody};
use hyper::body::{Frame, Incoming};
use hyper::header::{self, HeaderValue};
use hyper::{Method, Request, Response, StatusCode};
use hyper_util::rt::{TokioIo, TokioTimer};
use tokio::io::{AsyncRead, AsyncSeekExt, AsyncWrite, AsyncWriteExt, ReadBuf};
use tokio::net::TcpListener;
use tokio::task::JoinHandle;
use tokio_util::io::ReaderStream;
use tokio_util::sync::CancellationToken;

use base64::Engine;

use crate::guard::Verdict;
use crate::{
    ACCEPT_RETRY, Action, PathError, ServerError, Shared, constant_time_eq, display_path, hosts,
    resolve_existing, resolve_new,
};

type Body = BoxBody<Bytes, std::io::Error>;

/// Connections at once.
const MAX_CONNECTIONS: usize = 128;
/// Largest PUT body accepted.
const MAX_UPLOAD: u64 = 16 * 1024 * 1024 * 1024;

/// How long a silent client keeps its connection.
#[derive(Debug, Clone, Copy)]
struct Limits {
    /// Until a request has arrived in full, also between two requests.
    request: Duration,
    /// Between two pieces of an upload.
    upload_stall: Duration,
    /// While the system takes no more bytes of an answer.
    send_stall: Duration,
}

const LIMITS: Limits = Limits {
    request: Duration::from_secs(30),
    upload_stall: Duration::from_secs(60),
    // Much longer: Linux reports room only once about a third of its buffer
    // (up to 4 MiB) is sent, which takes a slow link minutes.
    send_stall: Duration::from_secs(5 * 60),
};

/// A connection whose writes fail once none succeeded for `limit`. A reader
/// that stops would otherwise keep its connection for ever: hyper has no
/// limit for this.
struct SendLimit<S> {
    stream: S,
    limit: Duration,
    /// Runs since the first write that had to wait.
    blocked: Option<Pin<Box<tokio::time::Sleep>>>,
}

impl<S> SendLimit<S> {
    fn new(stream: S, limit: Duration) -> Self {
        Self {
            stream,
            limit,
            blocked: None,
        }
    }

    fn limited(
        &mut self,
        cx: &mut Context<'_>,
        written: Poll<std::io::Result<usize>>,
    ) -> Poll<std::io::Result<usize>> {
        if written.is_ready() {
            self.blocked = None;
            return written;
        }
        let limit = self.limit;
        self.blocked
            .get_or_insert_with(|| Box::pin(tokio::time::sleep(limit)))
            .as_mut()
            .poll(cx)
            .map(|()| Err(std::io::ErrorKind::TimedOut.into()))
    }
}

impl<S: AsyncRead + Unpin> AsyncRead for SendLimit<S> {
    fn poll_read(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &mut ReadBuf<'_>,
    ) -> Poll<std::io::Result<()>> {
        Pin::new(&mut self.stream).poll_read(cx, buf)
    }
}

impl<S: AsyncWrite + Unpin> AsyncWrite for SendLimit<S> {
    fn poll_write(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &[u8],
    ) -> Poll<std::io::Result<usize>> {
        let written = Pin::new(&mut self.stream).poll_write(cx, buf);
        self.limited(cx, written)
    }

    fn poll_write_vectored(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        bufs: &[std::io::IoSlice<'_>],
    ) -> Poll<std::io::Result<usize>> {
        let written = Pin::new(&mut self.stream).poll_write_vectored(cx, bufs);
        self.limited(cx, written)
    }

    fn is_write_vectored(&self) -> bool {
        self.stream.is_write_vectored()
    }

    fn poll_flush(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<std::io::Result<()>> {
        Pin::new(&mut self.stream).poll_flush(cx)
    }

    fn poll_shutdown(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<std::io::Result<()>> {
        Pin::new(&mut self.stream).poll_shutdown(cx)
    }
}

pub(crate) async fn serve(
    addr: SocketAddr,
    shared: Arc<Shared>,
    stop: CancellationToken,
    login: Option<(String, String)>,
) -> Result<(SocketAddr, JoinHandle<()>), ServerError> {
    serve_with(addr, shared, stop, login, LIMITS).await
}

async fn serve_with(
    addr: SocketAddr,
    shared: Arc<Shared>,
    stop: CancellationToken,
    login: Option<(String, String)>,
    limits: Limits,
) -> Result<(SocketAddr, JoinHandle<()>), ServerError> {
    // The credentials as a Basic token, compared with what clients send.
    let token: Option<Arc<str>> = login.map(|(user, password)| {
        base64::engine::general_purpose::STANDARD
            .encode(format!("{user}:{password}"))
            .into()
    });
    let listener = TcpListener::bind(addr)
        .await
        .map_err(|source| ServerError::Listen { addr, source })?;
    let local = listener
        .local_addr()
        .map_err(|source| ServerError::Listen { addr, source })?;
    let slots = Arc::new(tokio::sync::Semaphore::new(MAX_CONNECTIONS));
    let task = tokio::spawn(async move {
        loop {
            let (stream, peer) = tokio::select! {
                () = stop.cancelled() => return,
                r = listener.accept() => match r {
                    Ok(r) => r,
                    Err(_) => {
                        tokio::time::sleep(ACCEPT_RETRY).await;
                        continue;
                    }
                },
            };
            let Ok(permit) = Arc::clone(&slots).try_acquire_owned() else {
                drop(stream);
                continue;
            };
            let (shared, stop, token) = (Arc::clone(&shared), stop.clone(), token.clone());
            tokio::spawn(async move {
                let _permit = permit;
                let stream = SendLimit::new(stream, limits.send_stall);
                let service = hyper::service::service_fn(move |req| {
                    let (shared, token) = (Arc::clone(&shared), token.clone());
                    async move {
                        let mut resp = answer(req, peer, &shared, token.as_deref(), limits).await;
                        // Browsers must not guess a type: an uploaded .txt
                        // stays text even if it looks like a page.
                        resp.headers_mut().insert(
                            header::X_CONTENT_TYPE_OPTIONS,
                            HeaderValue::from_static("nosniff"),
                        );
                        Ok::<_, Infallible>(resp)
                    }
                });
                let conn = hyper::server::conn::http1::Builder::new()
                    .timer(TokioTimer::new())
                    .header_read_timeout(limits.request)
                    .serve_connection(TokioIo::new(stream), service);
                tokio::select! {
                    () = stop.cancelled() => {}
                    _ = conn => {}
                }
            });
        }
    });
    Ok((local, task))
}

/// Checks who asks, then serves the request.
async fn answer(
    req: Request<Incoming>,
    peer: SocketAddr,
    shared: &Shared,
    token: Option<&str>,
    limits: Limits,
) -> Response<Body> {
    let refused = |why: String| {
        let shown =
            decode_path(req.uri().path()).map_or_else(|| "/".to_owned(), |p| display_path(&p));
        shared.report(peer, Action::Login, &shown, 0, Some(why));
    };
    let Some(token) = token else {
        // Without a login the name in the request is all that tells a web
        // page on a rebound domain from the user's own clients.
        if let Some(host) = foreign_host(&req) {
            refused(format!("refused for the name {host}"));
            return full(
                StatusCode::MISDIRECTED_REQUEST,
                "This share has no login, so it only answers to its IP address or a local \
                 computer name. Use the IP address in the URL, or turn on the login.",
            );
        }
        return handle(req, peer, shared, limits).await;
    };
    let Some(right) = authorized(&req, token) else {
        return unauthorized();
    };
    match shared.logins.check(peer.ip(), right) {
        Verdict::Ok => handle(req, peer, shared, limits).await,
        Verdict::Wrong => {
            refused("wrong user name or password".into());
            unauthorized()
        }
        // Not in the activity list: a guesser would flood it.
        Verdict::Wait(left) => {
            let mut r = full(
                StatusCode::TOO_MANY_REQUESTS,
                "too many wrong logins, try again later",
            );
            let secs = left.as_secs() + u64::from(left.subsec_nanos() > 0);
            r.headers_mut()
                .insert(header::RETRY_AFTER, HeaderValue::from(secs));
            r
        }
    }
}

/// The first `Host` that is not a local name (see [`hosts`]), shortened
/// for display.
fn foreign_host<B>(req: &Request<B>) -> Option<String> {
    req.headers()
        .get_all(header::HOST)
        .iter()
        .map(|v| String::from_utf8_lossy(v.as_bytes()))
        .find(|h| !hosts::is_local(h))
        .map(|h| h.chars().filter(|c| !c.is_control()).take(100).collect())
}

/// Whether the `Authorization: Basic …` header has the expected token;
/// `None` without one (a browser's first request).
fn authorized<B>(req: &Request<B>, token: &str) -> Option<bool> {
    let value = req
        .headers()
        .get(header::AUTHORIZATION)?
        .to_str()
        .unwrap_or_default();
    Some(value.trim().split_once(' ').is_some_and(|(scheme, given)| {
        scheme.eq_ignore_ascii_case("basic")
            && constant_time_eq(given.trim().as_bytes(), token.as_bytes())
    }))
}

fn unauthorized() -> Response<Body> {
    let mut r = full(StatusCode::UNAUTHORIZED, "user name and password needed");
    r.headers_mut().insert(
        header::WWW_AUTHENTICATE,
        HeaderValue::from_static("Basic realm=\"Termalith\", charset=\"UTF-8\""),
    );
    r
}

fn full(status: StatusCode, text: &str) -> Response<Body> {
    let mut r = Response::new(
        Full::new(Bytes::from(format!("{text}\n")))
            .map_err(|never| match never {})
            .boxed(),
    );
    *r.status_mut() = status;
    r.headers_mut().insert(
        header::CONTENT_TYPE,
        HeaderValue::from_static("text/plain; charset=utf-8"),
    );
    r
}

async fn handle(
    req: Request<Incoming>,
    peer: SocketAddr,
    shared: &Shared,
    limits: Limits,
) -> Response<Body> {
    let Some(path) = decode_path(req.uri().path()) else {
        return full(StatusCode::BAD_REQUEST, "bad path");
    };
    let shown = display_path(&path);
    match *req.method() {
        Method::GET | Method::HEAD => {
            let head = req.method() == Method::HEAD;
            let range = req
                .headers()
                .get(header::RANGE)
                .and_then(|v| v.to_str().ok())
                .map(str::to_owned);
            match get(&path, &shown, head, range.as_deref(), shared).await {
                Ok((resp, action, bytes)) => {
                    if !head {
                        shared.report(peer, action, &shown, bytes, None);
                    }
                    resp
                }
                Err((status, why)) => {
                    shared.report(peer, Action::Download, &shown, 0, Some(why.to_owned()));
                    full(status, why)
                }
            }
        }
        Method::PUT => {
            let result = put(req, &path, shared, limits).await;
            match result {
                Ok(bytes) => {
                    shared.report(peer, Action::Upload, &shown, bytes, None);
                    full(StatusCode::CREATED, "uploaded")
                }
                Err((status, why)) => {
                    shared.report(peer, Action::Upload, &shown, 0, Some(why.to_owned()));
                    full(status, why)
                }
            }
        }
        _ => {
            let mut r = full(StatusCode::METHOD_NOT_ALLOWED, "method not allowed");
            r.headers_mut()
                .insert(header::ALLOW, HeaderValue::from_static("GET, HEAD, PUT"));
            r
        }
    }
}

type Fail = (StatusCode, &'static str);

fn path_fail(e: PathError) -> Fail {
    match e {
        PathError::NotFound => (StatusCode::NOT_FOUND, "not found"),
        PathError::Outside => (StatusCode::FORBIDDEN, "forbidden"),
    }
}

async fn get(
    path: &str,
    shown: &str,
    head: bool,
    range: Option<&str>,
    shared: &Shared,
) -> Result<(Response<Body>, Action, u64), Fail> {
    let real = resolve_existing(&shared.root, path).map_err(path_fail)?;
    let meta = tokio::fs::metadata(&real)
        .await
        .map_err(|_| (StatusCode::NOT_FOUND, "not found"))?;
    if meta.is_dir() {
        // Links in a listing are relative, so the folder URL needs a slash.
        if !path.ends_with('/') && !path.is_empty() {
            let mut r = full(StatusCode::MOVED_PERMANENTLY, "moved");
            let location = format!("{}/", encode_path(shown));
            if let Ok(v) = HeaderValue::from_str(&location) {
                r.headers_mut().insert(header::LOCATION, v);
            }
            return Ok((r, Action::List, 0));
        }
        let html = listing(&real, shown, shared.allow_uploads)
            .await
            .map_err(|_| (StatusCode::FORBIDDEN, "cannot list the folder"))?;
        let len = html.len() as u64;
        let mut r = Response::new(if head {
            empty()
        } else {
            Full::new(Bytes::from(html))
                .map_err(|never| match never {})
                .boxed()
        });
        let h = r.headers_mut();
        h.insert(
            header::CONTENT_TYPE,
            HeaderValue::from_static("text/html; charset=utf-8"),
        );
        h.insert(header::CONTENT_LENGTH, HeaderValue::from(len));
        return Ok((r, Action::List, 0));
    }
    if !meta.is_file() {
        return Err((StatusCode::FORBIDDEN, "not a file"));
    }
    let size = meta.len();
    let (status, start, end) = match range.map(|r| parse_range(r, size)) {
        None => (StatusCode::OK, 0, size),
        Some(Some((s, e))) => (StatusCode::PARTIAL_CONTENT, s, e),
        Some(None) => {
            let mut r = full(StatusCode::RANGE_NOT_SATISFIABLE, "range not satisfiable");
            if let Ok(v) = HeaderValue::from_str(&format!("bytes */{size}")) {
                r.headers_mut().insert(header::CONTENT_RANGE, v);
            }
            return Ok((r, Action::Download, 0));
        }
    };
    let len = end - start;
    let body = if head || len == 0 {
        empty()
    } else {
        let mut file = tokio::fs::File::open(&real)
            .await
            .map_err(|_| (StatusCode::FORBIDDEN, "cannot read the file"))?;
        file.seek(std::io::SeekFrom::Start(start))
            .await
            .map_err(|_| (StatusCode::INTERNAL_SERVER_ERROR, "read error"))?;
        let stream =
            ReaderStream::new(tokio::io::AsyncReadExt::take(file, len)).map_ok(Frame::data);
        StreamBody::new(stream).boxed()
    };
    let mut r = Response::new(body);
    *r.status_mut() = status;
    let h = r.headers_mut();
    h.insert(header::CONTENT_LENGTH, HeaderValue::from(len));
    h.insert(header::ACCEPT_RANGES, HeaderValue::from_static("bytes"));
    h.insert(
        header::CONTENT_TYPE,
        HeaderValue::from_static(content_type(&real)),
    );
    if shared.allow_uploads && is_active(&real) {
        h.insert(
            header::CONTENT_SECURITY_POLICY,
            HeaderValue::from_static(UPLOADED_PAGE_POLICY),
        );
    }
    if status == StatusCode::PARTIAL_CONTENT
        && let Ok(v) = HeaderValue::from_str(&format!("bytes {start}-{}/{size}", end - 1))
    {
        h.insert(header::CONTENT_RANGE, v);
    }
    Ok((r, Action::Download, len))
}

/// With uploads on, a page may come from anyone who can reach the server.
/// In a sandbox of its own origin its scripts still run, but cannot read the
/// other files of the share or upload in the visitor's name.
const UPLOADED_PAGE_POLICY: &str =
    "sandbox allow-scripts allow-forms allow-popups allow-modals allow-downloads";

/// Whether browsers run scripts in this file.
fn is_active(path: &Path) -> bool {
    matches!(
        content_type(path),
        "text/html; charset=utf-8" | "image/svg+xml" | "application/xml"
    )
}

fn empty() -> Body {
    Full::new(Bytes::new())
        .map_err(|never| match never {})
        .boxed()
}

/// A single `bytes=` range as `[start, end)`; `None` if it cannot be served.
/// Several ranges are not supported (the whole range header is then refused).
fn parse_range(header: &str, size: u64) -> Option<(u64, u64)> {
    let spec = header.trim().strip_prefix("bytes=")?;
    if spec.contains(',') {
        return None;
    }
    let (a, b) = spec.split_once('-')?;
    let (a, b) = (a.trim(), b.trim());
    let (start, end) = if a.is_empty() {
        // Suffix: the last `b` bytes.
        let n: u64 = b.parse().ok()?;
        if n == 0 {
            return None;
        }
        (size.saturating_sub(n), size)
    } else {
        let s: u64 = a.parse().ok()?;
        let e = if b.is_empty() {
            size
        } else {
            b.parse::<u64>().ok()?.saturating_add(1).min(size)
        };
        (s, e)
    };
    (start < end && start < size).then_some((start, end))
}

async fn put(
    req: Request<Incoming>,
    path: &str,
    shared: &Shared,
    limits: Limits,
) -> Result<u64, Fail> {
    if !shared.allow_uploads {
        return Err((StatusCode::FORBIDDEN, "uploads are turned off"));
    }
    if req
        .headers()
        .get(header::CONTENT_LENGTH)
        .and_then(|v| v.to_str().ok()?.parse::<u64>().ok())
        .is_some_and(|n| n > MAX_UPLOAD)
    {
        return Err((StatusCode::PAYLOAD_TOO_LARGE, "file too large"));
    }
    let target = resolve_new(&shared.root, path).map_err(path_fail)?;
    let mut file = match tokio::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&target)
        .await
    {
        Ok(f) => f,
        Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {
            return Err((StatusCode::CONFLICT, "file already exists"));
        }
        Err(_) => return Err((StatusCode::FORBIDDEN, "cannot create the file")),
    };
    let mut body = req.into_body();
    let mut written = 0u64;
    let result: Result<(), Fail> = async {
        loop {
            let next = tokio::time::timeout(limits.upload_stall, body.frame())
                .await
                .map_err(|_| (StatusCode::REQUEST_TIMEOUT, "upload stalled"))?;
            let Some(frame) = next else { break };
            let frame = frame.map_err(|_| (StatusCode::BAD_REQUEST, "upload interrupted"))?;
            if let Ok(data) = frame.into_data() {
                written += data.len() as u64;
                if written > MAX_UPLOAD {
                    return Err((StatusCode::PAYLOAD_TOO_LARGE, "file too large"));
                }
                file.write_all(&data)
                    .await
                    .map_err(|_| (StatusCode::INSUFFICIENT_STORAGE, "write error"))?;
            }
        }
        file.flush()
            .await
            .map_err(|_| (StatusCode::INSUFFICIENT_STORAGE, "write error"))
    }
    .await;
    if let Err(e) = result {
        drop(file);
        let _ = tokio::fs::remove_file(&target).await;
        return Err(e);
    }
    Ok(written)
}

/// Percent-decodes a URL path; `None` for invalid escapes or UTF-8.
fn decode_path(raw: &str) -> Option<String> {
    let bytes = raw.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' {
            let digit = |at: usize| (*bytes.get(at)? as char).to_digit(16);
            out.push((digit(i + 1)? * 16 + digit(i + 2)?) as u8);
            i += 3;
        } else {
            out.push(bytes[i]);
            i += 1;
        }
    }
    String::from_utf8(out).ok()
}

/// Percent-encodes a path for a link (keeps `/` and unreserved characters).
fn encode_path(path: &str) -> String {
    let mut out = String::with_capacity(path.len());
    for b in path.bytes() {
        if b.is_ascii_alphanumeric() || b"-._~/".contains(&b) {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

fn escape_html(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

async fn listing(dir: &Path, shown: &str, uploads: bool) -> std::io::Result<String> {
    let mut entries = Vec::new();
    let mut rd = tokio::fs::read_dir(dir).await?;
    while let Some(e) = rd.next_entry().await? {
        let name = e.file_name().to_string_lossy().into_owned();
        let meta = e.metadata().await.ok();
        let is_dir = meta.as_ref().is_some_and(|m| m.is_dir());
        let size = meta.as_ref().filter(|m| m.is_file()).map(|m| m.len());
        entries.push((is_dir, name, size));
    }
    entries.sort_by(|a, b| {
        b.0.cmp(&a.0)
            .then_with(|| a.1.to_lowercase().cmp(&b.1.to_lowercase()))
    });
    let title = escape_html(shown);
    let mut html = format!(
        "<!doctype html><meta charset=utf-8><meta name=viewport content=\"width=device-width\">\
         <title>{title}</title><style>body{{font:14px system-ui,sans-serif;margin:24px}}\
         td{{padding:2px 16px 2px 0}}td.s{{text-align:right;color:#666}}</style>\
         <h1>{title}</h1><table>"
    );
    if shown != "/" {
        html.push_str("<tr><td><a href=\"../\">../</a></td><td></td></tr>");
    }
    for (is_dir, name, size) in entries {
        let slash = if is_dir { "/" } else { "" };
        let href = format!("{}{slash}", encode_path(&name));
        let size = size.map(|s| s.to_string()).unwrap_or_default();
        html.push_str(&format!(
            "<tr><td><a href=\"{href}\">{}{slash}</a></td><td class=s>{size}</td></tr>",
            escape_html(&name)
        ));
    }
    html.push_str("</table>");
    if uploads {
        html.push_str("<p>Upload with <code>curl -T FILE URL</code>.</p>");
    }
    Ok(html)
}

fn content_type(path: &Path) -> &'static str {
    let ext = path
        .extension()
        .map(|e| e.to_string_lossy().to_ascii_lowercase())
        .unwrap_or_default();
    match ext.as_str() {
        "txt" | "log" | "cfg" | "conf" | "ini" | "md" | "csv" => "text/plain; charset=utf-8",
        "html" | "htm" => "text/html; charset=utf-8",
        "css" => "text/css",
        "js" => "text/javascript",
        "json" => "application/json",
        "xml" => "application/xml",
        "png" => "image/png",
        "jpg" | "jpeg" => "image/jpeg",
        "gif" => "image/gif",
        "svg" => "image/svg+xml",
        "pdf" => "application/pdf",
        "zip" => "application/zip",
        "gz" | "tgz" => "application/gzip",
        "iso" => "application/x-iso9660-image",
        _ => "application/octet-stream",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ranges_parse() {
        assert_eq!(parse_range("bytes=0-99", 1000), Some((0, 100)));
        assert_eq!(parse_range("bytes=900-", 1000), Some((900, 1000)));
        assert_eq!(parse_range("bytes=-100", 1000), Some((900, 1000)));
        assert_eq!(parse_range("bytes=990-2000", 1000), Some((990, 1000)));
        assert_eq!(parse_range("bytes=1000-", 1000), None);
        assert_eq!(parse_range("bytes=0-1,5-9", 1000), None);
        assert_eq!(parse_range("items=0-1", 1000), None);
    }

    #[test]
    fn paths_decode_and_encode() {
        assert_eq!(decode_path("/a%20b/%D8%B3.txt").unwrap(), "/a b/س.txt");
        for bad in ["/%zz", "/%+f", "/%f", "/%"] {
            assert_eq!(decode_path(bad), None, "{bad}");
        }
        assert_eq!(decode_path("/%ff"), None, "not UTF-8");
        assert_eq!(encode_path("/a b/<x>"), "/a%20b/%3Cx%3E");
        assert_eq!(
            escape_html("<a href=\"x\">&"),
            "&lt;a href=&quot;x&quot;&gt;&amp;"
        );
    }

    const SHORT: Limits = Limits {
        request: Duration::from_millis(300),
        upload_stall: Duration::from_millis(300),
        send_stall: Duration::from_millis(300),
    };

    async fn short_server(root: &Path) -> (SocketAddr, CancellationToken) {
        server_with(root, SHORT).await
    }

    fn shared(root: &Path) -> Arc<Shared> {
        Arc::new(Shared {
            root: std::fs::canonicalize(root).unwrap(),
            allow_uploads: true,
            activity: Arc::new(|_| {}),
            logins: Default::default(),
        })
    }

    async fn server_with(root: &Path, limits: Limits) -> (SocketAddr, CancellationToken) {
        serving(shared(root), limits).await
    }

    async fn serving(shared: Arc<Shared>, limits: Limits) -> (SocketAddr, CancellationToken) {
        let stop = CancellationToken::new();
        let any = SocketAddr::from(([127, 0, 0, 1], 0));
        let (addr, _) = serve_with(any, shared, stop.clone(), None, limits)
            .await
            .unwrap();
        (addr, stop)
    }

    /// What the server still sends until it closes the connection.
    async fn rest(s: &mut tokio::net::TcpStream) -> String {
        let mut out = Vec::new();
        tokio::time::timeout(
            Duration::from_secs(10),
            tokio::io::AsyncReadExt::read_to_end(s, &mut out),
        )
        .await
        .expect("the server closes a silent connection")
        .unwrap();
        String::from_utf8_lossy(&out).into_owned()
    }

    #[tokio::test]
    async fn silent_clients_give_their_connection_back() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("a.txt"), b"hello").unwrap();
        let (addr, stop) = short_server(dir.path()).await;
        // Nothing at all, half a request, and nothing after a full one.
        for sent in [
            "",
            "GET /a.txt HTTP/1.1\r\nHost: x",
            "GET /a.txt HTTP/1.1\r\nHost: x\r\n\r\n",
        ] {
            let mut s = tokio::net::TcpStream::connect(addr).await.unwrap();
            s.write_all(sent.as_bytes()).await.unwrap();
            let got = rest(&mut s).await;
            assert_eq!(got.contains("hello"), sent.ends_with("\r\n\r\n"), "{got}");
        }
        stop.cancel();
    }

    #[tokio::test]
    async fn a_stalled_upload_ends_and_leaves_nothing() {
        let dir = tempfile::tempdir().unwrap();
        let (addr, stop) = short_server(dir.path()).await;
        let mut s = tokio::net::TcpStream::connect(addr).await.unwrap();
        s.write_all(b"PUT /big.bin HTTP/1.1\r\nHost: x\r\nContent-Length: 100\r\n\r\npart")
            .await
            .unwrap();
        let got = rest(&mut s).await;
        assert!(got.starts_with("HTTP/1.1 408"), "{got}");
        assert!(!dir.path().join("big.bin").exists());
        stop.cancel();
    }

    /// A file of `size` zeros that takes no disk space.
    fn sparse(dir: &Path, size: u64) {
        let file = std::fs::File::create(dir.join("big.bin")).unwrap();
        file.set_len(size).unwrap();
    }

    #[tokio::test]
    async fn a_reader_that_stops_gives_its_connection_back() {
        let dir = tempfile::tempdir().unwrap();
        // More than the system's buffers take on both sides.
        let size = 64 * 1024 * 1024;
        sparse(dir.path(), size);
        let shared = shared(dir.path());
        let (addr, stop) = serving(Arc::clone(&shared), SHORT).await;
        // The answer's task holds the share as long as the connection slot.
        let idle = Arc::strong_count(&shared);
        let mut s = tokio::net::TcpStream::connect(addr).await.unwrap();
        s.write_all(b"GET /big.bin HTTP/1.1\r\nHost: x\r\n\r\n")
            .await
            .unwrap();
        let mut start = [0u8; 12];
        tokio::io::AsyncReadExt::read_exact(&mut s, &mut start)
            .await
            .unwrap();
        assert_eq!(&start, b"HTTP/1.1 200");
        assert!(Arc::strong_count(&shared) > idle);
        tokio::time::timeout(Duration::from_secs(20), async {
            while Arc::strong_count(&shared) > idle {
                tokio::time::sleep(Duration::from_millis(20)).await;
            }
        })
        .await
        .expect("the server gives up on a reader that stopped");
        stop.cancel();
    }

    /// The limits are for silence: transfers may take much longer.
    #[tokio::test]
    async fn slow_transfers_are_not_cut_off() {
        let dir = tempfile::tempdir().unwrap();
        let size = 40 * 1024 * 1024;
        sparse(dir.path(), size as u64);
        // Far above the pauses below: a busy CI machine adds its own.
        let limit = Duration::from_millis(1500);
        let limits = Limits {
            request: limit,
            upload_stall: limit,
            send_stall: limit * 3,
        };
        let (addr, stop) = server_with(dir.path(), limits).await;
        let mut s = tokio::net::TcpStream::connect(addr).await.unwrap();
        s.write_all(b"PUT /new.txt HTTP/1.1\r\nHost: x\r\nContent-Length: 6\r\n\r\n")
            .await
            .unwrap();
        for _ in 0..6 {
            tokio::time::sleep(limit / 5).await;
            s.write_all(b"a").await.unwrap();
        }
        assert!(rest(&mut s).await.starts_with("HTTP/1.1 201"));
        // A reader that pauses longer than the limits for requests, then goes
        // on slowly for longer than the one for sending.
        let mut s = tokio::net::TcpStream::connect(addr).await.unwrap();
        s.write_all(b"GET /big.bin HTTP/1.1\r\nHost: x\r\nConnection: close\r\n\r\n")
            .await
            .unwrap();
        tokio::time::sleep(limit * 3 / 2).await;
        let mut piece = vec![0u8; size / 10];
        for _ in 0..9 {
            tokio::io::AsyncReadExt::read_exact(&mut s, &mut piece)
                .await
                .unwrap();
            tokio::time::sleep(limit / 3).await;
        }
        assert!(rest(&mut s).await.len() > size / 10);
        stop.cancel();
    }
}
