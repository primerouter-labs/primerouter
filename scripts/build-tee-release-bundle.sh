#!/usr/bin/env bash
set -euo pipefail

if [[ $# -ne 3 ]]; then
  echo "usage: $0 <release-spec.json> <signed-registry.json> <tee-release.zip>" >&2
  exit 2
fi

: "${PRIMEROUTER_TEE_REGISTRY_SIGNING_KEY_B64:?PRIMEROUTER_TEE_REGISTRY_SIGNING_KEY_B64 is required}"

ROOT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "${ROOT_DIR}"

cargo run --quiet -p primerouter-trust --bin primerouter-tee-registry -- \
  build-release \
  --spec-file "$1" \
  --registry-file "$2" \
  --out "$3"
