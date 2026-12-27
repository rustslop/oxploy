# ── Third-party tool pins (P18.S02) ────────────────────────────────────
# Every tool fetched over the network in this image is pinned to an exact
# version and a per-arch sha256, and verified with `sha256sum -c` before it
# is used. scripts/verify_image_pins.py re-downloads every artifact listed
# here and fails the release if upstream no longer matches a pin.
#
# Checksum provenance:
#   docker CLI  — computed over the TLS download from download.docker.com
#                 (upstream publishes no checksums for static builds)
#   compose     — upstream checksums.txt of the v5.7.0 release
#   buildx      — upstream checksums.txt of the v0.38.2 release
#   nixpacks    — computed over the TLS download from github.com (upstream
#                 publishes no checksums)
#   railpack    — upstream checksums.txt of the v0.45.0 release, and the
#                 same digests over the TLS download from github.com
#   pack        — the per-asset .sha256 files of the v0.40.11 release, and
#                 the same digests over the TLS download from github.com
#   bun         — upstream SHASUMS256.txt of the bun-v1.3.14 release
ARG DOCKER_CLI_VERSION=28.5.2
ARG DOCKER_CLI_SHA_AMD64=ea90cfd12e1eeb12aa1c971741adb8bd4ed88e2a574eaac13f5029a1dbc6300d
ARG DOCKER_CLI_SHA_ARM64=9e4f82996ab790724094475ebed33a736434bfe5d45231b676fef22ffb80044d
ARG DOCKER_COMPOSE_VERSION=5.7.0
ARG DOCKER_COMPOSE_SHA_AMD64=7758048ad38e580f22559603312874fec8bb638d021a9e64182385fc17cc12a2
ARG DOCKER_COMPOSE_SHA_ARM64=15861535d14e26555736b49376c95e14bfd94285366c8446bfac7156a972e76f
ARG DOCKER_BUILDX_VERSION=0.38.2
ARG DOCKER_BUILDX_SHA_AMD64=7992ec09413b80ff57ba4e081f56fc833d7bac1d5e71143c6c809e7e6065f6d6
ARG DOCKER_BUILDX_SHA_ARM64=46c0f334772de3cb0b341cc415caf7339fb5cfc8b8438ebcb5a10e7f23800d36
ARG NIXPACKS_VERSION=1.41.0
ARG NIXPACKS_SHA_AMD64=0f55de7874507b9cf7502113120bd96f2ab6979f78d10eaf2eb2ade9207b3af6
ARG NIXPACKS_SHA_ARM64=912bd02dd2bb6f9c3a9ed965fe8a68b4aa318dc7a2546e2eca6f2806a894ba39
ARG RAILPACK_VERSION=0.45.0
ARG RAILPACK_SHA_AMD64=532518acd96b20b2589c91f64e55864a2db1920731b92baa78db3f23e5055fa2
ARG RAILPACK_SHA_ARM64=83648f113ad80d698c2074adbd3bc1766e5482f1a0ce95bb9b0ea5a54d56aa4d
ARG PACK_VERSION=0.40.11
ARG PACK_SHA_AMD64=280a53ff6526f1aa26cc903b5c5aab515afef25e3d7abac977fe193331d3b301
ARG PACK_SHA_ARM64=3f8ccaacd512a203849944b3591f19f3ec5994188203386cb0f7abfb5fa93c56
ARG BUN_VERSION=1.3.14
ARG BUN_SHA_AMD64=951ee2aee855f08595aeec6225226a298d3fea83a3dcd6465c09cbccdf7e848f
ARG BUN_SHA_ARM64=a27ffb63a8310375836e0d6f668ae17fa8d8d18b88c37c821c65331973a19a3b

# ── Stage 1: Build admin SPA ───────────────────────────────────────────
FROM node:22-slim AS admin-builder

ARG TARGETARCH
ARG BUN_VERSION
ARG BUN_SHA_AMD64
ARG BUN_SHA_ARM64

WORKDIR /build

