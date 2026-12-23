//! What users keep must stay readable: databases, settings, session exports
//! and shared session files of released versions. The samples are written
//! out as those versions wrote them; do not adapt them to a changed format.

use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

use app_core::{
    AppError, AuthMethod, Connector, CursorStyle, PromptBroker, ProxyType, SerialFlow,
    SerialParity, SessionId, SessionProtocol, SessionRecord, SessionStore, Settings,
    SharedLocation, Theme, export_sessions, import_sessions,
};
use credential_store::{CredentialRef, MemorySecretStore};
use protocol_ssh::FileKnownHosts;
use rusqlite::Connection;
use serde_json::{Value, json};

/// An absolute path on the system the tests run on.
fn key_path() -> &'static str {
    if cfg!(windows) {
        r"C:\Users\me\.ssh\id_ed25519"
    } else {
        "/home/me/.ssh/id_ed25519"
    }
}

fn export_of(version: u32, sessions: Value) -> String {
    json!({ "format": "termalith-sessions", "version": version, "sessions": sessions }).to_string()
}

fn named<'a>(all: &'a [SessionRecord], name: &str) -> &'a SessionRecord {
    all.iter()
        .find(|s| s.input.name == name)
        .unwrap_or_else(|| panic!("{name} is missing"))
}

// ---------------------------------------------------------------- database

/// Table name -> its columns, for every table of the database at `path`.
fn layout(path: &Path) -> Vec<(String, Vec<String>)> {
    let conn = Connection::open(path).unwrap();
    let mut tables = conn
        .prepare("SELECT name FROM sqlite_master WHERE name NOT LIKE 'sqlite_%' ORDER BY name")
        .unwrap();
    let names: Vec<String> = tables
        .query_map([], |r| r.get(0))
        .unwrap()
        .collect::<Result<_, _>>()
        .unwrap();
    names
        .into_iter()
        .map(|t| {
            let mut q = conn
                .prepare("SELECT name || ' ' || type || ' ' || \"notnull\" || ' ' || ifnull(dflt_value, '-') FROM pragma_table_info(?1)")
                .unwrap();
            let columns = q
                .query_map([&t], |r| r.get(0))
                .unwrap()
                .collect::<Result<_, _>>()
                .unwrap();
            (t, columns)
        })
        .collect()
}

