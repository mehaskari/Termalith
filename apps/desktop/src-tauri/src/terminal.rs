//! Terminal IPC commands, shared by local and SSH terminals.
//!
//! For local terminals the frontend can only ask for "a terminal of this
//! size"; it cannot choose the program, arguments, working directory or
//! environment. The backend resolves the shell from OS configuration.

use serde::Serialize;
use std::sync::Arc;
use tauri::State;
use tauri::ipc::{Channel, InvokeResponseBody};

use app_core::{LogInfo, LogTap, Route, ServerStats, tapped};
use terminal_pty::{ExitInfo, TerminalEvent, TerminalEventSink, TerminalSize};

use crate::error::{IpcError, off_main_thread};
use crate::state::AppState;

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ExitPayload {
    /// `None` when the exit status could not be determined.
    exit: Option<ExitStatusPayload>,
}

#[derive(Debug, Clone, Serialize)]
pub struct ExitStatusPayload {
    code: u32,
    signal: Option<String>,
}

impl From<Option<ExitInfo>> for ExitPayload {
    fn from(info: Option<ExitInfo>) -> Self {
        Self {
            exit: info.map(|i| ExitStatusPayload {
                code: i.code,
                signal: i.signal,
            }),
        }
    }
}

/// What a new terminal's output passes through: the log tap and the route
/// that can move it to another window (ADR-042).
pub struct SinkHandles {
    tap: Arc<LogTap>,
    route: Arc<Route>,
}

impl SinkHandles {
    /// Registers both under the terminal id, once it is known.
    pub fn register(self, state: &AppState, id: u64) {
        state.logs.register(id, self.tap);
        state.routes.register(id, self.route);
    }
}

/// [`channel_sink`] behind a switchable route, with a log tap in front;
/// register the handles under the terminal id once it is known.
pub fn logged_sink(
    on_output: Channel<InvokeResponseBody>,
    on_exit: Channel<ExitPayload>,
) -> (SinkHandles, impl TerminalEventSink) {
    let tap = Arc::new(LogTap::default());
    let route = Route::new(channel_sink(on_output, on_exit));
    let sink = tapped(Arc::clone(&tap), route.sink());
    (SinkHandles { tap, route }, sink)
}

/// Forwards terminal events to the two frontend channels.
pub fn channel_sink(
    on_output: Channel<InvokeResponseBody>,
    on_exit: Channel<ExitPayload>,
) -> impl FnMut(TerminalEvent) -> bool + Send + 'static {
    move |event| match event {
        TerminalEvent::Output(bytes) => on_output.send(InvokeResponseBody::Raw(bytes)).is_ok(),
        TerminalEvent::Exited(info) => on_exit.send(ExitPayload::from(info)).is_ok(),
    }
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ShellChoice {
    id: String,
    name: String,
}

/// Shells installed on this machine, the system default first.
#[tauri::command]
pub async fn terminal_shells() -> Result<Vec<ShellChoice>, IpcError> {
    tauri::async_runtime::spawn_blocking(|| {
        terminal_pty::available_shells()
            .into_iter()
            .map(|p| ShellChoice {
                id: p.id,
                name: p.name,
            })
            .collect()
    })
    .await
    .map_err(|_| IpcError::internal("shell detection failed"))
}

/// Opens a local terminal. `shell` is an id from [`terminal_shells`]; the
/// frontend can pick a shell but never supply a program or arguments.
#[tauri::command]
pub async fn terminal_open(
    app: tauri::AppHandle,
    state: State<'_, AppState>,
    cols: u16,
    rows: u16,
    shell: Option<String>,
    on_output: Channel<InvokeResponseBody>,
    on_exit: Channel<ExitPayload>,
) -> Result<u64, IpcError> {
    let size = TerminalSize::new(cols, rows)?;
    let hub = state.hub.clone();
    let unix_tools = wants_unix_tools(&state).then(|| built_in_paths(&app));
    let (handles, sink) = logged_sink(on_output, on_exit);
    let id = tauri::async_runtime::spawn_blocking(move || -> Result<u64, IpcError> {
        let shell = match shell {
            Some(id) => terminal_pty::shell_by_id(&id)?,
            None => terminal_pty::default_shell()?,
        };
        let shell = add_unix_tools(shell, unix_tools);
        Ok(hub.open_local(&shell, size, sink)?)
    })
    .await
    .map_err(|_| IpcError::internal("terminal task failed"))??;
    handles.register(&state, id);
    Ok(id)
}

