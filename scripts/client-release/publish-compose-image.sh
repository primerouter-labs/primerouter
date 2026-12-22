#!/usr/bin/env bash
set -euo pipefail

if [[ $# -lt 4 || $# -gt 5 ]]; then
  echo "usage: $0 <USER_CLIENT|PARTNER_CLIENT> <image-repository> <private-key.pem> <output-dir> [platforms]" >&2
  exit 2
fi

product="$1"
repository="${2%/}"
private_key="$3"
output_dir="$4"
platforms="${5:-linux/amd64,linux/arm64}"
workspace="$(cd "$(dirname "$0")/../.." && pwd)"
source "$workspace/scripts/client-release/release-script-lib.sh"
require_release_signing_key "$private_key" "$workspace"

case "$product" in
  USER_CLIENT)
    dockerfile="apps/primerouter-user-client/Dockerfile"
    service="user-client"
    image_name="primerouter-user-client"
    ;;
  PARTNER_CLIENT)
    dockerfile="apps/primerouter-partner-client/Dockerfile"
    service="partner-client"
    image_name="primerouter-partner-client"
    ;;
  *) echo "unsupported product: $product" >&2; exit 2 ;;
esac
version="$(awk -F '"' '/^\[package\]/{in_package=1;next} /^\[/{in_package=0} in_package && /^version = /{print $2;exit}' "$workspace/apps/$image_name/Cargo.toml")"
[[ -n "$version" ]] || { echo "failed to resolve version from apps/$image_name/Cargo.toml" >&2; exit 1; }

command -v docker >/dev/null || { echo "docker is required" >&2; exit 2; }
[[ -f "$private_key" ]] || { echo "private signing key does not exist" >&2; exit 2; }
[[ "$repository" =~ ^[A-Za-z0-9._/:@-]+$ ]] || { echo "invalid image repository" >&2; exit 2; }
mkdir -p "$output_dir"
iid_file="$(mktemp "$output_dir/.image-id.XXXXXX")"
trap 'rm -f "$iid_file"' EXIT

docker buildx build \
  --file "$workspace/$dockerfile" \
  --platform "$platforms" \
  --build-arg "VERSION=$version" \
  --label "org.opencontainers.image.version=$version" \
  --tag "$repository:$version" \
  --iidfile "$iid_file" \
  --push \
  "$workspace"

digest="$(tr -d '\r\n' <"$iid_file")"
[[ "$digest" =~ ^sha256:[a-fA-F0-9]{64}$ ]] || { echo "buildx did not return a manifest digest" >&2; exit 1; }
image="$repository@$digest"
"$workspace/scripts/client-release/build-compose-package.sh" \
  "$product" "$version" "$image" "$service" "$private_key" "$output_dir"

printf 'Published %s %s\nImage: %s\n' "$image_name" "$version" "$image"
