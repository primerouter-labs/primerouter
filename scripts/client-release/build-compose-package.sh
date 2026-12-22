#!/usr/bin/env bash
set -euo pipefail

workspace="$(cd "$(dirname "$0")/../.." && pwd)"
source "$workspace/scripts/client-release/release-script-lib.sh"

if [[ $# -ne 6 ]]; then
  echo "usage: $0 <USER_CLIENT|PARTNER_CLIENT> <version> <image@sha256:digest> <service> <private-key.pem> <output-dir>" >&2
  exit 2
fi
product="$1"; version="$2"; image="$3"; service="$4"; private_key="$5"; output_dir="$6"
require_release_signing_key "$private_key" "$workspace"
product_slug="$(printf '%s' "$product" | tr '[:upper:]_' '[:lower:]-')"
case "$product" in
  USER_CLIENT) expected_service="user-client" ;;
  PARTNER_CLIENT) expected_service="partner-client" ;;
  *) echo "unsupported product: $product" >&2; exit 2 ;;
esac
[[ "$image" =~ ^[A-Za-z0-9._/:@-]+@sha256:[a-fA-F0-9]{64}$ ]] || { echo "image must be pinned by a SHA-256 digest" >&2; exit 2; }
[[ "$service" == "$expected_service" ]] || { echo "$product Compose service must be $expected_service" >&2; exit 2; }
[[ "$version" =~ ^(0|[1-9][0-9]*)\.[0-9]+\.[0-9]+(-[0-9A-Za-z.-]+)?(\+[0-9A-Za-z.-]+)?$ ]] || { echo "version must be SemVer" >&2; exit 2; }
mkdir -p "$output_dir"
file="$output_dir/primerouter-${product_slug}-${version}-docker-compose-any-any.json"
printf '{"service":"%s","image":"%s"}\n' "$service" "$image" > "$file"
sha256="$(sha256_file "$file")"
size="$(file_size_bytes "$file")"
payload_file="$(mktemp "$output_dir/.signature-payload.XXXXXX")"
trap 'rm -f "$payload_file"' EXIT
printf 'primerouter-artifact-v1\n%s\n%s\nDOCKER_COMPOSE\nany\nany\n%s\n%s\n' "$product" "$version" "$sha256" "$size" > "$payload_file"
signature="$(sign_release_payload "$private_key" "$payload_file")"
cat > "$file.artifact.json" <<JSON
{"schemaVersion":"primerouter-artifact-manifest-v1","product":"$product","version":"$version","distributionKind":"DOCKER_COMPOSE","targetOs":"any","targetArch":"any","packageFormat":"compose-json","fileName":"$(basename "$file")","contentType":"application/json","sizeBytes":$size,"sha256":"$sha256","signatureB64":"$signature"}
JSON
printf 'Artifact: %s\nMetadata: %s\n' "$file" "$file.artifact.json"
