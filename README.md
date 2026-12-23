<div align="center">

<img src="assets/primerouter-mark.png" width="96" height="96" alt="PrimeRouter">

<h1>PrimeRouter</h1>

<p><strong>An LLM API router and supply marketplace where the operator cannot read your prompts, swap models, or touch supplier keys.</strong></p>

<p><code>Apache-2.0</code> &nbsp;·&nbsp; <code>Rust 2024</code> &nbsp;·&nbsp; <code>AMD SEV-SNP</code> &nbsp;·&nbsp; <code>Noise E2EE</code> &nbsp;·&nbsp; <code>Tauri v2</code></p>

<p>
  <a href="https://primerouter.com">Website</a> ·
  <a href="https://primerouter.com/en/docs">Docs</a> ·
  <a href="https://primerouter.com/en/primerouter/downloads">Downloads</a> ·
  <a href="SECURITY.md">Security</a>
</p>

<p><strong>English</strong> · <a href="README.zh-CN.md">简体中文</a> · <a href="README.ru.md">Русский</a></p>

</div>

---

## What Is PrimeRouter?

PrimeRouter is a two-sided LLM routing network and API gateway:

- **For developers and coding agents:** Connect **Codex**, **Claude Code**, **Claude Desktop**, or any OpenAI/Anthropic-compatible tool or SDK through a local gateway (`http://127.0.0.1:18000`) to access pooled upstream models at market pricing, with your own price multiplier cap.
- **For account suppliers (Partners):** Share idle API keys or official subscriptions on the public market or invite-only private rooms, set your own pricing, concurrency, and rate guardrails, and settle earnings automatically.

This repository contains the open-source, security-critical half of PrimeRouter: **User Client**, **Partner Client**, **Attested Worker**, and the shared **Core** and **Contracts** crates.

## Why Build It This Way?

A normal LLM relay terminates TLS in plaintext on a server controlled by its operator. From the outside, you have no way to tell if it logs your source code and prompts, silently swaps a flagship model for a cheaper one, mixes free accounts behind paid tiers, or keeps copies of supplier credentials. Even publishing server code on GitHub does not prove what binary is actually running on the live host.

PrimeRouter splits **routing** from **plaintext execution**:

1. **The Worker runs inside AMD SEV-SNP hardware encryption.** Production Workers boot from a reproducible Unified Kernel Image (UKI) inside an SEV-SNP confidential VM whose memory cannot be read or tampered with by the host OS or operator.
2. **Your local client verifies hardware attestation first.** Neither Claude Code nor a browser page can verify a TEE for you. User Client and Partner Client run locally, check the signed TEE registry and the Worker's hardware attestation, and only then establish a Noise end-to-end encrypted session.
3. **Relay only sees ciphertext and routing metadata.** Prompts, responses, and supplier credentials pass end-to-end encrypted between your machine and the attested Worker. Relay handles auth, matching, quotas, and billing without decryption keys.
4. **Usage receipts are signed inside the Worker.** The open-source Worker host reads the actual model, tier, and token counts directly from upstream responses and signs a receipt your client verifies locally.

### How It Compares

| Dimension | Self-Hosted Proxy / Relay | Hosted LLM Gateway / Relay | **PrimeRouter** |
| --- | --- | --- | --- |
| Setup | Bring your own accounts and server | Paste a URL and API key | Run a lightweight local client (Desktop / CLI / Docker) |
| Pooled supply & market pricing | No (your own accounts only) | Yes | Yes (public market + private rooms) |
| Operator sees prompts & code | N/A (self-hosted) | **Yes** (decrypted on server) | **No** (Noise E2EE from your machine to SEV-SNP Worker) |
| Verifiable model & usage integrity | Self-managed | **No** (black box) | **Yes** (reproducible UKI attestation + signed receipts) |
| Supplier credential isolation | Stored on your server | Handed to operator in plaintext | Encrypted straight into SEV-SNP RAM; invisible to Relay |
| Main trade-off | You manage accounts, rotation, and ops | Must trust the operator | Requires running a local client (`127.0.0.1:18000`) |

## Architecture & Trust Boundaries

<img src="assets/architecture.svg" alt="PrimeRouter Architecture and Trust Boundaries" width="100%">

