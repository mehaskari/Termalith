//! S3 and S3-compatible object storage (AWS, MinIO, Cloudflare R2,
//! Backblaze B2, Wasabi, Ceph) for the file browser (ADR-040), on
//! `object_store`. Paths look like a file system (`/logs/app.txt`); folders
//! are key prefixes ending in `/`. Nothing here logs keys or secrets.

use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

use bytes::Bytes;
use futures_util::StreamExt;
use object_store::aws::{AmazonS3, AmazonS3Builder};
use object_store::path::Path as Key;
use object_store::{
    ClientOptions, GetOptions, GetRange, ObjectMeta, ObjectStore, ObjectStoreExt, PutPayload,
};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio_util::sync::CancellationToken;
use zeroize::Zeroizing;

/// Uploads above this size use multipart upload (parts of this size, or
/// larger ones for files that would need more than `MAX_PARTS`).
const PART: u64 = 8 * 1024 * 1024;
/// S3's limit for one multipart upload.
const MAX_PARTS: u64 = 10_000;
/// Longest wait for an answer, or for the next bytes of a download. There
/// is no limit on a whole transfer: a large file may take hours.
const IDLE: Duration = Duration::from_secs(60);
/// Sending a body reports no progress, so its limit grows with its size:
/// anything faster than this many bytes a second is let through.
const SLOWEST_UPLOAD: u64 = 8 * 1024;
/// A server-side copy (rename) of a large object answers only at its end.
const COPY_TIMEOUT: Duration = Duration::from_secs(15 * 60);

#[derive(Debug, thiserror::Error)]
pub enum S3Error {
    #[error("could not connect: {0}")]
    Connect(String),
    #[error("access denied: check the access key, the secret key and the bucket's permissions")]
    Denied,
    #[error("{0} not found")]
    NotFound(String),
    #[error("destination already exists: {0}")]
    DestinationExists(String),
    #[error("cancelled")]
    Cancelled,
    #[error("file is larger than {limit} bytes")]
    TooLarge { limit: u64 },
    #[error("{0} was changed on the server since it was opened")]
    Modified(String),
    #[error("{0}")]
    Refused(String),
    #[error("invalid path")]
    InvalidPath,
    #[error("I/O error: {0}")]
    Io(#[from] std::io::Error),
}

type Result<T> = std::result::Result<T, S3Error>;

/// Where and how to connect.
pub struct S3Config {
    /// Host name, e.g. `s3.eu-central-1.amazonaws.com`.
    pub endpoint_host: String,
    pub port: u16,
    pub https: bool,
    pub region: String,
    pub bucket: String,
    /// `https://host/bucket/key` instead of `https://bucket.host/key`
    /// (MinIO, Ceph and most self-hosted servers need it).
    pub path_style: bool,
    pub access_key: String,
    pub secret_key: Zeroizing<String>,
}

impl std::fmt::Debug for S3Config {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("S3Config")
            .field("endpoint_host", &self.endpoint_host)
            .field("port", &self.port)
            .field("bucket", &self.bucket)
            .finish_non_exhaustive()
    }
}

/// A listing entry.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Entry {
    pub name: String,
    pub dir: bool,
    pub size: u64,
    /// Seconds since the Unix epoch.
    pub modified: Option<u32>,
}

/// Size and modification time of an object.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Stat {
    pub size: Option<u64>,
    /// Seconds since the Unix epoch.
    pub modified: Option<u32>,
}

pub struct S3Client {
    store: Arc<AmazonS3>,
    /// [`IDLE`]; shorter in tests.
    idle: Duration,
}

/// The size of each part of a multipart upload of `size` bytes.
fn part_size(size: u64) -> u64 {
    const MIB: u64 = 1024 * 1024;
    size.div_ceil(MAX_PARTS).div_ceil(MIB).max(PART / MIB) * MIB
}

fn timed_out() -> S3Error {
    S3Error::Io(std::io::Error::new(
        std::io::ErrorKind::TimedOut,
        "the server stopped answering",
    ))
}

