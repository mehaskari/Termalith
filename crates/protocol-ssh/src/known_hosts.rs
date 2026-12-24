//! Known-hosts storage in OpenSSH `known_hosts` format.

use std::collections::HashSet;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use russh::keys::known_hosts::{known_host_keys_path, learn_known_hosts_path};
use russh::keys::{PublicKey, parse_public_key_base64};

use crate::SshError;
use crate::host_key::{HostKeyStatus, fingerprint};

pub trait KnownHostsStore: Send + Sync {
    /// All keys recorded for `host:port`, from every source.
    fn keys_for(&self, host: &str, port: u16) -> Result<Vec<PublicKey>, SshError>;
    /// Whether any source marks `key` as `@revoked` for `host:port`.
    fn is_revoked(&self, host: &str, port: u16, key: &PublicKey) -> Result<bool, SshError>;
    /// Record a key in the writable store.
    fn add(&self, host: &str, port: u16, key: &PublicKey) -> Result<(), SshError>;
    /// Remove every key recorded for `host:port` from the writable store.
    /// Read-only sources are never modified.
    fn remove(&self, host: &str, port: u16) -> Result<RemovedHostKeys, SshError>;

    fn status(&self, host: &str, port: u16, key: &PublicKey) -> Result<HostKeyStatus, SshError> {
        // First: a revoked key may still be recorded as trusted as well.
        if self.is_revoked(host, port, key)? {
            return Ok(HostKeyStatus::Revoked);
        }
        let known = self.keys_for(host, port)?;
        if known.iter().any(|k| k == key) {
            Ok(HostKeyStatus::Trusted)
        } else if known.is_empty() {
            Ok(HostKeyStatus::Unknown)
        } else {
            // Unlike russh's `check_known_hosts`, a recorded key of a
            // different algorithm also counts as "changed": an attacker could
            // otherwise present a new key type and get an "unknown" prompt.
            Ok(HostKeyStatus::Changed {
                known_fingerprints: known.iter().map(fingerprint).collect(),
            })
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RemovedHostKeys {
    pub removed: usize,
    /// Keys for this host that remain in read-only sources (e.g. the user's
    /// OpenSSH known_hosts), which this app does not edit.
    pub remaining_read_only: usize,
}

/// The host field as OpenSSH writes it.
fn host_pattern(host: &str, port: u16) -> String {
    if port == 22 {
        host.to_owned()
    } else {
        format!("[{host}]:{port}")
    }
}

/// App-owned known-hosts file (read/write), optionally consulting extra
/// read-only files such as the user's `~/.ssh/known_hosts`, which is never
/// modified.
#[derive(Debug)]
pub struct FileKnownHosts {
    path: PathBuf,
    read_only: Vec<PathBuf>,
    write_lock: Mutex<()>,
}

impl FileKnownHosts {
    pub fn new(path: impl Into<PathBuf>) -> Self {
        Self {
            path: path.into(),
            read_only: Vec::new(),
            write_lock: Mutex::new(()),
        }
    }

    pub fn with_read_only(mut self, path: impl Into<PathBuf>) -> Self {
        self.read_only.push(path.into());
        self
    }

    pub fn path(&self) -> &Path {
        &self.path
    }
}

fn read(path: &Path, host: &str, port: u16) -> Result<Vec<PublicKey>, SshError> {
    if !path.exists() {
        return Ok(Vec::new());
    }
    // russh knows no markers and splits at spaces only: with a tab after
    // `@cert-authority` it would take a CA's key for the host's own. Lines
    // are counted its way, without comments.
    let marked: HashSet<usize> = lines(path)?
        .iter()
        .filter(|l| !l.starts_with('#'))
        .enumerate()
        .filter(|(_, l)| l.trim_start().starts_with('@'))
        .map(|(i, _)| i + 1)
        .collect();
    known_host_keys_path(host, port, path)
        .map(|v| {
            v.into_iter()
                .filter(|(line, _)| !marked.contains(line))
                .map(|(_, k)| k)
                .collect()
        })
        .map_err(|e| SshError::KnownHosts(e.to_string()))
}

/// The lines of a known_hosts file; none if it cannot be opened, as in
/// OpenSSH.
fn lines(path: &Path) -> Result<Vec<String>, SshError> {
    let Ok(mut file) = std::fs::File::open(path) else {
        return Ok(Vec::new());
    };
    let mut content = Vec::new();
    file.read_to_end(&mut content)
        .map_err(|e| SshError::KnownHosts(e.to_string()))?;
    Ok(content
        .split(|b| *b == b'\n')
        .map(|l| String::from_utf8_lossy(l).into_owned())
        .collect())
}

/// The host field of a line that revokes `key`: `@revoked hosts type key`.
fn revoked_hosts<'a>(line: &'a str, key: &PublicKey) -> Option<&'a str> {
    let mut fields = line.split_whitespace();
    if fields.next()? != "@revoked" {
        return None;
    }
    let hosts = fields.next()?;
    let revoked = parse_public_key_base64(fields.nth(1)?).ok()?;
    // Not the whole key: that includes the comment.
    (revoked.key_data() == key.key_data()).then_some(hosts)
}

/// OpenSSH's pattern list: `*` and `?` are wildcards, a matching `!pattern`
/// rules the host out whatever else matches. Both sides in lower case.
fn matches_patterns(host: &str, patterns: &str) -> bool {
    let mut found = false;
    for p in patterns.split(',') {
        match p.strip_prefix('!') {
            Some(p) if matches_wildcards(host.as_bytes(), p.as_bytes()) => return false,
            Some(_) => {}
            None => found |= matches_wildcards(host.as_bytes(), p.as_bytes()),
        }
    }
    found
}

fn matches_wildcards(s: &[u8], pattern: &[u8]) -> bool {
    let (mut i, mut p) = (0, 0);
    // The last `*` and where the text it covers ends so far.
    let mut star: Option<(usize, usize)> = None;
    while i < s.len() {
        match pattern.get(p) {
            Some(b'*') => {
                star = Some((p, i));
                p += 1;
            }
            Some(c) if *c == b'?' || *c == s[i] => {
                i += 1;
                p += 1;
            }
            _ => {
                let Some((at, covered)) = star else {
                    return false;
                };
                star = Some((at, covered + 1));
                (i, p) = (covered + 1, at + 1);
            }
        }
    }
    pattern[p..].iter().all(|c| *c == b'*')
}

impl FileKnownHosts {
    /// Whether the hashed host field `hosts` (`|1|salt|hash`) is `host:port`.
    /// Only russh can tell, and only from a file: it gets one with that line.
    fn matches_hashed(
        &self,
        host: &str,
        port: u16,
        hosts: &str,
        key: &PublicKey,
    ) -> Result<bool, SshError> {
        let io = |e: std::io::Error| SshError::KnownHosts(e.to_string());
        let line = key
            .to_openssh()
            .map_err(|e| SshError::KnownHosts(e.to_string()))?;
        let path = self
            .path
            .with_extension(format!("{:016x}.tmp", rand::random::<u64>()));
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir).map_err(io)?;
        }
        let mut file = std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&path)
            .map_err(io)?;
        let found = writeln!(file, "{hosts} {line}")
            .map_err(io)
            .and_then(|()| read(&path, host, port));
        drop(file);
        let _ = std::fs::remove_file(&path);
        Ok(!found?.is_empty())
    }
}

