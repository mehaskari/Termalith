//! Master password for saved secrets (ADR-032): turning it on, off and
//! changing it, unlocking, and the reset when it is forgotten. The wrapped
//! data key is kept in the settings table; it is not secret on its own.

use std::sync::Arc;

use credential_store::{CredentialRef, DataKey, KdfCost, SecretStore, VaultStore, WrappedKey};
use rusqlite::{OptionalExtension, params};
use serde::{Deserialize, Serialize};
use zeroize::Zeroizing;

use crate::AppError;
use crate::sessions::SessionStore;

const MASTER_KEY: &str = "master_key";
pub const MIN_MASTER_PASSWORD: usize = 8;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct MasterStatus {
    /// A master password is set.
    pub protected: bool,
    /// Saved secrets cannot be read until it is entered.
    pub locked: bool,
    /// Saved secrets that could not be encrypted with it at the last try
    /// and are still stored without.
    pub unsealed: usize,
}

#[derive(Serialize, Deserialize)]
struct StoredKey {
    memory: u32,
    iterations: u32,
    lanes: u32,
    salt: String,
    sealed: String,
    /// Whether every saved secret is known to be sealed. Older versions
    /// neither write nor keep it.
    #[serde(default)]
    all_sealed: Option<bool>,
}

fn hex(b: &[u8]) -> String {
    b.iter().map(|x| format!("{x:02x}")).collect()
}

fn unhex(s: &str) -> Option<Vec<u8>> {
    (s.len().is_multiple_of(2))
        .then(|| {
            (0..s.len())
                .step_by(2)
                .map(|i| u8::from_str_radix(s.get(i..i + 2)?, 16).ok())
                .collect()
        })
        .flatten()
}

impl SessionStore {
    fn stored_master_key(&self) -> Result<Option<StoredKey>, AppError> {
        let raw: Option<String> = self
            .conn()
            .query_row(
                "SELECT value FROM settings WHERE key = ?1",
                [MASTER_KEY],
                |r| r.get(0),
            )
            .optional()?;
        raw.map(|raw| {
            serde_json::from_str(&raw)
                .map_err(|_| AppError::Db("the master password record is unreadable".into()))
        })
        .transpose()
    }

    pub fn master_key(&self) -> Result<Option<WrappedKey>, AppError> {
        let Some(k) = self.stored_master_key()? else {
            return Ok(None);
        };
        let salt = unhex(&k.salt)
            .and_then(|s| s.try_into().ok())
            .ok_or_else(|| AppError::Db("the master password record is unreadable".into()))?;
        Ok(Some(WrappedKey {
            cost: KdfCost {
                memory: k.memory,
                iterations: k.iterations,
                lanes: k.lanes,
            },
            salt,
            sealed: unhex(&k.sealed)
                .ok_or_else(|| AppError::Db("the master password record is unreadable".into()))?,
        }))
    }

    fn set_master_key(&self, key: Option<&WrappedKey>, all_sealed: bool) -> Result<(), AppError> {
        match key {
            Some(k) => {
                let json = serde_json::to_string(&StoredKey {
                    memory: k.cost.memory,
                    iterations: k.cost.iterations,
                    lanes: k.cost.lanes,
                    salt: hex(&k.salt),
                    sealed: hex(&k.sealed),
                    all_sealed: Some(all_sealed),
                })
                .map_err(|e| AppError::Db(e.to_string()))?;
                self.conn().execute(
                    "INSERT INTO settings (key, value) VALUES (?1, ?2)
                     ON CONFLICT(key) DO UPDATE SET value = excluded.value",
                    params![MASTER_KEY, json],
                )?
            }
            None => self
                .conn()
                .execute("DELETE FROM settings WHERE key = ?1", [MASTER_KEY])?,
        };
        Ok(())
    }

    fn all_sealed(&self) -> Result<Option<bool>, AppError> {
        Ok(self.stored_master_key()?.and_then(|k| k.all_sealed))
    }

