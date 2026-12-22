#!/usr/bin/env bash
set -euo pipefail

if [[ $# -ne 4 || "$(uname -s)" != Darwin ]]; then
  echo "usage (Mac signing node): $0 <USER_CLIENT|PARTNER_CLIENT> <STANDALONE|DESKTOP> <existing-private-key.pem> <output-dir>" >&2
  echo 'Windows/WSL compile unsigned packages through build-unsigned-package.py; keys remain on Mac.' >&2
  exit 2
fi
product="$1"
distribution="$2"
private_key="$3"
unset APPLE_SIGNING_IDENTITY APPLE_CERTIFICATE APPLE_CERTIFICATE_PASSWORD APPLE_API_ISSUER APPLE_API_KEY APPLE_API_KEY_PATH APPLE_ID APPLE_PASSWORD APPLE_TEAM_ID
workspace="$(cd "$(dirname "$0")/../.." && pwd)"
mkdir -p "$4"
output_dir="$(cd "$4" && pwd -P)"
cargo_target_dir="${CARGO_TARGET_DIR:-$workspace/target}"
[[ "$cargo_target_dir" == /* ]] || cargo_target_dir="$workspace/$cargo_target_dir"
export CARGO_TARGET_DIR="$cargo_target_dir"
source "$workspace/scripts/client-release/release-script-lib.sh"
require_release_signing_key "$private_key" "$workspace"
case "$product" in
  USER_CLIENT) app_name=PrimeRouter; prefix=primerouter-user; cli_name=primerouter ;;
  PARTNER_CLIENT) app_name='PrimeRouter Partner'; prefix=primerouter-partner; cli_name=primerouter-partner ;;
  *) echo 'invalid product' >&2; exit 2 ;;
esac
version="$(awk -F '"' '/^\[package\]/{in_package=1;next} /^\[/{in_package=0} in_package && /^version = /{print $2;exit}' "$workspace/apps/$prefix-client/Cargo.toml")"
[[ -n "$version" ]] || { echo "failed to resolve version from apps/$prefix-client/Cargo.toml" >&2; exit 1; }
target="${CARGO_BUILD_TARGET:-$(rustc -vV | sed -n 's/^host: //p')}"
release_dir="$cargo_target_dir/$target/client-release"
case "$target" in
  aarch64-apple-darwin) arch=arm64; filename_arch=arm64 ;;
  x86_64-apple-darwin) arch=amd64; filename_arch=x64 ;;
  *) echo 'Mac release entry only accepts Apple native targets; use a native target builder for other targets' >&2; exit 2 ;;
esac
case "$distribution" in STANDALONE|DESKTOP) ;; *) echo 'invalid distribution' >&2; exit 2 ;; esac
node "$workspace/scripts/client-release/prepare-frontend.mjs" "$product"
archive_product="${app_name// /-}"
[[ "$distribution" != STANDALONE ]] || archive_product+=-CLI
base="$archive_product-$version-macos-$filename_arch"
staging_root="$workspace/target/client-package-staging"
mkdir -p "$staging_root"
staging="$(mktemp -d "$staging_root/package.XXXXXX")"
trap 'rm -rf "$staging"' EXIT

publish_artifact() {
  local archive="$1" format="$2" content_type="$3"
  local sidecar="$archive.artifact.json"
  local unsigned="$staging/$(basename "$archive").json"
  node - "$unsigned" "$archive" "$product" "$version" "$distribution" "$arch" "$format" "$content_type" <<'JS'
const fs = require('node:fs'), path = require('node:path'), crypto = require('node:crypto');
const [sidecar, archive, product, version, distributionKind, targetArch, packageFormat, contentType] = process.argv.slice(2);
const bytes = fs.readFileSync(archive);
fs.writeFileSync(sidecar, JSON.stringify({schemaVersion:'primerouter-artifact-manifest-v1',product,version,distributionKind,
  targetOs:'macos',targetArch,packageFormat,fileName:path.basename(archive),contentType,sizeBytes:bytes.length,
  sha256:crypto.createHash('sha256').update(bytes).digest('hex')}, null, 2)+'\n');
JS
  node "$workspace/scripts/client-release/sign-artifact.mjs" "$unsigned" "$archive" "$private_key"
  mv "$unsigned" "$sidecar"
  printf 'Artifact: %s\nMetadata: %s\n' "$archive" "$sidecar"
}
if [[ "$distribution" == DESKTOP ]]; then
  (
    cd "$workspace/apps/$prefix-desktop"
    PRIMEROUTER_DISTRIBUTION=DESKTOP TAURI_BUNDLER_DMG_IGNORE_CI=true cargo tauri build --target "$target" --bundles app,dmg \
      --config '{"build":{"beforeBuildCommand":""}}' -- --profile client-release
  )
  app="$release_dir/bundle/macos/$app_name.app"
  codesign --verify --deep --strict "$app"
  # Shared update core archive shape: a single ad-hoc-signed .app bundle.
  COPYFILE_DISABLE=1 tar -C "$release_dir/bundle/macos" -czf "$output_dir/$base.app.tar.gz" "$app_name.app"
  publish_artifact "$output_dir/$base.app.tar.gz" tar.gz application/gzip
  dmg_files=("$release_dir/bundle/dmg/${app_name}_"*.dmg)
  [[ ${#dmg_files[@]} -eq 1 && -f "${dmg_files[0]}" ]] || { echo 'expected exactly one official Tauri DMG' >&2; exit 1; }
  cp "${dmg_files[0]}" "$output_dir/$base.dmg"
  publish_artifact "$output_dir/$base.dmg" dmg application/x-apple-diskimage
else
  (
    cd "$workspace"
    PRIMEROUTER_DISTRIBUTION=STANDALONE cargo build --target "$target" --profile client-release -p "$prefix-client"
  )
  cp "$release_dir/$prefix-client" "$staging/$cli_name-cli"
  codesign --force --sign - "$staging/$cli_name-cli"
  COPYFILE_DISABLE=1 tar --format=ustar -C "$staging" -czf "$output_dir/$base.tar.gz" "$cli_name-cli"
  publish_artifact "$output_dir/$base.tar.gz" tar.gz application/gzip
fi