impl KnownHostsStore for FileKnownHosts {
    fn keys_for(&self, host: &str, port: u16) -> Result<Vec<PublicKey>, SshError> {
        let mut keys = read(&self.path, host, port)?;
        for p in &self.read_only {
            keys.extend(read(p, host, port)?);
        }
        Ok(keys)
    }

    fn is_revoked(&self, host: &str, port: u16, key: &PublicKey) -> Result<bool, SshError> {
        let host = host.to_ascii_lowercase();
        let name = host_pattern(&host, port);
        for path in std::iter::once(&self.path).chain(&self.read_only) {
            for line in lines(path)? {
                let Some(hosts) = revoked_hosts(&line, key) else {
                    continue;
                };
                let revoked = if hosts.starts_with('|') {
                    self.matches_hashed(&host, port, hosts, key)?
                } else {
                    matches_patterns(&name, &hosts.to_ascii_lowercase())
                };
                if revoked {
                    return Ok(true);
                }
            }
        }
        Ok(false)
    }

    fn add(&self, host: &str, port: u16, key: &PublicKey) -> Result<(), SshError> {
        let _guard = self.write_lock.lock().unwrap_or_else(|e| e.into_inner());
        learn_known_hosts_path(host, port, key, &self.path)
            .map_err(|e| SshError::KnownHosts(e.to_string()))
    }