#[test]
fn a_database_of_the_first_release_keeps_everything() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("termalith.db");
    let [password, proxy] = [(); 2].map(|()| CredentialRef::generate().unwrap());
    let sealed = CredentialRef::generate().unwrap();
    let sealed = sealed.as_str().rsplit('-').next().unwrap().to_owned();
    {
        let conn = Connection::open(&path).unwrap();
        conn.execute_batch(include_str!("fixtures/v0.5.0.sql"))
            .unwrap();
        conn.execute(
            "UPDATE sessions SET key_path = ?1 WHERE name = 'app'",
            [key_path()],
        )
        .unwrap();
        conn.execute(
            "UPDATE sessions SET credential_ref = ?1 WHERE name = 'bastion'",
            [password.as_str()],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO settings VALUES ('proxy_credential', ?1)",
            [proxy.as_str()],
        )
        .unwrap();
        let master = json!({ "memory": 19456, "iterations": 2, "lanes": 1, "salt": sealed, "sealed": sealed });
        conn.execute(
            "INSERT INTO settings VALUES ('master_key', ?1)",
            [master.to_string()],
        )
        .unwrap();
    }

    let store = SessionStore::open(&path).unwrap();
    assert!(dir.path().join("termalith.db.v20.bak").is_file());
    let all = store.list().unwrap();
    assert_eq!(all.len(), 9);
    for (name, protocol, port) in [
        ("bastion", SessionProtocol::Ssh, 22),
        ("app", SessionProtocol::Ssh, 2222),
        ("files", SessionProtocol::Ssh, 22),
        ("roaming", SessionProtocol::Ssh, 22),
        ("desk", SessionProtocol::Rdp, 3389),
        ("screen", SessionProtocol::Vnc, 5900),
        ("switch", SessionProtocol::Telnet, 23),
        ("mirror", SessionProtocol::Ftp, 21),
        ("drop", SessionProtocol::Ftps, 21),
    ] {
        let s = named(&all, name);
        assert_eq!((s.input.protocol, s.input.port), (protocol, port), "{name}");
        s.input.validate().unwrap();
        // Later settings start as the old version behaved.
        assert!(!s.input.legacy_ssh && !s.input.telnet_login && !s.input.implicit_tls);
        assert!(!s.input.direct && s.input.keepalive_seconds.is_none());
        assert!(s.input.credential_id.is_none() && s.shared.is_none() && s.position.is_none());
    }
    let bastion = named(&all, "bastion");
    assert_eq!(bastion.id.as_str(), "ses-000000000000000000000001");
    assert_eq!(bastion.credential.as_ref(), Some(&password));
    assert!(bastion.favorite);
    assert_eq!(bastion.input.auth, AuthMethod::Password);
    assert_eq!(bastion.input.tags, ["edge", "dmz"]);
    assert_eq!(bastion.input.username, "ops");
    let app = named(&all, "app");
    assert_eq!(app.input.jump_via.as_ref(), Some(&bastion.id));
    assert_eq!(app.input.folder.as_deref(), Some("Prod/Web"));
    assert_eq!(
        app.input.auth,
        AuthMethod::KeyFile {
            path: key_path().into()
        }
    );
    assert!(app.input.forward_agent && app.input.x11_forward);
    assert_eq!(app.input.startup_command.as_deref(), Some("cd /srv"));
    let look = app.input.appearance.as_ref().unwrap();
    assert_eq!(look.font_family.as_deref(), Some("Menlo"));
    assert_eq!(look.font_size, Some(15));
    assert_eq!(look.terminal_scheme.as_deref(), Some("nord"));
    assert!(named(&all, "files").input.files_only);
    assert_eq!(named(&all, "files").input.auth, AuthMethod::Agent);
    assert!(named(&all, "roaming").input.mosh);
    let desk = named(&all, "desk");
    assert_eq!(desk.input.domain.as_deref(), Some("CORP"));
    assert_eq!(desk.input.jump_via.as_ref(), Some(&bastion.id));

    assert_eq!(store.folders().unwrap(), ["Empty/Folder"]);
    let snippet = &store.snippets().unwrap()[0].input;
    assert_eq!(snippet.command, "df -h {{path}}");
    let recorded = &store.macros().unwrap()[0].input;
    assert_eq!((recorded.name.as_str(), recorded.steps.len()), ("login", 2));
    assert_eq!(recorded.steps[1].data, "conf t\r");
    assert_eq!(recorded.steps[1].delay_ms, 1500);
    assert_eq!(store.transfer_history(10).unwrap()[0].name, "a.log");
    let cert = store.rdp_certificate("10.0.0.5", 3389).unwrap().unwrap();
    assert_eq!(cert.hex(), "ab".repeat(32));
    assert_eq!(store.proxy_credential().unwrap(), Some(proxy));
    let master = store.master_key().unwrap().unwrap();
    assert_eq!((master.cost.memory, master.sealed.len()), (19456, 16));

    let s = store.settings().unwrap();
    assert_eq!((s.theme, s.cursor_style), (Theme::Light, CursorStyle::Bar));
    assert_eq!((s.font_size, s.scrollback), (16, 9000));
    assert_eq!(s.font_family, "Menlo");
    assert_eq!(s.default_shell.as_deref(), Some("zsh"));
    assert_eq!(s.terminal_scheme, "nord");
    assert!(s.log_sessions && s.copy_on_select && s.right_click_paste);
    assert!(s.embedded_rdp && s.server_monitor && s.highlight_output);
    assert!(!s.cursor_blink && !s.auto_reconnect);
    let p = s.proxy.unwrap();
    assert_eq!(
        (p.kind, p.host.as_str()),
        (ProxyType::Socks5, "proxy.example.com")
    );
    assert_eq!((p.port, p.username.as_deref()), (1080, Some("me")));
    // Added later: the defaults.
    assert_eq!((s.line_height, s.ssh_keepalive_seconds), (100, 30));
    drop(store);

    // The upgraded database looks like a new one.
    let fresh = dir.path().join("fresh.db");
    drop(SessionStore::open(&fresh).unwrap());
    assert_eq!(layout(&path), layout(&fresh));
}