/// Waits for one request, at most `limit`.
async fn within<T>(
    limit: Duration,
    request: impl Future<Output = object_store::Result<T>>,
) -> Result<T> {
    match tokio::time::timeout(limit, request).await {
        Ok(r) => r.map_err(map),
        Err(_) => Err(timed_out()),
    }
}

/// Like [`within`], for a request that sends `len` bytes; ends on `cancel`.
async fn sending<T>(
    idle: Duration,
    len: u64,
    cancel: &CancellationToken,
    request: impl Future<Output = object_store::Result<T>>,
) -> Result<T> {
    let limit = idle + Duration::from_secs(len / SLOWEST_UPLOAD);
    tokio::select! {
        () = cancel.cancelled() => Err(S3Error::Cancelled),
        r = within(limit, request) => r,
    }
}

/// A connection that broke or went silent: worth another attempt, unlike an
/// answer from the server.
fn broken_connection(e: &object_store::Error) -> Option<std::io::ErrorKind> {
    use object_store::client::{HttpError, HttpErrorKind};
    let mut cause: Option<&(dyn std::error::Error + 'static)> = Some(e);
    while let Some(c) = cause {
        if let Some(http) = c.downcast_ref::<HttpError>() {
            return match http.kind() {
                HttpErrorKind::Timeout => Some(std::io::ErrorKind::TimedOut),
                HttpErrorKind::Request | HttpErrorKind::Interrupted => {
                    Some(std::io::ErrorKind::ConnectionReset)
                }
                _ => None,
            };
        }
        cause = c.source();
    }
    None
}

fn map(e: object_store::Error) -> S3Error {
    use object_store::Error as E;
    match e {
        E::NotFound { path, .. } => S3Error::NotFound(path),
        E::AlreadyExists { path, .. } => S3Error::DestinationExists(path),
        E::PermissionDenied { .. } => S3Error::Denied,
        E::InvalidPath { .. } => S3Error::InvalidPath,
        other => {
            let text = other.to_string();
            if let Some(kind) = broken_connection(&other) {
                return S3Error::Io(std::io::Error::new(kind, text));
            }
            if [
                "403",
                "AccessDenied",
                "SignatureDoesNotMatch",
                "InvalidAccessKeyId",
            ]
            .iter()
            .any(|m| text.contains(m))
            {
                S3Error::Denied
            } else if text.contains("error sending request") || text.contains("onnect") {
                S3Error::Connect(text)
            } else {
                S3Error::Refused(text)
            }
        }
    }
}

fn epoch(meta: &ObjectMeta) -> Option<u32> {
    u32::try_from(meta.last_modified.timestamp()).ok()
}

fn stat_of(meta: &ObjectMeta) -> Stat {
    Stat {
        size: Some(meta.size),
        modified: epoch(meta),
    }
}

/// `/a/b.txt` → key `a/b.txt`; `/` → None (the bucket root). Refuses `..`
/// and empty segments.
fn key(path: &str) -> Result<Option<Key>> {
    let trimmed = path.trim_matches('/');
    if trimmed.is_empty() {
        return Ok(None);
    }
    if trimmed
        .split('/')
        .any(|s| s.is_empty() || s == "." || s == "..")
    {
        return Err(S3Error::InvalidPath);
    }
    Key::parse(trimmed)
        .map(Some)
        .map_err(|_| S3Error::InvalidPath)
}

fn required(path: &str) -> Result<Key> {
    key(path)?.ok_or(S3Error::InvalidPath)
}

/// A folder made here holds this empty object: S3 has no folders, and
/// `object_store` paths cannot end in `/` (the usual `name/` marker).
/// Listings hide it.
const KEEP: &str = ".keep";

fn keep_object(path: &str) -> Result<Key> {
    Ok(required(path)?.join(KEEP))
}

impl S3Client {
    /// Builds the client and checks the bucket can be listed.
    pub async fn connect(config: &S3Config) -> Result<Self> {
        let client = Self::build(config, IDLE)?;
        match client.list("/").await {
            Ok(_) => Ok(client),
            // Nothing was connected yet, so nothing was "lost".
            Err(S3Error::Io(e)) => Err(S3Error::Connect(e.to_string())),
            Err(e) => Err(e),
        }
    }

    fn build(config: &S3Config, idle: Duration) -> Result<Self> {
        let scheme = if config.https { "https" } else { "http" };
        let default = if config.https { 443 } else { 80 };
        let host = config.endpoint_host.trim();
        if host.is_empty() || host.contains('/') || host.chars().any(char::is_whitespace) {
            return Err(S3Error::Connect("invalid endpoint host".into()));
        }
        let endpoint = if config.port == default {
            format!("{scheme}://{host}")
        } else {
            format!("{scheme}://{host}:{}", config.port)
        };
        let region = match config.region.trim() {
            "" => "us-east-1",
            r => r,
        };
        let store = AmazonS3Builder::new()
            .with_endpoint(endpoint)
            .with_region(region)
            .with_bucket_name(config.bucket.trim())
            .with_access_key_id(config.access_key.trim())
            .with_secret_access_key(config.secret_key.as_str())
            .with_virtual_hosted_style_request(!config.path_style)
            // Fail fast on a wrong address instead of ten retries.
            .with_retry(object_store::RetryConfig {
                max_retries: 2,
                retry_timeout: Duration::from_secs(20),
                ..object_store::RetryConfig::default()
            })
            // Set in the client options: `with_client_options` replaces them.
            .with_client_options(
                ClientOptions::new()
                    .with_allow_http(!config.https)
                    // It would limit whole transfers; `idle` is used instead.
                    .with_timeout_disabled()
                    .with_connect_timeout(Duration::from_secs(15)),
            )
            .build()
            .map_err(|e| S3Error::Connect(e.to_string()))?;
        Ok(Self {
            store: Arc::new(store),
            idle,
        })
    }

    pub async fn home(&self) -> Result<String> {
        Ok("/".into())
    }

    /// Folders (common prefixes) and objects directly under `dir`.
    pub async fn list(&self, dir: &str) -> Result<Vec<Entry>> {
        let prefix = key(dir)?;
        // One request for each 1,000 entries, so a long listing takes longer.
        let listed = within(
            self.idle * 10,
            self.store.list_with_delimiter(prefix.as_ref()),
        )
        .await?;
        let mut out = Vec::new();
        for p in listed.common_prefixes {
            if let Some(name) = p.filename() {
                out.push(Entry {
                    name: name.to_owned(),
                    dir: true,
                    size: 0,
                    modified: None,
                });
            }
        }
        for o in listed.objects {
            // A folder's own marker (made by other tools) and our .keep.
            if prefix.as_ref() == Some(&o.location) {
                continue;
            }
            match o.location.filename() {
                Some(name) if !name.is_empty() && name != KEEP => out.push(Entry {
                    name: name.to_owned(),
                    dir: false,
                    size: o.size,
                    modified: epoch(&o),
                }),
                // The marker of this folder itself.
                _ => {}
            }
        }
        Ok(out)
    }

    pub async fn stat(&self, remote: &str) -> Result<Stat> {
        Ok(stat_of(&self.head(&required(remote)?).await?))
    }

    async fn head(&self, k: &Key) -> Result<ObjectMeta> {
        within(self.idle, self.store.head(k)).await
    }

    async fn exists(&self, k: &Key) -> Result<bool> {
        match self.head(k).await {
            Ok(_) => Ok(true),
            Err(S3Error::NotFound(_)) => Ok(false),
            Err(e) => Err(e),
        }
    }

    /// Uploads a local file; multipart above 8 MiB, aborted on failure.
    pub async fn upload(
        &self,
        local: &Path,
        remote: &str,
        overwrite: bool,
        cancel: &CancellationToken,
        mut progress: impl FnMut(u64) + Send,
    ) -> Result<u64> {
        let k = required(remote)?;
        if !overwrite && self.exists(&k).await? {
            return Err(S3Error::DestinationExists(remote.to_owned()));
        }
        let mut file = tokio::fs::File::open(local).await?;
        let size = file.metadata().await?.len();
        if size <= PART {
            let mut data = Vec::with_capacity(size as usize);
            file.read_to_end(&mut data).await?;
            if cancel.is_cancelled() {
                return Err(S3Error::Cancelled);
            }
            let put = self.store.put(&k, PutPayload::from(data));
            sending(self.idle, size, cancel, put).await?;
            progress(size);
            return Ok(size);
        }
        let part_size = part_size(size);
        let mut upload = within(self.idle, self.store.put_multipart(&k)).await?;
        let mut sent: u64 = 0;
        let result: Result<()> = async {
            loop {
                let mut part = Vec::with_capacity(part_size.min(size - sent.min(size)) as usize);
                (&mut file).take(part_size).read_to_end(&mut part).await?;
                if part.is_empty() {
                    break;
                }
                if cancel.is_cancelled() {
                    return Err(S3Error::Cancelled);
                }
                let n = part.len() as u64;
                let put = upload.put_part(PutPayload::from(Bytes::from(part)));
                sending(self.idle, n, cancel, put).await?;
                sent += n;
                progress(sent);
            }
            // The server puts the parts together before it answers.
            within(COPY_TIMEOUT, upload.complete()).await?;
            Ok(())
        }
        .await;
        if result.is_err() {
            let _ = within(self.idle, upload.abort()).await;
        }
        result.map(|()| sent)
    }

    async fn write_stream(
        &self,
        k: &Key,
        range: Option<GetRange>,
        dst: &mut tokio::fs::File,
        cancel: &CancellationToken,
        progress: &mut (impl FnMut(u64) + Send),
    ) -> Result<u64> {
        let options = GetOptions {
            range,
            ..GetOptions::default()
        };
        let got = tokio::select! {
            () = cancel.cancelled() => return Err(S3Error::Cancelled),
            r = within(self.idle, self.store.get_opts(k, options)) => r?,
        };
        let mut stream = got.into_stream();
        let mut n: u64 = 0;
        let received: Result<()> = async {
            loop {
                let chunk = tokio::select! {
                    () = cancel.cancelled() => return Err(S3Error::Cancelled),
                    c = tokio::time::timeout(self.idle, stream.next()) => {
                        c.map_err(|_| timed_out())?
                    }
                };
                let Some(chunk) = chunk else { return Ok(()) };
                let chunk = chunk.map_err(map)?;
                dst.write_all(&chunk).await?;
                n += chunk.len() as u64;
                progress(n);
            }
        }
        .await;
        // Also after an error: a later attempt continues after these bytes.
        let flushed = dst.flush().await;
        received?;
        flushed?;
        Ok(n)
    }

    /// Downloads to `local` through a temporary file next to it.
    pub async fn download(
        &self,
        remote: &str,
        local: &Path,
        overwrite: bool,
        cancel: &CancellationToken,
        mut progress: impl FnMut(u64) + Send,
    ) -> Result<u64> {
        let k = required(remote)?;
        if !overwrite && tokio::fs::try_exists(local).await.unwrap_or(false) {
            return Err(S3Error::DestinationExists(local.display().to_string()));
        }
        let mut name = local.file_name().unwrap_or_default().to_os_string();
        name.push(".termalith-tmp");
        let tmp = local.with_file_name(name);
        let mut dst = tokio::fs::File::create(&tmp).await?;
        let result = self
            .write_stream(&k, None, &mut dst, cancel, &mut progress)
            .await;
        drop(dst);
        match result {
            Ok(n) => {
                tokio::fs::rename(&tmp, local).await?;
                Ok(n)
            }
            Err(e) => {
                let _ = tokio::fs::remove_file(&tmp).await;
                Err(e)
            }
        }
    }

    /// Downloads through `partial`, continuing after the bytes it holds
    /// (a ranged GET); it becomes `local` when complete. Returns the full
    /// length.
    pub async fn download_resume(
        &self,
        remote: &str,
        local: &Path,
        partial: &Path,
        cancel: &CancellationToken,
        mut progress: impl FnMut(u64) + Send,
    ) -> Result<u64> {
        let k = required(remote)?;
        let size = self.head(&k).await?.size;
        let mut offset = tokio::fs::metadata(partial)
            .await
            .map(|m| m.len())
            .unwrap_or(0);
        if offset > size {
            tokio::fs::remove_file(partial).await?;
            offset = 0;
        }
        let mut dst = tokio::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(partial)
            .await?;
        if offset < size {
            let range = (offset > 0).then_some(GetRange::Offset(offset));
            let mut report = |n: u64| progress(offset + n);
            self.write_stream(&k, range, &mut dst, cancel, &mut report)
                .await?;
        }
        dst.sync_all().await?;
        drop(dst);
        tokio::fs::rename(partial, local).await?;
        Ok(size)
    }

    pub async fn read_file(&self, remote: &str, limit: u64) -> Result<(Vec<u8>, Stat)> {
        let k = required(remote)?;
        let meta = self.head(&k).await?;
        if meta.size > limit {
            return Err(S3Error::TooLarge { limit });
        }
        let got = within(self.idle, self.store.get(&k)).await?;
        let mut stream = got.into_stream();
        let mut data = Vec::with_capacity(meta.size as usize);
        while let Some(chunk) = tokio::time::timeout(self.idle, stream.next())
            .await
            .map_err(|_| timed_out())?
        {
            data.extend_from_slice(&chunk.map_err(map)?);
            // The object may have grown since its size was read.
            if data.len() as u64 > limit {
                return Err(S3Error::TooLarge { limit });
            }
        }
        Ok((data, stat_of(&meta)))
    }

    /// Saves `data` unless the object changed since `expected` was read.
    pub async fn replace_file(&self, remote: &str, data: &[u8], expected: &Stat) -> Result<Stat> {
        let k = required(remote)?;
        if self.stat(remote).await? != *expected {
            return Err(S3Error::Modified(remote.to_owned()));
        }
        let put = self
            .store
            .put(&k, PutPayload::from(Bytes::copy_from_slice(data)));
        sending(self.idle, data.len() as u64, &CancellationToken::new(), put).await?;
        self.stat(remote).await
    }

    pub async fn create_dir(&self, remote: &str) -> Result<()> {
        let keep = keep_object(remote)?;
        if self.exists(&required(remote)?).await?
            || self.exists(&keep).await?
            || !self.list(remote).await?.is_empty()
        {
            return Err(S3Error::DestinationExists(remote.to_owned()));
        }
        within(self.idle, self.store.put(&keep, PutPayload::default())).await?;
        Ok(())
    }

    /// Renames a file (copy, then delete). Folders cannot be renamed.
    pub async fn rename(&self, from: &str, to: &str) -> Result<()> {
        let (src, dst) = (required(from)?, required(to)?);
        if !self.exists(&src).await? {
            return Err(S3Error::Refused(
                "only files can be renamed on S3 (folders are key prefixes)".into(),
            ));
        }
        if self.exists(&dst).await? {
            return Err(S3Error::DestinationExists(to.to_owned()));
        }
        within(COPY_TIMEOUT, self.store.copy(&src, &dst)).await?;
        within(self.idle, self.store.delete(&src)).await
    }

    /// Deletes a file, or an empty folder (its `.keep`).
    pub async fn delete(&self, remote: &str) -> Result<()> {
        let k = required(remote)?;
        if self.exists(&k).await? {
            return within(self.idle, self.store.delete(&k)).await;
        }
        if !self.list(remote).await?.is_empty() {
            return Err(S3Error::Refused("the folder is not empty".into()));
        }
        let keep = keep_object(remote)?;
        if self.exists(&keep).await? {
            return within(self.idle, self.store.delete(&keep)).await;
        }
        Err(S3Error::NotFound(remote.to_owned()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn paths_map_to_keys_and_refuse_escapes() {
        assert!(key("/").unwrap().is_none());
        assert_eq!(
            key("/logs/app.txt").unwrap().unwrap().as_ref(),
            "logs/app.txt"
        );
        assert_eq!(key("logs/").unwrap().unwrap().as_ref(), "logs");
        assert!(key("/a/../b").is_err());
        assert!(key("/a//b").is_err());
    }

    #[test]
    fn large_uploads_stay_within_the_part_limit() {
        assert_eq!(part_size(9 * 1024 * 1024), PART);
        for size in [PART * MAX_PARTS, PART * MAX_PARTS + 1, 5 << 40] {
            let part = part_size(size);
            assert!(part >= PART && size.div_ceil(part) <= MAX_PARTS, "{size}");
        }
    }

    /// Serves an object of `chunks` bytes, one every 50 ms. Ranged requests
    /// are answered from their offset. After `stall_at` bytes of the first
    /// answer it goes silent.
    async fn slow_server(chunks: usize, stall_at: Option<usize>) -> std::net::SocketAddr {
        use std::sync::atomic::{AtomicBool, Ordering};
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let stalled = Arc::new(AtomicBool::new(false));
        tokio::spawn(async move {
            while let Ok((mut socket, _)) = listener.accept().await {
                let stalled = Arc::clone(&stalled);
                tokio::spawn(async move {
                    let mut request = Vec::new();
                    while !request.ends_with(b"\r\n\r\n") {
                        match socket.read_u8().await {
                            Ok(b) => request.push(b),
                            Err(_) => return,
                        }
                    }
                    let request = String::from_utf8_lossy(&request).to_ascii_lowercase();
                    let from = request
                        .split_once("range: bytes=")
                        .and_then(|(_, r)| r.split('-').next()?.parse::<usize>().ok())
                        .unwrap_or(0);
                    let status = if from > 0 {
                        format!(
                            "206 Partial Content\r\nContent-Range: bytes {from}-{}/{chunks}",
                            chunks - 1
                        )
                    } else {
                        "200 OK".to_owned()
                    };
                    let head = format!(
                        "HTTP/1.1 {status}\r\nContent-Length: {}\r\nETag: \"a\"\r\n\
                         Last-Modified: Tue, 01 Dec 2026 10:00:00 GMT\r\nConnection: close\r\n\r\n",
                        chunks - from
                    );
                    if socket.write_all(head.as_bytes()).await.is_err()
                        || request.starts_with("head")
                    {
                        return;
                    }
                    for i in from..chunks {
                        if stall_at == Some(i) && !stalled.swap(true, Ordering::Relaxed) {
                            tokio::time::sleep(Duration::from_secs(30)).await;
                        }
                        if socket.write_all(b"x").await.is_err() {
                            return;
                        }
                        tokio::time::sleep(Duration::from_millis(50)).await;
                    }
                });
            }
        });
        addr
    }

    fn client(addr: std::net::SocketAddr, idle: Duration) -> S3Client {
        let config = S3Config {
            endpoint_host: addr.ip().to_string(),
            port: addr.port(),
            https: false,
            region: String::new(),
            bucket: "test".into(),
            path_style: true,
            access_key: "test".into(),
            secret_key: Zeroizing::new(format!("{:x}", std::process::id())),
        };
        S3Client::build(&config, idle).unwrap()
    }

    #[tokio::test]
    async fn a_download_may_take_longer_than_the_idle_limit() {
        let idle = Duration::from_millis(1000);
        let c = client(slow_server(40, None).await, idle);
        let dir = tempfile::tempdir().unwrap();
        let local = dir.path().join("slow.bin");
        let started = std::time::Instant::now();
        let n = c
            .download(
                "/slow.bin",
                &local,
                false,
                &CancellationToken::new(),
                |_| {},
            )
            .await
            .unwrap();
        assert_eq!(n, 40);
        assert!(started.elapsed() > idle, "{:?}", started.elapsed());
    }

    #[tokio::test]
    async fn a_silent_server_is_given_up_and_the_download_continues_later() {
        let c = client(slow_server(12, Some(5)).await, Duration::from_millis(1000));
        let dir = tempfile::tempdir().unwrap();
        let (local, partial) = (dir.path().join("a.bin"), dir.path().join("a.part"));
        let cancel = CancellationToken::new();
        let first = c
            .download_resume("/a.bin", &local, &partial, &cancel, |_| {})
            .await;
        // An I/O error, which transfers try again.
        assert!(matches!(first, Err(S3Error::Io(_))), "{first:?}");
        assert_eq!(std::fs::metadata(&partial).unwrap().len(), 5);
        let n = c
            .download_resume("/a.bin", &local, &partial, &cancel, |_| {})
            .await
            .unwrap();
        assert_eq!((n, std::fs::read(&local).unwrap().len()), (12, 12));
    }
}
