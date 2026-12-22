# PrimeRouter Enterprise Edge (Docker Compose)

All-in-one self-hosted Enterprise Edge bundle combining:

- **Partner Client (`partner-client`, port `18090`)** — authenticates with an Organization Partner Key (`PRIMEROUTER_ORG_PARTNER_KEY`, `sk_...`) to provision Organization BYOK API keys into Attested Workers via E2EE and optionally act as an intranet/VPC egress relay (`PARTNER_CLIENT` / `PARTNER_PROXY`) for private vLLM, Ollama, LiteLLM, Azure, or Bedrock gateways.
- **Centralized User Client (`user-client`, port `18000`)** — runs in **Org Gateway Mode** (`PRIMEROUTER_ORG_GATEWAY_KEY`, `sk_...` + `PRIMEROUTER_ORG_ID`) so employees can point Codex, Claude Code, or OpenAI/Anthropic SDKs directly at one internal HTTPS gateway URL using their own managed workspace API keys without running a local desktop client.
- **MySQL (`mysql`)** — provides isolated databases (`primerouter_partner` and `primerouter_user`) for durable state, per-user Responses continuity, and request/usage records.

## Architecture & Security Properties

1. **Zero-Trust E2EE & TEE Attestation Preserved**: Both `partner-client` and `user-client` independently verify the signed PrimeRouter TEE Registry and Attested Worker SEV-SNP attestation evidence before establishing Noise E2EE channels.
2. **Strict Per-Employee Isolation in Org Gateway Mode**:
   - Incoming `/v1/*` requests carrying `Authorization: Bearer <employee_key>` or `x-api-key: <employee_key>` are validated dynamically via `POST /relay/org-gateway/resolve-key` using `PRIMEROUTER_ORG_GATEWAY_KEY`.
   - Validated employee keys are cached for **15 seconds** and evicted immediately upon `401`/`403` revocation.
   - `responses-state/`, request logs, and usage records are partitioned strictly per `user_id`; local host `$HOME` paths are never exposed (`local_loopback = false`).
3. **Intranet BYOK Egress & SSRF Defense**:
   - Custom channels routed via `ATTESTED_WORKER` are protected by Worker connect-time SSRF pinning and redirect blocking.
   - Private/intranet endpoints (e.g. `http://10.0.12.8:8000/v1`) are reached securely through this `partner-client` container by selecting `PARTNER_CLIENT` or `PARTNER_PROXY` egress mode.

## Quick Start

1. Copy `.env.example` to `.env` and fill in your organization credentials:

   ```bash
   cp .env.example .env
   chmod 600 .env
   ```

   Obtain `PRIMEROUTER_ORG_PARTNER_KEY` (`sk_...`), `PRIMEROUTER_ORG_GATEWAY_KEY` (`sk_...`), and `PRIMEROUTER_ORG_ID` from **Enterprise Console -> Security, SSO & Machine Keys**.

2. Ensure the MySQL init script is executable (already set in Git) and start the stack:

   ```bash
   docker compose up -d
   ```

3. Verify all three services are healthy:

   ```bash
   docker compose ps
   curl -fsS http://127.0.0.1:18090/health
   curl -fsS http://127.0.0.1:18000/health
   ```

4. Place a TLS reverse proxy (Nginx, Caddy, Envoy, or Traefik) in front of `127.0.0.1:18000` (e.g. `https://ai-gateway.internal.company.com`) and declare that URL in **Enterprise Console -> Security -> Centralized Gateway**.
   - Keep `partner-client` (`18090`) restricted to administrators only (localhost / bastion / VPN).
   - Enable WebSocket upgrade headers (`Upgrade` / `Connection`) and disable proxy response buffering (`proxy_buffering off`) on the reverse proxy for `/v1/*` SSE and Realtime traffic.

## Employee Usage (Centralized Gateway)

Once declared in Enterprise Console, employees configure their tools directly with their personal managed workspace API key:

### Claude Code

```bash
export ANTHROPIC_BASE_URL="https://ai-gateway.internal.company.com"
export ANTHROPIC_AUTH_TOKEN="<employee_managed_api_key>"
claude
```

### Codex CLI

```bash
export OPENAI_BASE_URL="https://ai-gateway.internal.company.com/v1"
export OPENAI_API_KEY="<employee_managed_api_key>"
codex
```

## Updating

Update `PRIMEROUTER_PARTNER_IMAGE` and `PRIMEROUTER_USER_IMAGE` in `.env`, then pull and recreate:

```bash
docker compose pull
docker compose up -d
```

Database and runtime volumes (`mysql-data`, `partner-client-data`, `user-client-data`) are preserved across upgrades.
