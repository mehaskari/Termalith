//! SFTP transfers with cancellation and no partial files at the destination.
//!
//! Data is streamed through one fixed-size buffer into a temporary file next
//! to the destination, which is renamed into place only after the whole file
//! was written. On cancellation or error the temporary file is removed.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use russh_sftp::client::SftpSession;
use russh_sftp::client::error::Error as SftpError;
use russh_sftp::client::fs::File;
use russh_sftp::protocol::OpenFlags;
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};
use tokio_util::sync::CancellationToken;

use crate::SshError;

#[derive(Debug, Clone, Copy)]
pub struct TransferOptions {
    /// Replace an existing destination. Off by default.
    pub overwrite: bool,
    pub chunk_size: usize,
}

impl Default for TransferOptions {
    fn default() -> Self {
        Self {
            overwrite: false,
            chunk_size: 64 * 1024,
        }
    }
}

/// Writes (32 KiB each) under way at once, per file, on a connection that
/// also carries a terminal. Everything queued goes out before the next key
/// press, so more makes typing lag during an upload on a slow line.
const WRITES_AHEAD: usize = 16;
/// The same on a connection only for files. More writes under way make
/// uploads to distant servers faster: otherwise each one waits for answers.
const WRITES_AHEAD_FILES_ONLY: usize = 64;

/// How long one request may stay unanswered. All requests of a connection
/// share the line, and the time counts from when a request is queued: behind
/// up to 4 MiB of the same file, so a transfer needs a share of the line of
/// at least 35 KiB/s. (With the default of 10 seconds it was over 400 KiB/s,
/// and transfers on slow lines failed.) A dead connection is found by the
/// SSH keepalive, if that is on.
const REQUEST_TIMEOUT_SECS: u64 = 120;

pub(crate) fn sftp_config(files_only: bool) -> russh_sftp::client::Config {
    russh_sftp::client::Config {
        max_concurrent_writes: if files_only {
            WRITES_AHEAD_FILES_ONLY
        } else {
            WRITES_AHEAD
        },
        request_timeout_secs: REQUEST_TIMEOUT_SECS,
        ..Default::default()
    }
}

pub struct SftpClient {
    inner: SftpSession,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RemoteKind {
    Dir,
    File,
    Symlink,
    Other,
}

/// One directory entry. Names come from the server and are untrusted.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RemoteEntry {
    pub name: String,
    pub kind: RemoteKind,
    pub size: Option<u64>,
    /// Seconds since the Unix epoch.
    pub modified: Option<u32>,
    /// Unix mode bits, if reported.
    pub permissions: Option<u32>,
}

/// The local file's permission bits to carry over (rwx only; Unix).
fn local_mode(local: &Path) -> Option<u32> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::metadata(local)
            .ok()
            .map(|m| m.permissions().mode() & 0o777)
    }
    #[cfg(not(unix))]
    {
        let _ = local;
        None
    }
}

/// What a save needs to know about a remote file: used to detect that
/// someone else changed it in the meantime.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RemoteStat {
    pub size: Option<u64>,
    /// Seconds since the Unix epoch (1 s resolution in SFTP v3).
    pub modified: Option<u32>,
    pub permissions: Option<u32>,
}

static COUNTER: AtomicU64 = AtomicU64::new(0);

fn temp_suffix() -> String {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.subsec_nanos())
        .unwrap_or(0);
    format!(
        "termalith-part-{}-{}-{}",
        std::process::id(),
        COUNTER.fetch_add(1, Ordering::Relaxed),
        nanos
    )
}

impl SftpClient {
    pub(crate) fn new(inner: SftpSession) -> Self {
        Self { inner }
    }

    /// Opens a new file for writing; fails if it exists.
    async fn open_new(&self, remote: &str, mode: Option<u32>) -> Result<File, SftpError> {
        let attrs = russh_sftp::protocol::FileAttributes {
            permissions: mode,
            ..Default::default()
        };
        self.inner
            .open_with_flags_and_attributes(
                remote,
                OpenFlags::CREATE | OpenFlags::EXCLUDE | OpenFlags::WRITE,
                attrs,
            )
            .await
    }

