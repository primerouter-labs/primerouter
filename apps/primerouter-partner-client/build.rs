use std::env;
use std::path::PathBuf;

fn main() {
    let assets = env::var_os("PRIMEROUTER_PARTNER_WEB_DIST")
        .map(PathBuf::from)
        .unwrap_or_else(|| {
            PathBuf::from(env::var_os("CARGO_MANIFEST_DIR").unwrap()).join("web/dist")
        });
    println!("cargo:rerun-if-env-changed=PRIMEROUTER_PARTNER_WEB_DIST");
    println!("cargo:rerun-if-changed={}", assets.display());
    println!(
        "cargo:rustc-env=PRIMEROUTER_PARTNER_WEB_DIST={}",
        assets.display()
    );

    if env::var("PROFILE").as_deref() != Ok("release") {
        return;
    }

    let index_path = assets.join("index.html");
    if index_path.is_file() {
        return;
    }

    panic!(
        "partner web assets are missing. Run `npm run build` in apps/primerouter-partner-client/web \
         before building the release binary, or use scripts/build-primerouter-partner-web.sh."
    );
}
