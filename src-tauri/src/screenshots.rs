use std::{os::windows::ffi::OsStrExt, path::PathBuf, time::Duration};

use anyhow::{Context, Result};
use tauri::{State, WebviewWindow};
use tokio::sync::mpsc;
use webview2_com::{
    CapturePreviewCompletedHandler,
    Microsoft::Web::WebView2::Win32::COREWEBVIEW2_CAPTURE_PREVIEW_IMAGE_FORMAT_PNG,
};
use windows::{
    Win32::{
        System::Com::{STGC_DEFAULT, STGM_CREATE, STGM_SHARE_EXCLUSIVE, STGM_WRITE},
        UI::Shell::SHCreateStreamOnFileEx,
    },
    core::PCWSTR,
};

#[derive(serde::Deserialize)]
#[serde(rename_all = "camelCase")]
enum View {
    Main,
    Settings,
}

#[tauri::command]
async fn capture_screenshot(
    window: WebviewWindow,
    output: State<'_, PathBuf>,
    view: View,
) -> Result<(), String> {
    let path = output.join(match view {
        View::Main => "lancube-main.png",
        View::Settings => "lancube-settings.png",
    });
    capture(&window, path)
        .await
        .map_err(|error| format!("{error:#}"))
}

async fn capture(window: &WebviewWindow, path: PathBuf) -> Result<()> {
    let (result_tx, mut result_rx) = mpsc::unbounded_channel();
    window.with_webview(move |webview| {
        let filename: Vec<u16> = path.as_os_str().encode_wide().chain([0]).collect();
        let completed_tx = result_tx.clone();
        // WebView2 and the stream are created and used only on the WebView UI thread.
        let start = || unsafe {
            let stream = SHCreateStreamOnFileEx(
                PCWSTR(filename.as_ptr()),
                (STGM_CREATE | STGM_WRITE | STGM_SHARE_EXCLUSIVE).0,
                0,
                false,
                None,
            )?;
            let output = stream.clone();
            let completed = CapturePreviewCompletedHandler::create(Box::new(move |result| {
                let saved = result
                    .and_then(|()| output.Commit(STGC_DEFAULT))
                    .context("Could not save the WebView2 screenshot");
                let _ = completed_tx.send(saved);
                Ok(())
            }));
            webview.controller().CoreWebView2()?.CapturePreview(
                COREWEBVIEW2_CAPTURE_PREVIEW_IMAGE_FORMAT_PNG,
                &stream,
                &completed,
            )
        };
        if let Err(error) = start() {
            let _ = result_tx
                .send(Err(error).with_context(|| format!("Could not capture {}", path.display())));
        }
    })?;
    result_rx
        .recv()
        .await
        .context("WebView2 capture ended without a result")?
}

#[tauri::command]
fn finish_screenshots(app: tauri::AppHandle, error: Option<String>) {
    if let Some(error) = error {
        eprintln!("Screenshot capture failed: {error}");
        app.exit(1);
    } else {
        app.exit(0);
    }
}

pub fn run(context: tauri::Context<tauri::Wry>, output: PathBuf) -> tauri::Result<()> {
    eprintln!("Starting the Tauri screenshot session");
    let exit_code = tauri::Builder::default()
        .manage(output)
        .invoke_handler(tauri::generate_handler![
            capture_screenshot,
            finish_screenshots
        ])
        .setup(|app| {
            let app = app.handle().clone();
            std::thread::spawn(move || {
                std::thread::sleep(Duration::from_secs(45));
                eprintln!("Timed out waiting for the screenshot renderer");
                app.exit(1);
            });
            Ok(())
        })
        .build(context)?
        .run_return(|_, _| {});
    std::process::exit(exit_code);
}