    /// Creates a temporary file next to `remote` that is never more open
    /// than `mode`, not even while it is written: the new content of a 600
    /// file must not be readable by others on the server for a moment.
    async fn create_temp(
        &self,
        remote: &str,
        mode: Option<u32>,
    ) -> Result<(String, File), SshError> {
        let tmp = format!("{remote}.{}", temp_suffix());
        // The owner must be able to write until the final mode is set.
        let mode = mode.map(|m| m & 0o777 | 0o600);
        let (tmp, file) = match self.open_new(&tmp, mode).await {
            Ok(f) => (tmp, f),
            // Some servers refuse permissions here, possibly after making
            // the file: try without, under another name.
            Err(SftpError::Status(_)) if mode.is_some() => {
                let _ = self.inner.remove_file(&tmp).await;
                let tmp = format!("{remote}.{}", temp_suffix());
                let file = self.open_new(&tmp, None).await?;
                (tmp, file)
            }
            Err(e) => return Err(e.into()),
        };
        // Others ignore them. Best effort, while the file is still empty.
        if let Some(m) = mode.filter(|m| m & 0o044 != 0o044) {
            let _ = self.set_mode(&tmp, m).await;
        }
        Ok((tmp, file))
    }

    pub async fn exists(&self, remote: &str) -> Result<bool, SshError> {
        Ok(self.inner.try_exists(remote).await?)
    }

    pub async fn remove_file(&self, remote: &str) -> Result<(), SshError> {
        Ok(self.inner.remove_file(remote).await?)
    }

    /// Lists file names in a remote directory (spike helper).
    pub async fn list_names(&self, remote_dir: &str) -> Result<Vec<String>, SshError> {
        Ok(self
            .inner
            .read_dir(remote_dir)
            .await?
            .map(|e| e.file_name())
            .collect())
    }

