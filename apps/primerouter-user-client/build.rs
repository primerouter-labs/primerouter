use std::{env, path::PathBuf};

fn main() {
    let assets = env::var_os("PRIMEROUTER_USER_WEB_DIST")
        .map(PathBuf::from)
        .unwrap_or_else(|| {
            PathBuf::from(env::var_os("CARGO_MANIFEST_DIR").unwrap()).join("web/dist")
        });
    println!("cargo:rerun-if-env-changed=PRIMEROUTER_USER_WEB_DIST");
    println!("cargo:rerun-if-changed={}", assets.display());
    println!(
        "cargo:rustc-env=PRIMEROUTER_USER_WEB_DIST={}",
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
        "user web assets are missing. Run `npm run build` in apps/primerouter-user-client/web \
         before building the release binary."
    );
}
