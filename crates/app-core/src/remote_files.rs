//! The file operations the Files panel, the editor and transfers need,
//! independent of the protocol behind them (ADR-031).

use std::path::Path;
use std::sync::Arc;

use protocol_ftp::{EntryKind, FtpClient, FtpError, Stat};
use protocol_s3::{S3Client, S3Error};
use protocol_ssh::{
    CancellationToken, RemoteEntry, RemoteKind, RemoteStat, SftpClient, SshError, TransferOptions,
};

/// A connection's file access. Cheap to clone.
#[derive(Clone)]
pub enum RemoteFiles {
    Sftp(Arc<SftpClient>),
    Ftp(Arc<FtpClient>),
    S3(Arc<S3Client>),
}

/// S3 errors in the shared error type (ADR-031, ADR-040).
pub(crate) fn s3_error(e: S3Error) -> SshError {
    match e {
        S3Error::Connect(m) => SshError::Connect(m),
        S3Error::Denied => SshError::AuthFailed,
        S3Error::Cancelled => SshError::Cancelled,
        S3Error::DestinationExists(p) => SshError::DestinationExists(p),
        S3Error::TooLarge { limit } => SshError::TooLarge { limit },
        S3Error::Modified(p) => SshError::Modified(p),
        S3Error::Io(e) => SshError::Io(e),
        e @ (S3Error::NotFound(_) | S3Error::Refused(_) | S3Error::InvalidPath) => {
            SshError::Remote(e.to_string())
        }
    }
}

fn s3_stat(s: protocol_s3::Stat) -> RemoteStat {
    RemoteStat {
        size: s.size,
        modified: s.modified,
        permissions: None,
    }
}

fn ftp_entries(entries: Vec<protocol_ftp::Entry>) -> Vec<RemoteEntry> {
    entries
        .into_iter()
        .map(|e| RemoteEntry {
            name: e.name,
            kind: match e.kind {
                EntryKind::Dir => RemoteKind::Dir,
                EntryKind::File => RemoteKind::File,
                EntryKind::Symlink => RemoteKind::Symlink,
            },
            size: Some(e.size),
            modified: e.modified,
            permissions: None,
        })
        .collect()
}

/// FTP errors in the shared error type (ADR-031).
pub(crate) fn ftp_error(e: FtpError) -> SshError {
    match e {
        FtpError::Connect(m) => SshError::Connect(m),
        FtpError::AuthFailed => SshError::AuthFailed,
        FtpError::Cancelled => SshError::Cancelled,
        FtpError::DestinationExists(p) => SshError::DestinationExists(p),
        FtpError::TooLarge { limit } => SshError::TooLarge { limit },
        FtpError::Modified(p) => SshError::Modified(p),
        FtpError::Io(e) => SshError::Io(e),
        // Retried by transfers, like a dropped SSH connection.
        e @ (FtpError::Timeout | FtpError::Protocol(_)) => SshError::Protocol(e.to_string()),
        e @ (FtpError::Refused(_) | FtpError::InvalidPath | FtpError::Tls(_)) => {
            SshError::Remote(e.to_string())
        }
    }
}

fn remote_stat(s: Stat) -> RemoteStat {
    RemoteStat {
        size: s.size,
        modified: s.modified,
        permissions: None,
    }
}

impl From<Arc<SftpClient>> for RemoteFiles {
    fn from(client: Arc<SftpClient>) -> Self {
        Self::Sftp(client)
    }
}

impl RemoteFiles {
    /// How many small files of a folder to transfer at once. Over SFTP they
    /// share the connection, and each costs several round trips whatever its
    /// size. FTP logs in again for every file, so there it is one.
    pub(crate) fn small_files_at_once(&self) -> usize {
        match self {
            Self::Sftp(_) => 8,
            Self::Ftp(_) | Self::S3(_) => 1,
        }
    }

    /// The folder a session starts in.
    pub async fn home(&self) -> Result<String, SshError> {
        match self {
            Self::Sftp(c) => c.canonicalize(".").await,
            Self::Ftp(c) => c.home().await.map_err(ftp_error),
            Self::S3(c) => c.home().await.map_err(s3_error),
        }
    }

    pub async fn list(&self, dir: &str) -> Result<Vec<RemoteEntry>, SshError> {
        match self {
            Self::Sftp(c) => c.list(dir).await,
            Self::Ftp(c) => c.list(dir).await.map(ftp_entries).map_err(ftp_error),
            Self::S3(c) => Ok(c
                .list(dir)
                .await
                .map_err(s3_error)?
                .into_iter()
                .map(|e| RemoteEntry {
                    name: e.name,
                    kind: if e.dir {
                        RemoteKind::Dir
                    } else {
                        RemoteKind::File
                    },
                    size: Some(e.size),
                    modified: e.modified,
                    permissions: None,
                })
                .collect()),
        }
    }

    /// Like [`Self::list`], for copying the folder: fails when the server
    /// lists something that cannot be read, instead of leaving it out.
    pub async fn list_complete(&self, dir: &str) -> Result<Vec<RemoteEntry>, SshError> {
        match self {
            Self::Ftp(c) => c
                .list_complete(dir)
                .await
                .map(ftp_entries)
                .map_err(ftp_error),
            _ => self.list(dir).await,
        }
    }