/// Whether local terminals should get installed Unix commands (setting).
fn wants_unix_tools(state: &AppState) -> bool {
    state
        .connector
        .sessions
        .settings()
        .map(|s| s.unix_tools)
        .unwrap_or(false)
}

/// The built-in Microsoft Coreutils (Windows installers, ADR-046 step B):
/// the shipped file, and where its usable copy and links go.
#[derive(Clone)]
struct BuiltInPaths {
    exe: Option<std::path::PathBuf>,
    dest: Option<std::path::PathBuf>,
}

fn built_in_paths(app: &tauri::AppHandle) -> BuiltInPaths {
    use tauri::Manager;
    let exe = app
        .path()
        .resource_dir()
        .ok()
        .map(|d| d.join("resources").join("unix-tools").join("coreutils.exe"))
        .filter(|p| cfg!(windows) && p.is_file());
    let dest = crate::portable::data_root()
        .or_else(|| app.path().app_local_data_dir().ok())
        .map(|d| d.join("unix-tools"));
    BuiltInPaths { exe, dest }
}

/// PowerShell and cmd with Unix commands on their PATH: an installed
/// Microsoft Coreutils, the built-in copy, or Git for Windows / MSYS2
/// (Windows, ADR-046); other shells and systems are unchanged.
fn add_unix_tools(
    shell: terminal_pty::ShellSpec,
    on: Option<BuiltInPaths>,
) -> terminal_pty::ShellSpec {
    use terminal_pty::unix_tools;
    let Some(paths) = on else { return shell };
    if !unix_tools::wants_unix_tools(&shell) {
        return shell;
    }
    let built_in = || match (paths.exe, paths.dest) {
        (Some(exe), Some(dest)) => {
            unix_tools::prepare_built_in(&exe, &dest, unix_tools::list_commands).ok()
        }
        _ => None,
    };
    match unix_tools::choose(unix_tools::find_installed(), built_in) {
        Some(tools) => unix_tools::with_unix_tools(shell, &tools),
        None => shell,
    }
}

/// Which Unix tools local terminals would get (Settings shows it).
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct UnixToolsInfo {
    name: &'static str,
    dir: String,
}

#[tauri::command]
pub async fn unix_tools_status(app: tauri::AppHandle) -> Result<Option<UnixToolsInfo>, IpcError> {
    off_main_thread(move || Ok(find_unix_tools(&app))).await
}

fn find_unix_tools(app: &tauri::AppHandle) -> Option<UnixToolsInfo> {
    use terminal_pty::unix_tools::{UnixTools, UnixToolsKind, choose, find_installed};
    let paths = built_in_paths(app);
    // Reported without preparing the built-in copy (that happens when a
    // terminal opens).
    let built_in = || {
        paths.exe.map(|exe| UnixTools {
            kind: UnixToolsKind::BuiltIn,
            dir: exe.parent().map(|p| p.to_path_buf()).unwrap_or_default(),
        })
    };
    choose(find_installed(), built_in).map(|t| UnixToolsInfo {
        name: t.name(),
        dir: t.dir.to_string_lossy().into_owned(),
    })
}

/// Opens a saved Mosh session in a terminal with the installed `mosh`
/// client (ADR-034).
#[tauri::command]
pub async fn mosh_open(
    state: State<'_, AppState>,
    session_id: String,
    cols: u16,
    rows: u16,
    on_output: Channel<InvokeResponseBody>,
    on_exit: Channel<ExitPayload>,
) -> Result<u64, IpcError> {
    let size = TerminalSize::new(cols, rows)?;
    let rec = state
        .connector
        .sessions
        .get_for_connect(&app_core::SessionId::parse(&session_id)?)?;
    let hub = state.hub.clone();
    let (handles, sink) = logged_sink(on_output, on_exit);
    let id = tauri::async_runtime::spawn_blocking(move || -> Result<u64, IpcError> {
        let mosh = app_core::find_mosh().ok_or_else(|| {
            IpcError::coded(
                "mosh_missing",
                "Mosh is not installed on this computer (macOS: brew install mosh; Linux: install the mosh package)",
            )
        })?;
        let spec = app_core::mosh_command(&rec.input, &mosh)?;
        Ok(hub.open_local(&spec, size, sink)?)
    })
    .await
    .map_err(|_| IpcError::internal("terminal task failed"))??;
    handles.register(&state, id);
    Ok(id)
}