    /// Lists a directory: directories first, then by name; `.`/`..` omitted.
    pub async fn list(&self, remote_dir: &str) -> Result<Vec<RemoteEntry>, SshError> {
        use russh_sftp::protocol::FileType;
        let mut out: Vec<RemoteEntry> = self
            .inner
            .read_dir(remote_dir)
            .await?
            .filter(|e| e.file_name() != "." && e.file_name() != "..")
            .map(|e| {
                let m = e.metadata();
                RemoteEntry {
                    name: e.file_name(),
                    kind: match e.file_type() {
                        FileType::Dir => RemoteKind::Dir,
                        FileType::File => RemoteKind::File,
                        FileType::Symlink => RemoteKind::Symlink,
                        FileType::Other => RemoteKind::Other,
                    },
                    size: m.size,
                    modified: m.mtime,
                    permissions: m.permissions,
                }
            })
            .collect();
        out.sort_by(|a, b| {
            (a.kind != RemoteKind::Dir)
                .cmp(&(b.kind != RemoteKind::Dir))
                .then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase()))
        });
        Ok(out)
    }

    /// Resolves a path on the server (e.g. `"."` to the home directory).
    pub async fn canonicalize(&self, path: &str) -> Result<String, SshError> {
        Ok(self.inner.canonicalize(path).await?)
    }

    /// Uploads `local` to `remote`. Returns bytes transferred.
    pub async fn upload(
        &self,
        local: &Path,
        remote: &str,
        opts: TransferOptions,
        cancel: &CancellationToken,
        mut progress: impl FnMut(u64) + Send,
    ) -> Result<u64, SshError> {
        if !opts.overwrite && self.inner.try_exists(remote).await? {
            return Err(SshError::DestinationExists(remote.to_owned()));
        }
        // Permissions: a replaced file keeps its own (a 600 config stays
        // 600); a new one gets the local file's rwx bits (scripts stay
        // runnable) where the local system has them. Best effort.
        let replaced = opts.overwrite && self.inner.try_exists(remote).await?;
        let existing = if replaced {
            self.inner
                .metadata(remote)
                .await
                .ok()
                .and_then(|m| m.permissions)
        } else {
            None
        };
        let mode = existing.or_else(|| local_mode(local));
        let mut src = tokio::fs::File::open(local).await?;
        let (tmp, mut dst) = self.create_temp(remote, mode).await?;

        let copied = copy(&mut src, &mut dst, opts.chunk_size, cancel, &mut progress).await;
        let finished = match copied {
            Ok(n) => dst.shutdown().await.map(|()| n).map_err(SshError::from),
            Err(e) => Err(e),
        };
        drop(dst);
        let n = match finished {
            Ok(n) => n,
            Err(e) => {
                let _ = self.inner.remove_file(&tmp).await;
                return Err(e);
            }
        };
        // Again now that it is written: the umask may have removed bits.
        if let Some(mode) = mode {
            let _ = self.set_mode(&tmp, mode & 0o7777).await;
        }
        // SFTP v3 rename fails if the target exists. Replacing is
        // remove-then-rename, so not atomic (posix-rename@openssh.com is a
        // possible improvement).
        if replaced {
            self.inner.remove_file(remote).await?;
        }
        if let Err(e) = self.inner.rename(&tmp, remote).await {
            let _ = self.inner.remove_file(&tmp).await;
            return Err(e.into());
        }
        Ok(n)
    }

    /// Downloads `remote` to `local`. Returns bytes transferred.
    pub async fn download(
        &self,
        remote: &str,
        local: &Path,
        opts: TransferOptions,
        cancel: &CancellationToken,
        mut progress: impl FnMut(u64) + Send,
    ) -> Result<u64, SshError> {
        if !opts.overwrite && tokio::fs::try_exists(local).await? {
            return Err(SshError::DestinationExists(local.display().to_string()));
        }
        let tmp = local_temp_path(local)?;
        let mut src = self.inner.open(remote).await?;
        let mut dst = tokio::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&tmp)
            .await?;

        let copied = copy(&mut src, &mut dst, opts.chunk_size, cancel, &mut progress).await;
        let finished = match copied {
            Ok(n) => dst.sync_all().await.map(|()| n).map_err(SshError::from),
            Err(e) => Err(e),
        };
        drop(dst);
        match finished {
            Ok(n) => {
                if let Err(e) = tokio::fs::rename(&tmp, local).await {
                    let _ = tokio::fs::remove_file(&tmp).await;
                    return Err(e.into());
                }
                Ok(n)
            }
            Err(e) => {
                let _ = tokio::fs::remove_file(&tmp).await;
                Err(e)
            }
        }
    }

    /// Downloads `remote` to `local` through `partial`, continuing after
    /// the bytes `partial` already holds. The partial file is kept when the
    /// download stops, so a later call continues; it becomes `local` when
    /// complete. Returns the file's full length.
    pub async fn download_resume(
        &self,
        remote: &str,
        local: &Path,
        partial: &Path,
        opts: TransferOptions,
        cancel: &CancellationToken,
        mut progress: impl FnMut(u64) + Send,
    ) -> Result<u64, SshError> {
        use tokio::io::AsyncSeekExt;
        let offset = match tokio::fs::metadata(partial).await {
            Ok(m) => m.len(),
            Err(_) => 0,
        };
        let mut src = self.inner.open(remote).await?;
        if offset > 0 {
            src.seek(std::io::SeekFrom::Start(offset)).await?;
        }
        let mut dst = tokio::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(partial)
            .await?;
        let mut report = |n: u64| progress(offset + n);
        let copied = copy(&mut src, &mut dst, opts.chunk_size, cancel, &mut report).await;
        // Written bytes reach the file before the partial file is left for
        // a later attempt (tokio writes in the background otherwise).
        let flushed = dst.flush().await;
        let n = copied?;
        flushed?;
        dst.sync_all().await?;
        drop(dst);
        tokio::fs::rename(partial, local).await?;
        Ok(offset + n)
    }

    /// Sets Unix permission bits.
    pub async fn set_mode(&self, remote: &str, mode: u32) -> Result<(), SshError> {
        let attrs = russh_sftp::protocol::FileAttributes {
            permissions: Some(mode & 0o7777),
            ..Default::default()
        };
        Ok(self.inner.set_metadata(remote, attrs).await?)
    }

    /// Creates a new file with `data` and permission bits `mode`; fails if
    /// it exists.
    pub async fn create_file(&self, remote: &str, data: &[u8], mode: u32) -> Result<(), SshError> {
        // Without the mode: a server that makes the file and then refuses the
        // mode would leave one behind that is not safe to remove by name.
        let mut f = self.open_new(remote, None).await?;
        // Best effort, while the file is still empty.
        let _ = self.set_mode(remote, mode & 0o777 | 0o600).await;
        f.write_all(data).await?;
        f.shutdown().await?;
        drop(f);
        // Set after writing: the create-time mode is subject to the umask.
        self.set_mode(remote, mode).await
    }

    /// Creates a directory. Fails if anything exists at `remote`.
    pub async fn create_dir(&self, remote: &str) -> Result<(), SshError> {
        if self.inner.try_exists(remote).await? {
            return Err(SshError::DestinationExists(remote.to_owned()));
        }
        Ok(self.inner.create_dir(remote).await?)
    }

    /// Renames a file or directory; never replaces an existing `to`.
    pub async fn rename(&self, from: &str, to: &str) -> Result<(), SshError> {
        if self.inner.try_exists(to).await? {
            return Err(SshError::DestinationExists(to.to_owned()));
        }
        Ok(self.inner.rename(from, to).await?)
    }

    /// Deletes a file, a symlink (not its target) or an empty directory.
    /// Directories with content are refused by the server; there is
    /// deliberately no recursive delete.
    pub async fn delete(&self, remote: &str) -> Result<(), SshError> {
        let m = self.inner.symlink_metadata(remote).await?;
        if m.is_dir() {
            self.inner.remove_dir(remote).await.map_err(|e| {
                SshError::Sftp(format!("could not delete the folder (is it empty?): {e}"))
            })
        } else {
            Ok(self.inner.remove_file(remote).await?)
        }
    }

    /// Size, modification time and mode of a regular file.
    pub async fn stat(&self, remote: &str) -> Result<RemoteStat, SshError> {
        let m = self.inner.metadata(remote).await?;
        if !m.is_regular() {
            return Err(SshError::NotAFile(remote.to_owned()));
        }
        Ok(RemoteStat {
            size: m.size,
            modified: m.mtime,
            permissions: m.permissions,
        })
    }

    /// Reads a whole regular file of at most `limit` bytes.
    pub async fn read_file(
        &self,
        remote: &str,
        limit: u64,
    ) -> Result<(Vec<u8>, RemoteStat), SshError> {
        let stat = self.stat(remote).await?;
        if stat.size.is_some_and(|s| s > limit) {
            return Err(SshError::TooLarge { limit });
        }
        let file = self.inner.open(remote).await?;
        let mut data = Vec::new();
        // The size may be missing or stale: never read more than limit + 1.
        file.take(limit + 1).read_to_end(&mut data).await?;
        if data.len() as u64 > limit {
            return Err(SshError::TooLarge { limit });
        }
        Ok((data, stat))
    }

    /// Replaces an existing file with `data`, keeping its permissions.
    /// Refuses with [`SshError::Modified`] if the file no longer matches
    /// `expected` (size and modification time).
    ///
    /// The new content is written to a temporary file first; the original
    /// is moved aside and only deleted after the new file is in place, and
    /// restored if that fails.
    pub async fn replace_file(
        &self,
        remote: &str,
        data: &[u8],
        expected: &RemoteStat,
    ) -> Result<RemoteStat, SshError> {
        let current = self.stat(remote).await?;
        if current.size != expected.size || current.modified != expected.modified {
            return Err(SshError::Modified(remote.to_owned()));
        }
        let (tmp, mut dst) = self.create_temp(remote, current.permissions).await?;
        let written = async {
            dst.write_all(data).await?;
            dst.shutdown().await
        }
        .await;
        drop(dst);
        if let Err(e) = written {
            let _ = self.inner.remove_file(&tmp).await;
            return Err(e.into());
        }
        // Editing another user's file (as root) must not make it root's.
        // Before the mode: a change of owner can clear mode bits.
        if let (Ok(old), Ok(new)) = (
            self.inner.metadata(remote).await,
            self.inner.metadata(&tmp).await,
        ) && old.uid.is_some()
            && old.gid.is_some()
            && (old.uid, old.gid) != (new.uid, new.gid)
        {
            let attrs = russh_sftp::protocol::FileAttributes {
                uid: old.uid,
                gid: old.gid,
                ..Default::default()
            };
            let _ = self.inner.set_metadata(&tmp, attrs).await;
        }
        if let Some(mode) = current.permissions {
            let attrs = russh_sftp::protocol::FileAttributes {
                permissions: Some(mode & 0o7777),
                ..Default::default()
            };
            let _ = self.inner.set_metadata(&tmp, attrs).await;
        }
        let backup = format!("{tmp}-old");
        if let Err(e) = self.inner.rename(remote, &backup).await {
            let _ = self.inner.remove_file(&tmp).await;
            return Err(e.into());
        }
        if let Err(e) = self.inner.rename(&tmp, remote).await {
            let _ = self.inner.rename(&backup, remote).await;
            let _ = self.inner.remove_file(&tmp).await;
            return Err(e.into());
        }
        let _ = self.inner.remove_file(&backup).await;
        self.stat(remote).await
    }

    pub async fn close(self) -> Result<(), SshError> {
        Ok(self.inner.close().await?)
    }
}

