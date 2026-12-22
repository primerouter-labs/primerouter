# syntax=docker/dockerfile:1.7

FROM node:22-bookworm-slim AS web-builder
WORKDIR /src/apps/primerouter-partner-client/web
COPY apps/primerouter-partner-client/web/package.json apps/primerouter-partner-client/web/package-lock.json ./
RUN --mount=type=cache,target=/root/.npm npm ci
COPY apps/primerouter-partner-client/web/ ./
RUN npm run build

FROM rust:1.95-slim-bookworm AS rust-builder
ARG VERSION
ARG TARGETPLATFORM
WORKDIR /src
RUN apt-get update \
    && apt-get install -y --no-install-recommends \
        build-essential ca-certificates cmake libssl-dev ninja-build perl pkg-config \
    && rm -rf /var/lib/apt/lists/*
COPY . ./
COPY --from=web-builder /src/apps/primerouter-partner-client/web/dist ./apps/primerouter-partner-client/web/dist
RUN --mount=type=cache,id=primerouter-cargo-registry,target=/usr/local/cargo/registry \
    --mount=type=cache,id=primerouter-cargo-target-${TARGETPLATFORM},target=/target \
    test "$(awk -F '"' '/^\[package\]/{in_package=1;next} /^\[/{in_package=0} in_package && /^version = /{print $2;exit}' apps/primerouter-partner-client/Cargo.toml)" = "${VERSION}" \
    && PRIMEROUTER_DISTRIBUTION=DOCKER_COMPOSE \
       CARGO_TARGET_DIR=/target cargo build --locked --profile client-release -p primerouter-partner-client \
    && mkdir -p /src/target/client-release \
    && cp /target/client-release/primerouter-partner-client /src/target/client-release/primerouter-partner-client

FROM debian:bookworm-slim
ARG VERSION
LABEL org.opencontainers.image.title="PrimeRouter Partner Client" \
      org.opencontainers.image.version="${VERSION}" \
      org.opencontainers.image.vendor="PrimeRouter"
RUN apt-get update \
    && apt-get install -y --no-install-recommends ca-certificates curl libssl3 \
    && rm -rf /var/lib/apt/lists/* \
    && groupadd --gid 10001 primerouter \
    && useradd --uid 10001 --gid primerouter --home-dir /var/lib/primerouter/partner-client/data --no-create-home primerouter \
    && mkdir -p /var/lib/primerouter/partner-client/data \
    && chown -R primerouter:primerouter /var/lib/primerouter
COPY --from=rust-builder /src/target/client-release/primerouter-partner-client /usr/local/bin/primerouter-partner-client
USER 10001:10001
ENV HOME=/var/lib/primerouter/partner-client/data \
    PRIMEROUTER_UPDATE_STATE_DIR=/var/lib/primerouter/partner-client/data/updates
EXPOSE 18090
HEALTHCHECK --interval=30s --timeout=3s --start-period=15s --retries=3 \
    CMD curl -fsS http://127.0.0.1:18090/health >/dev/null || exit 1
ENTRYPOINT ["/usr/local/bin/primerouter-partner-client"]
