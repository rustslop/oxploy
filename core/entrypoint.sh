#!/bin/sh
set -e

echo "Running database migrations..."
oxploy migrate

echo "Starting Oxploy server..."
exec oxploy serve "$@"