| Component | Source | Sees Prompt / Response Plaintext? | Sees Supplier Credentials? | Role |
| --- | --- | --- | --- | --- |
| **User Client** | Open source (this repo) | Yes (your machine) | No | Local OpenAI/Anthropic API gateway, TEE attestation check, Noise E2EE, receipt verification |
| **Partner Client** | Open source (this repo) | No | Yes (supplier's machine) | Account management, local CLI credential sync, encrypted provisioning to verified Workers |
| **Attested Worker (Host)** | Open source (this repo, reproducible UKI) | Yes (SEV-SNP RAM only) | Yes (SEV-SNP RAM only) | E2EE termination, credential isolation, upstream egress, input moderation, metering & signed receipts |
| **Relay** | Private service | **No** (ciphertext only) | **No** | Auth, routing, pricing, quotas, billing/settlement, signed registry & config delivery |
| **WASM Compatibility Module** | Private (sandboxed in Worker) | Inside Worker sandbox | **No** (host-isolated) | Protocol conversion and provider request shaping; cannot read credentials or forge receipts |
| **CPA Sidecar (`kiro_cpa` only)** | Open source ([`primerouter-cpa`](https://github.com/primerouter-labs/primerouter-cpa)) | Kiro channel only (SNP RAM) | Kiro keys only (SNP RAM, no disk) | Unprivileged Go sidecar inside the same TEE, egress-bridged and SHA-256 attested by Worker (details in [SECURITY.md](SECURITY.md)) |
| **Model Provider** | External | Yes (runs inference) | Via upstream auth | Final model inference |

### Known Limitations & Closed-Source Parts

To keep the trust boundary explicit, here are the real trade-offs and the pieces that are not open-source:

- **The WASM compatibility module is currently closed-source:** Upstream APIs, streaming event formats, and coding-agent protocols change frequently, while production Workers run strictly in encrypted TEE RAM with no disk persistence (restarting a Worker clears in-memory credentials and requires Partner Clients to re-provision). Keeping protocol conversion, request shaping, and session adaptation in a hot-loadable WASM module lets us ship upstream fixes quickly without restarting Workers or changing TEE measurements.
  - *Trade-off:* Because this module is closed-source, you cannot audit its internal conversion code, and it does process decrypted request/response payloads inside the Worker sandbox.
  - *What the open-source code still enforces:* The open-source Worker host isolates WASM with **no network sockets, no disk access, and no access to supplier credentials**; WASM cannot swap accounts or models, and **cannot forge usage receipts** (actual upstream model, tier, and token counts are parsed directly from upstream responses and signed by the open-source Worker host). Because **User Client** is open-source, you can also audit, modify, and build it yourself to log and inspect every model response and signed receipt locally. See [WASM Compatibility Layer](https://primerouter.com/en/docs/wasm-compatibility-layer) for details.
- **Relay is closed-source:** Authentication, routing, pricing, quotas, and settlement run on our private Relay service, but it holds no E2EE session keys and only sees ciphertext plus billing/routing metadata.
- **A local client is required:** Unlike a standard relay where you just paste a remote URL and API key, hardware attestation and Noise E2EE have to terminate on your own machine, so you need to run User Client or Partner Client locally.
- **Upstream model providers still see plaintext:** E2EE keeps prompts, responses, and supplier credentials away from Relay; the external model provider executing inference still receives the request and returns the output.

## Quick Start

### Using Models (User Client)

1. Download **User Client** from [primerouter.com/en/primerouter/downloads](https://primerouter.com/en/primerouter/downloads) (Desktop tray app, standalone CLI `primerouter-cli serve`, or [Docker / Docker Compose](deploy/docker-compose/README.md)).
2. Create a **Platform User Key** on the website, sign in to User Client with it, and save a routing policy (default local endpoint: `http://127.0.0.1:18000`). Clients never hijack system traffic; they only serve requests sent to this local address.
3. Open **Local Agents** in User Client to connect **Codex**, **Claude Code**, or **Claude Desktop** in one click (automatically writes an internal local-only credential, or launches an isolated Codex App / Claude Code instance without touching your official login), or point any compatible tool/SDK at your local gateway using your Platform User Key:
   - OpenAI SDKs / Codex: `http://127.0.0.1:18000/v1` (Chat Completions, Responses, Responses WebSocket, Models, Images)
   - Claude Code / Anthropic SDKs: `http://127.0.0.1:18000` (`/v1/messages`)

```sh
curl http://127.0.0.1:18000/v1/responses \
  -H "Authorization: Bearer YOUR_PLATFORM_USER_KEY" \
  -H "Content-Type: application/json" \
  -d '{"model":"YOUR_AVAILABLE_MODEL","input":"Reply only OK","stream":false}'
```

### Supplying Accounts (Partner Client)

1. Install **Partner Client** (Desktop app, standalone CLI `primerouter-partner-cli` on `http://127.0.0.1:18090`, or [Docker / Docker Compose](deploy/docker-compose/README.md)) and sign in with your Partner API Key.
2. Import hosted accounts or sync an official local CLI login. Credentials are encrypted directly to attested Workers after local verification.
3. Set pricing multipliers, concurrency/rate limits, and supply scope (public market or private rooms), then enable scheduling.

Full user and partner docs live at [primerouter.com/en/docs](https://primerouter.com/en/docs).

## Independent Verification

- **Rebuild and verify Worker releases:** Follow [docs/BUILDING-WORKER.md](docs/BUILDING-WORKER.md) to rebuild the Worker ELF, initrd, and UKI EFI from locked release inputs, recompute the AMD SEV-SNP launch measurement, and compare it against the signed TEE registry.
- **Audit the trust and crypto code directly:**
  - TEE registry verification: [`crates/primerouter-trust/src/tee_registry.rs`](crates/primerouter-trust/src/tee_registry.rs)
  - AMD SEV-SNP attestation: [`crates/primerouter-trust/src/attestation.rs`](crates/primerouter-trust/src/attestation.rs)
  - Noise E2EE transport: [`crates/primerouter-trust/src/crypto.rs`](crates/primerouter-trust/src/crypto.rs)
  - Signed usage receipts: [`crates/primerouter-trust/src/receipt.rs`](crates/primerouter-trust/src/receipt.rs)
- **Verify Client installers:** Check package size and SHA-256 against `<package>.artifact.json` and verify the Ed25519 signature with [`resources/client-release-signing-public.b64`](resources/client-release-signing-public.b64) (implemented in [`crates/primerouter-update/src/lib.rs`](crates/primerouter-update/src/lib.rs)).

## Repository Layout

| Path | Contents |
| --- | --- |
| [`apps/`](apps/) | **User Client**, **Partner Client**, **User/Partner Desktop** (Tauri v2), and **Attested Worker** (with AMD SEV-SNP appliance packaging) |
| [`crates/`](crates/) | Shared **Core** (`primerouter-core`, `primerouter-trust`, `primerouter-transport`, `primerouter-public-api`, `primerouter-compat-runtime`), **Contracts** (`primerouter-compat-contract`, `primerouter-proto`, `primerouter-error-contract`, `primerouter-error-derive`), and **Client** crates (`primerouter-agent-context`, `primerouter-desktop-shell`, `primerouter-maintenance`, `primerouter-operations`, `primerouter-update`) |
| [`proto/`](proto/) | Versioned protobuf definitions for Relay/Worker RPC |
| [`vendor/`](vendor/) | Vendored transport patches (`btls-sys`, `hyper`) |
| [`deploy/`](deploy/) | Docker Compose client templates and Worker release/telemetry examples |
| [`resources/`](resources/) | Embedded Ed25519 public key for Client release verification |
| [`scripts/`](scripts/) | Client packaging, Worker Docker appliance build, and protobuf codegen scripts |
| [`docs/`](docs/) | [Architecture & Security Audit Guide](docs/ARCHITECTURE.md) and [Reproducible Worker Builds](docs/BUILDING-WORKER.md) |

## Building from Source

**Prerequisites:** Rust 1.95 (Edition 2024) with `wasm32-unknown-unknown` (`rustup target add wasm32-unknown-unknown`), Node.js 22 with `npm`, Git, C/C++ toolchain, `cmake`, `clang`/`libclang`, and OpenSSL development headers. Desktop installers also need [Tauri v2 prerequisites](https://v2.tauri.app/start/prerequisites/) and `tauri-cli` v2.

### Type-Check the Workspace

```sh
# Full workspace including Tauri desktop apps (macOS, or Linux with GTK/WebKitGTK)
cargo check --locked --workspace --all-targets
```

<details>
<summary>Headless check (CLI clients, Worker, and shared crates without Tauri GUI dependencies)</summary>

```sh
cargo check --locked \
  -p primerouter-compat-contract -p primerouter-error-contract -p primerouter-error-derive -p primerouter-proto \
  -p primerouter-compat-runtime -p primerouter-core -p primerouter-public-api -p primerouter-transport -p primerouter-trust \
  -p primerouter-agent-context -p primerouter-maintenance -p primerouter-operations -p primerouter-update \
  -p primerouter-user-client -p primerouter-partner-client \
  -p primerouter-attested-worker --all-targets
```

</details>

### Build Standalone Client Binaries

```sh
rustup target add wasm32-unknown-unknown
npm ci --prefix apps/primerouter-user-client/web && npm run build --prefix apps/primerouter-user-client/web
npm ci --prefix apps/primerouter-partner-client/web && npm run build --prefix apps/primerouter-partner-client/web
cargo build --locked --profile client-release -p primerouter-user-client -p primerouter-partner-client
```

Binaries are written to `target/client-release/` (`.exe` on Windows). To package desktop installers, run `cargo install --locked tauri-cli --version '^2'` and `cargo tauri build -- --profile client-release` inside `apps/primerouter-user-desktop/` or `apps/primerouter-partner-desktop/`.

### Check Protobuf Codegen

```sh
cargo install --locked protoc-gen-prost@0.4.0 protoc-gen-tonic@0.4.0
bash scripts/generate-rust-proto.sh
git diff --exit-code -- crates/primerouter-proto/src/generated/
```

For reproducible Linux/amd64 Worker UKI builds and SEV-SNP measurement checks, see [docs/BUILDING-WORKER.md](docs/BUILDING-WORKER.md).

## License & Security

- Licensed under [Apache-2.0](LICENSE). Vendored libraries in [`vendor/`](vendor/) retain their own licenses.
- Threat model, verification steps, and private vulnerability reporting: [SECURITY.md](SECURITY.md).
- Contribution guidelines: [CONTRIBUTING.md](CONTRIBUTING.md).