#[tauri::command]
pub async fn terminal_write(
    state: State<'_, AppState>,
    id: u64,
    data: String,
) -> Result<(), IpcError> {
    Ok(state.hub.write(id, data.as_bytes()).await?)
}

#[tauri::command]
pub async fn terminal_resize(
    state: State<'_, AppState>,
    id: u64,
    cols: u16,
    rows: u16,
) -> Result<(), IpcError> {
    let size = TerminalSize::new(cols, rows)?;
    Ok(state.hub.resize(id, size).await?)
}

/// Server monitor values for an SSH terminal; `None` on servers without
/// `/proc`. The command run on the server is fixed in `app_core`.
#[tauri::command]
pub async fn server_stats(
    state: State<'_, AppState>,
    id: u64,
) -> Result<Option<ServerStats>, IpcError> {
    let session = state.hub.ssh_session(id)?;
    Ok(state.monitor.sample(id, &session).await?)
}

#[tauri::command]
pub fn server_stats_stop(state: State<'_, AppState>, id: u64) {
    state.monitor.forget(id);
}

#[tauri::command]
pub async fn terminal_ack(state: State<'_, AppState>, id: u64, bytes: u32) -> Result<(), IpcError> {
    Ok(state.hub.ack(id, bytes as usize)?)
}

#[tauri::command]
pub async fn terminal_close(state: State<'_, AppState>, id: u64) -> Result<(), IpcError> {
    state.tunnels.stop_for_terminal(id);
    state.logs.forget(id);
    state.routes.remove(id);
    match state.hub.close(id).await {
        Ok(()) | Err(app_core::AppError::NotFound) => Ok(()),
        Err(e) => Err(e.into()),
    }
}

/// Opens a second terminal next to `source`: another local shell, or
/// another shell on the same SSH connection (no new login).
#[tauri::command]
pub async fn terminal_split(
    app: tauri::AppHandle,
    state: State<'_, AppState>,
    source: u64,
    cols: u16,
    rows: u16,
    on_output: Channel<InvokeResponseBody>,
    on_exit: Channel<ExitPayload>,
) -> Result<u64, IpcError> {
    let size = TerminalSize::new(cols, rows)?;
    let (handles, sink) = logged_sink(on_output, on_exit);
    let id = if state.hub.is_ssh(source)? {
        state.hub.open_ssh_sibling(source, size, sink).await?
    } else {
        let hub = state.hub.clone();
        let unix_tools = wants_unix_tools(&state).then(|| built_in_paths(&app));
        tauri::async_runtime::spawn_blocking(move || -> Result<u64, IpcError> {
            let shell = add_unix_tools(terminal_pty::default_shell()?, unix_tools);
            Ok(hub.open_local(&shell, size, sink)?)
        })
        .await
        .map_err(|_| IpcError::internal("terminal task failed"))??
    };
    handles.register(&state, id);
    Ok(id)
}

/// Opens saved Telnet session `session_id` (unencrypted; the UI says so).
/// With automatic login (ADR-044) the user name and the saved or typed
/// `password` answer the device's prompts; a typed password is saved
/// (`save_password`) only once the device shows a command prompt.
#[tauri::command]
#[allow(clippy::too_many_arguments)]
pub async fn telnet_open(
    state: State<'_, AppState>,
    session_id: String,
    password: Option<String>,
    save_password: Option<bool>,
    cols: u16,
    rows: u16,
    on_output: Channel<InvokeResponseBody>,
    on_exit: Channel<ExitPayload>,
) -> Result<u64, IpcError> {
    let password = password.map(zeroize::Zeroizing::new);
    let size = TerminalSize::new(cols, rows)?;
    let rec = state
        .connector
        .sessions
        .get_for_connect(&app_core::SessionId::parse(&session_id)?)?;
    if rec.input.protocol != app_core::SessionProtocol::Telnet {
        return Err(app_core::AppError::Invalid {
            field: "session",
            reason: "not a Telnet session".into(),
        }
        .into());
    }
    // Through a jump host: only the bastion-to-device leg is unencrypted.
    let via = match &rec.input.jump_via {
        Some(jump) => Some(state.connector.connect_tunnel(jump).await?),
        None => None,
    };
    let login = if rec.input.telnet_login {
        let secret = match &password {
            Some(p) => Some(p.clone()),
            None => state.connector.saved_secret(rec.credential.clone()).await,
        };
        let Some(secret) = secret else {
            return Err(app_core::AppError::PasswordRequired.into());
        };
        let save = save_password.unwrap_or(false) && state.secrets_available;
        let on_success: Option<Box<dyn FnOnce() + Send>> = match password {
            Some(typed) if save => {
                let connector = Arc::clone(&state.connector);
                let (id, cred) = (rec.id.clone(), rec.credential.clone());
                Some(Box::new(move || {
                    tauri::async_runtime::spawn(async move {
                        // Telnet has no other way to report it; the login itself worked.
                        let _ = connector.remember(&id, cred, Some(typed), true).await;
                    });
                }))
            }
            _ => None,
        };
        Some(app_core::AutoLogin {
            login: app_core::TelnetLogin::new(&rec.input.username, Some(secret)),
            on_success,
        })
    } else {
        None
    };
    let (handles, sink) = logged_sink(on_output, on_exit);
    let id = state
        .hub
        .open_telnet(
            rec.input.host.trim(),
            rec.input.port,
            via,
            if rec.input.direct {
                None
            } else {
                state.connector.proxy().await?
            },
            size,
            login,
            sink,
        )
        .await?;
    handles.register(&state, id);
    Ok(id)
}

