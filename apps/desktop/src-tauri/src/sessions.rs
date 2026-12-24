//! Saved-session IPC. Records never carry secrets to the frontend; only a
//! `hasSavedSecret` flag.

use std::path::Path;
use std::sync::Arc;

use app_core::{
    ImportCandidate, ImportReport, SessionId, SessionInput, SessionRecord, SessionStore,
};
use serde::Serialize;
use tauri::State;
use zeroize::Zeroizing;

use crate::error::{IpcError, off_main_thread};
use crate::state::AppState;

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AppInfo {
    version: &'static str,
    /// Operating system and CPU architecture, e.g. "macos aarch64".
    platform: String,
    secrets_available: bool,
    agent_available: bool,
    /// Running from a portable folder: passwords are saved only with a
    /// master password.
    portable: bool,
}

/// Compares this version with the newest published release on GitHub.
/// Never downloads anything.
#[tauri::command]
pub async fn update_check() -> Result<app_core::UpdateInfo, IpcError> {
    tauri::async_runtime::spawn_blocking(|| app_core::check_for_updates(env!("CARGO_PKG_VERSION")))
        .await
        .map_err(|e| IpcError::internal(e.to_string()))?
        .map_err(Into::into)
}

#[tauri::command]
pub fn app_info(state: State<'_, AppState>) -> AppInfo {
    AppInfo {
        version: env!("CARGO_PKG_VERSION"),
        platform: format!("{} {}", std::env::consts::OS, std::env::consts::ARCH),
        secrets_available: state.secrets_available,
        portable: state.portable,
        agent_available: state.agent_available,
    }
}

fn read_ssh_config(home: Option<&Path>) -> Result<Vec<ImportCandidate>, IpcError> {
    let Some(home) = home else {
        return Ok(Vec::new());
    };
    let text = match std::fs::read_to_string(home.join(".ssh").join("config")) {
        Ok(t) => t,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(e) => {
            return Err(IpcError::internal(format!(
                "cannot read ~/.ssh/config: {e}"
            )));
        }
    };
    let user = std::env::var("USER")
        .or_else(|_| std::env::var("USERNAME"))
        .unwrap_or_default();
    Ok(app_core::parse_ssh_config(&text, home, &user))
}

/// Sessions that would be imported from `~/.ssh/config` (nothing is saved).
#[tauri::command]
pub async fn ssh_config_preview(
    state: State<'_, AppState>,
) -> Result<Vec<ImportCandidate>, IpcError> {
    let home = state.home_dir.clone();
    off_main_thread(move || read_ssh_config(home.as_deref())).await
}

/// Imports the selected aliases; existing session names are skipped.
#[tauri::command]
pub async fn ssh_config_import(
    state: State<'_, AppState>,
    aliases: Vec<String>,
) -> Result<ImportReport, IpcError> {
    let home = state.home_dir.clone();
    let store = Arc::clone(&state.connector.sessions);
    off_main_thread(move || {
        let candidates = read_ssh_config(home.as_deref())?;
        Ok(app_core::import_candidates(&store, &candidates, &aliases)?)
    })
    .await
}

#[tauri::command]
pub fn sessions_list(state: State<'_, AppState>) -> Result<Vec<SessionRecord>, IpcError> {
    Ok(state.connector.sessions.list()?)
}

#[tauri::command]
pub fn session_create(
    state: State<'_, AppState>,
    input: SessionInput,
) -> Result<SessionRecord, IpcError> {
    Ok(state.connector.sessions.create(&input)?)
}

#[tauri::command]
pub async fn session_update(
    state: State<'_, AppState>,
    id: String,
    input: SessionInput,
) -> Result<SessionRecord, IpcError> {
    let id = SessionId::parse(&id)?;
    Ok(state.connector.update_session(&id, &input).await?)
}

#[tauri::command]
pub async fn session_delete(state: State<'_, AppState>, id: String) -> Result<(), IpcError> {
    let id = SessionId::parse(&id)?;
    Ok(state.connector.delete_session(&id).await?)
}

/// Shared (team) session files.
#[tauri::command]
pub fn shared_sources_list(
    state: State<'_, AppState>,
) -> Result<Vec<app_core::SharedSource>, IpcError> {
    Ok(state.connector.sessions.shared_sources()?)
}

/// Adds an https:// address as a shared session source.
#[tauri::command]
pub fn shared_source_add_url(
    state: State<'_, AppState>,
    label: String,
    url: String,
) -> Result<String, IpcError> {
    app_core::check_shared_url(&url)?;
    Ok(state.connector.sessions.add_shared_source(
        &label,
        app_core::SharedLocation::Https(url.trim().to_owned()),
    )?)
}

