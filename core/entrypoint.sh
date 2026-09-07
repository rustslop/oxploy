#!/bin/bash
set -e

DATA_DIR="${OXPLOY_DATA_DIR:-/etc/oxploy}"
PROXY="${OXPLOY_PROXY:-traefik}"

# Skip infrastructure setup if --no-setup is passed (for docker-compose dev)
SKIP_SETUP=false
for arg in "$@"; do
    if [ "$arg" = "--no-setup" ]; then
        SKIP_SETUP=true
    fi
done

# On first boot, run full infrastructure setup
if [ "$SKIP_SETUP" = "false" ] && [ ! -f "$DATA_DIR/.setup-complete" ]; then
    echo "First boot detected. Running infrastructure setup..."
    oxploy setup --proxy "$PROXY" --data-dir "$DATA_DIR"
fi

# Wait for Postgres
echo "Waiting for database..."
HOST="${PGHOST:-oxploy-postgres}"
PORT="${PGPORT:-5432}"

# Parse from DATABASE_URL if available
if [ -n "$DATABASE_URL" ]; then
    HOST=$(echo "$DATABASE_URL" | sed -n 's|.*@\([^:/]*\).*|\1|p')
    PORT=$(echo "$DATABASE_URL" | sed -n 's|.*:\([0-9]*\)/.*|\1|p')
    PORT="${PORT:-5432}"
fi

# Total wait budget and poll interval (documented env surface)
WAIT_TIMEOUT="${POSTGRES_WAIT_TIMEOUT:-60}"
WAIT_RETRY="${POSTGRES_WAIT_RETRY:-2}"
retries=$((WAIT_TIMEOUT / WAIT_RETRY))
[ "$retries" -lt 1 ] && retries=1

until timeout 2 bash -c "echo > /dev/tcp/$HOST/$PORT" 2>/dev/null; do
    retries=$((retries - 1))
    if [ "$retries" -le 0 ]; then
        echo "ERROR: Database did not become ready in ${WAIT_TIMEOUT}s."
        exit 1
    fi
    echo "  Database not ready yet, retrying in ${WAIT_RETRY}s..."
    sleep "$WAIT_RETRY"
done
echo "Database is ready."

# Run migrations
echo "Running database migrations..."
oxploy migrate --database-url "${DATABASE_URL:-postgres://oxploy:${OXPLOY_DB_PASSWORD:-oxploy}@${HOST}:${PORT}/oxploy}"

# Start server
echo "Starting Oxploy server..."
exec oxploy serve \
    --data-dir "$DATA_DIR" \
    --database-url "${DATABASE_URL:-postgres://oxploy:${OXPLOY_DB_PASSWORD:-oxploy}@${HOST}:${PORT}/oxploy}" \
    "$@"
