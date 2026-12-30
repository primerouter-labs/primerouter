use primerouter_desktop_shell::MAIN_WINDOW_LABEL;
use std::fs;
use std::path::{Path, PathBuf};
use tauri::{Manager, State, WebviewWindow, ipc::CapabilityBuilder};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum NativeItCheckpointStage {
    Applied,
    Restored,
    Failed,
}

impl NativeItCheckpointStage {
    fn parse(raw: &str) -> Option<Self> {
        match raw {
            "applied" => Some(Self::Applied),
            "restored" => Some(Self::Restored),
            "failed" => Some(Self::Failed),
            _ => None,
        }
    }

    const fn as_str(self) -> &'static str {
        match self {
            Self::Applied => "applied",
            Self::Restored => "restored",
            Self::Failed => "failed",
        }
    }
}

pub(super) struct FixtureScript(pub String);
pub(super) struct FixturePaths {
    home: PathBuf,
    data: PathBuf,
    origin: String,
}

pub(super) fn install(app: &tauri::AppHandle, data: &Path, origin: &str) -> std::io::Result<()> {
    let Some(home) = std::env::var_os("PRIMEROUTER_DESKTOP_TEST_HOME") else {
        return Ok(());
    };
    let script_path = data.join("native-it.js");
    if !script_path.exists() {
        return Ok(());
    }
    let script = fs::read_to_string(script_path)?;
    app.manage(FixtureScript(script));
    app.manage(FixturePaths {
        home: home.into(),
        data: data.to_path_buf(),
        origin: origin.to_string(),
    });
    app.add_capability(
        CapabilityBuilder::new("native-integration-fixture")
            .window(MAIN_WINDOW_LABEL)
            .local(false)
            .remote(format!("{}/*", origin.trim_end_matches('/')))
            .permission("allow-desktop-tool-config-it-checkpoint"),
    )
    .map_err(std::io::Error::other)
}

#[tauri::command]
pub(super) async fn desktop_tool_config_it_checkpoint(
    app: tauri::AppHandle,
    window: WebviewWindow,
    fixture: State<'_, FixturePaths>,
    stage: String,
    checks: serde_json::Value,
    finish: bool,
) -> Result<(), String> {
    if window.label() != MAIN_WINDOW_LABEL {
        return Err("fixture denied".to_string());
    }
    let Some(stage) = NativeItCheckpointStage::parse(&stage) else {
        return Err("fixture denied".to_string());
    };
    let url = window.url().map_err(|_| "fixture URL unavailable")?;
    let expected = url::Url::parse(&fixture.origin).map_err(|_| "fixture origin invalid")?;
    if url.origin() != expected.origin() {
        return Err("fixture denied".to_string());
    }
    let output = fixture.data.join("checkpoints").join(stage.as_str());
    fs::create_dir_all(&output).map_err(|_| "fixture output unavailable")?;
    for (name, relative) in [
        ("codex.toml", ".codex/config.toml"),
        ("claude.json", ".claude/settings.json"),
        ("codex-auth.json", ".codex/auth.json"),
    ] {
        let source = fixture.home.join(relative);
        if source.exists() {
            fs::copy(source, output.join(name)).map_err(|_| "fixture snapshot failed")?;
        }
    }
    fs::write(
        output.join("checks.json"),
        serde_json::to_vec_pretty(&checks).map_err(|_| "fixture serialization failed")?,
    )
    .map_err(|_| "fixture result failed")?;
    if finish {
        app.exit(if stage == NativeItCheckpointStage::Failed {
            2
        } else {
            0
        });
    }
    Ok(())
}
