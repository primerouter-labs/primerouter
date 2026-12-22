#!/usr/bin/env bash
set -euo pipefail

if [[ $# -ne 2 ]]; then
  echo "usage: $0 <private-key.pem> <output-dir>" >&2
  exit 2
fi

private_key="$1"
output_dir="$2"
workspace="$(cd "$(dirname "$0")/../.." && pwd)"

[[ -f "$private_key" ]] || { echo "private signing key does not exist" >&2; exit 2; }
mkdir -p "$output_dir"

for product in USER_CLIENT PARTNER_CLIENT; do
  for distribution in STANDALONE DESKTOP; do
    "$workspace/scripts/client-release/build-package.sh" \
      "$product" "$distribution" "$private_key" "$output_dir"
  done
done

printf 'Native artifacts for this build host are ready in %s\n' "$output_dir"
printf 'Assemble all native platforms before creating release bundles.\n'
