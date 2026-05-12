#!/usr/bin/env bash
#
# Oxploy single-command installer.
#
# Usage:
#   curl -fsSL https://oxploy.com/install.sh | bash
#   # or with custom secret:
#   curl -fsSL https://oxploy.com/install.sh | bash -s -- --secret my-secret-key
#
set -euo pipefail

RED='\033[0;31m'
GREEN='\033[0;32m'
YELLOW='\033[1;33m'
NC='\033[0m'

info()  { echo -e "${GREEN}[INFO]${NC} $*"; }
warn()  { echo -e "${YELLOW}[WARN]${NC} $*"; }
error() { echo -e "${RED}[ERROR]${NC} $*" >&2; exit 1; }

SECRET=""
DATA_DIR="/var/lib/oxploy"
PORT=3000

while [[ $# -gt 0 ]]; do
    case "$1" in
        --secret)   SECRET="$2"; shift 2 ;;
        --port)     PORT="$2"; shift 2 ;;
        --data-dir) DATA_DIR="$2"; shift 2 ;;
        --help)
            echo "Usage: install.sh [--secret SECRET] [--port PORT] [--data-dir DIR]"
            exit 0
            ;;
        *) error "Unknown option: $1" ;;
    esac
done

# Check Docker
if ! command -v docker &>/dev/null; then
    error "Docker is not installed. Install it first: https://docs.docker.com/get-docker/"
fi

if ! docker info &>/dev/null; then
    error "Docker daemon is not running. Start it and try again."
fi

# Check docker compose
if ! docker compose version &>/dev/null; then
    error "Docker Compose v2 is not available. Update Docker or install the compose plugin."
fi

# Generate secret if not provided
if [[ -z "$SECRET" ]]; then
    SECRET=$(openssl rand -hex 32 2>/dev/null || head -c 32 /dev/urandom | xxd -p)
    info "Generated random session secret"
fi

# Create directories
sudo mkdir -p "$DATA_DIR" /etc/oxploy/traefik/dynamic
info "Created data directories"

# Write docker-compose.yml
COMPOSE_FILE="/etc/oxploy/docker-compose.yml"

cat > "$COMPOSE_FILE" <<'COMPOSE'
services:
  oxploy:
    image: ghcr.io/hmziqrs/oxploy:latest
    container_name: oxploy
    restart: unless-stopped
    depends_on:
      postgres:
        condition: service_healthy
    environment:
      - DATABASE_URL=postgresql://oxploy:oxploy@postgres:5432/oxploy
      - OXPLOY_SECRET=${OXPLOY_SECRET}
    volumes:
      - oxploy-data:/var/lib/oxploy
      - /var/run/docker.sock:/var/run/docker.sock
    ports:
      - "${OXPLOY_PORT:-3000}:3000"
    networks:
      - oxploy

  postgres:
    image: postgres:16-alpine
    container_name: oxploy-postgres
    restart: unless-stopped
    environment:
      POSTGRES_USER: oxploy
      POSTGRES_PASSWORD: oxploy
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
  oxploy-pgdata:

networks:
  oxploy:
    driver: bridge
COMPOSE

info "Wrote compose file to $COMPOSE_FILE"

# Pull and start
OXPLOY_SECRET="$SECRET" OXPLOY_PORT="$PORT" docker compose -f "$COMPOSE_FILE" up -d

info "Oxploy is starting..."
info "  URL:    http://localhost:$PORT"
info "  Secret: ${SECRET:0:8}..."
info ""
info "Run 'docker compose -f $COMPOSE_FILE logs -f oxploy' to watch startup logs."