#[test]
fn a_database_of_a_newer_version_is_refused_and_left_alone() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("termalith.db");
    {
        // As restored from a backup: not in WAL mode.
        let conn = Connection::open(&path).unwrap();
        conn.execute_batch(
            "CREATE TABLE from_the_future (x TEXT); INSERT INTO from_the_future VALUES ('kept');
             PRAGMA user_version = 9999;",
        )
        .unwrap();
    }
    let before = std::fs::read(&path).unwrap();
    let Err(AppError::Db(message)) = SessionStore::open(&path) else {
        panic!("a newer database was opened");
    };
    assert!(message.contains("newer version of Termalith"), "{message}");
    assert!(before == std::fs::read(&path).unwrap(), "the file changed");
    let files = std::fs::read_dir(dir.path()).unwrap().count();
    assert_eq!(files, 1, "nothing was written next to it");
}

// ---------------------------------------------------------------- settings

/// A store whose settings row holds `json`, as another version left it.
fn with_settings(path: &Path, json: &str) -> SessionStore {
    drop(SessionStore::open(path).unwrap());
    let conn = Connection::open(path).unwrap();
    conn.execute(
        "INSERT INTO settings VALUES ('app', ?1) ON CONFLICT(key) DO UPDATE SET value = excluded.value",
        [json],
    )
    .unwrap();
    drop(conn);
    SessionStore::open(path).unwrap()
}

#[test]
fn an_unknown_settings_value_costs_only_that_setting() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("termalith.db");
    let store = with_settings(
        &path,
        &json!({
            "theme": "sepia", "fontSize": 200, "cursorStyle": 7, "scrollback": 9000,
            "pasteWarning": false, "highlightBad": ["down"], "holograms": true,
            "terminalScheme": "nord",
        })
        .to_string(),
    );
    let expected = Settings {
        scrollback: 9000,
        paste_warning: false,
        highlight_bad: vec!["down".into()],
        terminal_scheme: "nord".into(),
        ..Settings::default()
    };
    assert_eq!(store.settings().unwrap(), expected);
    drop(store);
    // Not settings at all: the defaults, not an error.
    let store = with_settings(&path, "{nope");
    assert_eq!(store.settings().unwrap(), Settings::default());
}

#[test]
fn an_unknown_idle_lock_still_locks() {
    let dir = tempfile::tempdir().unwrap();
    for (n, value) in [json!(5000), json!("onSleep"), json!(-1)]
        .into_iter()
        .enumerate()
    {
        let path = dir.path().join(format!("{n}.db"));
        let store = with_settings(&path, &json!({ "autoLockMinutes": value }).to_string());
        assert_ne!(store.settings().unwrap().auto_lock_minutes, 0, "{value}");
    }
}

fn connector(store: SessionStore, dir: &Path) -> Connector {
    Connector {
        sessions: Arc::new(store),
        secrets: Arc::new(MemorySecretStore::default()),
        known_hosts: Arc::new(FileKnownHosts::new(dir.join("known_hosts"))),
        broker: Arc::new(PromptBroker::new(|_| {}, Duration::from_secs(1))),
        timeout: Duration::from_secs(2),
        agent: None,
        kbd: None,
    }
}

#[tokio::test]
async fn an_unreadable_proxy_never_means_a_direct_connection() {
    let dir = tempfile::tempdir().unwrap();
    for (n, proxy) in [
        json!({ "kind": "quic", "host": "p", "port": 1 }),
        json!({ "kind": "http", "host": "p", "port": 0 }),
        // An option that must not be dropped without a word.
        json!({ "kind": "http", "host": "p", "port": 1, "tls": true }),
    ]
    .into_iter()
    .enumerate()
    {
        let path = dir.path().join(format!("{n}.db"));
        let store = with_settings(
            &path,
            &json!({ "scrollback": 9000, "proxy": proxy }).to_string(),
        );
        let c = connector(store, dir.path());
        let refused = |r: Result<Option<_>, AppError>| match r {
            Err(e) => assert!(e.to_string().contains("Settings"), "{e}"),
            Ok(_) => panic!("{proxy} was ignored"),
        };
        refused(c.proxy().await);
        // Saving something else (font zoom) does not drop it silently.
        let mut s = c.sessions.settings().unwrap();
        assert_eq!((s.proxy.as_ref(), s.scrollback), (None, 9000));
        s.font_size = 20;
        c.sessions.save_settings(&s).unwrap();
        assert_eq!(c.sessions.settings().unwrap().font_size, 20);
        refused(c.proxy().await);
        // Choosing another one does; then it can be turned off.
        s.proxy =
            serde_json::from_value(json!({ "kind": "http", "host": "q", "port": 1 })).unwrap();
        c.sessions.save_settings(&s).unwrap();
        assert_eq!(c.proxy().await.unwrap().unwrap().host, "q");
        s.proxy = None;
        c.sessions.save_settings(&s).unwrap();
        assert!(c.proxy().await.unwrap().is_none());
    }
}

