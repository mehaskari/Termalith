//! The SQLite schema of the session store: one SQL batch per version,
//! applied in order. The schema version is the number of entries
//! (`PRAGMA user_version`). Add a migration at the end, never edit an old
//! one, and add a migration test in `sessions.rs`.

use rusqlite::Connection;

use crate::AppError;

pub(crate) const MIGRATIONS: &[&str] = &[
    // v1
    "CREATE TABLE sessions (
        id TEXT PRIMARY KEY NOT NULL,
        name TEXT NOT NULL,
        host TEXT NOT NULL,
        port INTEGER NOT NULL CHECK (port BETWEEN 1 AND 65535),
        username TEXT NOT NULL,
        auth_kind TEXT NOT NULL CHECK (auth_kind IN ('password', 'key_file')),
        key_path TEXT,
        credential_ref TEXT,
        folder TEXT,
        created_at INTEGER NOT NULL,
        updated_at INTEGER NOT NULL
    );
    CREATE INDEX sessions_name ON sessions (name COLLATE NOCASE);",
    // v2: allow 'agent' auth. SQLite cannot alter a CHECK constraint, so the
    // table is rebuilt (inside the migration transaction).
    "CREATE TABLE sessions_v2 (
        id TEXT PRIMARY KEY NOT NULL,
        name TEXT NOT NULL,
        host TEXT NOT NULL,
        port INTEGER NOT NULL CHECK (port BETWEEN 1 AND 65535),
        username TEXT NOT NULL,
        auth_kind TEXT NOT NULL CHECK (auth_kind IN ('password', 'key_file', 'agent')),
        key_path TEXT,
        credential_ref TEXT,
        folder TEXT,
        created_at INTEGER NOT NULL,
        updated_at INTEGER NOT NULL
    );
    INSERT INTO sessions_v2 SELECT id, name, host, port, username, auth_kind, key_path,
        credential_ref, folder, created_at, updated_at FROM sessions;
    DROP TABLE sessions;
    ALTER TABLE sessions_v2 RENAME TO sessions;
    CREATE INDEX sessions_name ON sessions (name COLLATE NOCASE);",
    // v3: jump host (ProxyJump). Deleting the jump session clears the link.
    "ALTER TABLE sessions ADD COLUMN jump_session_id TEXT REFERENCES sessions(id) ON DELETE SET NULL;",
    // v4: favorites and application settings.
    "ALTER TABLE sessions ADD COLUMN favorite INTEGER NOT NULL DEFAULT 0;
    CREATE TABLE settings (key TEXT PRIMARY KEY NOT NULL, value TEXT NOT NULL);",
    // v5: command snippets.
    "CREATE TABLE snippets (
        id TEXT PRIMARY KEY NOT NULL,
        name TEXT NOT NULL,
        command TEXT NOT NULL,
        folder TEXT,
        created_at INTEGER NOT NULL,
        updated_at INTEGER NOT NULL
    );",
    // v6: RDP/VNC sessions.
    "ALTER TABLE sessions ADD COLUMN protocol TEXT NOT NULL DEFAULT 'ssh'
        CHECK (protocol IN ('ssh', 'rdp', 'vnc'));
    ALTER TABLE sessions ADD COLUMN domain TEXT;",
    // v7: tags (JSON array of strings).
    "ALTER TABLE sessions ADD COLUMN tags TEXT NOT NULL DEFAULT '[]';",
    // v8: agent forwarding.
    "ALTER TABLE sessions ADD COLUMN forward_agent INTEGER NOT NULL DEFAULT 0;",
    // v9: X11 forwarding.
    "ALTER TABLE sessions ADD COLUMN x11_forward INTEGER NOT NULL DEFAULT 0;",
    // v10: startup command.
    "ALTER TABLE sessions ADD COLUMN startup_command TEXT;",
    // v11: Telnet sessions. The protocol CHECK constraint cannot be altered,
    // so the table is rebuilt (foreign keys are off during migrations, so
    // dropping the old table does not clear jump links).
    "CREATE TABLE sessions_v11 (
        id TEXT PRIMARY KEY NOT NULL,
        name TEXT NOT NULL,
        host TEXT NOT NULL,
        port INTEGER NOT NULL CHECK (port BETWEEN 1 AND 65535),
        username TEXT NOT NULL,
        auth_kind TEXT NOT NULL CHECK (auth_kind IN ('password', 'key_file', 'agent')),
        key_path TEXT,
        credential_ref TEXT,
        folder TEXT,
        created_at INTEGER NOT NULL,
        updated_at INTEGER NOT NULL,
        jump_session_id TEXT REFERENCES sessions(id) ON DELETE SET NULL,
        favorite INTEGER NOT NULL DEFAULT 0,
        protocol TEXT NOT NULL DEFAULT 'ssh'
            CHECK (protocol IN ('ssh', 'rdp', 'vnc', 'telnet')),
        domain TEXT,
        tags TEXT NOT NULL DEFAULT '[]',
        forward_agent INTEGER NOT NULL DEFAULT 0,
        x11_forward INTEGER NOT NULL DEFAULT 0,
        startup_command TEXT
    );
    INSERT INTO sessions_v11 SELECT id, name, host, port, username, auth_kind, key_path,
        credential_ref, folder, created_at, updated_at, jump_session_id, favorite, protocol,
        domain, tags, forward_agent, x11_forward, startup_command FROM sessions;
    DROP TABLE sessions;
    ALTER TABLE sessions_v11 RENAME TO sessions;
    CREATE INDEX sessions_name ON sessions (name COLLATE NOCASE);",
    // v12: transfer history (no file contents, no credentials).
    "CREATE TABLE transfer_history (
        id INTEGER PRIMARY KEY AUTOINCREMENT,
        direction TEXT NOT NULL CHECK (direction IN ('download', 'upload')),
        name TEXT NOT NULL,
        remote_path TEXT NOT NULL,
        local_path TEXT,
        size INTEGER,
        outcome TEXT NOT NULL CHECK (outcome IN ('done', 'failed', 'cancelled')),
        message TEXT,
        connection TEXT NOT NULL,
        finished_at INTEGER NOT NULL
    );",
    // v13: folders that exist on their own (may be empty).
    "CREATE TABLE folders (path TEXT PRIMARY KEY NOT NULL COLLATE NOCASE);",
    // v14: RDP server certificates the user trusts (SHA-256, hex).
    "CREATE TABLE rdp_certificates (
        host TEXT NOT NULL COLLATE NOCASE,
        port INTEGER NOT NULL,
        sha256 TEXT NOT NULL,
        trusted_at INTEGER NOT NULL,
        PRIMARY KEY (host, port)
    );",
    // v15: sessions that open as a file browser, without a terminal.
    "ALTER TABLE sessions ADD COLUMN files_only INTEGER NOT NULL DEFAULT 0;",
    // v16: FTP sessions. Rebuilt for the protocol CHECK constraint, as in v11.
    "CREATE TABLE sessions_v16 (
        id TEXT PRIMARY KEY NOT NULL,
        name TEXT NOT NULL,
        host TEXT NOT NULL,
        port INTEGER NOT NULL CHECK (port BETWEEN 1 AND 65535),
        username TEXT NOT NULL,
        auth_kind TEXT NOT NULL CHECK (auth_kind IN ('password', 'key_file', 'agent')),
        key_path TEXT,
        credential_ref TEXT,
        folder TEXT,
        created_at INTEGER NOT NULL,
        updated_at INTEGER NOT NULL,
        jump_session_id TEXT REFERENCES sessions(id) ON DELETE SET NULL,
        favorite INTEGER NOT NULL DEFAULT 0,
        protocol TEXT NOT NULL DEFAULT 'ssh'
            CHECK (protocol IN ('ssh', 'rdp', 'vnc', 'telnet', 'ftp')),
        domain TEXT,
        tags TEXT NOT NULL DEFAULT '[]',
        forward_agent INTEGER NOT NULL DEFAULT 0,
        x11_forward INTEGER NOT NULL DEFAULT 0,
        startup_command TEXT,
        files_only INTEGER NOT NULL DEFAULT 0
    );
    INSERT INTO sessions_v16 SELECT id, name, host, port, username, auth_kind, key_path,
        credential_ref, folder, created_at, updated_at, jump_session_id, favorite, protocol,
        domain, tags, forward_agent, x11_forward, startup_command, files_only FROM sessions;
    DROP TABLE sessions;
    ALTER TABLE sessions_v16 RENAME TO sessions;
    CREATE INDEX sessions_name ON sessions (name COLLATE NOCASE);",
    // v17: FTPS sessions. Rebuilt for the protocol CHECK constraint, as in v11.
    "CREATE TABLE sessions_v17 (
        id TEXT PRIMARY KEY NOT NULL,
        name TEXT NOT NULL,
        host TEXT NOT NULL,
        port INTEGER NOT NULL CHECK (port BETWEEN 1 AND 65535),
        username TEXT NOT NULL,
        auth_kind TEXT NOT NULL CHECK (auth_kind IN ('password', 'key_file', 'agent')),
        key_path TEXT,
        credential_ref TEXT,
        folder TEXT,
        created_at INTEGER NOT NULL,
        updated_at INTEGER NOT NULL,
        jump_session_id TEXT REFERENCES sessions(id) ON DELETE SET NULL,
        favorite INTEGER NOT NULL DEFAULT 0,
        protocol TEXT NOT NULL DEFAULT 'ssh'
            CHECK (protocol IN ('ssh', 'rdp', 'vnc', 'telnet', 'ftp', 'ftps')),
        domain TEXT,
        tags TEXT NOT NULL DEFAULT '[]',
        forward_agent INTEGER NOT NULL DEFAULT 0,
        x11_forward INTEGER NOT NULL DEFAULT 0,
        startup_command TEXT,
        files_only INTEGER NOT NULL DEFAULT 0
    );
    INSERT INTO sessions_v17 SELECT id, name, host, port, username, auth_kind, key_path,
        credential_ref, folder, created_at, updated_at, jump_session_id, favorite, protocol,
        domain, tags, forward_agent, x11_forward, startup_command, files_only FROM sessions;
    DROP TABLE sessions;
    ALTER TABLE sessions_v17 RENAME TO sessions;
    CREATE INDEX sessions_name ON sessions (name COLLATE NOCASE);",
    // v18: recorded macros.
    "CREATE TABLE macros (
        id TEXT PRIMARY KEY NOT NULL,
        name TEXT NOT NULL,
        steps TEXT NOT NULL
    );",
    // v19: Mosh for SSH sessions.
    "ALTER TABLE sessions ADD COLUMN mosh INTEGER NOT NULL DEFAULT 0;",
    // v20: per-session terminal appearance (JSON).
    "ALTER TABLE sessions ADD COLUMN appearance TEXT;",
    // v21: icons for sessions (JSON) and folders.
    "ALTER TABLE sessions ADD COLUMN icon TEXT;
     CREATE TABLE folder_icons (
        path TEXT PRIMARY KEY NOT NULL COLLATE NOCASE,
        icon TEXT NOT NULL
     );",
    // v22: shared (team) session files; their sessions are marked read-only.
    "CREATE TABLE shared_sources (
        id TEXT PRIMARY KEY NOT NULL,
        label TEXT NOT NULL,
        location TEXT NOT NULL,
        synced_at INTEGER,
        last_error TEXT
     );
     ALTER TABLE sessions ADD COLUMN shared_source TEXT;",
    // v23: S3 object storage sessions (bucket, region, options as JSON).
    // Rebuilt for the protocol CHECK constraint, as in v11 and v17.
    "CREATE TABLE sessions_v23 (
        id TEXT PRIMARY KEY NOT NULL,
        name TEXT NOT NULL,
        host TEXT NOT NULL,
        port INTEGER NOT NULL CHECK (port BETWEEN 1 AND 65535),
        username TEXT NOT NULL,
        auth_kind TEXT NOT NULL CHECK (auth_kind IN ('password', 'key_file', 'agent')),
        key_path TEXT,
        credential_ref TEXT,
        folder TEXT,
        created_at INTEGER NOT NULL,
        updated_at INTEGER NOT NULL,
        jump_session_id TEXT REFERENCES sessions(id) ON DELETE SET NULL,
        favorite INTEGER NOT NULL DEFAULT 0,
        protocol TEXT NOT NULL DEFAULT 'ssh'
            CHECK (protocol IN ('ssh', 'rdp', 'vnc', 'telnet', 'ftp', 'ftps', 's3')),
        domain TEXT,
        tags TEXT NOT NULL DEFAULT '[]',
        forward_agent INTEGER NOT NULL DEFAULT 0,
        x11_forward INTEGER NOT NULL DEFAULT 0,
        startup_command TEXT,
        files_only INTEGER NOT NULL DEFAULT 0,
        mosh INTEGER NOT NULL DEFAULT 0,
        appearance TEXT,
        icon TEXT,
        shared_source TEXT,
        s3 TEXT
    );
    INSERT INTO sessions_v23 SELECT id, name, host, port, username, auth_kind, key_path,
        credential_ref, folder, created_at, updated_at, jump_session_id, favorite, protocol,
        domain, tags, forward_agent, x11_forward, startup_command, files_only, mosh,
        appearance, icon, shared_source, NULL FROM sessions;
    DROP TABLE sessions;
    ALTER TABLE sessions_v23 RENAME TO sessions;
    CREATE INDEX sessions_name ON sessions (name COLLATE NOCASE);",
    // v24: allow legacy SSH algorithms per session (old switches, ADR-043).
    "ALTER TABLE sessions ADD COLUMN legacy_ssh INTEGER NOT NULL DEFAULT 0;",
    // v25: Telnet sessions can log in automatically (ADR-044).
    "ALTER TABLE sessions ADD COLUMN telnet_login INTEGER NOT NULL DEFAULT 0;",
    // v26: implicit FTPS (TLS from the first byte, ADR-045).
    "ALTER TABLE sessions ADD COLUMN implicit_tls INTEGER NOT NULL DEFAULT 0;",
    // v27: shared credentials (ADR-048). The password is in the secret
    // store under `credential_ref`, never here.
    "CREATE TABLE credentials (
        id TEXT PRIMARY KEY NOT NULL,
        name TEXT NOT NULL,
        username TEXT NOT NULL,
        credential_ref TEXT NOT NULL,
        has_password INTEGER NOT NULL DEFAULT 0,
        created_at INTEGER NOT NULL,
        updated_at INTEGER NOT NULL
    );
    CREATE UNIQUE INDEX credentials_name ON credentials (name COLLATE NOCASE);
    ALTER TABLE sessions ADD COLUMN credential_id TEXT;",
    // v28: saved serial console sessions (device in `host`, line settings
    // as JSON in `serial`). Rebuilt for the protocol CHECK constraint, as
    // in v23.
    "CREATE TABLE sessions_v28 (
        id TEXT PRIMARY KEY NOT NULL,
        name TEXT NOT NULL,
        host TEXT NOT NULL,
        port INTEGER NOT NULL CHECK (port BETWEEN 1 AND 65535),
        username TEXT NOT NULL,
        auth_kind TEXT NOT NULL CHECK (auth_kind IN ('password', 'key_file', 'agent')),
        key_path TEXT,
        credential_ref TEXT,
        folder TEXT,
        created_at INTEGER NOT NULL,
        updated_at INTEGER NOT NULL,
        jump_session_id TEXT REFERENCES sessions(id) ON DELETE SET NULL,
        favorite INTEGER NOT NULL DEFAULT 0,
        protocol TEXT NOT NULL DEFAULT 'ssh'
            CHECK (protocol IN ('ssh', 'rdp', 'vnc', 'telnet', 'ftp', 'ftps', 's3', 'serial')),
        domain TEXT,
        tags TEXT NOT NULL DEFAULT '[]',
        forward_agent INTEGER NOT NULL DEFAULT 0,
        x11_forward INTEGER NOT NULL DEFAULT 0,
        startup_command TEXT,
        files_only INTEGER NOT NULL DEFAULT 0,
        mosh INTEGER NOT NULL DEFAULT 0,
        appearance TEXT,
        icon TEXT,
        shared_source TEXT,
        s3 TEXT,
        legacy_ssh INTEGER NOT NULL DEFAULT 0,
        telnet_login INTEGER NOT NULL DEFAULT 0,
        implicit_tls INTEGER NOT NULL DEFAULT 0,
        credential_id TEXT,
        serial TEXT
    );
    INSERT INTO sessions_v28 SELECT id, name, host, port, username, auth_kind, key_path,
        credential_ref, folder, created_at, updated_at, jump_session_id, favorite, protocol,
        domain, tags, forward_agent, x11_forward, startup_command, files_only, mosh,
        appearance, icon, shared_source, s3, legacy_ssh, telnet_login, implicit_tls,
        credential_id, NULL FROM sessions;
    DROP TABLE sessions;
    ALTER TABLE sessions_v28 RENAME TO sessions;
    CREATE INDEX sessions_name ON sessions (name COLLATE NOCASE);",
    // v29: per-session SSH keepalive (NULL: as in Settings) and "connect
    // directly" (ignore the proxy in Settings).
    "ALTER TABLE sessions ADD COLUMN keepalive_seconds INTEGER;
     ALTER TABLE sessions ADD COLUMN direct INTEGER NOT NULL DEFAULT 0;",
    // v30: manual order of sessions inside a folder (NULL: by name).
    "ALTER TABLE sessions ADD COLUMN position INTEGER;",
    // v31: whether a shared file may use its sensitive settings (NULL: not
    // answered yet), and how many sessions in it have them (JSON). They are
    // off until then, also while the file cannot be read.
    "ALTER TABLE shared_sources ADD COLUMN allowed INTEGER;
     ALTER TABLE shared_sources ADD COLUMN sensitive TEXT;
     UPDATE sessions SET startup_command = NULL, forward_agent = 0,
        x11_forward = 0, legacy_ssh = 0 WHERE shared_source IS NOT NULL;",
];