/// Starts saving terminal `id`'s output to a new plain-text file in the
/// logs folder (chosen by the backend). `label` only names the file.
#[tauri::command]
pub async fn terminal_log_start(
    state: State<'_, AppState>,
    id: u64,
    label: String,
) -> Result<LogInfo, IpcError> {
    let logs = Arc::clone(&state.logs);
    off_main_thread(move || Ok(logs.start(id, &label)?)).await
}

/// Saves a snapshot of a terminal's visible text and scrollback (sent by
/// the UI) to a new file in the logs folder; returns the path.
#[tauri::command]
pub async fn terminal_save_output(
    state: State<'_, AppState>,
    label: String,
    text: String,
) -> Result<String, IpcError> {
    let logs = Arc::clone(&state.logs);
    off_main_thread(move || {
        Ok(logs
            .save_text(&label, &text)?
            .to_string_lossy()
            .into_owned())
    })
    .await
}

/// Waits for the log's writer when it is behind (a slow disk).
#[tauri::command]
pub async fn terminal_log_stop(
    state: State<'_, AppState>,
    id: u64,
) -> Result<Option<LogInfo>, IpcError> {
    let logs = Arc::clone(&state.logs);
    off_main_thread(move || Ok(logs.stop(id)?)).await
}

#[tauri::command]
pub fn terminal_log_status(
    state: State<'_, AppState>,
    id: u64,
) -> Result<Option<LogInfo>, IpcError> {
    Ok(state.logs.status(id)?)
}

#[tauri::command]
pub async fn tunnel_start(
    state: State<'_, AppState>,
    terminal_id: u64,
    spec: app_core::TunnelSpec,
) -> Result<app_core::TunnelInfo, IpcError> {
    Ok(state.tunnels.start(&state.hub, terminal_id, spec).await?)
}

#[tauri::command]
pub fn tunnel_list(
    state: State<'_, AppState>,
    terminal_id: Option<u64>,
) -> Vec<app_core::TunnelInfo> {
    state.tunnels.list(terminal_id)
}

#[tauri::command]
pub fn tunnel_stop(state: State<'_, AppState>, id: u64) -> bool {
    state.tunnels.stop(id)
}

#[tauri::command]
pub async fn serial_ports() -> Result<Vec<serial_console::PortInfo>, IpcError> {
    off_main_thread(|| serial_console::list_ports().map_err(|e| app_core::AppError::from(e).into()))
        .await
}

#[tauri::command]
pub async fn serial_open(
    state: State<'_, AppState>,
    config: serial_console::SerialConfig,
    on_output: Channel<InvokeResponseBody>,
    on_exit: Channel<ExitPayload>,
) -> Result<u64, IpcError> {
    let hub = state.hub.clone();
    let (handles, sink) = logged_sink(on_output, on_exit);
    let id = tauri::async_runtime::spawn_blocking(move || -> Result<u64, IpcError> {
        Ok(hub.open_serial(&config, sink)?)
    })
    .await
    .map_err(|_| IpcError::internal("serial task failed"))??;
    handles.register(&state, id);
    Ok(id)
}