    pub async fn upload(
        &self,
        local: &Path,
        remote: &str,
        opts: TransferOptions,
        cancel: &CancellationToken,
        progress: impl FnMut(u64) + Send,
    ) -> Result<u64, SshError> {
        match self {
            Self::Sftp(c) => c.upload(local, remote, opts, cancel, progress).await,
            Self::Ftp(c) => c
                .upload(local, remote, opts.overwrite, cancel, progress)
                .await
                .map_err(ftp_error),
            Self::S3(c) => c
                .upload(local, remote, opts.overwrite, cancel, progress)
                .await
                .map_err(s3_error),
        }
    }

    pub async fn download(
        &self,
        remote: &str,
        local: &Path,
        opts: TransferOptions,
        cancel: &CancellationToken,
        progress: impl FnMut(u64) + Send,
    ) -> Result<u64, SshError> {
        match self {
            Self::Sftp(c) => c.download(remote, local, opts, cancel, progress).await,
            Self::Ftp(c) => c
                .download(remote, local, opts.overwrite, cancel, progress)
                .await
                .map_err(ftp_error),
            Self::S3(c) => c
                .download(remote, local, opts.overwrite, cancel, progress)
                .await
                .map_err(s3_error),
        }
    }

    /// Downloads through `partial`, continuing after what it holds; see
    /// `SftpClient::download_resume`. Returns the file's full length.
    pub async fn download_resume(
        &self,
        remote: &str,
        local: &Path,
        partial: &Path,
        cancel: &CancellationToken,
        progress: impl FnMut(u64) + Send,
    ) -> Result<u64, SshError> {
        match self {
            Self::Sftp(c) => {
                c.download_resume(
                    remote,
                    local,
                    partial,
                    TransferOptions::default(),
                    cancel,
                    progress,
                )
                .await
            }
            Self::Ftp(c) => c
                .download_resume(remote, local, partial, cancel, progress)
                .await
                .map_err(ftp_error),
            Self::S3(c) => c
                .download_resume(remote, local, partial, cancel, progress)
                .await
                .map_err(s3_error),
        }
    }

    /// Size and modification time of a remote file.
    pub async fn stat(&self, remote: &str) -> Result<RemoteStat, SshError> {
        match self {
            Self::Sftp(c) => c.stat(remote).await,
            Self::Ftp(c) => c.stat(remote).await.map(remote_stat).map_err(ftp_error),
            Self::S3(c) => c.stat(remote).await.map(s3_stat).map_err(s3_error),
        }
    }

    pub async fn read_file(
        &self,
        remote: &str,
        limit: u64,
    ) -> Result<(Vec<u8>, RemoteStat), SshError> {
        match self {
            Self::Sftp(c) => c.read_file(remote, limit).await,
            Self::Ftp(c) => {
                let (data, stat) = c.read_file(remote, limit).await.map_err(ftp_error)?;
                Ok((data, remote_stat(stat)))
            }
            Self::S3(c) => {
                let (data, stat) = c.read_file(remote, limit).await.map_err(s3_error)?;
                Ok((data, s3_stat(stat)))
            }
        }
    }

    pub async fn replace_file(
        &self,
        remote: &str,
        data: &[u8],
        expected: &RemoteStat,
    ) -> Result<RemoteStat, SshError> {
        match self {
            Self::Sftp(c) => c.replace_file(remote, data, expected).await,
            Self::Ftp(c) => {
                let expected = Stat {
                    size: expected.size,
                    modified: expected.modified,
                };
                c.replace_file(remote, data, &expected)
                    .await
                    .map(remote_stat)
                    .map_err(ftp_error)
            }
            Self::S3(c) => {
                let expected = protocol_s3::Stat {
                    size: expected.size,
                    modified: expected.modified,
                };
                c.replace_file(remote, data, &expected)
                    .await
                    .map(s3_stat)
                    .map_err(s3_error)
            }
        }
    }

    pub async fn create_dir(&self, remote: &str) -> Result<(), SshError> {
        match self {
            Self::Sftp(c) => c.create_dir(remote).await,
            Self::Ftp(c) => c.create_dir(remote).await.map_err(ftp_error),
            Self::S3(c) => c.create_dir(remote).await.map_err(s3_error),
        }
    }

    pub async fn rename(&self, from: &str, to: &str) -> Result<(), SshError> {
        match self {
            Self::Sftp(c) => c.rename(from, to).await,
            Self::Ftp(c) => c.rename(from, to).await.map_err(ftp_error),
            Self::S3(c) => c.rename(from, to).await.map_err(s3_error),
        }
    }

    /// Sets the Unix permission bits (`0o7777` at most). SFTP only: FTP and
    /// S3 have no standard way to change them.
    pub async fn set_mode(&self, remote: &str, mode: u32) -> Result<(), SshError> {
        if mode > 0o7777 {
            return Err(SshError::Remote(format!("not a permission mode: {mode:o}")));
        }
        match self {
            Self::Sftp(c) => c.set_mode(remote, mode).await,
            Self::Ftp(_) | Self::S3(_) => Err(SshError::Remote(
                "permissions can only be changed over SFTP".into(),
            )),
        }
    }

    pub async fn delete(&self, remote: &str) -> Result<(), SshError> {
        match self {
            Self::Sftp(c) => c.delete(remote).await,
            Self::Ftp(c) => c.delete(remote).await.map_err(ftp_error),
            Self::S3(c) => c.delete(remote).await.map_err(s3_error),
        }
    }
}