    /// Does nothing without a master password.
    fn set_all_sealed(&self, sealed: bool) -> Result<(), AppError> {
        self.conn().execute(
            "UPDATE settings SET value = json_set(value, '$.all_sealed', json(?2)) WHERE key = ?1",
            params![MASTER_KEY, if sealed { "true" } else { "false" }],
        )?;
        Ok(())
    }

    /// Every saved secret: sessions', shared credentials' (ADR-048) and the
    /// proxy's.
    fn credential_refs(&self) -> Result<Vec<CredentialRef>, AppError> {
        let mut refs: Vec<CredentialRef> = self
            .list()?
            .into_iter()
            .filter_map(|s| s.credential)
            .collect();
        refs.extend(self.shared_credential_refs()?);
        refs.extend(self.proxy_credential()?);
        Ok(refs)
    }
}

/// The master password operations, over the app's session store and the
/// vault in front of the OS credential store.
pub struct MasterPassword {
    pub store: Arc<SessionStore>,
    pub vault: Arc<VaultStore>,
    pub cost: KdfCost,
}

/// Argon2 takes a noticeable moment: off the async runtime.
async fn blocking<T: Send + 'static>(
    f: impl FnOnce() -> Result<T, AppError> + Send + 'static,
) -> Result<T, AppError> {
    tokio::task::spawn_blocking(f)
        .await
        .map_err(|e| AppError::Db(format!("background task failed: {e}")))?
}

fn check_new(password: &str) -> Result<(), AppError> {
    if password.chars().count() < MIN_MASTER_PASSWORD {
        return Err(AppError::invalid(
            "master password",
            format!("must be at least {MIN_MASTER_PASSWORD} characters"),
        ));
    }
    Ok(())
}

impl MasterPassword {
    pub fn status(&self) -> MasterStatus {
        MasterStatus {
            protected: self.vault.is_protected(),
            locked: self.vault.is_locked(),
            unsealed: self.vault.unsealed(),
        }
    }

    fn wrapped(&self) -> Result<WrappedKey, AppError> {
        self.store
            .master_key()?
            .ok_or_else(|| AppError::invalid("master password", "none is set"))
    }

    async fn open(&self, password: Zeroizing<String>) -> Result<DataKey, AppError> {
        let wrapped = self.wrapped()?;
        blocking(move || Ok(DataKey::unlock(&password, &wrapped)?)).await
    }

    /// Sets a master password and seals every saved secret with it.
    pub async fn enable(&self, password: Zeroizing<String>) -> Result<(), AppError> {
        if self.vault.is_protected() {
            return Err(AppError::invalid("master password", "is already set"));
        }
        check_new(&password)?;
        let cost = self.cost;
        let (key, wrapped) = blocking(move || Ok(DataKey::create(&password, cost)?)).await?;
        // The wrapped key first: a secret sealed with a key that was not
        // saved would be lost.
        self.store.set_master_key(Some(&wrapped), false)?;
        self.vault.unlock(key);
        // Protection is on from here even if one secret fails: others may
        // be sealed already, and need the key.
        self.seal_plain(self.store.credential_refs()?, true).await
    }

    /// Seals those of `refs` that are still plain. When they are `all` there
    /// are, records that none is left.
    async fn seal_plain(&self, refs: Vec<CredentialRef>, all: bool) -> Result<(), AppError> {
        let (store, vault) = (Arc::clone(&self.store), Arc::clone(&self.vault));
        blocking(move || {
            let missing = vault.seal_plain(&refs)?;
            // A secret that should be there may only be out of reach (no
            // credential store this time), so it is looked for again.
            let without = store.credentials_without_password()?;
            if all && missing.iter().all(|r| without.contains(r)) {
                store.set_all_sealed(true)?;
            }
            Ok(())
        })
        .await
    }

    pub async fn unlock(&self, password: Zeroizing<String>) -> Result<(), AppError> {
        let key = self.open(password).await?;
        self.vault.unlock(key);
        // What is still plain. Not looked for at every unlock: macOS may ask
        // the user for each secret read. A failure must not keep the user
        // out; the status counts them.
        let sealed = self.store.all_sealed();
        let all = !(cfg!(target_os = "macos") && matches!(sealed, Ok(None)));
        let refs = match sealed {
            Ok(Some(true)) => return Ok(()),
            // Set by an older version: 0.8 left the shared credentials
            // plain. The rest it sealed, or said at once that it could not;
            // on macOS that is not worth a question for each password.
            Ok(None) if !all => self.store.shared_credential_refs(),
            _ => self.store.credential_refs(),
        };
        if let Ok(refs) = refs {
            let _ = self.seal_plain(refs, all).await;
        }
        Ok(())
    }

