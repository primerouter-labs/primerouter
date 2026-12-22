# Contributing to PrimeRouter

Thank you for your interest in contributing to PrimeRouter!

## Repository Scope

This repository contains the open-source Rust and web components of PrimeRouter:

- **Clients** (`apps/primerouter-user-client`, `apps/primerouter-partner-client`, `apps/primerouter-user-desktop`, `apps/primerouter-partner-desktop`, and client crates under `crates/`)
- **Attested Worker** (`apps/primerouter-attested-worker`, including its AMD SEV-SNP appliance packaging)
- **Shared Core & Contracts** (`crates/primerouter-core`, `crates/primerouter-trust`, `crates/primerouter-transport`, `crates/primerouter-public-api`, `crates/primerouter-compat-runtime`, `crates/primerouter-compat-contract`, `crates/primerouter-proto`, `crates/primerouter-error-contract`, `crates/primerouter-error-derive`, and `proto/`)

The **Relay** control-plane service and **WASM compatibility modules** are maintained separately. Changes affecting cross-component protobuf definitions (`proto/`) or the WASM ABI (`crates/primerouter-compat-contract`) must remain backward-aware and coordinated with those boundaries.

## Prerequisites

- **Rust 1.95** (Edition 2024) with the `wasm32-unknown-unknown` target (`rustup target add wasm32-unknown-unknown`)
- **Node.js 22** with `npm` (for User Client and Partner Client web interfaces)
- **Native C/C++ toolchain**, `cmake`, `clang`/`libclang`, and OpenSSL development headers
- **Tauri v2 prerequisites** (only for building desktop installers — see [Tauri Prerequisites](https://v2.tauri.app/start/prerequisites/))
- **Docker with `linux/amd64` support** (only for reproducible Worker SNP appliance builds — see [docs/BUILDING-WORKER.md](docs/BUILDING-WORKER.md))
- **`protoc`** + `protoc-gen-prost@0.4.0` + `protoc-gen-tonic@0.4.0` (only when regenerating `crates/primerouter-proto/src/generated/`)

## Build & Verification Commands

### Rust Workspace Checks

```sh
# Check Core, Contracts, Client CLIs, and Worker (macOS & Linux without GTK)
cargo check --locked \
  -p primerouter-compat-contract -p primerouter-error-contract -p primerouter-error-derive -p primerouter-proto \
  -p primerouter-compat-runtime -p primerouter-core -p primerouter-public-api -p primerouter-transport -p primerouter-trust \
  -p primerouter-agent-context -p primerouter-maintenance -p primerouter-operations -p primerouter-update \
  -p primerouter-user-client -p primerouter-partner-client \
  -p primerouter-attested-worker --all-targets

# Check full workspace including Tauri desktop apps (macOS, or Linux with GTK/WebKitGTK)
cargo check --locked --workspace --all-targets
```

### Feature & Dependency Isolation Checks

Worker and Client binaries share one workspace while keeping runtime dependencies isolated:

```sh
# Worker must not pull in client/desktop crates
cargo tree --locked -p primerouter-attested-worker --features transport-fingerprint -e normal | grep -E 'tauri|sqlx|tree-sitter' && exit 1 || true

# Clients must not pull in worker-only runtime crates
cargo tree --locked -p primerouter-user-client -e normal | grep -E 'wasmtime|btls|opentelemetry|tikv-jemalloc' && exit 1 || true
```

### Client Web Frontends & Binaries

```sh
rustup target add wasm32-unknown-unknown
npm ci --prefix apps/primerouter-user-client/web
npm run build --prefix apps/primerouter-user-client/web
npm ci --prefix apps/primerouter-partner-client/web
npm run build --prefix apps/primerouter-partner-client/web
cargo build --locked --profile client-release -p primerouter-user-client -p primerouter-partner-client
```

### Protobuf Verification

```sh
cargo install --locked protoc-gen-prost@0.4.0 protoc-gen-tonic@0.4.0
bash scripts/generate-rust-proto.sh
git diff --exit-code -- crates/primerouter-proto/src/generated/
```

## Guidelines

- **Preserve security boundaries.** Never weaken authentication, AMD SEV-SNP verification, Noise E2EE, receipt signing, entitlement checks, or input moderation.
- **No secrets or captures.** Never commit API keys, OAuth tokens, private keys, or captured user payloads.
- **Keep product versions independent.** Clients (`apps/primerouter-*-client`, `apps/primerouter-*-desktop`), Worker (`apps/primerouter-attested-worker`), and shared Core/Contracts crates maintain explicit package versions.
- **Security issues:** Report vulnerabilities privately per [SECURITY.md](SECURITY.md) rather than opening a public issue or PR.
- **Licensing:** All contributions are submitted under the [Apache License 2.0](LICENSE).
