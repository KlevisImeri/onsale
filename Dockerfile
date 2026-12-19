# syntax=docker/dockerfile:1

FROM rust:trixie AS builder

ARG TARGETARCH
ARG DX_VERSION=v0.7.10

RUN apt-get update && apt-get install -y --no-install-recommends \
    pkg-config \
    libssl-dev \
    perl \
    make \
    cmake \
    curl \
    ca-certificates \
    && rm -rf /var/lib/apt/lists/*

RUN rustup target add wasm32-unknown-unknown

RUN case "${TARGETARCH}" in \
      arm64) DX_ARCH="aarch64-unknown-linux-gnu" ;; \
      *)     DX_ARCH="x86_64-unknown-linux-gnu" ;; \
    esac && \
    curl -fsSL "https://github.com/DioxusLabs/dioxus/releases/download/${DX_VERSION}/dx-${DX_ARCH}.tar.gz" \
      | tar -xz -C /usr/local/bin && \
    chmod +x /usr/local/bin/dx && \
    dx --version

WORKDIR /src

COPY Cargo.toml Cargo.lock Dioxus.toml ./
COPY xtask ./xtask
COPY assets ./assets
COPY src ./src

RUN dx build --release --fullstack

FROM debian:trixie-slim AS runtime

LABEL org.opencontainers.image.source="https://github.com/KlevisImeri/onsale" \
      org.opencontainers.image.description="Multi-country grocery promotions aggregator, SQLite archive, and Dioxus web UI" \
      org.opencontainers.image.licenses="MIT"

RUN apt-get update && apt-get install -y --no-install-recommends \
    ca-certificates \
    libssl3 \
    curl \
    && rm -rf /var/lib/apt/lists/*

RUN useradd --create-home --shell /bin/bash onsale && \
    mkdir -p /app /data && \
    chown -R onsale:onsale /app /data

WORKDIR /app

COPY --from=builder --chown=onsale:onsale /src/target/dx/onsale/release/web/ /app/
RUN ln -sf /app/server /app/onsale

USER onsale

ENV DATABASE_PATH=/data/onsale.db \
    IP=0.0.0.0 \
    PORT=8080 \
    ONSALE_SYNC_INTERVAL_HOURS=12 \
    ONSALE_SYNC_ON_START=true \
    ONSALE_MAX_ITEMS_PER_MARKET=1000 \
    RUST_LOG=onsale=info

VOLUME ["/data"]
EXPOSE 8080

HEALTHCHECK --interval=30s --timeout=5s --start-period=15s --retries=3 \
    CMD curl -fsS http://127.0.0.1:8080/api/health || exit 1

ENTRYPOINT ["/app/server"]
CMD ["serve"]
