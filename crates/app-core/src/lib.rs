//! Application services shared by every UI: saved sessions, terminals
//! (local PTY and SSH behind one id space), SSH connection setup and
//! host-key prompts. No Tauri or React dependencies.

mod auth_prompts;
mod connect;
mod crash;
mod credentials;
mod desktops;
mod diagnostics;
mod error;
mod files;
mod filezilla;
mod folders;
mod history;
mod host_keys;
mod keys;
mod logs;
mod macros;
mod master;
mod migrations;
mod mobaxterm;
mod monitor;
mod mosh;
mod putty;
mod rdp_certs;
mod remote_files;
mod routes;
mod servers;
mod sessions;
mod settings;
mod shared;
mod snippets;
mod ssh_config;
mod telnet_login;
mod terminals;
mod transfers;
mod tunnels;
mod updates;
pub mod xserver;

pub use auth_prompts::{AuthPrompt, AuthPromptBroker, AuthPromptField};
pub use connect::{ConnectRequest, Connected, Connector, LegacyChoice, LoginAs, PasswordInput};
pub use crash::{CrashKind, CrashReport, CrashReports, MAX_REPORTS, panic_report};
pub use credentials::{Credential, CredentialId};
pub use desktops::{DesktopHub, DesktopInfo, DesktopLaunch, DesktopState};
pub use diagnostics::{DiagnosticsInput, diagnostics_report, redact};
pub use error::AppError;
pub use files::{
    DroppedFile, DroppedFiles, LocalTree, LocalTreeFile, MAX_EDIT_BYTES, MAX_FOLDER_ENTRIES,
    decode_text, safe_file_name, unique_destination, walk_local_folder,
};
pub use filezilla::{FILEZILLA_FOLDER, import_filezilla, is_filezilla, parse_filezilla};
pub use folders::{MAX_FOLDER_DEPTH, MAX_FOLDER_LEN, normalize_folder};
pub use history::{
    MAX_HISTORY, TransferDirection, TransferMeta, TransferOutcome, TransferRecord, history_recorder,
};
pub use host_keys::{HostKeyPrompt, PromptBroker};
pub use keys::{KeyInstall, install_public_key};
pub use logs::{AnsiStripper, LogInfo, LogTap, TerminalLogs, tapped};
pub use macros::{MAX_MACRO_BYTES, Macro, MacroInput, MacroStep};
pub use master::{MIN_MASTER_PASSWORD, MasterPassword, MasterStatus};
pub use mobaxterm::{import_mobaxterm, is_mobaxterm, parse_mobaxterm};
pub use monitor::{ServerMonitor, ServerStats};
pub use mosh::{find_mosh, mosh_command};
pub use putty::{PUTTY_FOLDER, import_putty, is_putty_reg, parse_putty};
pub use rdp_certs::{CertificateCheck, FTPS_CERT_ALGORITHM, RDP_CERT_ALGORITHM};
pub use remote_files::RemoteFiles;
pub use routes::{MAX_HISTORY_BYTES, Route, TerminalRoutes, clip_history};
pub use servers::{
    ActivityEntry, LocalServers, LoginCredentials, ServerInfo, ServerSpec, ServerState,
};
pub use sessions::{
    Appearance, AuthMethod, Icon, S3Options, SerialFlow, SerialOptions, SerialParity, SessionId,
    SessionInput, SessionProtocol, SessionRecord, SessionStore,
};
pub use settings::{
    CursorStyle, MAX_IMPORT_BYTES, ProxySetting, ProxyType, Settings, Theme, export_sessions,
    export_sessions_in, import_sessions,
};
pub use shared::{Location as SharedLocation, SharedSource, check_url as check_shared_url};
pub use snippets::{MAX_SNIPPET_LEN, Snippet, SnippetInput};
pub use ssh_config::{
    IMPORT_FOLDER, ImportCandidate, ImportReport, import_candidates, parse_ssh_config,
};
pub use telnet_login::{AutoLogin, LOGIN_WINDOW, LoginStep, TelnetLogin};
pub use terminals::{FLOW_HIGH_WATERMARK, TerminalHub};
pub use transfers::{Download, TransferEvent, TransferRecorder, Transfers, remote_join};
pub use tunnels::{TunnelInfo, TunnelKind, TunnelSpec, Tunnels};
pub use updates::{UpdateInfo, check_for_updates, newest_release};