    fn remove(&self, host: &str, port: u16) -> Result<RemovedHostKeys, SshError> {
        let _guard = self.write_lock.lock().unwrap_or_else(|e| e.into_inner());
        let mut remaining_read_only = 0;
        for p in &self.read_only {
            remaining_read_only += read(p, host, port)?.len();
        }
        let content = match std::fs::read_to_string(&self.path) {
            Ok(c) => c,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                return Ok(RemovedHostKeys {
                    removed: 0,
                    remaining_read_only,
                });
            }
            Err(e) => return Err(SshError::KnownHosts(e.to_string())),
        };
        let pattern = host_pattern(host, port);
        let mut removed = 0;
        let mut kept = String::with_capacity(content.len());
        for line in content.lines() {
            let hosts = line.split_whitespace().next().unwrap_or("");
            let matches =
                !line.trim_start().starts_with('#') && hosts.split(',').any(|h| h == pattern);
            if matches {
                removed += 1;
            } else {
                kept.push_str(line);
                kept.push('\n');
            }
        }
        if removed > 0 {
            // Write-then-rename so a crash never leaves a truncated file.
            let tmp = self.path.with_extension("tmp");
            std::fs::write(&tmp, kept).map_err(|e| SshError::KnownHosts(e.to_string()))?;
            std::fs::rename(&tmp, &self.path).map_err(|e| SshError::KnownHosts(e.to_string()))?;
        }
        Ok(RemovedHostKeys {
            removed,
            remaining_read_only,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use russh::keys::PrivateKey;

    fn ed25519() -> PublicKey {
        PrivateKey::random(&mut rand::rng(), russh::keys::Algorithm::Ed25519)
            .unwrap()
            .public_key()
            .clone()
    }

    fn store() -> (tempfile::TempDir, FileKnownHosts) {
        let dir = tempfile::tempdir().unwrap();
        let s = FileKnownHosts::new(dir.path().join("known_hosts"));
        (dir, s)
    }

    #[test]
    fn missing_file_means_unknown() {
        let (_d, s) = store();
        assert_eq!(
            s.status("example.test", 22, &ed25519()).unwrap(),
            HostKeyStatus::Unknown
        );
    }

    #[test]
    fn added_key_is_trusted_and_port_scoped() {
        let (_d, s) = store();
        let k = ed25519();
        s.add("example.test", 2222, &k).unwrap();
        assert_eq!(
            s.status("example.test", 2222, &k).unwrap(),
            HostKeyStatus::Trusted
        );
        assert_eq!(
            s.status("example.test", 22, &k).unwrap(),
            HostKeyStatus::Unknown
        );
    }

    #[test]
    fn different_key_is_changed_even_with_other_algorithm() {
        let (_d, s) = store();
        let recorded = ed25519();
        s.add("example.test", 22, &recorded).unwrap();
        let presented = PrivateKey::random(
            &mut rand::rng(),
            russh::keys::Algorithm::Ecdsa {
                curve: russh::keys::EcdsaCurve::NistP256,
            },
        )
        .unwrap()
        .public_key()
        .clone();
        match s.status("example.test", 22, &presented).unwrap() {
            HostKeyStatus::Changed { known_fingerprints } => {
                assert_eq!(known_fingerprints, vec![fingerprint(&recorded)]);
            }
            other => panic!("expected Changed, got {other:?}"),
        }
    }

    /// `s` with the user's OpenSSH file (read only) holding `lines`.
    fn with_user_file(lines: &str) -> (tempfile::TempDir, FileKnownHosts) {
        let dir = tempfile::tempdir().unwrap();
        let user_file = dir.path().join("user_known_hosts");
        std::fs::write(&user_file, lines).unwrap();
        let s = FileKnownHosts::new(dir.path().join("app").join("known_hosts"))
            .with_read_only(user_file);
        (dir, s)
    }

    fn line(k: &PublicKey) -> String {
        k.to_openssh().unwrap()
    }

    #[test]
    fn a_revoked_key_is_revoked_even_if_recorded() {
        let (k, other) = (ed25519(), ed25519());
        // A comment, tabs, spaces in front, Windows line ends, and a line
        // that is no key: nothing hides the marker.
        for revoked in [
            format!("@revoked example.test {}\n", line(&k)),
            format!("@revoked example.test {} old key of bob\n", line(&k)),
            format!("@revoked\texample.test\t{}\r\n", line(&k)),
            format!("  @revoked  a.test,Example.TEST  {}", line(&k)),
            format!(
                "@revoked example.test ssh-new AAAA\n# x\n\n@revoked example.test {}",
                line(&k)
            ),
        ] {
            let trusted = format!("example.test {}\n{revoked}", line(&k));
            let (_d, s) = with_user_file(&trusted);
            s.add("example.test", 22, &k).unwrap();
            for host in ["example.test", "EXAMPLE.test"] {
                assert_eq!(
                    s.status(host, 22, &k).unwrap(),
                    HostKeyStatus::Revoked,
                    "{revoked:?}"
                );
            }
            // Only this key, and only for this host and port.
            assert!(!s.is_revoked("example.test", 22, &other).unwrap());
            assert!(!s.is_revoked("example.test", 2222, &k).unwrap());
            assert!(!s.is_revoked("other.test", 22, &k).unwrap());
        }
    }

    #[test]
    fn the_apps_own_file_can_revoke_too() {
        let (_d, s) = store();
        let k = ed25519();
        std::fs::write(s.path(), format!("@revoked * {}\n", line(&k))).unwrap();
        s.add("example.test", 22, &k).unwrap();
        assert_eq!(
            s.status("example.test", 22, &k).unwrap(),
            HostKeyStatus::Revoked
        );
    }

    #[test]
    fn revoked_host_patterns_follow_openssh() {
        let k = ed25519();
        for (patterns, host, port, revoked) in [
            ("*", "example.test", 22, true),
            ("*", "example.test", 2222, true),
            ("*.example.test", "a.example.test", 22, true),
            ("*.example.test", "example.test", 22, false),
            ("*.example.test", "a.example.test", 2222, false),
            ("[*.example.test]:2222", "a.example.test", 2222, true),
            ("[*.example.test]:2222", "a.example.test", 22, false),
            ("[example.test]:*", "example.test", 2222, true),
            ("192.0.2.?", "192.0.2.7", 22, true),
            ("192.0.2.?", "192.0.2.17", 22, false),
            ("a*b*c", "a-b-b-c", 22, true),
            ("a*b*c", "a-b-b", 22, false),
            ("*,!good.test", "good.test", 22, false),
            ("!good.test,*", "good.test", 22, false),
            ("*,!good.test", "bad.test", 22, true),
            ("!good.test", "bad.test", 22, false),
            ("::1", "::1", 22, true),
            ("[::1]:2222", "::1", 2222, true),
        ] {
            let (_d, s) = with_user_file(&format!("@revoked {patterns} {}\n", line(&k)));
            assert_eq!(
                s.is_revoked(host, port, &k).unwrap(),
                revoked,
                "{patterns} {host}:{port}"
            );
        }
    }

    /// Written by `ssh-keygen -H` (OpenSSH 10): `example.test` and
    /// `[example.test]:2222`.
    const HASHED: &str = "|1|O3whjIDw1H8Oz+GIbwLL1Os8jBM=|/LZZK5ZS58xrZUZXkeFuZ3zX090=";
    const HASHED_PORT: &str = "|1|Nx0cIinE1mnKNE9QLYZ2qy/IgkE=|iT1OpkqV71HH/jSyU1eKNKpV3vs=";

    #[test]
    fn hashed_revoked_hosts_match() {
        let k = ed25519();
        for (hashed, port, other_port) in [(HASHED, 22, 2222), (HASHED_PORT, 2222, 22)] {
            let (dir, s) = with_user_file(&format!("@revoked {hashed} {}\n", line(&k)));
            assert_eq!(
                s.status("Example.test", port, &k).unwrap(),
                HostKeyStatus::Revoked
            );
            assert!(!s.is_revoked("example.test", other_port, &k).unwrap());
            assert!(!s.is_revoked("other.test", port, &k).unwrap());
            // Nothing is left of the file the check needs.
            let left = std::fs::read_dir(dir.path().join("app")).unwrap().count();
            assert_eq!(left, 0);
        }
    }

    /// If it cannot be told whether a key is revoked, it is not trusted.
    #[test]
    fn a_failing_check_is_an_error() {
        let k = ed25519();
        let (dir, s) = with_user_file(&format!("@revoked {HASHED} {}\n", line(&k)));
        std::fs::write(dir.path().join("app"), b"in the way").unwrap();
        assert!(s.status("example.test", 22, &k).is_err());
    }

    /// The key of a CA (or a revoked one) is not a key of the host.
    #[test]
    fn marked_lines_are_never_host_keys() {
        let (ca, k) = (ed25519(), ed25519());
        for marker in ["@cert-authority", "@revoked", "@new-marker"] {
            for gap in [" ", "\t", " \t"] {
                for front in ["", " ", "\t"] {
                    let (_d, s) = with_user_file(&format!(
                        "# comment\n{front}{marker}{gap}a.test,example.test {}\nb.test {}\n",
                        line(&ca),
                        line(&k)
                    ));
                    assert!(s.keys_for("example.test", 22).unwrap().is_empty());
                    assert_eq!(s.keys_for("b.test", 22).unwrap(), vec![k.clone()]);
                    let expected = if marker == "@revoked" {
                        HostKeyStatus::Revoked
                    } else {
                        HostKeyStatus::Unknown
                    };
                    assert_eq!(s.status("example.test", 22, &ca).unwrap(), expected);
                }
            }
        }
    }

    #[test]
    fn remove_deletes_only_that_host_and_port() {
        let (_d, s) = store();
        let (a, b, c) = (ed25519(), ed25519(), ed25519());
        s.add("example.test", 22, &a).unwrap();
        s.add("example.test", 2222, &b).unwrap();
        s.add("other.test", 22, &c).unwrap();
        let r = s.remove("example.test", 22).unwrap();
        assert_eq!(
            r,
            RemovedHostKeys {
                removed: 1,
                remaining_read_only: 0
            }
        );
        assert_eq!(
            s.status("example.test", 22, &a).unwrap(),
            HostKeyStatus::Unknown
        );
        assert_eq!(
            s.status("example.test", 2222, &b).unwrap(),
            HostKeyStatus::Trusted
        );
        assert_eq!(
            s.status("other.test", 22, &c).unwrap(),
            HostKeyStatus::Trusted
        );
        // Removing again is a no-op; a missing file is fine too.
        assert_eq!(s.remove("example.test", 22).unwrap().removed, 0);
        assert_eq!(store().1.remove("x", 22).unwrap().removed, 0);
    }

    #[test]
    fn remove_reports_but_never_edits_read_only_sources() {
        let dir = tempfile::tempdir().unwrap();
        let user_file = dir.path().join("user_known_hosts");
        learn_known_hosts_path("example.test", 22, &ed25519(), &user_file).unwrap();
        let before = std::fs::read(&user_file).unwrap();
        let s = FileKnownHosts::new(dir.path().join("app")).with_read_only(&user_file);
        s.add("example.test", 22, &ed25519()).unwrap();
        let r = s.remove("example.test", 22).unwrap();
        assert_eq!(
            r,
            RemovedHostKeys {
                removed: 1,
                remaining_read_only: 1
            }
        );
        assert_eq!(std::fs::read(&user_file).unwrap(), before);
    }

    #[test]
    fn read_only_source_is_consulted_but_not_written() {
        let dir = tempfile::tempdir().unwrap();
        let user_file = dir.path().join("user_known_hosts");
        let k = ed25519();
        learn_known_hosts_path("example.test", 22, &k, &user_file).unwrap();
        let before = std::fs::read(&user_file).unwrap();

        let s = FileKnownHosts::new(dir.path().join("app_known_hosts")).with_read_only(&user_file);
        assert_eq!(
            s.status("example.test", 22, &k).unwrap(),
            HostKeyStatus::Trusted
        );
        s.add("other.test", 22, &ed25519()).unwrap();
        assert_eq!(std::fs::read(&user_file).unwrap(), before);
    }
}
