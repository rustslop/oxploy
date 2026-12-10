#!/usr/bin/env bash
#
# Oxploy single-command installer.
#
# Usage:
#   curl -fsSL https://oxploy.com/install.sh | bash
#   # or with custom options:
#   curl -fsSL https://oxploy.com/install.sh | bash -s -- --secret my-secret-key --port 3000
#
set -euo pipefail

BOLD='\033[1m'
RED='\033[0;31m'
GREEN='\033[0;32m'
YELLOW='\033[0;33m'
NC='\033[0m'

info()  { echo -e "${GREEN}[info]${NC}  $*"; }
warn()  { echo -e "${YELLOW}[warn]${NC}  $*"; }
error() { echo -e "${RED}[error]${NC} $*" >&2; exit 1; }

SECRET=""
PORT=3000
IMAGE="${OXPLOY_IMAGE:-ghcr.io/hmziqrs/oxploy:latest}"

while [[ $# -gt 0 ]]; do
    case "$1" in
        --secret)   SECRET="$2"; shift 2 ;;
        --port)     PORT="$2"; shift 2 ;;
        --image)    IMAGE="$2"; shift 2 ;;
        --help)
            echo "Usage: install.sh [--secret SECRET] [--port PORT] [--image IMAGE]"
            exit 0
            ;;
        *) error "Unknown option: $1" ;;
    esac
done

echo ""
info "Oxploy Installer"
echo ""

# Check Docker
if ! command -v docker &>/dev/null; then
    error "Docker is not installed. Install it first: https://docs.docker.com/get-docker/"
fi

if ! docker info &>/dev/null; then
    error "Docker daemon is not running. Start it and try again."
fi
info "Docker is available"

# Check docker compose
if ! docker compose version &>/dev/null; then
    error "Docker Compose v2 is not available. Update Docker or install the compose plugin."
fi
info "Docker Compose is available"

# Generate secrets
generate_secret() {
    openssl rand -hex 32 2>/dev/null || head -c 32 /dev/urandom | xxd -p -c 64
}

if [[ -z "$SECRET" ]]; then
    SECRET=$(generate_secret)
    info "Generated random session secret"
fi

POSTGRES_PASSWORD=$(generate_secret)

# Create directories
sudo mkdir -p /etc/oxploy/traefik/dynamic /var/lib/oxploy
info "Created data directories"

# Write docker-compose.yml
COMPOSE_FILE="/etc/oxploy/docker-compose.yml"

cat > "$COMPOSE_FILE" <<COMPOSE
services:
  oxploy:
    image: ${IMAGE}
    container_name: oxploy
    restart: unless-stopped
    depends_on:
      postgres:
        condition: service_healthy
    environment:
      - DATABASE_URL=postgresql://oxploy:${POSTGRES_PASSWORD}@postgres:5432/oxploy
      - OXPLOY_SECRET=${SECRET}
    volumes:
      - oxploy-data:/var/lib/oxploy
      - oxploy-config:/etc/oxploy
      - /var/run/docker.sock:/var/run/docker.sock
    ports:
      - "${PORT}:3000"
    networks:
      - oxploy

  postgres:
    image: postgres:16-alpine
    container_name: oxploy-postgres
    restart: unless-stopped
    environment:
      POSTGRES_USER: oxploy
      POSTGRES_PASSWORD: ${POSTGRES_PASSWORD}
      POSTGRES_DB: oxploy
    volumes:
      - oxploy-pgdata:/var/lib/postgresql/data
    healthcheck:
      test: ["CMD-SHELL", "pg_isready -U oxploy"]
      interval: 5s
      timeout: 5s
      retries: 10
    networks:
      - oxploy

volumes:
  oxploy-data:
  oxploy-config:
  oxploy-pgdata:

networks:
  oxploy:
    driver: bridge
COMPOSE

info "Wrote compose file to $COMPOSE_FILE"

# Pull and start
info "Pulling Oxploy image: $IMAGE"
docker compose -f "$COMPOSE_FILE" pull 2>&1 | tail -1

info "Starting services..."
docker compose -f "$COMPOSE_FILE" up -d

# Wait for health
info "Waiting for Oxploy to become healthy..."
retries=30
until docker exec oxploy curl -sf http://localhost:3000/api/v1/health > /dev/null 2>&1; do
    retries=$((retries - 1))
    if [ "$retries" -le 0 ]; then
        warn "Oxploy did not become healthy in time."
        warn "Check logs with: docker compose -f $COMPOSE_FILE logs -f"
        exit 1
    fi
    sleep 2
done

echo ""
info "Oxploy is running!"
echo ""
echo -e "  ${BOLD}URL:${NC}     http://localhost:${PORT}"
echo -e "  ${BOLD}Config:${NC}  $COMPOSE_FILE"
echo -e "  ${BOLD}Logs:${NC}    docker compose -f $COMPOSE_FILE logs -f"
echo ""
info "Open the URL in your browser to create your admin account."
echo ""
