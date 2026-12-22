# PrimeRouter Architecture & Security Audit Guide

This guide provides a code-level map of the `primerouter` workspace for engineers and security reviewers tracing how trust verification, end-to-end encryption, execution isolation, and signed usage receipts work across Clients and Worker.

## Layer & Dependency Graph

```mermaid
flowchart BT
    K["Contracts (ABI, Proto, Errors)"] --> C["Core (Domain, Trust, Transport, Public API, WASM Host)"]
    C --> CL["Clients (User Client, Partner Client, Desktop Shells)"]
    C --> W["Attested Worker (AMD SEV-SNP Host)"]
    K --> CL
    K --> W
    K -.-> M["WASM Compatibility Module (Separately Delivered)"]
    W -.-> CPA["CPA Sidecar (Open-Source Go, Kiro-Only)"]
```

- **Contracts** sits at the base with zero runtime or product logic.
- **Core** implements shared security, transport, envelope admission, and Wasmtime hosting on top of Contracts.
- **Clients** and **Worker** consume only the crates they need from Core and Contracts, preserving strict dependency isolation (e.g., Worker does not pull in Tauri, SQLx, or client-only crates; Clients do not pull in Wasmtime, BoringSSL, or OpenTelemetry).

---

## Recommended Security Audit Reading Order

Follow this path to verify PrimeRouter's end-to-end security claims directly in source:

### 1. Trust Primitives, Attestation, E2EE & Receipts (`crates/primerouter-trust`)

Start here — both Clients and Worker share this exact trust implementation:

- Entry point: [`crates/primerouter-trust/src/lib.rs`](../crates/primerouter-trust/src/lib.rs)
- **Signed TEE Registry verification:** [`crates/primerouter-trust/src/tee_registry.rs`](../crates/primerouter-trust/src/tee_registry.rs) (`verify_tee_registry_signature`) — authenticates published Worker measurements and policies.
- **AMD SEV-SNP remote attestation:** [`crates/primerouter-trust/src/attestation.rs`](../crates/primerouter-trust/src/attestation.rs) — verifies hardware attestation evidence, nonce freshness, and Worker identity against the verified registry.
- **End-to-end encryption (Noise):** [`crates/primerouter-trust/src/crypto.rs`](../crates/primerouter-trust/src/crypto.rs) and [`crates/primerouter-trust/src/protocol.rs`](../crates/primerouter-trust/src/protocol.rs) — session key agreement and framed ciphertext between Client and Worker (opaque to Relay).
- **Signed usage, moderation & CPA attestation:** [`crates/primerouter-trust/src/receipt.rs`](../crates/primerouter-trust/src/receipt.rs), [`crates/primerouter-trust/src/moderation_receipt.rs`](../crates/primerouter-trust/src/moderation_receipt.rs), [`crates/primerouter-trust/src/cpa_trust.rs`](../crates/primerouter-trust/src/cpa_trust.rs), and [`crates/primerouter-trust/src/signing.rs`](../crates/primerouter-trust/src/signing.rs).

### 2. Transport, TLS & Streaming (`crates/primerouter-transport`)

- Entry point: [`crates/primerouter-transport/src/lib.rs`](../crates/primerouter-transport/src/lib.rs)
- HTTP/SSE/WebSocket/gRPC primitives: [`http.rs`](../crates/primerouter-transport/src/http.rs), [`websocket.rs`](../crates/primerouter-transport/src/websocket.rs), [`grpc.rs`](../crates/primerouter-transport/src/grpc.rs)
- TLS, proxy egress, and DNS: [`tls.rs`](../crates/primerouter-transport/src/tls.rs), [`proxy.rs`](../crates/primerouter-transport/src/proxy.rs), [`dns.rs`](../crates/primerouter-transport/src/dns.rs)
- Vendored upstream patches used by transport: [`vendor/btls-sys/`](../vendor/btls-sys/) and [`vendor/hyper/`](../vendor/hyper/).

### 3. Worker Host Execution, WASM Boundary & CPA Sidecar (`apps/primerouter-attested-worker` & `crates/primerouter-compat-runtime`)