fn local_temp_path(local: &Path) -> Result<PathBuf, SshError> {
    let name = local
        .file_name()
        .ok_or_else(|| SshError::Io(std::io::Error::other("destination has no file name")))?;
    let mut tmp_name = std::ffi::OsString::from(".");
    tmp_name.push(name);
    tmp_name.push(".");
    tmp_name.push(temp_suffix());
    Ok(local.with_file_name(tmp_name))
}

async fn copy<R, W>(
    src: &mut R,
    dst: &mut W,
    chunk: usize,
    cancel: &CancellationToken,
    progress: &mut (impl FnMut(u64) + Send),
) -> Result<u64, SshError>
where
    R: AsyncRead + Unpin,
    W: AsyncWrite + Unpin,
{
    let mut buf = vec![0u8; chunk.max(1)];
    let mut total = 0u64;
    loop {
        let n = tokio::select! {
            biased;
            () = cancel.cancelled() => return Err(SshError::Cancelled),
            r = src.read(&mut buf) => r?,
        };
        if n == 0 {
            return Ok(total);
        }
        tokio::select! {
            biased;
            () = cancel.cancelled() => return Err(SshError::Cancelled),
            r = dst.write_all(&buf[..n]) => r?,
        }
        total += n as u64;
        progress(total);
    }
}

