FROM rust:1.88-bookworm AS builder

WORKDIR /build

COPY . .

RUN cargo build --release -p oxploy-cli

FROM debian:bookworm-slim

LABEL org.opencontainers.image.title="Oxploy" \
      org.opencontainers.image.description="Docker deployment platform" \
      org.opencontainers.image.source="https://github.com/hmziqrs/oxploy"

RUN apt-get update \
    && apt-get install -y --no-install-recommends ca-certificates \
    && rm -rf /var/lib/apt/lists/*

COPY --from=builder /build/target/release/oxploy /usr/local/bin/oxploy
COPY --from=builder /build/entrypoint.sh /usr/local/bin/entrypoint.sh

# Create admin SPA directory (will be populated via volume mount or CI)
RUN mkdir -p /usr/local/share/oxploy/admin

EXPOSE 3000

ENTRYPOINT ["entrypoint.sh"]
