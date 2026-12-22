fn main() {
    println!("cargo:rerun-if-changed=../primerouter-partner-desktop/icons/icon.ico");
    println!("cargo:rerun-if-changed=../primerouter-partner-desktop/icons/128x128@2x.png");
    tauri_build::try_build(tauri_build::Attributes::new().app_manifest(
        tauri_build::AppManifest::new().commands(&[
            "desktop_agent_launch",
            "desktop_tool_provider_catalog",
            "desktop_tool_config_editor",
            "desktop_tool_provider_preview",
            "desktop_tool_config_restore_preview",
            "desktop_tool_config_apply",
            "desktop_tool_config_it_checkpoint",
        ]),
    ))
    .expect("failed to build desktop permissions")
}
