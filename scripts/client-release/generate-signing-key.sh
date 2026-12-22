#!/usr/bin/env bash
set -euo pipefail

workspace="$(cd "$(dirname "$0")/../.." && pwd)"
source "$workspace/scripts/client-release/release-script-lib.sh"

output="${1:-primerouter-release-ed25519.pem}"
if [[ -e "$output" ]]; then
  printf 'Refusing to overwrite %s\n' "$output" >&2
  exit 1
fi
umask 077
"$OPENSSL_BIN" genpkey -algorithm ED25519 -out "$output"
public_key="$("$OPENSSL_BIN" pkey -in "$output" -pubout -outform DER | tail -c 32 | "$OPENSSL_BIN" base64 -A)"
printf '%s\n' "$public_key" > "${output%.pem}.public.b64"
printf 'Private key: %s\nPublic key: %s\n' "$output" "${output%.pem}.public.b64"