/// Backups kept next to the database, newest last.
pub const MAX_DB_BACKUPS: usize = 3;

/// Before an existing database is migrated, writes a consistent copy of
/// it (`VACUUM INTO`) next to `path` as `<name>.v<old>.bak`, and keeps only
/// the newest [`MAX_DB_BACKUPS`]. A new or current database needs none.
/// Returns the backup's path when one was written. The copy holds what the
/// database holds: no secrets (those are in the keychain or vault).
pub(crate) fn backup_before_migration(
    conn: &Connection,
    path: &std::path::Path,
) -> Result<Option<std::path::PathBuf>, AppError> {
    let version: i64 = conn.pragma_query_value(None, "user_version", |r| r.get(0))?;
    let target = MIGRATIONS.len() as i64;
    if version == 0 || version >= target {
        return Ok(None);
    }
    let (Some(dir), Some(name)) = (path.parent(), path.file_name().and_then(|n| n.to_str())) else {
        return Ok(None);
    };
    let backup = dir.join(format!("{name}.v{version}.bak"));
    if backup.exists() {
        std::fs::remove_file(&backup).map_err(|e| AppError::Db(e.to_string()))?;
    }
    conn.execute("VACUUM INTO ?1", [backup.to_string_lossy().as_ref()])?;
    // Oldest first by schema version; remove all but the newest few.
    let prefix = format!("{name}.v");
    let mut old: Vec<(i64, std::path::PathBuf)> = std::fs::read_dir(dir)
        .map_err(|e| AppError::Db(e.to_string()))?
        .filter_map(|e| e.ok())
        .filter_map(|e| {
            let file = e.file_name().to_str()?.to_owned();
            let v = file
                .strip_prefix(&prefix)?
                .strip_suffix(".bak")?
                .parse()
                .ok()?;
            Some((v, e.path()))
        })
        .collect();
    old.sort();
    let extra = old.len().saturating_sub(MAX_DB_BACKUPS);
    for (_, p) in old.into_iter().take(extra) {
        let _ = std::fs::remove_file(p);
    }
    Ok(Some(backup))
}

