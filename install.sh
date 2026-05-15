#!/usr/bin/env bash
# Oxploy Installation Script
#
# Usage:
#   curl -fsSL https://oxploy.com/install.sh | bash
#
# Or with docker compose:
#   git clone https://github.com/hmziqrs/oxploy.git
#   cd oxploy
#   ./install.sh
#
set -euo pipefail

BOLD='\033[1m'
GREEN='\033[0;32m'
YELLOW='\033[0;33m'
RED='\033[0;31m'
NC='\033[0m'

info()  { echo -e "${GREEN}[INFO]${NC} $*"; }
warn()  { echo -e "${YELLOW}[WARN]${NC} $*"; }
error() { echo -e "${RED}[ERROR]${NC} $*"; exit 1; }

echo -e "${BOLD}Oxploy Installer${NC}"
echo ""

# ── Preflight checks ────────────────────────────────────────────────────

command -v docker >/dev/null 2>&1 || error "Docker is not installed. Install it first: https://docs.docker.com/get-docker/"

if ! docker info >/dev/null 2>&1; then
    error "Docker daemon is not running. Start Docker first."
fi

# ── Detect installation mode ────────────────────────────────────────────

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
if [ -f "$SCRIPT_DIR/docker-compose.yml" ]; then
    # Running from a git clone — use docker compose
    info "Detected local installation (docker compose)"
    MODE="compose"
else
    # Running standalone — use single container
    info "Using standalone container mode"
    MODE="standalone"
fi

# ── Configuration ───────────────────────────────────────────────────────

OXPLOY_IMAGE="${OXPLOY_IMAGE:-ghcr.io/hmziqrs/oxploy:latest}"
OXPLOY_PORT="${OXPLOY_PORT:-3000}"
OXPLOY_SECRET="${OXPLOY_SECRET:-$(openssl rand -hex 32 2>/dev/null || head -c 64 /dev/urandom | xxd -p -c 64)}"
PG_PASSWORD="${PG_PASSWORD:-$(openssl rand -hex 16 2>/dev/null || head -c 32 /dev/urandom | xxd -p -c 32)}"
DATA_DIR="${OXPLOY_DATA_DIR:-/etc/oxploy}"
VOLUME_DIR="${OXPLOY_VOLUME_DIR:-/var/lib/oxploy}"

# ── Docker Compose mode ─────────────────────────────────────────────────

install_compose() {
    cd "$SCRIPT_DIR"

    # Generate secret
    if [ -z "${OXPLOY_SECRET:-}" ]; then
        export OXPLOY_SECRET
        OXPLOY_SECRET="$(openssl rand -hex 32)"
    fi

    info "Building and starting services..."
    docker compose up -d --build

    info "Waiting for PostgreSQL..."
    local retries=60
    until docker compose exec -T postgres pg_isready -U oxploy >/dev/null 2>&1; do
        retries=$((retries - 1))
        if [ "$retries" -le 0 ]; then
            error "PostgreSQL did not become healthy in time."
        fi
        sleep 2
    done

    info "Running migrations..."
    docker compose exec -T oxploy oxploy migrate

    echo ""
    echo -e "${BOLD}Oxploy is running!${NC}"
    echo ""
    echo "  URL:    http://localhost:${OXPLOY_PORT}"
    echo "  Secret: \${OXPLOY_SECRET} (save this!)"
    echo ""
    echo "Open the URL to create your admin account."
}

# ── Standalone mode ─────────────────────────────────────────────────────

install_standalone() {
    # Create directories
    info "Creating data directories..."
    sudo mkdir -p "$DATA_DIR/traefik/dynamic"
    sudo mkdir -p "$VOLUME_DIR"

    # Initialize Swarm
    if ! docker info 2>/dev/null | grep -q "Swarm: active"; then
        info "Initializing Docker Swarm..."
        docker swarm init --advertise-addr 127.0.0.1 2>/dev/null || true
    fi

    # Create network
    if ! docker network ls --format '{{.Name}}' | grep -q '^oxploy-network$'; then
        info "Creating oxploy-network..."
        docker network create --driver overlay --attachable oxploy-network >/dev/null
    fi

    # Start Postgres
    if ! docker service ls --format '{{.Name}}' | grep -q '^oxploy-postgres$'; then
        info "Starting PostgreSQL..."
        docker service create \
            --name oxploy-postgres \
            --network oxploy-network \
            --env POSTGRES_USER=oxploy \
            --env "POSTGRES_PASSWORD=$PG_PASSWORD" \
            --env POSTGRES_DB=oxploy \
            --mount type=volume,source=oxploy-pgdata,target=/var/lib/postgresql/data \
            postgres:16-alpine >/dev/null

        info "Waiting for PostgreSQL..."
        for i in $(seq 1 30); do
            local cid
            cid=$(docker ps -q --filter name=oxploy-postgres 2>/dev/null | head -1)
            if [ -n "$cid" ] && docker exec "$cid" pg_isready -U oxploy >/dev/null 2>&1; then
                break
            fi
            sleep 2
        done
    fi

    # Pull image
    info "Pulling Oxploy image..."
    docker pull "$OXPLOY_IMAGE" 2>/dev/null || warn "Could not pull image."

    # Remove existing container
    if docker ps -a --format '{{.Names}}' | grep -q '^oxploy$'; then
        info "Removing existing container..."
        docker stop oxploy 2>/dev/null || true
        docker rm oxploy 2>/dev/null || true
    fi

    # Start Oxploy
    info "Starting Oxploy..."
    docker run -d \
        --name oxploy \
        --restart unless-stopped \
        --network oxploy-network \
        --env "DATABASE_URL=postgresql://oxploy:${PG_PASSWORD}@oxploy-postgres:5432/oxploy" \
        --env "OXPLOY_SECRET=$OXPLOY_SECRET" \
        --volume /var/run/docker.sock:/var/run/docker.sock \
        --volume "$VOLUME_DIR:/var/lib/oxploy" \
        --volume "$DATA_DIR:/etc/oxploy" \
        --publish "$OXPLOY_PORT:3000" \
        "$OXPLOY_IMAGE" >/dev/null

    echo ""
    echo -e "${BOLD}Oxploy is running!${NC}"
    echo ""
    echo "  URL:      http://localhost:$OXPLOY_PORT"
    echo "  Database: postgresql://oxploy:${PG_PASSWORD}@oxploy-postgres:5432/oxploy"
    echo "  Data:     $VOLUME_DIR"
    echo "  Config:   $DATA_DIR"
    echo ""
    echo "Open the URL to create your admin account."
    echo ""
    echo "To stop:    docker stop oxploy"
    echo "To start:   docker start oxploy"
    echo "To view logs: docker logs -f oxploy"
}

# ── Run ──────────────────────────────────────────────────────────────────

if [ "$MODE" = "compose" ]; then
    install_compose
else
    install_standalone
fi
