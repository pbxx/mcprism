fn main() {
    println!("cargo:rerun-if-env-changed=TAURI_CONFIG");
    tauri_build::try_build(tauri_build::Attributes::new().app_manifest(
        tauri_build::AppManifest::new().commands(&[
            "desktop_command",
            "get_server_info",
            "capture_screenshot",
            "finish_screenshots",
        ]),
    ))
    .expect("could not configure the Tauri desktop app");
}
