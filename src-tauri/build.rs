fn main() {
    tauri_build::try_build(tauri_build::Attributes::new().app_manifest(
        tauri_build::AppManifest::new().commands(&["desktop_command", "get_server_info"]),
    ))
    .expect("could not configure the Tauri desktop app");
}