/// The database's schema version; an error when a newer Termalith wrote it.
pub(crate) fn refuse_newer(conn: &Connection) -> Result<i64, AppError> {
    let version: i64 = conn.pragma_query_value(None, "user_version", |r| r.get(0))?;
    let target = MIGRATIONS.len() as i64;
    if version > target {
        return Err(AppError::Db(format!(
            "your data was last used by a newer version of Termalith (layout v{version}, this version knows up to v{target}). Nothing was changed; install the newer version again to use it"
        )));
    }
    Ok(version)
}

pub(crate) fn migrate(conn: &mut Connection) -> Result<(), AppError> {
    // Table rebuilds must not trigger ON DELETE actions (SQLite's documented
    // procedure); integrity is checked before foreign keys are turned on.
    conn.pragma_update(None, "foreign_keys", false)?;
    let version = refuse_newer(conn)?;
    for (i, sql) in MIGRATIONS.iter().enumerate().skip(version as usize) {
        let tx = conn.transaction()?;
        tx.execute_batch(sql)?;
        tx.pragma_update(None, "user_version", (i + 1) as i64)?;
        tx.commit()?;
    }
    let broken: i64 = conn.query_row("SELECT count(*) FROM pragma_foreign_key_check", [], |r| {
        r.get(0)
    })?;
    if broken > 0 {
        return Err(AppError::Db(format!(
            "{broken} broken references after migration"
        )));
    }
    conn.pragma_update(None, "foreign_keys", true)?;
    Ok(())
}
