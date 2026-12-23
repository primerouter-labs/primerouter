# Running PrimeRouter Clients with Docker

Official multi-architecture images (`linux/amd64` and `linux/arm64`) are published on Docker Hub:

- **User Client**: `primerouter/primerouter:<version>` (default port `18000`)
- **Partner Client**: `primerouter/primerouter-partner:<version>` (default port `18090`)

Check the latest release version on [primerouter.com/en/primerouter/downloads](https://primerouter.com/en/primerouter/downloads).

## Quick Start (`docker run`)

### User Client

```sh
docker run -d \
  --name primerouter-user-client \
  --restart unless-stopped \
  -p 127.0.0.1:18000:18000 \
  -v primerouter-user-data:/var/lib/primerouter/user-client/data \
  primerouter/primerouter:1.0.5
```

Open `http://127.0.0.1:18000` in your browser to sign in and configure routing.

### Partner Client

```sh
docker run -d \
  --name primerouter-partner-client \
  --restart unless-stopped \
  -p 127.0.0.1:18090:18090 \
  -v primerouter-partner-data:/var/lib/primerouter/partner-client/data \
  primerouter/primerouter-partner:1.0.5
```

Open `http://127.0.0.1:18090` in your browser to sign in with your Partner API Key.

## Docker Compose

Ready-to-run Compose files live in [`user-client/docker-compose.yml`](user-client/docker-compose.yml) and [`partner-client/docker-compose.yml`](partner-client/docker-compose.yml):

```sh
# User Client
cd user-client && docker compose up -d

# Partner Client
cd partner-client && docker compose up -d
```

Both templates use Docker named volumes (`primerouter-user-data` / `primerouter-partner-data`) so login state and local configuration persist across upgrades without manual host directory setup. Optional overrides (`PRIMEROUTER_IMAGE`, `PRIMEROUTER_PORT`) can be placed in a local `.env` file (see `.env.example`).

## Remote Server Access

Ports bind to `127.0.0.1` by default. When running on a remote host, forward the port over SSH and open the local URL in your browser:

```sh
# User Client
ssh -L 18000:127.0.0.1:18000 user@your-server

# Partner Client
ssh -L 18090:127.0.0.1:18090 user@your-server
```

## Upgrading

Update the image tag to the latest version and recreate the container—your named volume keeps all local data intact:

```sh
docker compose pull && docker compose up -d
```