Review how the open-source Worker host enforces credentials, accounting, moderation, and isolation around both the separately delivered WASM compatibility module and the Kiro-only CPA sidecar:

- **WASM host runtime:** [`crates/primerouter-compat-runtime/src/lib.rs`](../crates/primerouter-compat-runtime/src/lib.rs) and [`source.rs`](../crates/primerouter-compat-runtime/src/source.rs) — exposes typed calls and immutable content sources while keeping network sockets, credentials, and receipt signing exclusively in the Rust host.
- **CPA Sidecar isolation & attestation (`kiro_cpa` only):** First-class channels (OpenAI / Codex, Anthropic / Claude Code, Google / Antigravity, API keys) run natively in the Rust Worker host + credential-less WASM sandbox; secondary channels with heavy adaptation cost (currently `kiro_cpa`) reuse the open-source `CLIProxyAPI` adapter in an isolated Go sidecar (`primerouter-cpa`) to keep the core Worker minimal:
  - Domain contracts, channel scope (`kiro_cpa` only), security-locked config overlay, and port-443/domain allowlist: [`apps/primerouter-attested-worker/src/domain/cpa.rs`](../apps/primerouter-attested-worker/src/domain/cpa.rs)
  - Process supervision, sealed `memfd` execution, unprivileged drop, dual-UDS blue-green hot-swap, and binary SHA-256 measurement: [`apps/primerouter-attested-worker/src/infrastructure/cpa/sidecar.rs`](../apps/primerouter-attested-worker/src/infrastructure/cpa/sidecar.rs)
  - Per-credential `127.0.0.1` HTTP `CONNECT` egress bridge enforcing host allowlist, public-IP SSRF filtering, and Partner/Proxy egress routing (TLS terminates inside the TEE): [`apps/primerouter-attested-worker/src/infrastructure/cpa/proxy_bridge.rs`](../apps/primerouter-attested-worker/src/infrastructure/cpa/proxy_bridge.rs)
  - Client-side `cpa_attestation` signature, Worker public-key binding, and manual SHA-256 policy verification: [`crates/primerouter-trust/src/cpa_trust.rs`](../crates/primerouter-trust/src/cpa_trust.rs), [`apps/primerouter-user-client/src/application/trust.rs`](../apps/primerouter-user-client/src/application/trust.rs), and [`apps/primerouter-partner-client/src/infrastructure/trust/session.rs`](../apps/primerouter-partner-client/src/infrastructure/trust/session.rs)
- **Worker service entry & layers:** [`apps/primerouter-attested-worker/src/lib.rs`](../apps/primerouter-attested-worker/src/lib.rs)
  - Completion execution, streaming, and authoritative upstream usage extraction: [`application/completion.rs`](../apps/primerouter-attested-worker/src/application/completion.rs)
  - Encrypted supplier credential provisioning: [`application/provisioning.rs`](../apps/primerouter-attested-worker/src/application/provisioning.rs)
  - Input moderation inside the TEE: [`application/moderation.rs`](../apps/primerouter-attested-worker/src/application/moderation.rs)
  - Infrastructure (upstream HTTP/WebSocket egress, telemetry): [`infrastructure/`](../apps/primerouter-attested-worker/src/infrastructure/)
- **Reproducible AMD SEV-SNP appliance:** [`apps/primerouter-attested-worker/snp-appliance/`](../apps/primerouter-attested-worker/snp-appliance/) and [`docs/BUILDING-WORKER.md`](BUILDING-WORKER.md).

### 4. Local Clients & Signed Updater (`apps/primerouter-*-client`, `apps/primerouter-*-desktop`, `crates/primerouter-update`)