// ---------------------------------------------------------------- exports

#[test]
fn exports_of_every_release_line_are_read() {
    let store = SessionStore::open_in_memory().unwrap();
    let import = |sessions: Value| {
        let n = sessions.as_array().unwrap().len();
        let report = import_sessions(&store, &export_of(1, sessions)).unwrap();
        assert_eq!(report.created.len(), n, "{report:?}");
        assert!(report.skipped.is_empty() && report.unresolved_jumps.is_empty());
    };
    // Only what the format always had.
    import(json!([
        { "name": "bare", "host": "h", "port": 22, "username": "u", "auth": { "kind": "password" } },
    ]));
    // 0.5.0: every field written, also the empty ones.
    import(json!([
        { "name": "bastion", "host": "10.0.0.1", "port": 22, "username": "ops", "auth": { "kind": "agent" },
          "folder": null, "favorite": true, "jumpVia": null, "protocol": "ssh", "domain": null,
          "tags": ["edge"], "forwardAgent": true, "x11Forward": true, "startupCommand": "cd /srv",
          "filesOnly": false, "mosh": false, "appearance": { "fontFamily": null, "fontSize": 15, "terminalScheme": "nord" } },
        { "name": "app", "host": "10.0.0.2", "port": 2222, "username": "deploy",
          "auth": { "kind": "keyFile", "path": key_path() }, "folder": "Prod/Web", "favorite": false,
          "jumpVia": "bastion", "protocol": "ssh", "domain": null, "tags": [], "forwardAgent": false,
          "x11Forward": false, "startupCommand": null, "filesOnly": true, "mosh": false, "appearance": null },
        { "name": "desk", "host": "10.0.0.5", "port": 3389, "username": "admin", "auth": { "kind": "password" },
          "folder": null, "favorite": false, "jumpVia": null, "protocol": "rdp", "domain": "CORP", "tags": [],
          "forwardAgent": false, "x11Forward": false, "startupCommand": null, "filesOnly": false,
          "mosh": false, "appearance": null },
    ]));
    // 0.5.10: icons and S3.
    import(json!([
        { "name": "backups", "host": "s3.example.com", "port": 443, "username": "AK", "auth": { "kind": "password" },
          "folder": null, "protocol": "s3", "icon": { "name": "database", "color": "#ff8800" },
          "s3": { "bucket": "nightly", "region": "eu-central-1", "pathStyle": true, "https": true } },
    ]));
    // 0.6.0: old SSH algorithms. 0.7.0: Telnet login, implicit FTPS.
    import(json!([
        { "name": "old-switch", "host": "h", "port": 22, "username": "u", "auth": { "kind": "password" },
          "folder": null, "protocol": "ssh", "icon": null, "s3": null, "legacySsh": true },
        { "name": "telnet", "host": "h", "port": 23, "username": "u", "auth": { "kind": "password" },
          "folder": null, "protocol": "telnet", "telnetLogin": true },
        { "name": "ftps", "host": "h", "port": 990, "username": "u", "auth": { "kind": "password" },
          "folder": null, "protocol": "ftps", "implicitTls": true },
    ]));
    // 0.8.0: serial consoles, keepalive, direct, no user name.
    import(json!([
        { "name": "console", "host": "/dev/ttyUSB0", "port": 1, "username": "", "auth": { "kind": "password" },
          "folder": null, "protocol": "serial",
          "serial": { "baudRate": 115200, "dataBits": 7, "parity": "even", "stopBits": 2, "flowControl": "hardware" } },
        { "name": "ask", "host": "h", "port": 22, "username": "", "auth": { "kind": "password" },
          "folder": null, "protocol": "ssh", "keepaliveSeconds": 0, "direct": true },
    ]));

    let all = store.list().unwrap();
    let get = |n: &str| &named(&all, n).input;
    let bastion = named(&all, "bastion");
    assert!(bastion.favorite && bastion.input.forward_agent && bastion.input.x11_forward);
    assert_eq!(bastion.input.auth, AuthMethod::Agent);
    assert_eq!(bastion.input.tags, ["edge"]);
    assert_eq!(bastion.input.startup_command.as_deref(), Some("cd /srv"));
    assert_eq!(
        bastion.input.appearance.as_ref().unwrap().font_size,
        Some(15)
    );
    let app = get("app");
    assert_eq!(app.jump_via.as_ref(), Some(&bastion.id));
    assert_eq!((app.port, app.files_only), (2222, true));
    assert_eq!(app.folder.as_deref(), Some("Prod/Web"));
    assert_eq!(
        app.auth,
        AuthMethod::KeyFile {
            path: key_path().into()
        }
    );
    assert_eq!(get("desk").domain.as_deref(), Some("CORP"));
    let s3 = get("backups").s3.as_ref().unwrap();
    assert_eq!(
        (s3.bucket.as_str(), s3.region.as_str()),
        ("nightly", "eu-central-1")
    );
    assert!(s3.path_style && s3.https);
    assert_eq!(get("backups").icon.as_ref().unwrap().name, "database");
    assert!(get("old-switch").legacy_ssh && get("telnet").telnet_login);
    assert!(get("ftps").implicit_tls);
    let serial = get("console").serial.as_ref().unwrap();
    assert_eq!(
        (serial.baud_rate, serial.data_bits, serial.stop_bits),
        (115_200, 7, 2)
    );
    assert_eq!(
        (serial.parity, serial.flow_control),
        (SerialParity::Even, SerialFlow::Hardware)
    );
    assert_eq!(
        (get("ask").keepalive_seconds, get("ask").direct),
        (Some(0), true)
    );
    let bare = get("bare");
    assert_eq!(
        (bare.protocol, bare.folder.as_ref()),
        (SessionProtocol::Ssh, None)
    );
}

