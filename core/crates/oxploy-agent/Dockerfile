# The image of oxploy-agent (OBS-007, P12.S01): one statically linked binary
# on a base with nothing else.
#
# The build context is core/, the root of the workspace, because the agent is
# a member of it and reads the wire types from oxploy-domain:
#
#   docker build -f crates/oxploy-agent/Dockerfile -t oxploy-agent .
#
# The rust image on Alpine builds for *-linux-musl, so the binary it makes is
# statically linked: it runs from any base and on any glibc or musl host.
# The build runs on the platform it builds for, so the same file serves
# amd64 and arm64 with no cross toolchain.
#
# The panel starts this image with OXPLOY_AGENT_IMAGE naming another one, as a
# test bed does with an image it built here.

FROM rust:1.100.0-alpine AS builder

WORKDIR /build

# Everything the workspace declares, so that cargo can load it: the agent
# pulls in oxploy-domain, and the lock file covers the whole workspace.
COPY . .

# A small binary: one codegen unit, everything inlined across crates, and no
# symbols or debug info. `--locked` keeps the versions Cargo.lock pins.
RUN cargo build --release --locked -p oxploy-agent \
        --config 'profile.release.lto="fat"' \
        --config profile.release.codegen-units=1 \
        --config profile.release.panic='"abort"' \
        --config profile.release.strip='"symbols"' \
        --config profile.release.opt-level='"s"' \
    && test -x target/release/oxploy-agent

FROM gcr.io/distroless/static-debian12:latest

LABEL org.opencontainers.image.title="oxploy-agent" \
      org.opencontainers.image.description="The metrics agent of Oxploy" \
      org.opencontainers.image.source="https://github.com/hmziqrs/oxploy"

COPY --from=builder /build/target/release/oxploy-agent /usr/local/bin/oxploy-agent

# Where the agent keeps what it read until the panel has taken it. The panel
# mounts a named volume here, so a reading outlives a replacement of the agent.
VOLUME ["/var/lib/oxploy-agent"]

ENTRYPOINT ["/usr/local/bin/oxploy-agent"]
