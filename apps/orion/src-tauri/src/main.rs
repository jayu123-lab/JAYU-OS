//! JAYU ORION AI HUB: an independent app. It has its own data folder
//! (`%LOCALAPPDATA%\JAYU-ORION`), its own process and its own workspace; if it
//! fails, JAYU OS and everything else keep working.

#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]
#![cfg_attr(test, allow(clippy::unwrap_used, clippy::expect_used))]

mod commands;
mod error;
mod events;
mod settings;
mod state;

use std::{path::Path, sync::Arc, sync::atomic::Ordering};

use state::AppState;
use tauri::{AppHandle, Manager, RunEvent, WindowEvent};

/// Writes a short note when ORION cannot start (no console in release).
fn report_startup_failure(dir: Option<&Path>, message: &str) {
    if let Some(dir) = dir {
        let _ = std::fs::create_dir_all(dir);
        let _ = std::fs::write(
            dir.join("startup-error.txt"),
            orion_hub_core::redact::redact(message),
        );
    }
}

/// Stops child processes, then exits. Runs once, whichever way the app closes.
fn begin_exit(app: &AppHandle) {
    let Some(state) = app.try_state::<Arc<AppState>>() else {
        app.exit(0);
        return;
    };
    let state = Arc::clone(&state);
    if state.closing.swap(true, Ordering::SeqCst) {
        return;
    }
    let app = app.clone();
    tauri::async_runtime::spawn(async move {
        state.shutdown().await;
        app.exit(0);
    });
}

fn main() {
    let dir = match settings::data_dir() {
        Ok(dir) => dir,
        Err(message) => {
            report_startup_failure(None, &message);
            std::process::exit(1);
        }
    };
    // First thing, before any adapter exists: children then die with ORION.
    if let Err(e) = orion_hub_core::procs::adopt_current_process_into_job() {
        report_startup_failure(
            Some(&dir),
            &format!("no se pudo preparar el control de procesos de ORION: {e}"),
        );
        std::process::exit(1);
    }
    let app_state = match AppState::open(dir.clone()) {
        Ok(state) => Arc::new(state),
        Err(message) => {
            report_startup_failure(Some(&dir), &message);
            std::process::exit(1);
        }
    };

    let built = tauri::Builder::default()
        .plugin(tauri_plugin_single_instance::init(|app, _args, _cwd| {
            if let Some(window) = app.get_webview_window("main") {
                let _ = window.unminimize();
                let _ = window.show();
                let _ = window.set_focus();
            }
        }))
        .manage(app_state)
        .invoke_handler(tauri::generate_handler![
            commands::hub_status,
            commands::hub_refresh_quota,
            commands::get_declarations,
            commands::set_declaration,
            commands::hub_connect,
            commands::hub_disconnect,
            commands::hub_models,
            commands::hub_authorize_model,
            commands::list_projects,
            commands::create_project,
            commands::list_conversations,
            commands::create_conversation,
            commands::get_messages,
            commands::get_consent,
            commands::set_sharing,
            commands::set_consent,
            commands::send_message,
            commands::cancel_request,
            commands::get_personality,
            commands::save_personality,
            commands::reset_personality,
            commands::get_limits,
        ])
        .on_window_event(|window, event| {
            if let WindowEvent::CloseRequested { api, .. } = event {
                api.prevent_close();
                begin_exit(window.app_handle());
            }
        })
        .build(tauri::generate_context!());

    match built {
        Ok(app) => app.run(|handle, event| {
            if let RunEvent::ExitRequested { api, .. } = event
                && let Some(state) = handle.try_state::<Arc<AppState>>()
                && !state.closing.load(Ordering::SeqCst)
            {
                api.prevent_exit();
                begin_exit(handle);
            }
        }),
        Err(_) => {
            report_startup_failure(Some(&dir), "no se pudo crear la ventana de ORION");
            std::process::exit(1);
        }
    }
}