/// Other people's Termalith reads what this one writes: names, spelling and
/// structure of the format, version 1.
#[test]
fn the_export_format_stays_as_it_is() {
    let sample = json!({ "format": "termalith-sessions", "version": 1, "sessions": [
        { "name": "app", "host": "10.0.0.2", "port": 2222, "username": "deploy",
          "auth": { "kind": "keyFile", "path": key_path() }, "folder": "Prod", "favorite": true,
          "jumpVia": "bastion", "protocol": "ssh", "domain": null, "tags": ["a"], "forwardAgent": true,
          "x11Forward": true, "startupCommand": "ls", "filesOnly": false, "mosh": false,
          "appearance": { "fontFamily": "Menlo", "fontSize": 15, "terminalScheme": "nord" },
          "icon": { "name": "server", "color": "#ff8800" }, "s3": null, "legacySsh": true,
          "keepaliveSeconds": 60, "direct": true },
        { "name": "backups", "host": "s3.example.com", "port": 443, "username": "AK",
          "auth": { "kind": "password" }, "folder": "Prod", "favorite": false, "jumpVia": null,
          "protocol": "s3", "domain": null, "tags": [], "forwardAgent": false, "x11Forward": false,
          "startupCommand": null, "filesOnly": false, "mosh": false, "appearance": null, "icon": null,
          "s3": { "bucket": "nightly", "region": "", "pathStyle": false, "https": true } },
        { "name": "bastion", "host": "10.0.0.1", "port": 22, "username": "", "auth": { "kind": "agent" },
          "folder": "Prod", "favorite": false, "jumpVia": null, "protocol": "ssh", "domain": null,
          "tags": [], "forwardAgent": false, "x11Forward": false, "startupCommand": null,
          "filesOnly": false, "mosh": false, "appearance": null, "icon": null, "s3": null },
        { "name": "console", "host": "COM3", "port": 1, "username": "", "auth": { "kind": "password" },
          "folder": "Prod", "favorite": false, "jumpVia": null, "protocol": "serial", "domain": null,
          "tags": [], "forwardAgent": false, "x11Forward": false, "startupCommand": null,
          "filesOnly": false, "mosh": false, "appearance": null, "icon": null, "s3": null,
          "serial": { "baudRate": 9600, "dataBits": 8, "parity": "none", "stopBits": 1, "flowControl": "none" } },
        { "name": "ftps", "host": "h", "port": 990, "username": "u", "auth": { "kind": "password" },
          "folder": "Prod", "favorite": false, "jumpVia": null, "protocol": "ftps", "domain": null,
          "tags": [], "forwardAgent": false, "x11Forward": false, "startupCommand": null,
          "filesOnly": false, "mosh": false, "appearance": null, "icon": null, "s3": null, "implicitTls": true },
        { "name": "telnet", "host": "h", "port": 23, "username": "u", "auth": { "kind": "password" },
          "folder": "Prod", "favorite": false, "jumpVia": null, "protocol": "telnet", "domain": null,
          "tags": [], "forwardAgent": false, "x11Forward": false, "startupCommand": null,
          "filesOnly": false, "mosh": false, "appearance": null, "icon": null, "s3": null, "telnetLogin": true },
    ]});
    let store = SessionStore::open_in_memory().unwrap();
    import_sessions(&store, &sample.to_string()).unwrap();
    let written: Value = serde_json::from_str(&export_sessions(&store).unwrap()).unwrap();
    assert_eq!(written, sample);
}

