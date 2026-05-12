#!/bin/sh
set -e

# Wait for Postgres to be ready
echo "Waiting for database..."
until curl -sf http://localhost:3000/health 2>/dev/null || \
      pg_isready -h "${PGHOST:-postgres}" -p "${PGPORT:-5432}" -U "${PGUSER:-oxploy}" 2>/dev/null || \
      timeout 2 sh -c "echo > /dev/tcp/${PGHOST:-postgres}/${PGPORT:-5432}" 2>/dev/null; do
    # Try connecting via the DATABASE_URL
    if [ -n "$DATABASE_URL" ]; then
        HOST=$(echo "$DATABASE_URL" | sed -n 's|.*@\([^:/]*\).*|\1|p')
        PORT=$(echo "$DATABASE_URL" | sed -n 's|.*:\([0-9]*\)/.*|\1|p')
        if timeout 2 sh -c "echo > /dev/tcp/$HOST/${PORT:-5432}" 2>/dev/null; then
            break
        fi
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
