//! Shared credentials (ADR-048): a named user name and password that many
//! sessions use, so a changed password is entered once. The password lives
//! in the secret store under the credential's [`CredentialRef`]; the
//! database holds only the reference and whether a password is saved.

use credential_store::CredentialRef;
use rusqlite::{OptionalExtension, params};
use serde::{Deserialize, Serialize};

use crate::AppError;
use crate::sessions::{AuthMethod, SessionId, SessionRecord, SessionStore, now};

#[cfg_attr(
    feature = "ts",
    derive(ts_rs::TS),
    ts(export, export_to = "../../../apps/desktop/src/generated/")
)]
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(transparent)]
pub struct CredentialId(pub(crate) String);

impl CredentialId {
    fn generate() -> Result<Self, AppError> {
        let mut b = [0u8; 12];
        getrandom::fill(&mut b).map_err(|e| AppError::Db(e.to_string()))?;
        Ok(Self(format!(
            "cred-{}",
            b.iter().map(|x| format!("{x:02x}")).collect::<String>()
        )))
    }

    pub fn parse(s: &str) -> Result<Self, AppError> {
        let ok = s.strip_prefix("cred-").is_some_and(|h| {
            h.len() == 24
                && h.bytes()
                    .all(|c| c.is_ascii_digit() || (b'a'..=b'f').contains(&c))
        });
        if ok {
            Ok(Self(s.to_owned()))
        } else {
            Err(AppError::invalid("credential id", "malformed"))
        }
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

/// A shared credential as the UI sees it (never the password).
#[cfg_attr(
    feature = "ts",
    derive(ts_rs::TS),
    ts(export, export_to = "../../../apps/desktop/src/generated/")
)]
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Credential {
    pub id: CredentialId,
    pub name: String,
    pub username: String,
    /// Whether a password is saved for it.
    pub has_password: bool,
    /// How many sessions use it.
    pub sessions: u32,
}

fn validate(name: &str, username: &str) -> Result<(), AppError> {
    let name = name.trim();
    if name.is_empty() || name.chars().count() > 100 || name.chars().any(char::is_control) {
        return Err(AppError::invalid("credential name", "1-100 characters"));
    }
    let user = username.trim();
    if user.is_empty()
        || user.chars().count() > 128
        || user.chars().any(char::is_whitespace)
        || user.starts_with('-')
        || user.starts_with('/')
    {
        return Err(AppError::invalid(
            "credential user name",
            "required, no spaces, not starting with '-' or '/'",
        ));
    }
    Ok(())
}

fn unique_name(e: rusqlite::Error) -> AppError {
    match e {
        rusqlite::Error::SqliteFailure(f, _)
            if f.code == rusqlite::ErrorCode::ConstraintViolation =>
        {
            AppError::invalid("credential name", "already used")
        }
        other => other.into(),
    }
}

impl SessionStore {
    pub fn list_credentials(&self) -> Result<Vec<Credential>, AppError> {
        let conn = self.conn();
        let mut stmt = conn.prepare(
            "SELECT c.id, c.name, c.username, c.has_password,
                    (SELECT COUNT(*) FROM sessions s WHERE s.credential_id = c.id)
             FROM credentials c ORDER BY c.name COLLATE NOCASE",
        )?;
        let rows = stmt.query_map([], |r| {
            Ok(Credential {
                id: CredentialId(r.get(0)?),
                name: r.get(1)?,
                username: r.get(2)?,
                has_password: r.get::<_, i64>(3)? != 0,
                sessions: r.get(4)?,
            })
        })?;
        rows.map(|r| r.map_err(AppError::from)).collect()
    }

    /// Creates a credential with a fresh secret-store reference (no
    /// password yet).
    pub fn create_credential(
        &self,
        name: &str,
        username: &str,
    ) -> Result<(CredentialId, CredentialRef), AppError> {
        validate(name, username)?;
        let id = CredentialId::generate()?;
        let cred = CredentialRef::generate()?;
        let t = now();
        self.conn()
            .execute(
                "INSERT INTO credentials (id, name, username, credential_ref, created_at, updated_at)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?5)",
                params![id.as_str(), name.trim(), username.trim(), cred.as_str(), t],
            )
            .map_err(unique_name)?;
        Ok((id, cred))
    }

    pub fn update_credential(
        &self,
        id: &CredentialId,
        name: &str,
        username: &str,
    ) -> Result<(), AppError> {
        validate(name, username)?;
        let n = self
            .conn()
            .execute(
                "UPDATE credentials SET name = ?2, username = ?3, updated_at = ?4 WHERE id = ?1",
                params![id.as_str(), name.trim(), username.trim(), now()],
            )
            .map_err(unique_name)?;
        if n == 0 {
            return Err(AppError::NotFound);
        }
        Ok(())
    }

    /// The secret-store reference of credential `id`.
    pub fn credential_ref(&self, id: &CredentialId) -> Result<CredentialRef, AppError> {
        let s: String = self
            .conn()
            .query_row(
                "SELECT credential_ref FROM credentials WHERE id = ?1",
                [id.as_str()],
                |r| r.get(0),
            )
            .optional()?
            .ok_or(AppError::NotFound)?;
        CredentialRef::parse(&s).map_err(|_| AppError::Db("bad credential ref".into()))
    }

