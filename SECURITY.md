# Security Policy

PrimeRouter is designed so that critical security guarantees can be verified from public source code, reproducible builds, cryptographic attestation, and signed artifacts rather than platform promises alone.

## Security Model & Boundaries

| Boundary | Guarantee | Limits / Non-goals |
| --- | --- | --- |
| **Client ↔ Worker E2EE** | Requests, responses, and supplier credentials travel through a Noise-encrypted session terminated inside the Attested Worker. Relay forwards ciphertext and routing/billing metadata without session decryption keys. | The selected upstream model provider still receives inference input and produces inference output. |
| **Worker Runtime Identity** | Production Workers run in **AMD SEV-SNP** virtual machines packaged as reproducible Unified Kernel Images (UKI). Clients authenticate the signed TEE registry and verify hardware attestation + nonce + Worker version before establishing an encrypted session. | Remote attestation proves the measured guest image running inside the TEE; it does not turn the user's local machine into a TEE or inspect unrelated network traffic from local AI tools. |
| **Authoritative Usage Receipts** | The open-source Worker host extracts upstream model, tier, and usage facts directly from upstream responses and signs receipts. Separately delivered WASM compatibility modules cannot access raw supplier credentials or forge signed receipts. | Receipts reflect observed upstream execution; clients should verify signatures and Claims rather than trusting unsigned UI state alone. |
| **CPA Sidecar (Kiro Channel Isolation)** | Only the `kiro_cpa` channel runs through the open-source static Go CPA sidecar (`primerouter-cpa`, based on MIT `CLIProxyAPI`) inside the same AMD SEV-SNP TEE. Worker runs it unprivileged from a sealed Linux `memfd` with zero TCP listeners, zero Web UI, and zero disk persistence, communicates over a private UDS with a per-process secret, forces all outbound traffic through Worker's `127.0.0.1` HTTP `CONNECT` bridge (enforcing port `443`, the route's allowed upstream domain list with multi-tenant AWS abuse suffixes blocked, public-IP SSRF checks, and Partner egress), and signs the measured binary SHA-256 into `cpa_attestation` chained to its hardware-attested key. | Unlike the network-less, credential-less WASM sandbox, the CPA sidecar holds `kiro_cpa` credentials in TEE RAM and proxies Kiro upstream responses back to Worker for metering and receipt signing. Non-CPA channels (OpenAI, Anthropic, Google, Antigravity, API keys) never interact with CPA or inject credentials into it, and CPA cannot access Worker's receipt signing key. Clients can pin specific CPA SHA-256 releases or reject unpinned releases in `TEE Trust`. |
| **Client Release Integrity** | Official User Client and Partner Client installers and archives are signed with Ed25519. The updater checks size, SHA-256, product, version, OS/arch, and signature before installing. | Self-compiled binaries verify source compilation; byte-for-byte identity with an official release requires comparing the resulting artifact independently. |

For a code-level walkthrough of these boundaries, see [docs/ARCHITECTURE.md](docs/ARCHITECTURE.md).

## Independent Verification

- **Verify a Worker release:** Follow [docs/BUILDING-WORKER.md](docs/BUILDING-WORKER.md) to rebuild the Worker ELF, initrd, and UKI EFI image from locked release inputs, recompute the AMD SEV-SNP launch measurement, and compare it against the authenticated TEE registry. The verification implementation lives in [`crates/primerouter-trust/src/tee_registry.rs`](crates/primerouter-trust/src/tee_registry.rs) and [`crates/primerouter-trust/src/attestation.rs`](crates/primerouter-trust/src/attestation.rs).
- **Verify a CPA Sidecar release (Kiro channel):** Inspect the Worker-signed `cpa_attestation` metadata (version, Git commit, binary SHA-256) in the Client's **TEE Trust** view and compare the SHA-256 against a deterministic `CGO_ENABLED=0` build of `primerouter-cpa`. Verification and policy enforcement live in [`crates/primerouter-trust/src/cpa_trust.rs`](crates/primerouter-trust/src/cpa_trust.rs), [`apps/primerouter-user-client/src/application/trust.rs`](apps/primerouter-user-client/src/application/trust.rs), and [`apps/primerouter-partner-client/src/infrastructure/trust/session.rs`](apps/primerouter-partner-client/src/infrastructure/trust/session.rs).
- **Verify a Client release:** Obtain the signed `<package>.artifact.json` metadata alongside the official download, check the package size and SHA-256, and verify the Ed25519 signature using [`resources/client-release-signing-public.b64`](resources/client-release-signing-public.b64). The updater implements these checks in [`crates/primerouter-update/src/lib.rs`](crates/primerouter-update/src/lib.rs) (`verify_artifact`).

## Reporting a Vulnerability

**Please do not report security vulnerabilities in public issues or pull requests.**

Report suspected vulnerabilities privately through:

1. **GitHub Private Vulnerability Reporting** — open the **Security** tab of this repository and select **Report a vulnerability** (preferred).
2. **Official Contact Page** — if GitHub Private Vulnerability Reporting is unavailable, reach us via [https://primerouter.com/en/contact](https://primerouter.com/en/contact).

### What to Include

- Affected component (`primerouter-user-client`, `primerouter-partner-client`, `primerouter-attested-worker`, or specific crate/version)
- Clear description of the security boundary affected (attestation, E2EE, receipt signing, credential isolation, client updater, or local gateway)
- Reproduction steps or minimal proof of concept
- Any relevant non-sensitive logs or verification outputs (**never** include live API keys, OAuth tokens, or private credentials)

We will acknowledge receipt, investigate the report, coordinate a fix, and disclose details responsibly once affected users and deployments can update.