#[cfg(test)]
mod tests {
    use std::collections::HashMap;
    use std::sync::{Arc, Mutex};

    use russh_sftp::protocol::{Attrs, FileAttributes, Handle, Status, StatusCode};

    use super::*;

    /// What a server does with permissions in an open request.
    #[derive(Clone, Copy, PartialEq, Debug)]
    enum OnOpen {
        Applies,
        Ignores,
        /// Makes the file, then fails to apply them.
        Refuses,
    }

    #[derive(Default)]
    struct Disk {
        files: HashMap<String, (Vec<u8>, u32)>,
        /// Files that do not belong to the logged-in user (0).
        owners: HashMap<String, (u32, u32)>,
        /// Permissions of the written file at each write.
        while_writing: Vec<u32>,
    }

    struct Server {
        on_open: OnOpen,
        disk: Arc<Mutex<Disk>>,
    }

    fn ok(id: u32) -> Status {
        Status {
            id,
            status_code: StatusCode::Ok,
            error_message: String::new(),
            language_tag: String::new(),
        }
    }

    impl russh_sftp::server::Handler for Server {
        type Error = StatusCode;

        fn unimplemented(&self) -> StatusCode {
            StatusCode::OpUnsupported
        }

        async fn open(
            &mut self,
            id: u32,
            name: String,
            _flags: OpenFlags,
            attrs: FileAttributes,
        ) -> Result<Handle, StatusCode> {
            let mut disk = self.disk.lock().unwrap();
            if disk.files.contains_key(&name) {
                return Err(StatusCode::Failure);
            }
            let mode = match (self.on_open, attrs.permissions) {
                (OnOpen::Applies, Some(m)) => m,
                _ => 0o644,
            };
            disk.files.insert(name.clone(), (Vec::new(), mode));
            if self.on_open == OnOpen::Refuses && attrs.permissions.is_some() {
                return Err(StatusCode::Failure);
            }
            Ok(Handle { id, handle: name })
        }