/// Picks a session file in the system dialog and adds it as a shared
/// source. `None` when the dialog was cancelled.
#[tauri::command]
pub async fn shared_source_add_file(
    app: tauri::AppHandle,
    state: State<'_, AppState>,
    label: String,
) -> Result<Option<String>, IpcError> {
    use tauri::Manager;
    let (tx, rx) = tokio::sync::oneshot::channel();
    let window = app.get_webview_window("main");
    app.run_on_main_thread(move || {
        let mut dialog = rfd::FileDialog::new()
            .set_title("Shared session file")
            .add_filter("Termalith sessions", &["json"]);
        if let Some(window) = window.as_ref() {
            dialog = dialog.set_parent(window);
        }
        let _ = tx.send(dialog.pick_file());
    })
    .map_err(|e| IpcError::coded("dialog", format!("could not show the file dialog: {e}")))?;
    let Ok(Some(path)) = rx.await else {
        return Ok(None);
    };
    Ok(Some(state.connector.sessions.add_shared_source(
        &label,
        app_core::SharedLocation::File(path),
    )?))
}

/// The user's answer about a source's sensitive settings.
#[tauri::command]
pub fn shared_source_allow(
    state: State<'_, AppState>,
    id: String,
    allow: bool,
) -> Result<(), IpcError> {
    Ok(state.connector.sessions.allow_shared_source(&id, allow)?)
}

#[tauri::command]
pub async fn shared_source_remove(state: State<'_, AppState>, id: String) -> Result<(), IpcError> {
    Ok(state.connector.remove_shared_source(&id).await?)
}

#[derive(serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SharedSyncItem {
    label: String,
    sessions: Option<usize>,
    error: Option<String>,
}

/// Reads every shared source again and updates its sessions.
#[tauri::command]
pub async fn shared_sync(state: State<'_, AppState>) -> Result<Vec<SharedSyncItem>, IpcError> {
    let agent = format!("Termalith/{}", env!("CARGO_PKG_VERSION"));
    let report = state.connector.sync_shared(agent).await?;
    Ok(report
        .into_iter()
        .map(|(label, r)| SharedSyncItem {
            label,
            sessions: r.as_ref().ok().copied(),
            error: r.err(),
        })
        .collect())
}

#[tauri::command]
pub async fn session_forget_secret(state: State<'_, AppState>, id: String) -> Result<(), IpcError> {
    let id = SessionId::parse(&id)?;
    Ok(state.connector.forget_secret(&id).await?)
}

#[tauri::command]
pub fn settings_get(state: State<'_, AppState>) -> Result<app_core::Settings, IpcError> {
    Ok(state.connector.sessions.settings()?)
}

/// Whether a proxy password is saved (the password itself never goes to
/// the UI).
#[tauri::command]
pub fn proxy_password_status(state: State<'_, AppState>) -> Result<bool, IpcError> {
    Ok(state.connector.has_proxy_password()?)
}

/// Saves the proxy password in the OS credential store; `None` removes it.
#[tauri::command]
pub async fn proxy_password_set(
    state: State<'_, AppState>,
    password: Option<String>,
) -> Result<(), IpcError> {
    let password = password.map(zeroize::Zeroizing::new);
    if password.as_ref().is_some_and(|p| p.len() > 255) {
        return Err(IpcError::coded(
            "invalid",
            "the proxy password is longer than 255 bytes",
        ));
    }
    if password.is_some() && !state.secrets_available {
        return Err(IpcError::coded(
            "secret_store",
            "no credential store is available, so the proxy password cannot be saved",
        ));
    }
    Ok(state.connector.set_proxy_password(password).await?)
}

#[tauri::command]
pub fn settings_save(
    state: State<'_, AppState>,
    settings: app_core::Settings,
) -> Result<(), IpcError> {
    state.connector.sessions.save_settings(&settings)?;
    state
        .transfers
        .set_limit(usize::from(settings.max_transfers));
    Ok(())
}

#[tauri::command]
pub fn session_set_favorite(
    state: State<'_, AppState>,
    id: String,
    favorite: bool,
) -> Result<(), IpcError> {
    let id = SessionId::parse(&id)?;
    Ok(state.connector.sessions.set_favorite(&id, favorite)?)
}

/// Folders stored on their own (empty ones included).
#[tauri::command]
pub fn folders_list(state: State<'_, AppState>) -> Result<Vec<String>, IpcError> {
    Ok(state.connector.sessions.folders()?)
}

#[tauri::command]
pub fn folder_create(state: State<'_, AppState>, path: String) -> Result<String, IpcError> {
    Ok(state.connector.sessions.create_folder(&path)?)
}

/// Folders that have an icon.
#[tauri::command]
pub fn folder_icons_list(
    state: State<'_, AppState>,
) -> Result<Vec<(String, app_core::Icon)>, IpcError> {
    Ok(state.connector.sessions.folder_icons()?)
}