# bun, pinned by version and sha256 (replaces the old unpinned
# `npm install -g bun@latest`, which resolved to whatever was latest at
# build time). unzip/curl/ca-certificates come from Debian's signed repo.
RUN set -eux; \
    case "${TARGETARCH}" in \
      amd64) BUN_ZIP_ARCH=x64;   BUN_SHA="${BUN_SHA_AMD64}" ;; \
      arm64) BUN_ZIP_ARCH=aarch64; BUN_SHA="${BUN_SHA_ARM64}" ;; \
      *) echo "unsupported TARGETARCH: ${TARGETARCH}" >&2; exit 1 ;; \
    esac; \
    apt-get update; \
    apt-get install -y --no-install-recommends ca-certificates curl unzip; \
    rm -rf /var/lib/apt/lists/*; \
    curl -fsSL "https://github.com/oven-sh/bun/releases/download/bun-v${BUN_VERSION}/bun-linux-${BUN_ZIP_ARCH}.zip" -o /tmp/bun.zip; \
    echo "${BUN_SHA}  /tmp/bun.zip" > /tmp/bun.zip.sha256; \
    sha256sum -c /tmp/bun.zip.sha256; \
    unzip -j -o /tmp/bun.zip '*/bun' -d /usr/local/bin; \
    chmod +x /usr/local/bin/bun; \
    bun --version

# Copy admin package files first (cache layer)
COPY admin/package.json admin/bun.lock* ./

# Install dependencies
RUN bun install --frozen-lockfile || bun install

# Copy admin source
COPY admin/ ./

# Build the SPA
RUN bun run build

# ── Stage 2: Build Rust backend ────────────────────────────────────────
FROM rust:1.100.0-bookworm AS builder

WORKDIR /build

# The workspace demands rustc 1.100 (rust-version in Cargo.toml), which the
# old rust:1.88-bookworm base could not provide. The image's cargo is a
# rustup proxy, so this file overrides the image's rustc with its pinned
# channel — and when the floor rises again, the tag alone would break the
# build while the copied pin keeps working. It must precede the first
# cargo invocation so the dependency-cache layer below compiles with the
# same toolchain as the final binary.
COPY core/rust-toolchain.toml ./

COPY core/Cargo.toml core/Cargo.lock ./

COPY core/crates/oxploy-cli/Cargo.toml crates/oxploy-cli/Cargo.toml
COPY core/crates/oxploy-api/Cargo.toml crates/oxploy-api/Cargo.toml
COPY core/crates/oxploy-domain/Cargo.toml crates/oxploy-domain/Cargo.toml
COPY core/crates/oxploy-infra/Cargo.toml crates/oxploy-infra/Cargo.toml
COPY core/crates/oxploy-auth/Cargo.toml crates/oxploy-auth/Cargo.toml
COPY core/crates/oxploy-jobs/Cargo.toml crates/oxploy-jobs/Cargo.toml
COPY core/crates/oxploy-providers/Cargo.toml crates/oxploy-providers/Cargo.toml
COPY core/crates/oxploy-proxy/Cargo.toml crates/oxploy-proxy/Cargo.toml
COPY core/crates/oxploy-traefik/Cargo.toml crates/oxploy-traefik/Cargo.toml
COPY core/crates/oxploy-caddy/Cargo.toml crates/oxploy-caddy/Cargo.toml
COPY core/crates/oxploy-monitoring/Cargo.toml crates/oxploy-monitoring/Cargo.toml
COPY core/crates/oxploy-notifications/Cargo.toml crates/oxploy-notifications/Cargo.toml
COPY core/crates/oxploy-templates/Cargo.toml crates/oxploy-templates/Cargo.toml
COPY core/crates/oxploy-test-support/Cargo.toml crates/oxploy-test-support/Cargo.toml
COPY core/crates/oxploy-e2e/Cargo.toml crates/oxploy-e2e/Cargo.toml

