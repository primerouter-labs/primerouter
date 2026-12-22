#!/usr/bin/env bash
set -euo pipefail

if [[ $# -lt 2 || $# -gt 4 ]]; then
  echo "usage: $0 <private-key.pem> <output-dir> [user-image-repository] [partner-image-repository]" >&2
  exit 2
fi

private_key="$1"
output_dir="$2"
user_repository="${3:-}"
partner_repository="${4:-}"
workspace="$(cd "$(dirname "$0")/../.." && pwd)"

"$workspace/scripts/client-release/build-native-release-set.sh" "$private_key" "$output_dir"

if [[ -n "$user_repository" || -n "$partner_repository" ]]; then
  [[ -n "$user_repository" && -n "$partner_repository" ]] || {
    echo "both image repositories are required when publishing Compose artifacts" >&2
    exit 2
  }
  [[ "$(uname -s)" == "Darwin" ]] || {
    echo "Compose publication and release signing must run from a macOS release host" >&2
    exit 2
  }
  "$workspace/scripts/client-release/publish-compose-image.sh" \
    USER_CLIENT "$user_repository" "$private_key" "$output_dir"
  "$workspace/scripts/client-release/publish-compose-image.sh" \
    PARTNER_CLIENT "$partner_repository" "$private_key" "$output_dir"
fi

node "$workspace/scripts/client-release/generate-release-manifest.mjs" "$output_dir"
printf 'Partial build-host artifacts are ready in %s.\n' "$output_dir"
printf 'Use the all-platform workflow or merge every supported target before creating release bundles.\n'