        async fn write(
            &mut self,
            id: u32,
            handle: String,
            _offset: u64,
            data: Vec<u8>,
        ) -> Result<Status, StatusCode> {
            let mut disk = self.disk.lock().unwrap();
            let file = disk.files.get_mut(&handle).ok_or(StatusCode::Failure)?;
            file.0.extend(data);
            let mode = file.1;
            disk.while_writing.push(mode);
            Ok(ok(id))
        }

        async fn close(&mut self, id: u32, _handle: String) -> Result<Status, StatusCode> {
            Ok(ok(id))
        }

        async fn stat(&mut self, id: u32, path: String) -> Result<Attrs, StatusCode> {
            let disk = self.disk.lock().unwrap();
            let (data, mode) = disk.files.get(&path).ok_or(StatusCode::NoSuchFile)?;
            let (uid, gid) = disk.owners.get(&path).copied().unwrap_or((0, 0));
            Ok(Attrs {
                id,
                attrs: FileAttributes {
                    uid: Some(uid),
                    gid: Some(gid),
                    size: Some(data.len() as u64),
                    permissions: Some(0o100_000 | mode),
                    ..Default::default()
                },
            })
        }

        async fn setstat(
            &mut self,
            id: u32,
            path: String,
            attrs: FileAttributes,
        ) -> Result<Status, StatusCode> {
            let mut disk = self.disk.lock().unwrap();
            let file = disk.files.get_mut(&path).ok_or(StatusCode::NoSuchFile)?;
            if let Some(m) = attrs.permissions {
                file.1 = m;
            }
            if let (Some(uid), Some(gid)) = (attrs.uid, attrs.gid) {
                disk.owners.insert(path, (uid, gid));
            }
            Ok(ok(id))
        }

        async fn remove(&mut self, id: u32, path: String) -> Result<Status, StatusCode> {
            let mut disk = self.disk.lock().unwrap();
            disk.files.remove(&path).ok_or(StatusCode::NoSuchFile)?;
            Ok(ok(id))
        }

        async fn rename(&mut self, id: u32, a: String, b: String) -> Result<Status, StatusCode> {
            let mut disk = self.disk.lock().unwrap();
            let file = disk.files.remove(&a).ok_or(StatusCode::NoSuchFile)?;
            if let Some(owner) = disk.owners.remove(&a) {
                disk.owners.insert(b.clone(), owner);
            }
            disk.files.insert(b, file);
            Ok(ok(id))
        }
    }

    /// Answers every read only after `delay` and in order, like a slow line.
    struct SlowServer {
        delay: std::time::Duration,
        reads: Arc<AtomicU64>,
    }

    impl russh_sftp::server::Handler for SlowServer {
        type Error = StatusCode;

        fn unimplemented(&self) -> StatusCode {
            StatusCode::OpUnsupported
        }

        async fn open(
            &mut self,
            id: u32,
            name: String,
            _flags: OpenFlags,
            _attrs: FileAttributes,
        ) -> Result<Handle, StatusCode> {
            Ok(Handle { id, handle: name })
        }

        async fn close(&mut self, id: u32, _handle: String) -> Result<Status, StatusCode> {
            Ok(ok(id))
        }

        async fn read(
            &mut self,
            id: u32,
            _handle: String,
            offset: u64,
            _len: u32,
        ) -> Result<russh_sftp::protocol::Data, StatusCode> {
            if offset >= SLOW_FILE {
                return Err(StatusCode::Eof);
            }
            self.reads.fetch_add(1, Ordering::Relaxed);
            tokio::time::sleep(self.delay).await;
            // A short read: the rest is asked for again.
            let data = vec![offset as u8; 1000];
            Ok(russh_sftp::protocol::Data { id, data })
        }
    }

    const SLOW_FILE: u64 = 20_000;