# Create dummy source files for dependency caching
RUN mkdir -p crates/oxploy-cli/src && echo "fn main() {}" > crates/oxploy-cli/src/main.rs && \
    mkdir -p crates/oxploy-api/src && touch crates/oxploy-api/src/lib.rs && \
    mkdir -p crates/oxploy-domain/src && touch crates/oxploy-domain/src/lib.rs && \
    mkdir -p crates/oxploy-infra/src && touch crates/oxploy-infra/src/lib.rs && \
    mkdir -p crates/oxploy-auth/src && touch crates/oxploy-auth/src/lib.rs && \
    mkdir -p crates/oxploy-jobs/src && touch crates/oxploy-jobs/src/lib.rs && \
    mkdir -p crates/oxploy-providers/src && touch crates/oxploy-providers/src/lib.rs && \
    mkdir -p crates/oxploy-proxy/src && touch crates/oxploy-proxy/src/lib.rs && \
    mkdir -p crates/oxploy-traefik/src && touch crates/oxploy-traefik/src/lib.rs && \
    mkdir -p crates/oxploy-caddy/src && touch crates/oxploy-caddy/src/lib.rs && \
    mkdir -p crates/oxploy-monitoring/src && touch crates/oxploy-monitoring/src/lib.rs && \
    mkdir -p crates/oxploy-notifications/src && touch crates/oxploy-notifications/src/lib.rs && \
    mkdir -p crates/oxploy-templates/src && touch crates/oxploy-templates/src/lib.rs && \
    mkdir -p crates/oxploy-test-support/src && touch crates/oxploy-test-support/src/lib.rs && \
    mkdir -p crates/oxploy-e2e/src && touch crates/oxploy-e2e/src/lib.rs && echo "fn main() {}" > crates/oxploy-e2e/src/main.rs

RUN cargo build --release -p oxploy-cli 2>/dev/null || true

# Copy real source code
COPY core/crates/ crates/

# Touch all source files to invalidate cargo's fingerprint cache
RUN find crates/ -name '*.rs' -exec touch {} +

RUN cargo build --release -p oxploy-cli

# ── Stage 3: Runtime ───────────────────────────────────────────────────
FROM debian:bookworm-slim

LABEL org.opencontainers.image.title="Oxploy" \
      org.opencontainers.image.description="Docker deployment platform" \
      org.opencontainers.image.source="https://github.com/hmziqrs/oxploy"

ARG TARGETARCH
ARG DOCKER_CLI_VERSION
ARG DOCKER_CLI_SHA_AMD64
ARG DOCKER_CLI_SHA_ARM64
ARG DOCKER_COMPOSE_VERSION
ARG DOCKER_COMPOSE_SHA_AMD64
ARG DOCKER_COMPOSE_SHA_ARM64
ARG DOCKER_BUILDX_VERSION
ARG DOCKER_BUILDX_SHA_AMD64
ARG DOCKER_BUILDX_SHA_ARM64
ARG NIXPACKS_VERSION
ARG NIXPACKS_SHA_AMD64
ARG NIXPACKS_SHA_ARM64
ARG RAILPACK_VERSION
ARG RAILPACK_SHA_AMD64
ARG RAILPACK_SHA_ARM64
ARG PACK_VERSION
ARG PACK_SHA_AMD64
ARG PACK_SHA_ARM64

