#!/usr/bin/env bash
set -euo pipefail

REPO_DIR="${OXPLOY_REPO_DIR:-/opt/oxploy}"
REPO_URL="https://github.com/hmziqrs/oxploy.git"

check_prerequisites() {
    local missing=()

    if ! command -v docker &>/dev/null; then
        missing+=("docker")
    fi

    if ! docker compose version &>/dev/null; then
        missing+=("docker compose")
    fi

    if [ ${#missing[@]} -gt 0 ]; then
        echo "Error: missing prerequisites: ${missing[*]}"
        echo "Install Docker Desktop or Docker Engine + Docker Compose plugin first."
        exit 1
    fi
}

clone_or_pull() {
    if [ -d "$REPO_DIR/.git" ]; then
        echo "Updating existing installation..."
        git -C "$REPO_DIR" pull --ff-only
    else
        echo "Cloning repository to $REPO_DIR..."
        git clone "$REPO_URL" "$REPO_DIR"
    fi
}

generate_secret() {
    if [ -z "${OXPLOY_SECRET:-}" ]; then
        export OXPLOY_SECRET
        OXPLOY_SECRET="$(openssl rand -hex 32)"
        echo "Generated OXPLOY_SECRET (set OXPLOY_SECRET env var to persist it)."
    fi
}

wait_for_postgres() {
    echo "Waiting for PostgreSQL to be healthy..."
    local retries=60
    until docker compose -f "$REPO_DIR/docker-compose.yml" exec -T postgres pg_isready -U oxploy &>/dev/null; do
        retries=$((retries - 1))
        if [ "$retries" -le 0 ]; then
            echo "Error: PostgreSQL did not become healthy in time."
            exit 1
        fi
        sleep 1
    done
}

prompt_admin() {
    if [ -n "${OXPLOY_ADMIN_EMAIL:-}" ]; then
        EMAIL="$OXPLOY_ADMIN_EMAIL"
    else
        read -rp "Enter admin email: " EMAIL
    fi

    if [ -z "$EMAIL" ]; then
        echo "Error: admin email is required."
        exit 1
    fi

    if [ -n "${OXPLOY_ADMIN_PASSWORD:-}" ]; then
        PASSWORD="$OXPLOY_ADMIN_PASSWORD"
    else
        read -rsp "Enter admin password: " PASSWORD
        echo
        read -rsp "Confirm admin password: " PASSWORD_CONFIRM
        echo
        if [ "$PASSWORD" != "$PASSWORD_CONFIRM" ]; then
            echo "Error: passwords do not match."
            exit 1
        fi
    fi

    if [ -z "$PASSWORD" ]; then
        echo "Error: admin password is required."
        exit 1
    fi
}

main() {
    check_prerequisites
    clone_or_pull
    generate_secret

    echo "Starting Oxploy..."
    docker compose -f "$REPO_DIR/docker-compose.yml" up -d --build

    wait_for_postgres

    echo "Running database migrations..."
    docker compose -f "$REPO_DIR/docker-compose.yml" exec -T oxploy oxploy migrate

    prompt_admin

    echo "Creating admin user..."
    docker compose -f "$REPO_DIR/docker-compose.yml" exec -T oxploy \
        oxploy setup-admin --email "$EMAIL" --password "$PASSWORD"

    HOST="${OXPLOY_HOST:-localhost}"
    echo ""
    echo "Oxploy is running at http://$HOST"
    echo "Traefik dashboard at http://$HOST:8080"
}

main "$@"
