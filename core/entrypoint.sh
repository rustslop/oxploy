#!/bin/bash
set -e

# Wait for Postgres to be ready
echo "Waiting for database..."
HOST="${PGHOST:-postgres}"
PORT="${PGPORT:-5432}"

# Parse from DATABASE_URL if available
if [ -n "$DATABASE_URL" ]; then
    HOST=$(echo "$DATABASE_URL" | sed -n 's|.*@\([^:/]*\).*|\1|p')
    PORT=$(echo "$DATABASE_URL" | sed -n 's|.*:\([0-9]*\)/.*|\1|p')
    PORT="${PORT:-5432}"
fi

retries=60
until timeout 2 bash -c "echo > /dev/tcp/$HOST/$PORT" 2>/dev/null; do
    retries=$((retries - 1))
    if [ "$retries" -le 0 ]; then
        echo "ERROR: Database did not become ready in time."
        exit 1
    fi
    echo "  Database not ready yet, retrying in 2s..."
    sleep 2
done
echo "Database is ready."

# Run migrations
echo "Running database migrations..."
oxploy migrate

# Start server
echo "Starting Oxploy server..."
exec oxploy serve "$@"