/// Sets or clears a folder's icon.
#[tauri::command]
pub fn folder_icon_set(
    state: State<'_, AppState>,
    path: String,
    icon: Option<app_core::Icon>,
) -> Result<(), IpcError> {
    Ok(state
        .connector
        .sessions
        .set_folder_icon(&path, icon.as_ref())?)
}

/// Renames or moves a folder with everything in it.
#[tauri::command]
pub fn folder_rename(
    state: State<'_, AppState>,
    from: String,
    to: String,
) -> Result<String, IpcError> {
    Ok(state.connector.sessions.rename_folder(&from, &to)?)
}

/// Deletes an empty folder (and its empty subfolders).
#[tauri::command]
pub fn folder_delete(state: State<'_, AppState>, path: String) -> Result<(), IpcError> {
    Ok(state.connector.sessions.delete_folder(&path)?)
}

#[tauri::command]
pub fn session_move(
    state: State<'_, AppState>,
    id: String,
    folder: Option<String>,
) -> Result<(), IpcError> {
    let id = SessionId::parse(&id)?;
    Ok(state
        .connector
        .sessions
        .move_session(&id, folder.as_deref())?)
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ExportResult {
    /// The exported JSON (also offered for copying).
    json: String,
    /// Where a copy was saved, if writing it succeeded.
    saved_to: Option<String>,
}

/// Exports all sessions, or those in `folder` and its subfolders (no
/// secrets), and saves a copy in Downloads.
#[tauri::command]
pub async fn sessions_export(
    state: State<'_, AppState>,
    folder: Option<String>,
) -> Result<ExportResult, IpcError> {
    let store = Arc::clone(&state.connector.sessions);
    let downloads = state.downloads_dir.clone();
    off_main_thread(move || export(&store, &downloads, folder)).await
}

fn export(
    store: &SessionStore,
    downloads: &Path,
    folder: Option<String>,
) -> Result<ExportResult, IpcError> {
    let folder = folder.filter(|f| !f.trim().is_empty());
    let json = app_core::export_sessions_in(store, folder.as_deref())?;
    let file = match &folder {
        Some(f) => format!("termalith-{}.json", file_safe(f)),
        None => "termalith-sessions.json".to_owned(),
    };
    let dest = app_core::unique_destination(downloads, &file);
    let saved_to = std::fs::write(&dest, &json)
        .ok()
        .map(|()| dest.to_string_lossy().into_owned());
    Ok(ExportResult { json, saved_to })
}

/// A folder path as part of a file name: letters, digits, '-' and '_'.
fn file_safe(folder: &str) -> String {
    let s: String = folder
        .chars()
        .map(|c| {
            if c.is_alphanumeric() || c == '-' || c == '_' {
                c
            } else {
                '-'
            }
        })
        .collect();
    let s = s.trim_matches('-');
    if s.is_empty() {
        "folder".into()
    } else {
        s.chars().take(60).collect()
    }
}

/// Imports sessions from pasted export JSON.
#[tauri::command]
pub async fn sessions_import(
    state: State<'_, AppState>,
    json: String,
) -> Result<ImportReport, IpcError> {
    let store = Arc::clone(&state.connector.sessions);
    off_main_thread(move || import(&store, &json)).await
}

fn import(store: &SessionStore, json: &str) -> Result<ImportReport, IpcError> {
    if json.len() > app_core::MAX_IMPORT_BYTES {
        return Err(IpcError::coded(
            "invalid",
            "the import is larger than 5 MiB; split it into smaller files",
        ));
    }
    // The same box accepts a Termalith export, a MobaXterm .mxtsessions
    // file, a PuTTY registry export or a FileZilla Site Manager file.
    if app_core::is_putty_reg(json) {
        return Ok(app_core::import_putty(store, json)?);
    }
    if app_core::is_filezilla(json) {
        return Ok(app_core::import_filezilla(store, json)?);
    }
    if app_core::is_mobaxterm(json) {
        return Ok(app_core::import_mobaxterm(store, json)?);
    }
    Ok(app_core::import_sessions(store, json)?)
}

#[tauri::command]
pub fn snippets_list(state: State<'_, AppState>) -> Result<Vec<app_core::Snippet>, IpcError> {
    Ok(state.connector.sessions.snippets()?)
}

#[tauri::command]
pub fn snippet_create(
    state: State<'_, AppState>,
    input: app_core::SnippetInput,
) -> Result<app_core::Snippet, IpcError> {
    Ok(state.connector.sessions.create_snippet(&input)?)
}

#[tauri::command]
pub fn snippet_update(
    state: State<'_, AppState>,
    id: String,
    input: app_core::SnippetInput,
) -> Result<app_core::Snippet, IpcError> {
    Ok(state.connector.sessions.update_snippet(&id, &input)?)
}

#[tauri::command]
pub fn macros_list(state: State<'_, AppState>) -> Result<Vec<app_core::Macro>, IpcError> {
    Ok(state.connector.sessions.macros()?)
}

#[tauri::command]
pub fn macro_create(
    state: State<'_, AppState>,
    input: app_core::MacroInput,
) -> Result<app_core::Macro, IpcError> {
    Ok(state.connector.sessions.create_macro(&input)?)
}

#[tauri::command]
pub fn macro_update(
    state: State<'_, AppState>,
    id: String,
    input: app_core::MacroInput,
) -> Result<app_core::Macro, IpcError> {
    Ok(state.connector.sessions.update_macro(&id, &input)?)
}

#[tauri::command]
pub fn macro_delete(state: State<'_, AppState>, id: String) -> Result<(), IpcError> {
    Ok(state.connector.sessions.delete_macro(&id)?)
}

#[tauri::command]
pub fn snippet_delete(state: State<'_, AppState>, id: String) -> Result<(), IpcError> {
    Ok(state.connector.sessions.delete_snippet(&id)?)
}

// ---------------------------------------------------------------- master password

#[tauri::command]
pub fn master_status(state: State<'_, AppState>) -> app_core::MasterStatus {
    state.master.status()
}

#[tauri::command]
pub async fn master_enable(state: State<'_, AppState>, password: String) -> Result<(), IpcError> {
    Ok(state.master.enable(Zeroizing::new(password)).await?)
}

#[tauri::command]
pub async fn master_unlock(state: State<'_, AppState>, password: String) -> Result<(), IpcError> {
    Ok(state.master.unlock(Zeroizing::new(password)).await?)
}

#[tauri::command]
pub fn master_lock(state: State<'_, AppState>) {
    state.master.lock();
}

#[tauri::command]
pub async fn master_change(
    state: State<'_, AppState>,
    old: String,
    new: String,
) -> Result<(), IpcError> {
    Ok(state
        .master
        .change(Zeroizing::new(old), Zeroizing::new(new))
        .await?)
}

#[tauri::command]
pub async fn master_disable(state: State<'_, AppState>, password: String) -> Result<(), IpcError> {
    Ok(state.master.disable(Zeroizing::new(password)).await?)
}

/// Forgotten master password: deletes every saved password and the master
/// password itself.
#[tauri::command]
pub async fn master_reset(state: State<'_, AppState>) -> Result<(), IpcError> {
    let master = Arc::clone(&state.master);
    off_main_thread(move || Ok(master.reset()?)).await
}

/// Shared credentials (ADR-048), without passwords.
#[tauri::command]
pub fn credentials_list(state: State<'_, AppState>) -> Result<Vec<app_core::Credential>, IpcError> {
    Ok(state.connector.sessions.list_credentials()?)
}

#[derive(serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CredentialSave {
    /// `None` creates a credential.
    id: Option<String>,
    name: String,
    username: String,
    /// A new password, saved at once; `None` keeps the current one.
    password: Option<String>,
    /// Removes the saved password.
    #[serde(default)]
    clear_password: bool,
}