fn shared(store: &SessionStore) -> String {
    let address = SharedLocation::Https("https://example.com/s.json".into());
    store.add_shared_source("Team", address).unwrap()
}

#[test]
fn a_newer_export_is_refused_by_its_version() {
    let store = SessionStore::open_in_memory().unwrap();
    let source = shared(&store);
    // Version 2 may look quite different.
    let newer =
        json!({ "format": "termalith-sessions", "version": 2, "groups": { "sessions": 3 } });
    for error in [
        import_sessions(&store, &newer.to_string()).unwrap_err(),
        store.apply_shared(&source, &newer.to_string()).unwrap_err(),
    ] {
        let error = error.to_string();
        assert!(error.contains("newer version of Termalith"), "{error}");
    }
    let other = json!({ "format": "something-else", "version": 1, "sessions": [] });
    let error = import_sessions(&store, &other.to_string()).unwrap_err();
    assert!(error.to_string().contains("not a Termalith"), "{error}");
}

#[test]
fn unknown_kinds_refuse_the_file_and_name_the_session() {
    let ok = json!({ "name": "fine", "host": "h", "port": 22, "username": "u", "auth": { "kind": "agent" } });
    for (key, value) in [
        ("protocol", json!("telepathy")),
        ("auth", json!({ "kind": "retina" })),
    ] {
        let mut odd = ok.clone();
        odd["name"] = json!("odd one");
        odd[key] = value;
        let file = export_of(1, json!([ok, odd]));
        let store = SessionStore::open_in_memory().unwrap();
        let source = shared(&store);
        let before = export_of(1, json!([ok]));
        store.apply_shared(&source, &before).unwrap();
        for error in [
            import_sessions(&store, &file).unwrap_err(),
            store.apply_shared(&source, &file).unwrap_err(),
        ] {
            let error = error.to_string();
            assert!(error.contains("odd one"), "{error}");
            assert!(!error.contains("not a Termalith"), "{error}");
        }
        assert_eq!(store.list().unwrap().len(), 1, "nothing changed");
    }
}

#[test]
fn unknown_fields_are_ignored() {
    let file = json!({ "format": "termalith-sessions", "version": 1, "madeBy": "1.9", "sessions": [
        { "name": "a", "host": "h", "port": 22, "username": "u", "auth": { "kind": "agent" },
          "folder": null, "hologram": { "depth": 3 } },
    ]})
    .to_string();
    let store = SessionStore::open_in_memory().unwrap();
    assert_eq!(import_sessions(&store, &file).unwrap().created, ["a"]);
    let source = shared(&store);
    assert_eq!(store.apply_shared(&source, &file).unwrap().sessions, 1);
}

