# Oxploy development commands

# The cargo every recipe runs. Set CARGO to use another one: a wrapper, or
# `cargo +nightly`. The toolchain itself is pinned in core/rust-toolchain.toml.
cargo := env("CARGO", "cargo")
# Run all dev servers
dev:
    #!/usr/bin/env bash
    set -m
    (cd website && bun run dev) &
    (cd core && {{cargo}} run -p oxploy-cli -- serve --no-setup) &
    cd admin && bun run dev

# Run specific components
dev-website:
    cd website && bun run dev

dev-core:
    cd core && {{cargo}} run -p oxploy-cli -- serve

dev-admin:
    cd admin && bun run dev

# Dev with docker-compose (Postgres + Oxploy container)
dev-docker:
    docker compose -f docker-compose.dev.yml up --build

# Provision infrastructure (Docker Swarm + Traefik/Caddy + Postgres)
setup proxy="traefik":
    cd core && {{cargo}} run -p oxploy-cli -- setup --proxy {{proxy}}

# Initial admin setup
setup-admin:
    cd core && {{cargo}} run -p oxploy-cli -- setup-admin

# Install all dependencies
install:
    cd admin && bun install
    cd website && bun install

# Build all
build: build-admin build-core build-website

build-admin:
    cd admin && bun run build

build-core:
    cd core && {{cargo}} build --release

build-website:
    cd website && bun run build

# Tests
test: test-core test-admin

test-core:
    cd core && {{cargo}} test --workspace

test-admin:
    cd admin && bun run test

# Measure the panel's idle cost and the 100-application listing (P18.S03).
# Needs a Postgres the bench may write to; OXPLOY_BENCH_DATABASE_URL names it.
# The soak run (P18.S04): deploys, backups and restores while the panel and
# node B are killed at random. Minutes from OXPLOY_E2E_SOAK_MINUTES (default
# 30 in the scenario; 1440 is the plan's 24 hours).
soak:
    just e2e soak

