ARG RUST_IMAGE=public.ecr.aws/docker/library/rust@sha256:6f9e63259f12e1e599296f5ecfed2bae46de4af0ee0525dd8b89c046e236d5c5
FROM ${RUST_IMAGE}
ARG RUST_TARGET=x86_64-unknown-linux-gnu

RUN apt-get update \
  && DEBIAN_FRONTEND=noninteractive apt-get install -y --no-install-recommends \
    build-essential \
    busybox-static \
    ca-certificates \
    clang \
    cmake \
    cpio \
    file \
    git \
    gzip \
    libssl-dev \
    libclang-dev \
    pkg-config \
    python3 \
  && rm -rf /var/lib/apt/lists/* \
  && rustup target add ${RUST_TARGET}

ENV BUSYBOX=/bin/busybox \
    RUST_TARGET=x86_64-unknown-linux-gnu

WORKDIR /workspace/primerouter