    /// The secret-store references of every shared credential.
    pub(crate) fn shared_credential_refs(&self) -> Result<Vec<CredentialRef>, AppError> {
        self.refs("SELECT credential_ref FROM credentials")
    }

    /// Those of shared credentials that never got a password.
    pub(crate) fn credentials_without_password(&self) -> Result<Vec<CredentialRef>, AppError> {
        self.refs("SELECT credential_ref FROM credentials WHERE has_password = 0")
    }

    fn refs(&self, sql: &str) -> Result<Vec<CredentialRef>, AppError> {
        let conn = self.conn();
        let mut stmt = conn.prepare(sql)?;
        let rows = stmt.query_map([], |r| r.get::<_, String>(0))?;
        // An unreadable reference cannot name a secret.
        Ok(rows
            .collect::<Result<Vec<_>, _>>()?
            .iter()
            .filter_map(|s| CredentialRef::parse(s).ok())
            .collect())
    }

    /// Records that a password is (or is no longer) saved under `cred`,
    /// if it belongs to a shared credential; other references are ignored.
    pub fn mark_credential_password(
        &self,
        cred: &CredentialRef,
        saved: bool,
    ) -> Result<(), AppError> {
        self.conn().execute(
            "UPDATE credentials SET has_password = ?2, updated_at = ?3 WHERE credential_ref = ?1",
            params![cred.as_str(), i64::from(saved), now()],
        )?;
        Ok(())
    }

    /// Deletes credential `id` and unlinks its sessions; returns its
    /// reference so the caller deletes the secret.
    pub fn delete_credential(&self, id: &CredentialId) -> Result<CredentialRef, AppError> {
        let cred = self.credential_ref(id)?;
        let mut conn = self.conn();
        let tx = conn.transaction()?;
        tx.execute(
            "UPDATE sessions SET credential_id = NULL WHERE credential_id = ?1",
            [id.as_str()],
        )?;
        tx.execute("DELETE FROM credentials WHERE id = ?1", [id.as_str()])?;
        tx.commit()?;
        Ok(cred)
    }

    pub(crate) fn credential_exists(&self, id: &CredentialId) -> Result<bool, AppError> {
        Ok(self
            .conn()
            .query_row(
                "SELECT 1 FROM credentials WHERE id = ?1",
                [id.as_str()],
                |_| Ok(()),
            )
            .optional()?
            .is_some())
    }

    /// Session `id` as a connection uses it: with a shared credential, its
    /// user name and secret reference replace the session's own. A session
    /// with a key keeps its own secret: that is the key's passphrase.
    pub fn get_for_connect(&self, id: &SessionId) -> Result<SessionRecord, AppError> {
        let mut rec = self.get(id)?;
        if let Some(cid) = rec.input.credential_id.clone() {
            let row: Option<(String, String, i64)> = self
                .conn()
                .query_row(
                    "SELECT username, credential_ref, has_password FROM credentials WHERE id = ?1",
                    [cid.as_str()],
                    |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
                )
                .optional()?;
            if let Some((user, cref, has)) = row {
                rec.input.username = user;
                if rec.input.auth == AuthMethod::Password {
                    rec.credential = Some(
                        CredentialRef::parse(&cref)
                            .map_err(|_| AppError::Db("bad credential ref".into()))?,
                    );
                    rec.has_saved_secret = has != 0;
                }
            }
        }
        Ok(rec)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sessions::{SessionInput, SessionProtocol};

    fn input(name: &str) -> SessionInput {
        SessionInput {
            name: name.into(),
            host: "10.0.0.1".into(),
            port: 22,
            username: "own".into(),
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
        }
    }

    #[test]
    fn credentials_are_listed_used_and_deleted() {
        let store = SessionStore::open_in_memory().unwrap();
        let (id, cref) = store.create_credential("Switches", "netops").unwrap();
        assert!(
            store.create_credential("switches", "x").is_err(),
            "unique name"
        );
        assert!(store.create_credential("bad", "a b").is_err());

        let mut s = input("sw1");
        s.credential_id = Some(id.clone());
        let rec = store.create(&s).unwrap();
        assert_eq!(rec.input.credential_id.as_ref(), Some(&id));
        assert_eq!(rec.input.username, "own", "stored as typed");

        let used = store.get_for_connect(&rec.id).unwrap();
        assert_eq!(used.input.username, "netops");
        assert_eq!(used.credential.as_ref(), Some(&cref));
        assert!(!used.has_saved_secret);

        store.mark_credential_password(&cref, true).unwrap();
        let list = store.list_credentials().unwrap();
        assert_eq!(list.len(), 1);
        assert!(list[0].has_password);
        assert_eq!(list[0].sessions, 1);

        store
            .update_credential(&id, "Core switches", "admin")
            .unwrap();
        assert_eq!(
            store.get_for_connect(&rec.id).unwrap().input.username,
            "admin"
        );

        assert_eq!(store.delete_credential(&id).unwrap(), cref);
        let after = store.get(&rec.id).unwrap();
        assert_eq!(after.input.credential_id, None);
        assert_eq!(
            store.get_for_connect(&rec.id).unwrap().input.username,
            "own"
        );
    }

    #[test]
    fn a_session_cannot_point_to_a_missing_credential() {
        let store = SessionStore::open_in_memory().unwrap();
        let mut s = input("x");
        s.credential_id = Some(CredentialId::parse("cred-000000000000000000000000").unwrap());
        assert!(store.create(&s).is_err());
    }
}
