//! Tauri boundary. Translates IPC to calls on platform-neutral crates; holds
//! no domain logic of its own.

#[cfg(test)]
mod command_lists;
mod crash;
mod desktop;
mod diagnostics;
mod error;
mod files;
mod keys;
mod launch;
mod links;
mod nettools;
mod portable;
mod quit;
mod servers;
mod sessions;
mod ssh;
mod state;
mod terminal;
mod windows;

use tauri::webview::PageLoadEvent;
use tauri::{DragDropEvent, Emitter, Manager, RunEvent, WindowEvent};

use std::sync::Arc;

use crate::crash::CrashState;
use crate::state::AppState;

pub fn run() {
    network_tools::raise_open_file_limit();
    let app = tauri::Builder::default()
        .setup(|app| {
            let crash_dir = match portable::data_root() {
                Some(root) => root.join("crashes"),
                None => app.path().app_log_dir()?.join("crashes"),
            };
            let reports = Arc::new(app_core::CrashReports::new(
                crash_dir,
                env!("CARGO_PKG_VERSION"),
            ));
            crash::install_hook(reports.clone());
            app.manage(CrashState(reports));
            let state = match AppState::init(app.handle()) {
                Ok(state) => state,
                // Returning the error ends the app without a word: say why
                // it does not start (e.g. data of a newer version).
                Err(e) => {
                    if let Some(window) = app.get_webview_window("main") {
                        let _ = window.hide();
                    }
                    rfd::MessageDialog::new()
                        .set_level(rfd::MessageLevel::Error)
                        .set_title("Termalith cannot start")
                        .set_description(e.to_string())
                        .show();
                    std::process::exit(1);
                }
            };
            let dropped = state.dropped.clone();
            app.manage(state);
            app.manage(quit::QuitGuard::default());
            // The yserver shipped with the Windows installers (ADR-047).
            if cfg!(windows) {
                let exe = app
                    .path()
                    .resource_dir()
                    .ok()
                    .map(|d| d.join("resources").join("x-server").join("yserver.exe"));
                app_core::xserver::LOCAL_X_SERVER.set_built_in(exe);
            }
            // Dropped paths stay in the backend; the UI only gets tokens,
            // names and sizes, so it can never name a local file itself.
            if let Some(window) = app.get_webview_window("main") {
                let handle = app.handle().clone();
                window.on_window_event(move |event| match event {
                    WindowEvent::DragDrop(DragDropEvent::Drop { paths, .. }) => {
                        let _ = handle.emit("files-hover", false);
                        // Folders are walked to size them: not on the UI thread.
                        let (dropped, handle, paths) =
                            (dropped.clone(), handle.clone(), paths.clone());
                        tauri::async_runtime::spawn_blocking(move || {
                            let files = dropped.register(&paths);
                            let _ = handle.emit("files-dropped", files);
                        });
                    }
                    WindowEvent::DragDrop(DragDropEvent::Enter { .. }) => {
                        let _ = handle.emit("files-hover", true);
                    }
                    WindowEvent::DragDrop(DragDropEvent::Leave) => {
                        let _ = handle.emit("files-hover", false);
                    }
                    // Asked first while connections are open (setting).
                    WindowEvent::CloseRequested { api, .. } => {
                        if handle.state::<quit::QuitGuard>().hold(&handle) {
                            api.prevent_close();
                        }
                    }
                    // Moved terminals' windows go with the main window.
                    WindowEvent::Destroyed => handle.exit(0),
                    _ => {}
                });
            }
            Ok(())
        })
        .on_page_load(|webview, payload| {
            // A reload of the main window orphans every channel it held;
            // nothing would ever acknowledge their output, so close those
            // sessions now. Terminals moved to their own windows stay, and a
            // moved terminal's window attaches again when it reloads.
            if payload.event() == PageLoadEvent::Started
                && webview.label() == "main"
                && let Some(state) = webview.try_state::<AppState>()
            {
                let hub = state.hub.clone();
                let keep = state.routes.moved_ids();
                tauri::async_runtime::spawn_blocking(move || hub.close_all_except(&keep));
            }
        })
        .invoke_handler(tauri::generate_handler![
            terminal::terminal_open,
            terminal::unix_tools_status,
            terminal::terminal_shells,
            terminal::telnet_open,
            terminal::terminal_write,
            terminal::terminal_resize,
            terminal::terminal_ack,
            terminal::terminal_close,
            terminal::terminal_split,
            terminal::terminal_log_start,
            terminal::terminal_log_stop,
            terminal::terminal_save_output,
            terminal::terminal_log_status,
            windows::terminal_move_to_window,
            windows::terminal_take_history,
            windows::terminal_attach,
            terminal::tunnel_start,
            terminal::tunnel_list,
            terminal::tunnel_stop,
            launch::launch_requests,
            servers::server_folder,
            servers::server_pick_folder,
            servers::server_use_dropped,
            servers::server_reset_folder,
            servers::server_start,
            servers::server_list,
            servers::server_stop,
            servers::server_open_folder,
            terminal::serial_ports,
            terminal::serial_open,
            nettools::net_tcp_check,
            nettools::net_dns_lookup,
            nettools::net_probe_start,
            nettools::net_probe_cancel,
            nettools::net_scan_start,
            nettools::net_bandwidth_start,
            nettools::net_local_subnet,
            nettools::net_interfaces,
            nettools::net_lan_scan_start,
            nettools::net_wake,
            ssh::ssh_open,
            ssh::ssh_files_open,
            terminal::mosh_open,
            ssh::ftp_files_open,
            ssh::s3_files_open,
            desktop::desktop_clients,
            desktop::desktop_open,
            desktop::desktop_list,
            desktop::desktop_close,
            desktop::embedded_open,
            desktop::embedded_input,
            desktop::embedded_ack,
            desktop::embedded_resize,
            desktop::embedded_clipboard,
            desktop::embedded_close,
            ssh::host_key_respond,
            ssh::auth_prompt_respond,
            links::open_web_link,
            links::open_local_network_settings,
            links::app_restart,
            diagnostics::diagnostics_report,
            diagnostics::diagnostics_save,
            quit::app_set_quit_guard,
            quit::app_quit,
            crash::crash_reports,
            crash::crash_dismiss,
            crash::frontend_error,
            keys::keys_list,
            keys::key_generate,
            keys::key_public,
            keys::key_install,
            sessions::app_info,
            sessions::proxy_password_status,
            sessions::proxy_password_set,
            sessions::update_check,
            sessions::master_status,
            sessions::master_enable,
            sessions::master_unlock,
            sessions::master_lock,
            sessions::master_change,
            sessions::master_disable,
            sessions::master_reset,
            terminal::server_stats,
            terminal::server_stats_stop,
            sessions::sessions_list,
            sessions::session_create,
            sessions::session_update,
            sessions::session_delete,
            sessions::session_forget_secret,
            sessions::credentials_list,
            sessions::sessions_reorder,
            sessions::credential_save,
            sessions::credential_delete,
            sessions::ssh_config_preview,
            sessions::ssh_config_import,
            sessions::settings_get,
            sessions::settings_save,
            sessions::session_set_favorite,
            sessions::folders_list,
            sessions::folder_create,
            sessions::shared_sources_list,
            sessions::shared_source_add_url,
            sessions::shared_source_add_file,
            sessions::shared_source_allow,
            sessions::shared_source_remove,
            sessions::shared_sync,
            sessions::folder_icons_list,
            sessions::folder_icon_set,
            sessions::folder_rename,
            sessions::folder_delete,
            sessions::session_move,
            sessions::sessions_export,
            sessions::sessions_import,
            sessions::snippets_list,
            sessions::snippet_create,
            sessions::snippet_update,
            sessions::snippet_delete,
            sessions::macros_list,
            sessions::macro_create,
            sessions::macro_update,
            sessions::macro_delete,
            files::sftp_home,
            files::sftp_sudo_start,
            files::sftp_sudo_stop,
            files::sftp_is_root,
            files::sftp_list,
            files::sftp_download,
            files::sftp_upload,
            files::transfer_cancel,
            files::transfer_pause,
            files::transfer_retry,
            files::transfer_history,
            files::transfer_history_clear,
            files::sftp_read_text,
            files::sftp_save_text,
            files::sftp_mkdir,
            files::sftp_rename,
            files::sftp_chmod,
            files::sftp_delete,
            ssh::known_host_forget,
        ])
        .build(tauri::generate_context!())
        .expect("failed to build Tauri application");

    app.run(|handle, event| {
        // Cmd+Q / the Quit menu (no exit code): asked first like closing.
        if let RunEvent::ExitRequested {
            code: None, api, ..
        } = &event
            && let Some(guard) = handle.try_state::<quit::QuitGuard>()
            && guard.hold(handle)
        {
            api.prevent_exit();
        }
        if let RunEvent::Exit = event
            && let Some(state) = handle.try_state::<AppState>()
        {
            state.hub.close_all();
            state.desktops.close_all();
            // The X server Termalith started for X11 forwarding (Windows).
            app_core::xserver::LOCAL_X_SERVER.stop();
            state.logs.stop_all();
        }
    });
}
