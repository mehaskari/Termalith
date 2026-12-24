//! The diagnostic report (About → Diagnostic report): built and redacted in
//! the backend; the UI only shows it, copies it or asks to save it.

use std::time::{SystemTime, UNIX_EPOCH};

use tauri::{AppHandle, Manager};

use crate::crash::CrashState;
use crate::error::{IpcError, off_main_thread};
use crate::state::AppState;

fn build(app: &AppHandle) -> Result<String, IpcError> {
    let (state, crashes) = (app.state::<AppState>(), app.state::<CrashState>());
    let settings = state.connector.sessions.settings()?;
    let sessions = state.connector.sessions.list()?;
    let reports = crashes.0.pending();
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    Ok(app_core::diagnostics_report(&app_core::DiagnosticsInput {
        version: env!("CARGO_PKG_VERSION"),
        os: std::env::consts::OS,
        arch: std::env::consts::ARCH,
        portable: state.portable,
        secrets_available: state.secrets_available,
        agent_available: state.agent_available,
        master: state.master.status(),
        settings: &settings,
        sessions: &sessions,
        crashes: &reports,
        home: state.home_dir.as_deref(),
        now,
    }))
}

/// The report text, for the preview and the clipboard.
#[tauri::command]
pub async fn diagnostics_report(app: AppHandle) -> Result<String, IpcError> {
    off_main_thread(move || build(&app)).await
}

/// Saves a fresh report to the logs folder; returns the path.
#[tauri::command]
pub async fn diagnostics_save(app: AppHandle) -> Result<String, IpcError> {
    off_main_thread(move || {
        let text = build(&app)?;
        Ok(app
            .state::<AppState>()
            .logs
            .save_text("diagnostics", &text)?
            .to_string_lossy()
            .into_owned())
    })
    .await
}