# Base runtime deps:
#   tini     — init process for zombie reaping (HEALTHCHECK children etc.)
#   git-lfs  — LFS repos cloned by build jobs
#   curl     — HEALTHCHECK + entrypoint probes
#   git, openssh-client — the git CLI clones Git LFS repositories (P05.S05), and
#   needs ssh for an SSH remote. git comes with git-lfs as a dependency; it is
#   named here because the jobs call it.
# (upstream Dockerfile parity)
RUN apt-get update \
    && apt-get install -y --no-install-recommends \
        ca-certificates curl tini git git-lfs openssh-client \
    && rm -rf /var/lib/apt/lists/* \
    && git lfs install --skip-repo || true

RUN set -eux; \
    apt-get update; \
    apt-get install -y --no-install-recommends postgresql-common; \
    /usr/share/postgresql-common/pgdg/apt.postgresql.org.sh -y; \
    apt-get install -y --no-install-recommends postgresql-client-16 postgresql-client-17 postgresql-client-18; \
    rm -rf /var/lib/apt/lists/*

# Docker CLI + compose and buildx plugins, each pinned by version and
# sha256 for the target arch (P18.S02). This replaces `sh get.docker.sh`,
# which downloaded and executed a remote script and installed the whole
# engine; this image only ever *talks to* a Docker socket, so it ships the
# client plus the two plugins the deploy jobs invoke (`docker compose` in
# oxploy-jobs/src/compose_builder.rs, `docker build` through buildx).
# containerd/rootless-extras/model-plugin are server-side or unused and
# stay out on purpose.
RUN set -eux; \
    case "${TARGETARCH}" in \
      amd64) DOCKER_STATIC_DIR=x86_64;  COMPOSE_ARCH=x86_64;  BUILDX_ARCH=amd64;  NIXPACKS_TARGET=x86_64-unknown-linux-musl; \
             DOCKER_CLI_SHA="${DOCKER_CLI_SHA_AMD64}";  COMPOSE_SHA="${DOCKER_COMPOSE_SHA_AMD64}";  BUILDX_SHA="${DOCKER_BUILDX_SHA_AMD64}";  NIXPACKS_SHA="${NIXPACKS_SHA_AMD64}" ;; \
      arm64) DOCKER_STATIC_DIR=aarch64; COMPOSE_ARCH=aarch64; BUILDX_ARCH=arm64;  NIXPACKS_TARGET=aarch64-unknown-linux-musl; \
             DOCKER_CLI_SHA="${DOCKER_CLI_SHA_ARM64}";  COMPOSE_SHA="${DOCKER_COMPOSE_SHA_ARM64}";  BUILDX_SHA="${DOCKER_BUILDX_SHA_ARM64}";  NIXPACKS_SHA="${NIXPACKS_SHA_ARM64}" ;; \
      *) echo "unsupported TARGETARCH: ${TARGETARCH}" >&2; exit 1 ;; \
    esac; \
    curl -fsSL "https://download.docker.com/linux/static/stable/${DOCKER_STATIC_DIR}/docker-${DOCKER_CLI_VERSION}.tgz" -o /tmp/docker.tgz; \
    echo "${DOCKER_CLI_SHA}  /tmp/docker.tgz" > /tmp/docker.tgz.sha256; \
    sha256sum -c /tmp/docker.tgz.sha256; \
    tar -xzf /tmp/docker.tgz -C /usr/local/bin --strip-components=1 docker/docker; \
    mkdir -p /usr/local/lib/docker/cli-plugins; \
    curl -fsSL "https://github.com/docker/compose/releases/download/v${DOCKER_COMPOSE_VERSION}/docker-compose-linux-${COMPOSE_ARCH}" -o /usr/local/lib/docker/cli-plugins/docker-compose; \
    echo "${COMPOSE_SHA}  /usr/local/lib/docker/cli-plugins/docker-compose" | sha256sum -c -; \
    chmod +x /usr/local/lib/docker/cli-plugins/docker-compose; \
    curl -fsSL "https://github.com/docker/buildx/releases/download/v${DOCKER_BUILDX_VERSION}/buildx-v${DOCKER_BUILDX_VERSION}.linux-${BUILDX_ARCH}" -o /usr/local/lib/docker/cli-plugins/docker-buildx; \
    echo "${BUILDX_SHA}  /usr/local/lib/docker/cli-plugins/docker-buildx" | sha256sum -c -; \
    chmod +x /usr/local/lib/docker/cli-plugins/docker-buildx; \
    docker --version; docker compose version; docker buildx version

# Nixpacks CLI (builder used by jobs::build), pinned by version and sha256
# instead of piped from nixpacks.com/install.sh.
RUN set -eux; \
    case "${TARGETARCH}" in \
      amd64) NIXPACKS_SHA="${NIXPACKS_SHA_AMD64}";  NIXPACKS_TARGET=x86_64-unknown-linux-musl ;; \
      arm64) NIXPACKS_SHA="${NIXPACKS_SHA_ARM64}";  NIXPACKS_TARGET=aarch64-unknown-linux-musl ;; \
      *) echo "unsupported TARGETARCH: ${TARGETARCH}" >&2; exit 1 ;; \
    esac; \
    curl -fsSL "https://github.com/railwayapp/nixpacks/releases/download/v${NIXPACKS_VERSION}/nixpacks-v${NIXPACKS_VERSION}-${NIXPACKS_TARGET}.tar.gz" -o /tmp/nixpacks.tar.gz; \
    echo "${NIXPACKS_SHA}  /tmp/nixpacks.tar.gz" > /tmp/nixpacks.tar.gz.sha256; \
    sha256sum -c /tmp/nixpacks.tar.gz.sha256; \
    tar -xzf /tmp/nixpacks.tar.gz -C /usr/local/bin nixpacks; \
    chmod +x /usr/local/bin/nixpacks; \
    nixpacks --version

# Railpack CLI (builder used by jobs::build, P05.S01), pinned by version and
# sha256 the same way. Its arm64 Linux asset is named `arm64-unknown-linux-musl`
# upstream, unlike nixpacks' `aarch64-unknown-linux-musl`.
RUN set -eux; \
    case "${TARGETARCH}" in \
      amd64) RAILPACK_SHA="${RAILPACK_SHA_AMD64}";  RAILPACK_TARGET=x86_64-unknown-linux-musl ;; \
      arm64) RAILPACK_SHA="${RAILPACK_SHA_ARM64}";  RAILPACK_TARGET=arm64-unknown-linux-musl ;; \
      *) echo "unsupported TARGETARCH: ${TARGETARCH}" >&2; exit 1 ;; \
    esac; \
    curl -fsSL "https://github.com/railwayapp/railpack/releases/download/v${RAILPACK_VERSION}/railpack-v${RAILPACK_VERSION}-${RAILPACK_TARGET}.tar.gz" -o /tmp/railpack.tar.gz; \
    echo "${RAILPACK_SHA}  /tmp/railpack.tar.gz" > /tmp/railpack.tar.gz.sha256; \
    sha256sum -c /tmp/railpack.tar.gz.sha256; \
    tar -xzf /tmp/railpack.tar.gz -C /usr/local/bin railpack; \
    chmod +x /usr/local/bin/railpack; \
    railpack --version

# pack CLI (the Cloud Native Buildpacks client behind the Heroku and Paketo
# builders of jobs::build, P05.S02), pinned by version and sha256 the same
# way. Its Linux assets are `linux` for amd64 and `linux-arm64`, and the
# archive holds the bare binary.
RUN set -eux; \
    case "${TARGETARCH}" in \
      amd64) PACK_SHA="${PACK_SHA_AMD64}";  PACK_ASSET=linux ;; \
      arm64) PACK_SHA="${PACK_SHA_ARM64}";  PACK_ASSET=linux-arm64 ;; \
      *) echo "unsupported TARGETARCH: ${TARGETARCH}" >&2; exit 1 ;; \
    esac; \
    curl -fsSL "https://github.com/buildpacks/pack/releases/download/v${PACK_VERSION}/pack-v${PACK_VERSION}-${PACK_ASSET}.tgz" -o /tmp/pack.tgz; \
    echo "${PACK_SHA}  /tmp/pack.tgz" > /tmp/pack.tgz.sha256; \
    sha256sum -c /tmp/pack.tgz.sha256; \
    tar -xzf /tmp/pack.tgz -C /usr/local/bin pack; \
    chmod +x /usr/local/bin/pack; \
    pack --version

COPY --from=builder /build/target/release/oxploy /usr/local/bin/oxploy
COPY core/entrypoint.sh /usr/local/bin/entrypoint.sh
RUN chmod +x /usr/local/bin/entrypoint.sh
COPY --from=admin-builder /build/dist /usr/local/share/oxploy/admin

RUN mkdir -p /var/lib/oxploy /etc/oxploy/traefik/dynamic /etc/oxploy/caddy/sites

EXPOSE 3000

# Container health: the public liveness endpoint (carries the server version).
HEALTHCHECK --interval=30s --timeout=5s --start-period=60s --retries=5 \
    CMD curl -fs http://localhost:3000/api/v1/health || exit 1

# tini reaps HEALTHCHECK child processes that the entrypoint (as PID 1) would
# otherwise leave defunct.
ENTRYPOINT ["/usr/bin/tini", "--", "entrypoint.sh"]