- **User Client (local API gateway & web UI):** [`apps/primerouter-user-client/src/lib.rs`](../apps/primerouter-user-client/src/lib.rs) — exposes local OpenAI/Anthropic endpoints, verifies Worker attestation before encrypting requests, and verifies/stores signed receipts.
- **Partner Client (supplier management & encrypted provisioning):** [`apps/primerouter-partner-client/src/lib.rs`](../apps/primerouter-partner-client/src/lib.rs) — manages account authorization, local CLI credential synchronization, egress checks, and encrypted Worker provisioning.
- **Desktop shells (Tauri v2):** [`apps/primerouter-user-desktop/`](../apps/primerouter-user-desktop/) and [`apps/primerouter-partner-desktop/`](../apps/primerouter-partner-desktop/), sharing [`crates/primerouter-desktop-shell/`](../crates/primerouter-desktop-shell/).
- **Signed release verification & updates:** [`crates/primerouter-update/src/lib.rs`](../crates/primerouter-update/src/lib.rs) (`verify_artifact`) and [`installer.rs`](../crates/primerouter-update/src/installer.rs), pinned to [`resources/client-release-signing-public.b64`](../resources/client-release-signing-public.b64).
- **Public request-envelope admission:** [`crates/primerouter-public-api/README.md`](../crates/primerouter-public-api/README.md).
- **Agent context & directory mapping:** [`crates/primerouter-agent-context/`](../crates/primerouter-agent-context/), distributed by Relay with SHA-256 digest and schema validation.

### 5. Contracts, Protobuf & Structured Errors (`crates/primerouter-*-contract`, `crates/primerouter-proto`, `proto/`)

- **WASM compatibility ABI:** [`crates/primerouter-compat-contract/src/lib.rs`](../crates/primerouter-compat-contract/src/lib.rs)
- **Relay/Worker protobuf definitions & generated Rust:** [`proto/`](../proto/) and [`crates/primerouter-proto/src/lib.rs`](../crates/primerouter-proto/src/lib.rs) (regenerated & verified via [`scripts/generate-rust-proto.sh`](../scripts/generate-rust-proto.sh))
- **Structured error contract & safe parameter export:** [`crates/primerouter-error-contract/README.md`](../crates/primerouter-error-contract/README.md) and [`crates/primerouter-error-derive/`](../crates/primerouter-error-derive/)

---

## Complete Workspace Inventory

| Path | Role |
| --- | --- |
| `apps/primerouter-user-client` | User Client local API gateway, CLI (`primerouter-cli`), and embedded Web UI |
| `apps/primerouter-user-desktop` | User Client native Tauri v2 desktop wrapper |
| `apps/primerouter-partner-client` | Partner Client service, CLI (`primerouter-partner-cli`), and embedded Web UI |
| `apps/primerouter-partner-desktop` | Partner Client native Tauri v2 desktop wrapper |
| `apps/primerouter-attested-worker` | Attested Worker execution service and AMD SEV-SNP appliance packaging |
| `crates/primerouter-core` | Shared domain types (accounts, models, credentials, canonical content) |
| `crates/primerouter-trust` | AMD SEV-SNP verification, TEE registry checks, Noise E2EE, signed receipts |
| `crates/primerouter-transport` | HTTP, SSE, WebSocket, gRPC, TLS, proxy, and content-transfer primitives |
| `crates/primerouter-public-api` | Public request-envelope admission and SDK conformity diagnostics |
| `crates/primerouter-compat-runtime` | Wasmtime host runtime for separately delivered compatibility modules |
| `crates/primerouter-compat-contract` | Typed WASM host/module invocation and content-source ABI |
| `crates/primerouter-proto` | Committed Rust protobuf messages and gRPC service interfaces |
| `crates/primerouter-error-contract` | Stable error identities, safe parameters, contexts, and cause records |
| `crates/primerouter-error-derive` | Proc macros for declaring `ApiStatus` and `ErrorContract` |
| `crates/primerouter-agent-context` | Agent classification and working-directory path mapping |
| `crates/primerouter-desktop-shell` | Shared Tauri v2 desktop lifecycle, tray, and single-instance support |
| `crates/primerouter-maintenance` | Client local data layout and confirmed minimal local data reset |
| `crates/primerouter-operations` | Shared client background task and operation tracking |
| `crates/primerouter-update` | Signed client release download, Ed25519 verification, and installation |
