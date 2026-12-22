#!/usr/bin/env bash

if [[ -n "${PRIMEROUTER_OPENSSL_BIN:-}" ]]; then
  OPENSSL_BIN="${PRIMEROUTER_OPENSSL_BIN}"
elif [[ -x /opt/homebrew/bin/openssl ]]; then
  OPENSSL_BIN="/opt/homebrew/bin/openssl"
else
  OPENSSL_BIN="$(command -v openssl || true)"
fi
[[ -n "${OPENSSL_BIN}" && -x "${OPENSSL_BIN}" ]] || {
  echo "OpenSSL is required" >&2
  return 1 2>/dev/null || exit 1
}

require_release_signing_key() {
  [[ "$(uname -s)" == Darwin ]] || { echo "Release private-key operations run only on Mac" >&2; return 1; }
  local signing_key_file="$1"
  local release_workspace="$2"
  local derived_public_key
  derived_public_key="$("$OPENSSL_BIN" pkey -in "$signing_key_file" -pubout -outform DER | tail -c 32 | "$OPENSSL_BIN" base64 -A)"
  if [[ "$derived_public_key" != "$(tr -d '[:space:]' <"$release_workspace/resources/client-release-signing-public.b64")" ]]; then
    echo "Signing key does not match the Client's fixed release verification key" >&2
    return 1
  fi
}

sign_release_payload() {
  [[ "$(uname -s)" == Darwin ]] || { echo "Release signing runs only on Mac" >&2; return 1; }
  node - "$1" "$2" <<'JS'
const { readFileSync } = require("node:fs");
const { createPrivateKey, sign } = require("node:crypto");
const key = createPrivateKey(readFileSync(process.argv[2]));
process.stdout.write(sign(null, readFileSync(process.argv[3]), key).toString("base64"));
JS
}

sha256_file() {
  if command -v shasum >/dev/null 2>&1; then
    shasum -a 256 "$1" | awk '{print $1}'
  else
    sha256sum "$1" | awk '{print $1}'
  fi
}

file_size_bytes() {
  wc -c <"$1" | tr -d '[:space:]'
}
