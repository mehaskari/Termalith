//! Shared credentials (ADR-048) through the connector, without a server:
//! whose password is used, and that one session never changes or deletes
//! the password every other session uses.

use std::sync::Arc;
use std::time::Duration;

use app_core::{
    AppError, AuthMethod, ConnectRequest, Connector, CredentialId, LoginAs, PasswordInput,
    PromptBroker, SessionId, SessionInput, SessionStore,
};
use credential_store::{CredentialRef, MemorySecretStore, SecretError, SecretStore};
use protocol_ssh::FileKnownHosts;
use zeroize::Zeroizing;

/// Neither saves nor deletes, like a locked keychain.
struct UnavailableStore;

impl SecretStore for UnavailableStore {
    fn put(&self, _: &CredentialRef, _: &[u8]) -> Result<(), SecretError> {
        Err(SecretError::Unavailable("locked".into()))
    }
    fn get(&self, _: &CredentialRef) -> Result<Option<Zeroizing<Vec<u8>>>, SecretError> {
        Ok(None)
    }
    fn delete(&self, _: &CredentialRef) -> Result<(), SecretError> {
        Err(SecretError::Unavailable("locked".into()))
    }
}

fn connector(secrets: Arc<dyn SecretStore>) -> (Connector, tempfile::TempDir) {
    let dir = tempfile::tempdir().unwrap();
    let c = Connector {
        sessions: Arc::new(SessionStore::open_in_memory().unwrap()),
        secrets,
        known_hosts: Arc::new(FileKnownHosts::new(dir.path().join("known_hosts"))),
        broker: Arc::new(PromptBroker::new(|_| {}, Duration::from_secs(1))),
        timeout: Duration::from_secs(2),
        agent: None,
        kbd: None,
    };
    (c, dir)
}

fn session(c: &Connector, name: &str, credential: Option<&CredentialId>) -> SessionId {
    // Parsed from JSON, so new optional fields need no change here.
    let mut input: SessionInput = serde_json::from_value(serde_json::json!({
        "name": name, "host": "127.0.0.1", "port": 9, "username": "own",
        "auth": { "kind": "password" }, "folder": null,
    }))
    .unwrap();
    input.credential_id = credential.cloned();
    c.sessions.create(&input).unwrap().id
}

fn secret() -> Zeroizing<String> {
    static N: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
    let n = N.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    Zeroizing::new(format!("s-{}-{n}", std::process::id()))
}

/// The saved password of credential `id`, and what the list says about it.
async fn shared_password(c: &Connector, id: &CredentialId) -> (Option<String>, bool) {
    let cref = c.sessions.credential_ref(id).unwrap();
    let list = c.sessions.list_credentials().unwrap();
    let listed = list.iter().find(|x| &x.id == id).unwrap().has_password;
    let saved = c.saved_secret(Some(cref)).await.map(|s| s.to_string());
    (saved, listed)
}

#[tokio::test]
async fn the_shared_password_is_never_tried_for_another_user() {
    let (c, _dir) = connector(Arc::new(MemorySecretStore::default()));
    let password = secret();
    let cred = c
        .save_credential(None, "switches", "netops", Some(password.clone()), false)
        .await
        .unwrap();
    let id = session(&c, "sw1", Some(&cred));
    for remember in [false, true] {
        let r = c
            .connect(ConnectRequest::Saved {
                id: id.clone(),
                secret: PasswordInput::None,
                login_as: Some(LoginAs {
                    username: "backup".into(),
                    remember,
                }),
            })
            .await;
        assert!(
            matches!(r, Err(AppError::PasswordRequired)),
            "must ask for that user's password (remember: {remember})"
        );
    }
    assert_eq!(
        shared_password(&c, &cred).await,
        (Some(password.to_string()), true)
    );
}

#[tokio::test]
async fn one_session_cannot_delete_the_shared_password() {
    let (c, _dir) = connector(Arc::new(MemorySecretStore::default()));
    let password = secret();
    let cred = c
        .save_credential(None, "switches", "netops", Some(password.clone()), false)
        .await
        .unwrap();
    let id = session(&c, "sw1", Some(&cred));

    c.forget_secret(&id).await.unwrap();
    // Another login method: only the session's own secret goes.
    let mut input = c.sessions.get(&id).unwrap().input;
    input.auth = AuthMethod::Agent;
    c.update_session(&id, &input).await.unwrap();
    c.delete_session(&id).await.unwrap();

    assert_eq!(
        shared_password(&c, &cred).await,
        (Some(password.to_string()), true)
    );
}

#[tokio::test]
async fn changing_the_login_method_deletes_the_sessions_own_secret() {
    let (c, _dir) = connector(Arc::new(MemorySecretStore::default()));
    let id = session(&c, "own", None);
    assert_eq!(c.remember(&id, None, Some(secret()), true).await, None);
    let own = c.sessions.get(&id).unwrap().credential.unwrap();
    let mut input = c.sessions.get(&id).unwrap().input;
    input.auth = AuthMethod::Agent;
    let rec = c.update_session(&id, &input).await.unwrap();
    assert!(!rec.has_saved_secret);
    assert_eq!(c.saved_secret(Some(own)).await, None, "nothing left behind");
}

#[tokio::test]
async fn a_key_keeps_its_own_passphrase_next_to_a_credential() {
    let (c, dir) = connector(Arc::new(MemorySecretStore::default()));
    let password = secret();
    let cred = c
        .save_credential(None, "switches", "netops", Some(password.clone()), false)
        .await
        .unwrap();
    let id = session(&c, "with key", Some(&cred));
    let mut input = c.sessions.get(&id).unwrap().input;
    input.auth = AuthMethod::KeyFile {
        path: dir.path().join("id_ed25519"),
    };
    c.update_session(&id, &input).await.unwrap();

    let used = c.sessions.get_for_connect(&id).unwrap();
    assert_eq!(used.input.username, "netops", "the credential's user");
    assert!(
        used.credential.is_none(),
        "not its password as a passphrase"
    );
    // A passphrase typed and saved belongs to this session.
    let passphrase = secret();
    assert_eq!(
        c.remember(&id, used.credential, Some(passphrase.clone()), true)
            .await,
        None
    );
    assert_eq!(
        shared_password(&c, &cred).await,
        (Some(password.to_string()), true)
    );
    let own = c.sessions.get_for_connect(&id).unwrap().credential;
    assert_eq!(
        c.saved_secret(own).await.map(|s| s.to_string()),
        Some(passphrase.to_string())
    );
}

#[tokio::test]
async fn a_credential_that_could_not_be_saved_can_be_saved_again() {
    let (c, _dir) = connector(Arc::new(UnavailableStore));
    let save = |password| c.save_credential(None, "switches", "netops", password, false);
    assert!(save(Some(secret())).await.is_err());
    assert!(c.sessions.list_credentials().unwrap().is_empty());
    save(None).await.expect("the name is still free");
}