bench:
    #!/usr/bin/env bash
    set -euo pipefail
    (cd core && {{cargo}} build -p oxploy-cli)
    target="$(cd core && {{cargo}} metadata --format-version 1 --no-deps | sed -n 's/.*"target_directory":"\([^"]*\)".*/\1/p')"
    if [ -z "$target" ]; then echo "bench: cannot find cargo's target directory" >&2; exit 2; fi
    OXPLOY_BIN="$target/debug/oxploy" python3 scripts/bench.py

# The clients of the OpenAPI document the panel builds from its handlers: the
# TypeScript types of the admin (P16.S02) and the Rust client of the CLI
# (P16.S07). CI runs this and fails when either file changes, so commit what
# it prints with the change that caused it. The Rust client goes through
# rustfmt, of the toolchain core/rust-toolchain.toml pins, so that the file
# is what `cargo fmt --check` wants. A file is replaced only when its command
# succeeded.
gen-api:
    #!/usr/bin/env bash
    set -euo pipefail
    tmp="$(mktemp)"
    trap 'rm -f "$tmp"' EXIT
    (cd core && {{cargo}} run -q -p oxploy-cli -- openapi --typescript) > "$tmp"
    mv "$tmp" admin/src/lib/api/generated.ts
    (cd core && {{cargo}} run -q -p oxploy-cli -- openapi --rust | rustfmt --edition 2024) > "$tmp"
    mv "$tmp" core/crates/oxploy-cli/src/client/generated.rs

# End-to-end scenarios on a throwaway Docker-in-Docker host (P01.S02).
#   just e2e              every scenario
#   just e2e smoke        only the named ones
#   just e2e --stack      one clean environment, kept up for the browser suite
#                         of admin/ (P01.S05): what `bunx playwright test` starts
# OXPLOY_BIN tests that binary instead of building oxploy-cli.
# OXPLOY_E2E_SSH runs the scenarios on another machine: a command prefix that
# runs what follows over SSH, for a Docker host that is not this one. The
# runner's own OXPLOY_E2E_* settings are passed on to it.
e2e *scenarios:
    #!/usr/bin/env bash
    set -euo pipefail
    # `just` gives a shebang recipe its arguments through interpolation alone, so they are read as written here.
    case " {{scenarios}} " in
        *" --stack "*) stack=1 ;;
        *) stack=0 ;;
    esac
    if [ "$stack" = 1 ]; then
        # The stack's server serves the admin SPA to the browser suite, so the SPA is built and the server is told where.
        (cd admin && bun run build)
        export OXPLOY_E2E_ADMIN_DIR="$PWD/admin/dist"
    fi
    if [ -z "${OXPLOY_BIN:-}" ]; then
        (cd core && {{cargo}} build -p oxploy-cli -p oxploy-e2e -p oxploy-agent)
        build_cli=1
    else
        (cd core && {{cargo}} build -p oxploy-e2e -p oxploy-agent)
        build_cli=0
    fi
    target="$(cd core && {{cargo}} metadata --format-version 1 --no-deps | sed -n 's/.*"target_directory":"\([^"]*\)".*/\1/p')"
    if [ -z "$target" ]; then
        echo "e2e: cannot find cargo's target directory" >&2
        exit 2
    fi
    runner="$target/debug/oxploy-e2e"
    if [ "$build_cli" = 1 ]; then
        OXPLOY_BIN="$target/debug/oxploy"
    fi
    if [ -n "${OXPLOY_E2E_SSH:-}" ]; then
        # The runner's own settings travel with it, so a run over there is configured like one here.
        settings=" "
        quote="'"
        for name in OXPLOY_E2E_WORK_ROOT OXPLOY_E2E_KEEP_WORK_DIR OXPLOY_E2E_IMAGE_DIND OXPLOY_E2E_IMAGE_POSTGRES OXPLOY_E2E_IMAGE_S3 OXPLOY_E2E_ADMIN_DIR OXPLOY_E2E_BIND OXPLOY_E2E_PROXY OXPLOY_E2E_RUNTIME OXPLOY_E2E_SOAK_MINUTES; do
            if [ -n "${!name+x}" ]; then
                case "${!name}" in *"$quote"*) echo "e2e: $name must not contain a single quote" >&2; exit 2 ;; esac
                settings="$settings $name='${!name}'"
            fi
        done
        # Both binaries go to the same path over there, through a pipe: any ssh command prefix works, and no scp or rsync is needed.
        agent_bin="$(dirname "$OXPLOY_BIN")/oxploy-agent"
        bins=("$OXPLOY_BIN" "$runner")
        if [ -f "$agent_bin" ]; then bins+=("$agent_bin"); fi
        for bin in "${bins[@]}"; do
            dir="$(dirname "$bin")"
            $OXPLOY_E2E_SSH "mkdir -p '$dir' && cat > '$bin.new' && chmod +x '$bin.new' && mv -f '$bin.new' '$bin'" < "$bin"
        done
        if [ "$stack" = 1 ]; then
            dir="$(dirname "$OXPLOY_E2E_ADMIN_DIR")"
            name="$(basename "$OXPLOY_E2E_ADMIN_DIR")"
            tar -C "$dir" -c "$name" | $OXPLOY_E2E_SSH "rm -rf '$OXPLOY_E2E_ADMIN_DIR' && mkdir -p '$dir' && tar -C '$dir' -x"
            fifo_dir="$(mktemp -d)"
            trap 'rm -rf "$fifo_dir"' EXIT
            fifo="$fifo_dir/in"
            mkfifo "$fifo"
            exec 3<>"$fifo"
            exec 4>"$fifo"
            exec 5<"$fifo"
            exec 3>&-
            rm -rf "$fifo_dir"
            stopped=0
            feeder_pid=""
            stop_remote() {
                stopped=1
                if [ -n "$feeder_pid" ]; then
                    kill "$feeder_pid" 2>/dev/null || true
                fi
            }
            trap stop_remote TERM INT
            exec 6<&0
            cat <&6 >&4 2>/dev/null 4>&- 5>&- 6<&- &
            feeder_pid=$!
            exec 4>&- 6<&-
            if [ "$stopped" = 1 ]; then
                kill "$feeder_pid" 2>/dev/null || true
            fi
            set -m
            $OXPLOY_E2E_SSH "env$settings OXPLOY_BIN='$OXPLOY_BIN' '$runner' {{scenarios}}" <&5 5>&- &
            ssh_pid=$!
            set +m
            exec 5>&-
            status=0
            while true; do
                set +e
                wait "$ssh_pid"
                status=$?
                set -e
                if ! kill -0 "$ssh_pid" 2>/dev/null; then
                    break
                fi
            done
            kill "$feeder_pid" 2>/dev/null || true
            wait "$feeder_pid" 2>/dev/null || true
            exit "$status"
        fi
        exec $OXPLOY_E2E_SSH "env$settings OXPLOY_BIN='$OXPLOY_BIN' '$runner' {{scenarios}}"
    fi
    OXPLOY_BIN="$OXPLOY_BIN" exec "$runner" {{scenarios}}

# Code quality
check:
    cd core && {{cargo}} clippy --workspace --all-targets -- -D warnings
    cd core && {{cargo}} fmt --check
    cd admin && bun run check

fmt:
    cd core && {{cargo}} fmt

# Database migrations
mup:
    cd core && sea-orm-cli migrate up

mdown:
    cd core && sea-orm-cli migrate down

# Deploy website to Cloudflare
deploy-website:
    cd website && bun run deploy