    /// The requests waiting for an answer count against their own time
    /// limit: a slow line made downloads fail after ten seconds.
    #[tokio::test(start_paused = true)]
    async fn a_slow_line_does_not_time_out_queued_requests() {
        let (ours, theirs) = tokio::io::duplex(1 << 20);
        let reads = Arc::new(AtomicU64::new(0));
        let server = SlowServer {
            delay: std::time::Duration::from_secs(5),
            reads: Arc::clone(&reads),
        };
        russh_sftp::server::run(theirs, server).await;
        let session = SftpSession::new_with_config(ours, sftp_config(true))
            .await
            .unwrap();
        let sftp = SftpClient::new(session);
        let dir = tempfile::tempdir().unwrap();
        let local = dir.path().join("got");
        let n = sftp
            .download(
                "/big",
                &local,
                TransferOptions::default(),
                &CancellationToken::new(),
                |_| {},
            )
            .await
            .unwrap();
        assert_eq!(n, SLOW_FILE);
        let expected: Vec<u8> = (0..SLOW_FILE).map(|i| (i / 1000 * 1000) as u8).collect();
        assert_eq!(std::fs::read(&local).unwrap(), expected);
        assert!(reads.load(Ordering::Relaxed) >= 20);
    }

    #[tokio::test]
    async fn private_files_stay_private_whatever_the_server_does_with_modes() {
        let dir = tempfile::tempdir().unwrap();
        let local = dir.path().join("new");
        std::fs::write(&local, b"new content").unwrap();
        for on_open in [OnOpen::Applies, OnOpen::Ignores, OnOpen::Refuses] {
            let disk = Arc::new(Mutex::new(Disk::default()));
            disk.lock()
                .unwrap()
                .files
                .insert("/s.env".into(), (b"old".to_vec(), 0o600));
            let (ours, theirs) = tokio::io::duplex(1 << 20);
            let server = Server {
                on_open,
                disk: Arc::clone(&disk),
            };
            russh_sftp::server::run(theirs, server).await;
            let session = SftpSession::new_with_config(ours, sftp_config(true))
                .await
                .unwrap();
            let sftp = SftpClient::new(session);

            let overwrite = TransferOptions {
                overwrite: true,
                ..Default::default()
            };
            sftp.upload(
                &local,
                "/s.env",
                overwrite,
                &CancellationToken::new(),
                |_| {},
            )
            .await
            .unwrap();
            let stat = sftp.stat("/s.env").await.unwrap();
            sftp.replace_file("/s.env", b"edited", &stat).await.unwrap();

            sftp.create_file("/keys", b"key", 0o600).await.unwrap();
            assert!(sftp.create_file("/keys", b"other", 0o600).await.is_err());

            let disk = disk.lock().unwrap();
            assert_eq!(disk.while_writing, [0o600; 3], "{on_open:?}");
            assert_eq!(disk.files.len(), 2, "{on_open:?}: no leftovers");
            assert_eq!(disk.files["/keys"], (b"key".to_vec(), 0o600));
            assert_eq!(disk.files["/s.env"], (b"edited".to_vec(), 0o600));
        }
    }
    /// Edited as root (sudo), a file still belongs to who it belonged to.
    #[tokio::test]
    async fn replacing_a_file_keeps_its_owner() {
        let disk = Arc::new(Mutex::new(Disk::default()));
        {
            let mut d = disk.lock().unwrap();
            d.files.insert("/site".into(), (b"old".to_vec(), 0o640));
            d.owners.insert("/site".into(), (33, 34));
        }
        let (ours, theirs) = tokio::io::duplex(1 << 20);
        let server = Server {
            on_open: OnOpen::Applies,
            disk: Arc::clone(&disk),
        };
        russh_sftp::server::run(theirs, server).await;
        let sftp = SftpClient::new(SftpSession::new(ours).await.unwrap());
        let stat = sftp.stat("/site").await.unwrap();
        sftp.replace_file("/site", b"new", &stat).await.unwrap();
        let disk = disk.lock().unwrap();
        assert_eq!(disk.files["/site"], (b"new".to_vec(), 0o640));
        assert_eq!(disk.owners["/site"], (33, 34));
    }
}