    pub fn lock(&self) {
        self.vault.lock();
    }

    /// A new master password for the same data key.
    pub async fn change(
        &self,
        old: Zeroizing<String>,
        new: Zeroizing<String>,
    ) -> Result<(), AppError> {
        check_new(&new)?;
        let key = self.open(old).await?;
        let cost = self.cost;
        let (key, wrapped) = blocking(move || {
            let wrapped = key.wrap(&new, cost)?;
            Ok((key, wrapped))
        })
        .await?;
        let all_sealed = self.store.all_sealed()? == Some(true);
        self.store.set_master_key(Some(&wrapped), all_sealed)?;
        self.vault.unlock(key);
        Ok(())
    }

    /// Removes the master password; saved secrets are stored plain again.
    pub async fn disable(&self, password: Zeroizing<String>) -> Result<(), AppError> {
        let key = self.open(password).await?;
        self.vault.unlock(key);
        // If it fails half way, the next unlock seals again what is plain.
        self.store.set_all_sealed(false)?;
        self.vault.unprotect(&self.store.credential_refs()?)?;
        self.store.set_master_key(None, false)
    }

    /// For a forgotten master password: deletes every saved secret (they
    /// cannot be opened any more) and the master password itself.
    pub fn reset(&self) -> Result<(), AppError> {
        for session in self.store.list()? {
            if let Some(r) = &session.credential {
                self.vault.delete(r)?;
                self.store.set_credential(&session.id, None)?;
            }
        }
        // Shared credentials stay, without their passwords.
        for r in self.store.shared_credential_refs()? {
            self.vault.delete(&r)?;
            self.store.mark_credential_password(&r, false)?;
        }
        if let Some(r) = self.store.proxy_credential()? {
            self.vault.delete(&r)?;
            self.store.set_proxy_credential(None)?;
        }
        self.store.set_master_key(None, false)?;
        self.vault.reset();
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use credential_store::MemorySecretStore;

    const FAST: KdfCost = KdfCost {
        memory: 64,
        iterations: 1,
        lanes: 1,
    };

    fn pw(s: &str) -> Zeroizing<String> {
        Zeroizing::new(s.to_owned())
    }

    /// A random password per run, so no secret is written in the source.
    fn random_password() -> String {
        let mut b = [0u8; 12];
        getrandom::fill(&mut b).unwrap();
        b.iter().map(|x| format!("{x:02x}")).collect()
    }

    fn rig() -> (MasterPassword, Arc<MemorySecretStore>, CredentialRef) {
        let store = Arc::new(SessionStore::open_in_memory().unwrap());
        let os = Arc::new(MemorySecretStore::default());
        let vault = Arc::new(VaultStore::new(os.clone(), false));
        let cred = CredentialRef::generate().unwrap();
        store.set_proxy_credential(Some(&cred)).unwrap();
        vault.put(&cred, b"proxy secret").unwrap();
        (
            MasterPassword {
                store,
                vault,
                cost: FAST,
            },
            os,
            cred,
        )
    }

    #[tokio::test]
    async fn enable_lock_unlock_change_disable() {
        let (m, os, cred) = rig();
        let (first, second, wrong) = (random_password(), random_password(), random_password());
        assert!(m.enable(pw("short")).await.is_err(), "too short");
        m.enable(pw(&first)).await.unwrap();
        assert!(m.store.master_key().unwrap().is_some());
        assert_ne!(os.get(&cred).unwrap().unwrap().as_slice(), b"proxy secret");

        m.lock();
        assert_eq!(
            m.status(),
            MasterStatus {
                protected: true,
                locked: true,
                unsealed: 0
            }
        );
        assert!(m.vault.get(&cred).is_err());
        assert!(matches!(
            m.unlock(pw(&wrong)).await,
            Err(AppError::Secret(
                credential_store::SecretError::WrongPassword
            ))
        ));
        m.unlock(pw(&first)).await.unwrap();
        assert_eq!(
            m.vault.get(&cred).unwrap().unwrap().as_slice(),
            b"proxy secret"
        );

        m.change(pw(&first), pw(&second)).await.unwrap();
        m.lock();
        assert!(m.unlock(pw(&first)).await.is_err());
        m.unlock(pw(&second)).await.unwrap();

        // A store reopened later starts locked and opens with the new password.
        let again = MasterPassword {
            store: Arc::clone(&m.store),
            vault: Arc::new(VaultStore::new(os.clone(), true)),
            cost: FAST,
        };
        again.unlock(pw(&second)).await.unwrap();

        m.disable(pw(&second)).await.unwrap();
        assert!(!m.status().protected);
        assert!(m.store.master_key().unwrap().is_none());
        assert_eq!(os.get(&cred).unwrap().unwrap().as_slice(), b"proxy secret");
    }

    /// A shared credential (ADR-048) with `secret` saved.
    fn shared(m: &MasterPassword, name: &str, secret: &[u8]) -> CredentialRef {
        let (_, r) = m.store.create_credential(name, "netops").unwrap();
        m.vault.put(&r, secret).unwrap();
        m.store.mark_credential_password(&r, true).unwrap();
        r
    }

    #[tokio::test]
    async fn shared_credentials_are_sealed_and_survive_turning_it_off() {
        let (m, os, _) = rig();
        let master = random_password();
        let (first, second) = (random_password(), random_password());
        let before = shared(&m, "before", first.as_bytes());
        m.enable(pw(&master)).await.unwrap();
        assert!(credential_store::is_sealed(
            &os.get(&before).unwrap().unwrap()
        ));
        let during = shared(&m, "during", second.as_bytes());
        assert!(credential_store::is_sealed(
            &os.get(&during).unwrap().unwrap()
        ));
        m.lock();
        assert!(m.vault.get(&before).is_err(), "needs the master password");

        m.disable(pw(&master)).await.unwrap();
        assert_eq!(
            os.get(&before).unwrap().unwrap().as_slice(),
            first.as_bytes()
        );
        assert_eq!(
            os.get(&during).unwrap().unwrap().as_slice(),
            second.as_bytes()
        );
    }

    #[tokio::test]
    async fn unlocking_seals_what_an_older_version_left_plain() {
        let (m, os, _) = rig();
        let master = random_password();
        m.enable(pw(&master)).await.unwrap();
        let secret = random_password();
        let r = shared(&m, "left plain", secret.as_bytes());
        os.put(&r, secret.as_bytes()).unwrap();
        // Its record does not say whether everything is sealed.
        m.store
            .conn()
            .execute(
                "UPDATE settings SET value = json_remove(value, '$.all_sealed') WHERE key = ?1",
                [MASTER_KEY],
            )
            .unwrap();
        m.lock();
        m.unlock(pw(&master)).await.unwrap();
        assert!(credential_store::is_sealed(&os.get(&r).unwrap().unwrap()));
        assert_eq!(
            m.vault.get(&r).unwrap().unwrap().as_slice(),
            secret.as_bytes()
        );
    }

    /// An OS store that refuses to write the entries in `refuse`, and counts
    /// what is read.
    #[derive(Default)]
    struct Flaky {
        items: MemorySecretStore,
        refuse: std::sync::Mutex<Vec<CredentialRef>>,
        reads: std::sync::atomic::AtomicUsize,
    }

    impl Flaky {
        fn refuse(&self, refs: &[&CredentialRef]) {
            *self.refuse.lock().unwrap() = refs.iter().map(|r| (*r).clone()).collect();
        }
        fn is_sealed(&self, r: &CredentialRef) -> bool {
            credential_store::is_sealed(&self.items.get(r).unwrap().unwrap())
        }
    }

    impl SecretStore for Flaky {
        fn put(
            &self,
            r: &CredentialRef,
            secret: &[u8],
        ) -> Result<(), credential_store::SecretError> {
            if self.refuse.lock().unwrap().contains(r) {
                return Err(credential_store::SecretError::Platform("refused".into()));
            }
            self.items.put(r, secret)
        }
        fn get(
            &self,
            r: &CredentialRef,
        ) -> Result<Option<Zeroizing<Vec<u8>>>, credential_store::SecretError> {
            self.reads
                .fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            self.items.get(r)
        }
        fn delete(&self, r: &CredentialRef) -> Result<(), credential_store::SecretError> {
            self.items.delete(r)
        }
    }

    /// One secret of every kind (a session's, the proxy's, a shared
    /// credential's), saved without a master password.
    fn every_kind() -> (MasterPassword, Arc<Flaky>, Vec<(CredentialRef, String)>) {
        let store = Arc::new(SessionStore::open_in_memory().unwrap());
        let os = Arc::new(Flaky::default());
        let m = MasterPassword {
            vault: Arc::new(VaultStore::new(os.clone(), false)),
            store,
            cost: FAST,
        };
        let secrets: Vec<String> = (0..3).map(|_| random_password()).collect();
        let input: crate::SessionInput = serde_json::from_value(serde_json::json!({
            "name": "router", "host": "192.0.2.1", "port": 22, "username": "admin",
            "auth": { "kind": "password" }, "folder": null,
        }))
        .unwrap();
        let session = m.store.create(&input).unwrap();
        let of_session = CredentialRef::generate().unwrap();
        m.store
            .set_credential(&session.id, Some(&of_session))
            .unwrap();
        let of_proxy = CredentialRef::generate().unwrap();
        m.store.set_proxy_credential(Some(&of_proxy)).unwrap();
        let of_shared = shared(&m, "netops", secrets[2].as_bytes());
        m.vault.put(&of_session, secrets[0].as_bytes()).unwrap();
        m.vault.put(&of_proxy, secrets[1].as_bytes()).unwrap();
        let refs = [of_session, of_proxy, of_shared];
        (m, os, refs.into_iter().zip(secrets).collect())
    }

    fn assert_readable(m: &MasterPassword, saved: &[(CredentialRef, String)]) {
        for (r, secret) in saved {
            assert_eq!(
                m.vault.get(r).unwrap().unwrap().as_slice(),
                secret.as_bytes()
            );
        }
    }

    /// Whatever kind of secret fails, it stays usable, is reported, and is
    /// sealed at a later unlock.
    #[tokio::test]
    async fn sealing_that_failed_is_tried_again_at_the_next_unlock() {
        for failing in 0..3 {
            let (m, os, saved) = every_kind();
            let master = random_password();
            let (bad, _) = &saved[failing];
            os.refuse(&[bad]);
            assert!(m.enable(pw(&master)).await.is_err(), "reported");
            assert_eq!(m.status().unsealed, 1);
            for (r, _) in &saved {
                assert_eq!(os.is_sealed(r), r != bad);
            }
            assert_readable(&m, &saved);

            // Still failing: unlocking works all the same.
            m.lock();
            m.unlock(pw(&master)).await.unwrap();
            assert_eq!(
                m.status(),
                MasterStatus {
                    protected: true,
                    locked: false,
                    unsealed: 1
                }
            );
            assert_readable(&m, &saved);

            os.refuse(&[]);
            m.lock();
            m.unlock(pw(&master)).await.unwrap();
            assert_eq!(m.status().unsealed, 0);
            assert!(saved.iter().all(|(r, _)| os.is_sealed(r)));
            assert_readable(&m, &saved);
        }
    }

    /// Reading a secret may make the OS ask the user.
    #[tokio::test]
    async fn unlocking_reads_no_secrets_once_all_are_sealed() {
        let (m, os, saved) = every_kind();
        // One without a password does not count as missing.
        m.store.create_credential("empty", "netops").unwrap();
        let (master, other) = (random_password(), random_password());
        m.enable(pw(&master)).await.unwrap();
        m.change(pw(&master), pw(&other)).await.unwrap();
        m.lock();
        let before = os.reads.load(std::sync::atomic::Ordering::Relaxed);
        m.unlock(pw(&other)).await.unwrap();
        assert_eq!(os.reads.load(std::sync::atomic::Ordering::Relaxed), before);
        assert_readable(&m, &saved);
    }

    /// A record of an older version. On macOS only the shared credentials
    /// are looked at, as each of the others could mean a question; so it is
    /// not taken for "all sealed".
    #[tokio::test]
    async fn the_first_unlock_after_an_update_asks_little() {
        let (m, os, saved) = every_kind();
        let master = random_password();
        m.enable(pw(&master)).await.unwrap();
        os.items.put(&saved[2].0, saved[2].1.as_bytes()).unwrap();
        m.store
            .conn()
            .execute(
                "UPDATE settings SET value = json_remove(value, '$.all_sealed') WHERE key = ?1",
                [MASTER_KEY],
            )
            .unwrap();
        let reads = || os.reads.load(std::sync::atomic::Ordering::Relaxed);
        let mac = cfg!(target_os = "macos");
        for looked_at in if mac { [1, 1] } else { [3, 0] } {
            m.lock();
            let before = reads();
            m.unlock(pw(&master)).await.unwrap();
            assert_eq!(reads() - before, looked_at);
            assert!(os.is_sealed(&saved[2].0));
            assert_eq!(m.store.all_sealed().unwrap(), (!mac).then_some(true));
        }
        assert_readable(&m, &saved);
    }

    /// Without its credential store Termalith runs on an empty one: that
    /// says nothing about the secrets in the real one.
    #[tokio::test]
    async fn secrets_that_are_out_of_reach_are_not_taken_for_sealed() {
        let (m, os, saved) = every_kind();
        let master = random_password();
        os.refuse(&[&saved[0].0]);
        assert!(m.enable(pw(&master)).await.is_err());
        os.refuse(&[]);
        let start = |os: Arc<dyn SecretStore>| MasterPassword {
            store: Arc::clone(&m.store),
            vault: Arc::new(VaultStore::new(os, true)),
            cost: FAST,
        };
        let without = start(Arc::new(MemorySecretStore::default()));
        without.unlock(pw(&master)).await.unwrap();
        assert!(!os.is_sealed(&saved[0].0));
        start(os.clone()).unlock(pw(&master)).await.unwrap();
        assert!(os.is_sealed(&saved[0].0));
    }

    /// Turning it off that fails half way leaves it on, with some secrets
    /// plain already.
    #[tokio::test]
    async fn turning_it_off_half_way_is_repaired_at_the_next_unlock() {
        let (m, os, saved) = every_kind();
        let master = random_password();
        m.enable(pw(&master)).await.unwrap();
        os.refuse(&[&saved[1].0]);
        assert!(m.disable(pw(&master)).await.is_err());
        assert!(m.status().protected);
        assert!(saved.iter().any(|(r, _)| !os.is_sealed(r)));
        assert_readable(&m, &saved);
        os.refuse(&[]);
        m.lock();
        m.unlock(pw(&master)).await.unwrap();
        assert!(saved.iter().all(|(r, _)| os.is_sealed(r)));
        assert_readable(&m, &saved);
    }

    #[tokio::test]
    async fn reset_keeps_shared_credentials_without_their_passwords() {
        let (m, os, _) = rig();
        m.enable(pw(&random_password())).await.unwrap();
        let r = shared(&m, "switches", random_password().as_bytes());
        m.lock();
        m.reset().unwrap();
        assert!(os.get(&r).unwrap().is_none());
        let list = m.store.list_credentials().unwrap();
        assert_eq!(list.len(), 1);
        assert!(!list[0].has_password);
    }

    #[tokio::test]
    async fn reset_forgets_secrets_and_the_password() {
        let (m, os, cred) = rig();
        m.enable(pw(&random_password())).await.unwrap();
        m.lock();
        m.reset().unwrap();
        assert!(!m.status().protected);
        assert!(m.store.master_key().unwrap().is_none());
        assert!(m.store.proxy_credential().unwrap().is_none());
        assert!(os.get(&cred).unwrap().is_none());
    }
}