// ---------------------------------------------------------------- shared files

#[test]
fn a_shared_file_says_what_it_could_not_use() {
    let store = SessionStore::open_in_memory().unwrap();
    let source = shared(&store);
    let entry = |name: &str, host: &str| json!({ "name": name, "host": host, "port": 22, "username": "u", "auth": { "kind": "password" } });
    let last_error = || store.shared_sources().unwrap()[0].last_error.clone();
    let id = |name: &str| named(&store.list().unwrap(), name).id.clone();
    let good = export_of(
        1,
        json!([entry("web", "10.0.0.5"), entry("db", "10.0.0.6")]),
    );
    assert_eq!(store.apply_shared(&source, &good).unwrap().sessions, 2);
    assert_eq!(last_error(), None);
    let web: SessionId = id("web");
    let cred = CredentialRef::generate().unwrap();
    store.set_credential(&web, Some(&cred)).unwrap();

    // One entry is wrong: the last good one stays, with its password.
    let bad = export_of(1, json!([entry("web", "-oops"), entry("db", "10.0.0.7")]));
    let applied = store.apply_shared(&source, &bad).unwrap();
    assert_eq!((applied.sessions, applied.unused), (1, vec![]));
    let all = store.list().unwrap();
    assert_eq!(
        (
            &named(&all, "web").id,
            named(&all, "web").input.host.as_str()
        ),
        (&web, "10.0.0.5")
    );
    assert_eq!(named(&all, "web").credential.as_ref(), Some(&cred));
    assert_eq!(named(&all, "db").input.host, "10.0.0.7");
    assert!(
        last_error().unwrap().contains("web: invalid host"),
        "{:?}",
        last_error()
    );

    // The same name twice, and a jump host the file does not have.
    let mut via = entry("db", "10.0.0.6");
    via["jumpVia"] = json!("bastion");
    let mut again = entry("WEB", "10.0.0.9");
    again["folder"] = json!("Other");
    let odd = export_of(1, json!([entry("web", "10.0.0.5"), again, via]));
    assert_eq!(store.apply_shared(&source, &odd).unwrap().sessions, 2);
    let error = last_error().unwrap();
    assert!(
        error.contains("WEB") && error.contains("bastion"),
        "{error}"
    );
    store.apply_shared(&source, &good).unwrap();
    assert_eq!(last_error(), None, "gone once the file is right");
}

#[test]
fn a_repeated_name_does_not_change_the_first_sessions_way() {
    let store = SessionStore::open_in_memory().unwrap();
    let source = shared(&store);
    let entry = |name: &str, jump: Value| json!({ "name": name, "host": "h", "port": 22, "username": "u", "auth": { "kind": "agent" }, "jumpVia": jump });
    let file = json!([
        entry("web", Value::Null),
        entry("bastion", Value::Null),
        entry("web", json!("bastion")),
    ]);
    store.apply_shared(&source, &export_of(1, file)).unwrap();
    let all = store.list().unwrap();
    assert_eq!(named(&all, "web").input.jump_via, None);
}

#[test]
fn a_key_path_of_another_system_does_not_refuse_the_file() {
    let store = SessionStore::open_in_memory().unwrap();
    let entry = |name: &str, path: &str| {
        json!({ "name": name, "protocol": "ssh", "host": "h", "port": 22, "username": "u",
                "auth": { "kind": "keyFile", "path": path } })
    };
    let good = [r"C:\Users\me\key", "/home/me/key", r"\\nas\keys\me"];
    let list: Vec<Value> = good.iter().map(|p| entry(p, p)).collect();
    import_sessions(&store, &export_of(1, json!(list))).unwrap();
    for p in good {
        let all = store.list().unwrap();
        assert_eq!(
            named(&all, p).input.auth,
            AuthMethod::KeyFile { path: p.into() }
        );
    }
    for p in ["key", "../key", "C:key", ""] {
        assert!(
            import_sessions(&store, &export_of(1, json!([entry("x", p)]))).is_err(),
            "{p}"
        );
    }
}
