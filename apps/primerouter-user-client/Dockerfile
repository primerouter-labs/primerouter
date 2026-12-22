# syntax=docker/dockerfile:1.7

FROM rust:1.95-slim-bookworm AS config-builder
WORKDIR /src
RUN rustup target add wasm32-unknown-unknown
COPY . ./
RUN --mount=type=cache,target=/usr/local/cargo/registry \
    cargo build --locked --release --target wasm32-unknown-unknown --target-dir target \
    --manifest-path apps/primerouter-user-desktop/web-config/Cargo.toml

FROM node:22-bookworm-slim AS web-builder
WORKDIR /src/apps/primerouter-user-client/web
COPY apps/primerouter-user-client/web/package.json apps/primerouter-user-client/web/package-lock.json ./
RUN --mount=type=cache,target=/root/.npm npm ci
COPY apps/primerouter-user-client/web/ ./
COPY --from=config-builder /src/target/wasm32-unknown-unknown/release/primerouter_web_config.wasm /tmp/config.wasm
RUN PRIMEROUTER_WEB_CONFIG_WASM=/tmp/config.wasm npm run build

FROM rust:1.95-slim-bookworm AS rust-builder
ARG VERSION
ARG TARGETPLATFORM
WORKDIR /src
RUN apt-get update \
    && apt-get install -y --no-install-recommends \
        build-essential ca-certificates cmake libssl-dev ninja-build perl pkg-config \
    && rm -rf /var/lib/apt/lists/*
COPY . ./
COPY --from=web-builder /src/apps/primerouter-user-client/web/dist ./apps/primerouter-user-client/web/dist
RUN --mount=type=cache,id=primerouter-cargo-registry,target=/usr/local/cargo/registry \
    --mount=type=cache,id=primerouter-cargo-target-${TARGETPLATFORM},target=/target \
    test "$(awk -F '"' '/^\[package\]/{in_package=1;next} /^\[/{in_package=0} in_package && /^version = /{print $2;exit}' apps/primerouter-user-client/Cargo.toml)" = "${VERSION}" \
    && PRIMEROUTER_DISTRIBUTION=DOCKER_COMPOSE \
       CARGO_TARGET_DIR=/target cargo build --locked --profile client-release -p primerouter-user-client \
    && mkdir -p /src/target/client-release \
    && cp /target/client-release/primerouter-user-client /src/target/client-release/primerouter-user-client

FROM debian:bookworm-slim
ARG VERSION
LABEL org.opencontainers.image.title="PrimeRouter User Client" \
      org.opencontainers.image.version="${VERSION}" \
      org.opencontainers.image.vendor="PrimeRouter"
RUN apt-get update \
    && apt-get install -y --no-install-recommends ca-certificates curl libssl3 \
    && rm -rf /var/lib/apt/lists/* \
    && groupadd --gid 10001 primerouter \
    && useradd --uid 10001 --gid primerouter --home-dir /var/lib/primerouter/user-client/data --no-create-home primerouter \
    && mkdir -p /var/lib/primerouter/user-client/data \
    && chown -R primerouter:primerouter /var/lib/primerouter
COPY --from=rust-builder /src/target/client-release/primerouter-user-client /usr/local/bin/primerouter-user-client
USER 10001:10001
ENV HOME=/var/lib/primerouter/user-client/data \
    PRIMEROUTER_UPDATE_STATE_DIR=/var/lib/primerouter/user-client/data/updates
EXPOSE 18000
HEALTHCHECK --interval=30s --timeout=3s --start-period=15s --retries=3 \
    CMD curl -fsS http://127.0.0.1:18000/health >/dev/null || exit 1
ENTRYPOINT ["/usr/local/bin/primerouter-user-client"]
CMD ["serve"]