/// Creates or changes a shared credential; returns its id.
#[tauri::command]
pub async fn credential_save(
    state: State<'_, AppState>,
    request: CredentialSave,
) -> Result<String, IpcError> {
    let password = request.password.map(zeroize::Zeroizing::new);
    if password.is_some() && !state.secrets_available {
        return Err(app_core::AppError::Invalid {
            field: "password",
            reason: "no secure password store is available on this system".into(),
        }
        .into());
    }
    let id = request
        .id
        .map(|id| app_core::CredentialId::parse(&id))
        .transpose()?;
    let id = state
        .connector
        .save_credential(
            id,
            &request.name,
            &request.username,
            password,
            request.clear_password,
        )
        .await?;
    Ok(id.as_str().to_owned())
}

/// Deletes a shared credential and its password; its sessions keep their
/// own user name.
#[tauri::command]
pub async fn credential_delete(state: State<'_, AppState>, id: String) -> Result<(), IpcError> {
    let id = app_core::CredentialId::parse(&id)?;
    Ok(state.connector.delete_credential(&id).await?)
}

/// Sorts sessions by hand: puts `ids` into `folder` in this order; no ids
/// sorts that folder by name again.
#[tauri::command]
pub fn sessions_reorder(
    state: State<'_, AppState>,
    folder: Option<String>,
    ids: Vec<String>,
) -> Result<(), IpcError> {
    if ids.len() > 100_000 {
        return Err(IpcError::internal("too many sessions"));
    }
    let ids = ids
        .iter()
        .map(|id| SessionId::parse(id))
        .collect::<Result<Vec<_>, _>>()?;
    Ok(state.connector.sessions.reorder(folder.as_deref(), &ids)?)
}
