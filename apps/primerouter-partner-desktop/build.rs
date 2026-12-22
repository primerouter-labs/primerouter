fn main() {
    println!("cargo:rerun-if-changed=icons/icon.ico");
    println!("cargo:rerun-if-changed=icons/128x128@2x.png");
    tauri_build::try_build(tauri_build::Attributes::new().app_manifest(
        tauri_build::AppManifest::new().commands(&[
            "desktop_save_json_export",
            "desktop_mihomo_load",
            "desktop_mihomo_import",
            "desktop_mihomo_probe_node",
            "desktop_mihomo_probe_delay",
            "desktop_mihomo_pick_config",
        ]),
    ))
    .expect("failed to build desktop permissions")
}
