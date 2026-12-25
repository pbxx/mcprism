#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod desktop;
#[cfg(all(windows, feature = "screenshots"))]
mod screenshots;

use std::sync::atomic::{AtomicU8, Ordering};

use anyhow::{Context, Result};
use desktop::{Command, Desktop, Snapshot};
use lancube_core::{ServerInfo, query_status};
use tauri::{Emitter, Manager, RunEvent, State, WebviewWindow};
use tokio::sync::Mutex;

const MAIN: &str = "main";
const SNAPSHOT_EVENT: &str = "lancube-snapshot";
const RUNNING: u8 = 0;
const QUITTING: u8 = 1;
const STOPPED: u8 = 2;

struct AppState {
    desktop: Result<Mutex<Option<Desktop>>, String>,
    quit: AtomicU8,
}

impl AppState {
    fn desktop(&self) -> Result<&Mutex<Option<Desktop>>, String> {
        self.desktop.as_ref().map_err(Clone::clone)
    }
}

#[tauri::command]
async fn desktop_command(
    window: WebviewWindow,
    state: State<'_, AppState>,
    command: Command,
    list_revision: Option<u64>,
) -> Result<Option<Snapshot>, String> {
    match command {
        Command::CloseWindow => window.close().map(|()| None).map_err(|e| e.to_string()),
        Command::MinimizeWindow => window.minimize().map(|()| None).map_err(|e| e.to_string()),
        command => {
            let mut guard = state.desktop()?.lock().await;
            if state.quit.load(Ordering::Acquire) != RUNNING {
                return Err("LANCube is quitting".to_owned());
            }
            let desktop = guard.as_mut().ok_or("LANCube is quitting")?;
            let result = desktop.apply(command, list_revision).await;
            let snapshot = desktop.snapshot();
            match result {
                Ok(()) => Ok(Some(snapshot)),
                Err(error) => {
                    emit_snapshot(&window, snapshot);
                    Err(format!("{error:#}"))
                }
            }
        }
    }
}

#[tauri::command]
async fn get_server_info(
    address: String,
    state: State<'_, AppState>,
) -> Result<ServerInfo, String> {
    let (probe, target) = {
        let guard = state.desktop()?.lock().await;
        let desktop = guard.as_ref().ok_or("LANCube is quitting")?;
        let Some(query) = desktop.status_query(&address) else {
            return Ok(ServerInfo {
                online: false,
                server_motd: String::new(),
                players: String::new(),
            });
        };
        query
    };
    Ok(query_status(&probe, &target).await)
}

fn emit_snapshot(window: &WebviewWindow, snapshot: Snapshot) {
    if let Err(error) = window.emit_to(MAIN, SNAPSHOT_EVENT, snapshot) {
        tracing::warn!(%error, "Could not emit the desktop snapshot");
    }
}

fn init_desktop(app: &tauri::AppHandle) -> Result<Desktop> {
    let data = app.path().app_data_dir()?;
    let import = std::env::var_os("LANCUBE_IMPORT_PROFILE")
        .or_else(|| std::env::var_os("MCPRISM_IMPORT_PROFILE"))
        .map(std::path::PathBuf::from);
    let store = lancube_core::profile::Store::open(data.join("profile.json"), import.as_deref())?;
    let log = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(data.join("lan-listeners.log"))
        .context("Could not open lan-listeners.log")?;
    use tracing_subscriber::{filter::Targets, prelude::*};
    tracing_subscriber::registry()
        .with(
            tracing_subscriber::fmt::layer()
                .with_ansi(false)
                .with_writer(std::sync::Mutex::new(log))
                .with_filter(
                    Targets::new()
                        .with_target("lancube_core", tracing::Level::DEBUG)
                        .with_target("lancube", tracing::Level::INFO),
                ),
        )
        .init();
    tauri::async_runtime::block_on(Desktop::restore(store))
}

fn main() -> tauri::Result<()> {
    let context = tauri::generate_context!();
    #[cfg(all(windows, feature = "screenshots"))]
    if let Some(output) = std::env::var_os("LANCUBE_SCREENSHOT_OUTPUT") {
        return screenshots::run(context, output.into());
    }

    let app = tauri::Builder::default()
        .invoke_handler(tauri::generate_handler![desktop_command, get_server_info])
        .setup(|app| {
            let desktop = init_desktop(app.handle()).map_err(|error| format!("{error:#}"));
            let changes = desktop.as_ref().ok().map(Desktop::listener_changes);
            app.manage(AppState {
                desktop: desktop.map(|desktop| Mutex::new(Some(desktop))),
                quit: AtomicU8::new(RUNNING),
            });
            if let Some(mut changes) = changes {
                let app = app.handle().clone();
                tauri::async_runtime::spawn(async move {
                    while changes.changed().await.is_ok() {
                        let state = app.state::<AppState>();
                        let Ok(desktop) = state.desktop() else { break };
                        let mut guard = desktop.lock().await;
                        let Some(desktop) = guard.as_mut() else { break };
                        if let Some(window) = app.get_webview_window(MAIN) {
                            emit_snapshot(&window, desktop.snapshot());
                        }
                    }
                });
            }
            Ok(())
        })
        .on_window_event(|window, event| {
            #[cfg(target_os = "macos")]
            if let tauri::WindowEvent::CloseRequested { api, .. } = event
                && window.label() == MAIN
                && window.state::<AppState>().quit.load(Ordering::Acquire) == RUNNING
            {
                api.prevent_close();
                let _ = window.hide();
            }
            #[cfg(not(target_os = "macos"))]
            let _ = (window, event);
        })
        .build(context)?;

    app.run(|app, event| match event {
        RunEvent::ExitRequested { api, .. } => {
            let state = app.state::<AppState>();
            if state.quit.load(Ordering::Acquire) == STOPPED {
                return;
            }
            api.prevent_exit();
            if state
                .quit
                .compare_exchange(RUNNING, QUITTING, Ordering::AcqRel, Ordering::Acquire)
                .is_ok()
            {
                let app = app.clone();
                tauri::async_runtime::spawn(async move {
                    let state = app.state::<AppState>();
                    if let Ok(desktop) = state.desktop()
                        && let Some(desktop) = desktop.lock().await.take()
                    {
                        desktop.shutdown().await;
                    }
                    state.quit.store(STOPPED, Ordering::Release);
                    app.exit(0);
                });
            }
        }
        #[cfg(target_os = "macos")]
        RunEvent::Reopen { .. } => {
            if let Some(window) = app.get_webview_window(MAIN) {
                let _ = window.show();
                let _ = window.set_focus();
            }
        }
        _ => {}
    });
    Ok(())
}
