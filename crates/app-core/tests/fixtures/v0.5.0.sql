-- The database as Termalith 0.5.0 (the first stable release, schema v20)
-- created it, with data in every table. Written out instead of built from
-- MIGRATIONS, so that a changed old migration is noticed. The test adds the
-- credential references and a key path valid on its system.
CREATE TABLE settings (key TEXT PRIMARY KEY NOT NULL, value TEXT NOT NULL);
CREATE TABLE snippets (
    id TEXT PRIMARY KEY NOT NULL,
    name TEXT NOT NULL,
    command TEXT NOT NULL,
    folder TEXT,
    created_at INTEGER NOT NULL,
    updated_at INTEGER NOT NULL
);
CREATE TABLE transfer_history (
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
);
CREATE TABLE folders (path TEXT PRIMARY KEY NOT NULL COLLATE NOCASE);
CREATE TABLE rdp_certificates (
    host TEXT NOT NULL COLLATE NOCASE,
    port INTEGER NOT NULL,
    sha256 TEXT NOT NULL,
    trusted_at INTEGER NOT NULL,
    PRIMARY KEY (host, port)
);
CREATE TABLE "sessions" (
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
, mosh INTEGER NOT NULL DEFAULT 0, appearance TEXT);
CREATE INDEX sessions_name ON sessions (name COLLATE NOCASE);
CREATE TABLE macros (
    id TEXT PRIMARY KEY NOT NULL,
    name TEXT NOT NULL,
    steps TEXT NOT NULL
);

INSERT INTO sessions (id, name, host, port, username, auth_kind, key_path, folder, created_at, updated_at,
    jump_session_id, favorite, protocol, domain, tags, forward_agent, x11_forward, startup_command,
    files_only, mosh, appearance) VALUES
 ('ses-000000000000000000000001', 'bastion', '10.0.0.1', 22, 'ops', 'password', NULL, 'Prod', 100, 101,
    NULL, 1, 'ssh', NULL, '["edge","dmz"]', 0, 0, NULL, 0, 0, NULL),
 ('ses-000000000000000000000002', 'app', '10.0.0.2', 2222, 'deploy', 'key_file', '/home/me/.ssh/id_ed25519', 'Prod/Web', 100, 102,
    'ses-000000000000000000000001', 0, 'ssh', NULL, '[]', 1, 1, 'cd /srv', 0, 0,
    '{"fontFamily":"Menlo","fontSize":15,"terminalScheme":"nord"}'),
 ('ses-000000000000000000000003', 'files', '10.0.0.3', 22, 'me', 'agent', NULL, NULL, 100, 103,
    NULL, 0, 'ssh', NULL, '[]', 0, 0, NULL, 1, 0, NULL),
 ('ses-000000000000000000000004', 'roaming', '10.0.0.4', 22, 'me', 'agent', NULL, NULL, 100, 104,
    NULL, 0, 'ssh', NULL, '[]', 0, 0, NULL, 0, 1, NULL),
 ('ses-000000000000000000000005', 'desk', '10.0.0.5', 3389, 'admin', 'password', NULL, NULL, 100, 105,
    'ses-000000000000000000000001', 0, 'rdp', 'CORP', '[]', 0, 0, NULL, 0, 0, NULL),
 ('ses-000000000000000000000006', 'screen', '10.0.0.6', 5900, '', 'password', NULL, NULL, 100, 106,
    NULL, 0, 'vnc', NULL, '[]', 0, 0, NULL, 0, 0, NULL),
 ('ses-000000000000000000000007', 'switch', '10.0.0.7', 23, '', 'password', NULL, NULL, 100, 107,
    NULL, 0, 'telnet', NULL, '[]', 0, 0, NULL, 0, 0, NULL),
 ('ses-000000000000000000000008', 'mirror', '10.0.0.8', 21, 'anonymous', 'password', NULL, NULL, 100, 108,
    NULL, 0, 'ftp', NULL, '[]', 0, 0, NULL, 0, 0, NULL),
 ('ses-000000000000000000000009', 'drop', '10.0.0.9', 21, 'me', 'password', NULL, NULL, 100, 109,
    NULL, 0, 'ftps', NULL, '[]', 0, 0, NULL, 0, 0, NULL);

INSERT INTO folders (path) VALUES ('Empty/Folder');
INSERT INTO snippets VALUES ('snp-000000000000000000000001', 'disk', 'df -h {{path}}', 'Linux', 100, 100);
INSERT INTO macros VALUES ('mac-000000000000000000000001', 'login', '[{"delayMs":0,"data":"en\r"},{"delayMs":1500,"data":"conf t\r"}]');
INSERT INTO transfer_history (direction, name, remote_path, local_path, size, outcome, message, connection, finished_at)
 VALUES ('download', 'a.log', '/var/log/a.log', '/home/me/a.log', 1024, 'done', NULL, 'bastion', 100);
INSERT INTO rdp_certificates VALUES ('10.0.0.5', 3389, 'abababababababababababababababababababababababababababababababab', 100);
INSERT INTO settings VALUES ('app', '{"theme":"light","fontSize":16,"fontFamily":"Menlo","cursorStyle":"bar","cursorBlink":false,"scrollback":9000,"logSessions":true,"defaultShell":"zsh","copyOnSelect":true,"rightClickPaste":true,"autoReconnect":false,"terminalScheme":"nord","proxy":{"kind":"socks5","host":"proxy.example.com","port":1080,"username":"me"},"checkUpdates":false,"embeddedRdp":true,"serverMonitor":true,"highlightOutput":true}');
PRAGMA user_version = 20;
