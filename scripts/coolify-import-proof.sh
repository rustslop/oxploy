#!/usr/bin/env bash
# P18.S10 / REL-008 proof on GitHub native Docker (workflow_dispatch only):
# a real Coolify v4 stack (published coollabsio/coolify + postgres:15 +
# redis) seeded through its own API, then this branch's Oxploy panel
# (host binary, runner Docker daemon, Swarm like the bench job) previews
# and imports it with deploy=true. Asserts: preview lists the project,
# dockerimage app and Postgres without leaking env values or tokens;
# import creates them; the app deployment reaches done; the Postgres
# answers a write/read inside its container; the source's project/app/db
# lists are unchanged afterwards (the importer only ever GETs).
# See ci.yml job coolify-import-proof.
set -u
WT=$(cd "$(dirname "$0")/.." && pwd)
WORK=$(mktemp -d /tmp/coolify-import-proof.XXXXXX)
COOLIFY_PORT="${COOLIFY_PORT:-18000}"
OXPORT="${OXPORT:-18081}"
OXPG_PORT="${OXPG_PORT:-55433}"
COOLIFY_IMAGE="${COOLIFY_IMAGE:-coollabsio/coolify:latest}"
PASSN=0
FAILN=0
PANEL_PID=""
SWARM_INITED=0
echo "work dir: $WORK"
mkdir -p "$WORK/logs"
check() {
  if [ "$2" = "0" ]; then echo "PASS: $1"; PASSN=$((PASSN+1)); else echo "FAIL: $1 ($3)"; FAILN=$((FAILN+1)); fi
}
bail() {
  echo "BAIL: $1"
  FAILN=$((FAILN+1))
  dump_logs
  exit 1
}
need() {
  if [ "$2" != "0" ]; then bail "$1 ($3)"; fi
  echo "PASS: $1"; PASSN=$((PASSN+1))
}
dump_logs() {
  echo "== docker ps =="
  docker ps -a --format '{{.Names}} {{.Status}} {{.Image}}' 2>&1 | head -40
  echo "== coolify logs (tail 80) =="
  docker logs --tail 80 coolify 2>&1 | tail -80
  echo "== panel log (tail 60) =="
  tail -n 60 "$WORK/logs/panel.log" 2>/dev/null
  echo "== work files =="
  ls -la "$WORK" "$WORK/logs" 2>/dev/null
}
cleanup() {
  rc=$?
  if [ -n "$PANEL_PID" ]; then kill "$PANEL_PID" >/dev/null 2>&1; wait "$PANEL_PID" 2>/dev/null; fi
  if [ "${COOLIFY_KEEP:-0}" != "1" ]; then
    docker compose -p coolifyproof -f "$WORK/coolify-compose.yml" down -v --timeout 10 >/dev/null 2>&1
    docker rm -f oxploy-proof-pg >/dev/null 2>&1
    if [ "$SWARM_INITED" = "1" ]; then
      docker swarm leave --force >/dev/null 2>&1
    fi
    docker network rm oxploy-network >/dev/null 2>&1
  fi
  echo "RESULT: pass=$PASSN fail=$FAILN (script exit follows)"
  if [ "$FAILN" != "0" ]; then rc=1; fi
  echo "logs kept at $WORK"
  exit "$rc"
}
trap cleanup EXIT
D() { docker "$@"; }

echo "== preflight =="
free -m | head -3
df -h / | tail -1
docker version --format 'docker client/server: {{.Client.Version}} / {{.Server.Version}}'
docker compose version
BIN="${OXPLOY_BIN:-$WT/core/target/debug/oxploy}"
[ -x "$BIN" ] && echo "panel binary: $BIN" || bail "panel binary missing at $BIN (build it first: cargo build -p oxploy-cli)" "missing"

echo "== secrets =="
python3 - "$WORK/secrets.env" <<'PYEOF'
import base64, secrets, string, sys
def randhex(n=16):
    return secrets.token_hex(n)
def rootpw():
    alphabet = string.ascii_letters + string.digits
    body = "".join(secrets.choice(alphabet) for _ in range(18))
    return "Cp9!" + body + "zZ7#"
vals = {
    "APP_ID": randhex(16),
    "APP_KEY": "base64:" + base64.b64encode(secrets.token_bytes(32)).decode(),
    "COOLIFY_DB_PASSWORD": randhex(16),
    "REDIS_PASSWORD": randhex(16),
    "PUSHER_SECRET": randhex(16),
    "ROOT_USER_PASSWORD": rootpw(),
    "OX_SECRET": randhex(32),
}
with open(sys.argv[1], "w") as fh:
    for k, v in vals.items():
        fh.write("%s=%s\n" % (k, v))
print("secrets written (values not printed)")
PYEOF
need "secrets generated" "$?" "python secret generation failed"
. "$WORK/secrets.env"

echo "== Coolify compose =="
# Coolify's ProductionSeeder creates storage/app/ssh/keys as www-data
# (uid 9999); the install script chowns /data/coolify/* to 9999 for the
# same reason (run 49450057346 died there, before RootUserSeeder). Bind
# mounts prepared and chowned here give the seeder a writable tree.
mkdir -p "$WORK/cdata/ssh/keys" "$WORK/cdata/ssh/mux" "$WORK/cdata/applications" "$WORK/cdata/databases" "$WORK/cdata/services" "$WORK/cdata/backups" "$WORK/cdata/images"
if sudo -n true 2>/dev/null; then sudo chown -R 9999:9999 "$WORK/cdata"; echo "cdata chowned to 9999"; else echo "no sudo: leaving cdata owned by $(id -un)"; fi
cat > "$WORK/coolify.env" <<EOF
APP_ID=$APP_ID
APP_NAME=Coolify
APP_KEY=$APP_KEY
APP_URL=http://127.0.0.1:$COOLIFY_PORT
DB_USERNAME=coolify
DB_PASSWORD=$COOLIFY_DB_PASSWORD
DB_DATABASE=coolify
DB_HOST=coolify-db
REDIS_HOST=coolify-redis
REDIS_PASSWORD=$REDIS_PASSWORD
PUSHER_APP_ID=coolify
PUSHER_APP_KEY=coolify
PUSHER_APP_SECRET=$PUSHER_SECRET
ROOT_USERNAME=RootUser
ROOT_USER_EMAIL=root@coolify-proof.test
ROOT_USER_PASSWORD=$ROOT_USER_PASSWORD
REGISTRY_URL=docker.io
EOF
cat > "$WORK/coolify-compose.yml" <<EOF
services:
  postgres:
    image: postgres:15-alpine
    container_name: coolify-db
    restart: "no"
    environment:
      POSTGRES_USER: coolify
      POSTGRES_PASSWORD: "$COOLIFY_DB_PASSWORD"
      POSTGRES_DB: coolify
    volumes:
      - db-data:/var/lib/postgresql/data
    healthcheck:
      test: ["CMD-SHELL", "pg_isready -U coolify -d coolify"]
      interval: 5s
      timeout: 3s
      retries: 20
    networks: [coolify]
  redis:
    image: redis:7-alpine
    container_name: coolify-redis
    restart: "no"
    command: ["redis-server", "--save", "20", "1", "--loglevel", "warning", "--requirepass", "$REDIS_PASSWORD"]
    volumes:
      - redis-data:/data
    healthcheck:
      test: ["CMD", "redis-cli", "-a", "$REDIS_PASSWORD", "--no-auth-warning", "ping"]
      interval: 5s
      timeout: 3s
      retries: 20
    networks: [coolify]
  coolify:
    image: $COOLIFY_IMAGE
    container_name: coolify
    restart: "no"
    extra_hosts:
      - "host.docker.internal:host-gateway"
    depends_on:
      postgres:
        condition: service_healthy
      redis:
        condition: service_healthy
    environment:
      APP_ENV: production
      PHP_MEMORY_LIMIT: 1024M
      PHP_FPM_PM_CONTROL: dynamic
      PHP_FPM_PM_START_SERVERS: "2"
      PHP_FPM_PM_MIN_SPARE_SERVERS: "1"
      PHP_FPM_PM_MAX_SPARE_SERVERS: "6"
      PUSHER_BACKEND_PORT: "6001"
    volumes:
      - type: bind
        source: $WORK/coolify.env
        target: /var/www/html/.env
        read_only: true
      - $WORK/cdata/ssh:/var/www/html/storage/app/ssh
      - $WORK/cdata/applications:/var/www/html/storage/app/applications
      - $WORK/cdata/databases:/var/www/html/storage/app/databases
      - $WORK/cdata/services:/var/www/html/storage/app/services
      - $WORK/cdata/backups:/var/www/html/storage/app/backups
      - $WORK/cdata/images:/var/www/html/storage/app/images
    ports:
      - "127.0.0.1:$COOLIFY_PORT:8080"
      - "127.0.0.1:16001:6001"
    networks: [coolify]
volumes:
  db-data:
  redis-data:
networks:
  coolify:
    name: coolify
    driver: bridge
EOF
D compose -p coolifyproof -f "$WORK/coolify-compose.yml" config >/dev/null 2>"$WORK/logs/compose-config.err"
need "coolify compose renders" "$?" "$(cat $WORK/logs/compose-config.err)"
D compose -p coolifyproof -f "$WORK/coolify-compose.yml" pull >"$WORK/logs/coolify-pull.log" 2>&1
need "coolify images pulled ($COOLIFY_IMAGE)" "$?" "$(tail -n 5 $WORK/logs/coolify-pull.log)"
D compose -p coolifyproof -f "$WORK/coolify-compose.yml" up -d >"$WORK/logs/coolify-up.log" 2>&1
need "coolify compose up" "$?" "$(tail -n 10 $WORK/logs/coolify-up.log)"
sleep 5
echo "dns from coolify container: $(D exec coolify getent hosts coolify-redis coolify-db 2>&1 | tr '\n' ' ')"

echo "== wait for Coolify HTTP readiness (up to ~15 min) =="
COOL_OK=0
COOL_CODE=""
n=0
while [ $n -lt 60 ]; do
  COOL_CODE=$(curl -sS -m 8 -o "$WORK/logs/health.json" -w "%{http_code}" "http://127.0.0.1:$COOLIFY_PORT/api/v1/health" 2>/dev/null || echo 000)
  if [ "$COOL_CODE" != "200" ]; then
    COOL_CODE2=$(curl -sS -m 8 -o "$WORK/logs/health.json" -w "%{http_code}" "http://127.0.0.1:$COOLIFY_PORT/api/health" 2>/dev/null || echo 000)
    if [ "$COOL_CODE2" = "200" ]; then COOL_CODE=200; fi
  fi
  if [ "$COOL_CODE" = "200" ]; then COOL_OK=1; break; fi
  if [ $((n % 6)) = 5 ]; then
    echo "still waiting ($n): health code=$COOL_CODE body=$(head -c 200 $WORK/logs/health.json 2>/dev/null)"
    docker logs --tail 15 coolify 2>&1 | tail -15
  fi
  n=$((n+1)); sleep 10
done
echo "coolify health: code=$COOL_CODE body=$(cat $WORK/logs/health.json 2>/dev/null | head -c 300)"
need "real Coolify answers /api/v1/health" "$((1-COOL_OK))" "code=$COOL_CODE; logs above"
D inspect coolify --format 'image={{.Config.Image}} created={{.Created}}' 2>&1 | tee "$WORK/logs/coolify-image.txt"
D exec coolify php -r 'echo "php ok\n";' >/dev/null 2>&1
check "coolify container php runs" "$?" "docker exec php failed"

echo "== mint API token inside Coolify (root user id 0) =="
cat > "$WORK/mint-token.php" <<'PHPEOF'
<?php
require '/var/www/html/vendor/autoload.php';
$app = require '/var/www/html/bootstrap/app.php';
$kernel = $app->make(Illuminate\Contracts\Console\Kernel::class);
$kernel->bootstrap();
// Production Coolify ships with is_api_enabled=false (403 "API is disabled.");
// a self-hoster enabling the API in Settings>Advanced lands the same row.
$settings = \App\Models\InstanceSettings::find(0);
if ($settings) { $settings->forceFill(['is_api_enabled' => true])->save(); }
$user = \App\Models\User::find(0);
if (! $user) { fwrite(STDERR, "no root user (id 0)\n"); exit(1); }
$abilities = ['root', 'read', 'write', 'deploy', 'read:sensitive', 'write:sensitive'];
try {
    $res = $user->createToken('coolify-import-proof', $abilities, null, 0);
    echo $res->plainTextToken, PHP_EOL;
    exit(0);
} catch (\Throwable $e) {
    fwrite(STDERR, "createToken failed (".$e->getMessage()."), falling back to direct insert\n");
}
$secret = bin2hex(random_bytes(24));
$token = \App\Models\PersonalAccessToken::create([
    'tokenable_type' => \App\Models\User::class,
    'tokenable_id' => $user->id,
    'name' => 'coolify-import-proof',
    'token' => hash('sha256', $secret),
    'abilities' => $abilities,
    'team_id' => 0,
]);
echo $token->getKey().'|'.$secret, PHP_EOL;
PHPEOF
D cp "$WORK/mint-token.php" coolify:/tmp/mint-token.php >/dev/null 2>&1
# /api* answers OK while the entrypoint is still migrating/seeding; the
# root user (id 0) appears only when ProductionSeeder reaches
# RootUserSeeder, so retry until it exists (and surface the last error).
COOLIFY_TOKEN=""
n=0
while [ $n -lt 36 ]; do
  COOLIFY_TOKEN=$(D exec coolify php /tmp/mint-token.php 2>"$WORK/logs/mint.err" | tail -n 1)
  if [ -n "$COOLIFY_TOKEN" ] && [ ${#COOLIFY_TOKEN} -gt 10 ]; then break; fi
  COOLIFY_TOKEN=""
  if [ $((n % 6)) = 5 ]; then echo "waiting for root user ($n): $(cat $WORK/logs/mint.err)"; fi
  n=$((n+1)); sleep 10
done
echo "mint stderr: $(cat $WORK/logs/mint.err)"
[ -n "$COOLIFY_TOKEN" ] && [ ${#COOLIFY_TOKEN} -gt 10 ]
need "coolify API token minted" "$?" "empty/short token after retries; stderr above"
export COOLIFY_TOKEN COOLIFY_PORT
VERSION_CODE=$(curl -sS -m 20 -H "Authorization: Bearer $COOLIFY_TOKEN" "http://127.0.0.1:$COOLIFY_PORT/api/v1/version" -o "$WORK/logs/coolify-version.txt" -w "%{http_code}" 2>/dev/null || echo 000)
echo "coolify version: code=$VERSION_CODE body=$(cat $WORK/logs/coolify-version.txt)"
[ "$VERSION_CODE" = "200" ]
check "token authenticates (GET /version)" "$?" "code=$VERSION_CODE body=$(cat $WORK/logs/coolify-version.txt)"

echo "== seed Coolify: project, dockerimage app, envs, postgresql =="
cat > "$WORK/seed_coolify.py" <<'PYEOF'
import json, os, sys, urllib.error, urllib.request

BASE = "http://127.0.0.1:%s/api/v1" % os.environ["COOLIFY_PORT"]
TOKEN = os.environ["COOLIFY_TOKEN"]
WORK = os.environ["WORK"]

def call(method, path, body=None, want=(200, 201)):
    data = json.dumps(body).encode() if body is not None else None
    req = urllib.request.Request(BASE + path, data=data, method=method,
        headers={"Authorization": "Bearer " + TOKEN, "Accept": "application/json",
                 "Content-Type": "application/json"})
    try:
        with urllib.request.urlopen(req, timeout=60) as r:
            text = r.read().decode()
            try:
                return r.status, (json.loads(text) if text else {})
            except Exception:
                return r.status, text
    except urllib.error.HTTPError as e:
        text = e.read().decode()
        print("FAIL %s %s -> %s: %s" % (method, path, e.code, text[:600]))
        if e.code not in want:
            sys.exit(1)
        return e.code, (json.loads(text) if text else {})

def as_list(v):
    if isinstance(v, list):
        return v
    if isinstance(v, dict):
        for k in ("data", "items"):
            if isinstance(v.get(k), list):
                return v[k]
    return []

def uid_of(body):
    for k in ("uuid", "id"):
        if isinstance(body, dict) and body.get(k):
            return str(body[k])
    print("no uuid/id in:", json.dumps(body)[:400]); sys.exit(1)

_, version = call("GET", "/version")
print("COOLIFY_VERSION:", json.dumps(version)[:300])

_, servers = call("GET", "/servers")
servers = as_list(servers)
print("SERVERS:", [(s.get("name"), s.get("uuid"), s.get("ip")) for s in servers])
if not servers:
    print("no server seeded by Coolify"); sys.exit(1)
server = servers[0]
server_uuid = str(server["uuid"])
_, dests = call("GET", "/servers/%s/destinations" % server_uuid)
dests = as_list(dests)
print("DESTINATIONS:", [(d.get("name"), d.get("uuid"), d.get("network")) for d in dests])
dest_uuid = str(dests[0]["uuid"]) if dests and dests[0].get("uuid") else None

st, proj = call("POST", "/projects", {"name": "coolshop"})
project_uuid = uid_of(proj)
print("project created:", st, project_uuid)

_, detail = call("GET", "/projects/%s" % project_uuid)
envs = detail.get("environments") or []
print("project environments:", [(e.get("name"), e.get("uuid"), e.get("id")) for e in envs])
env_name = next((e.get("name") for e in envs if e.get("name") == "production"), envs[0]["name"] if envs else "production")

app_body = {
    "project_uuid": project_uuid,
    "server_uuid": server_uuid,
    "environment_name": env_name,
    "name": "coolweb",
    "docker_registry_image_name": "nginx",
    "docker_registry_image_tag": "1.29",
    "ports_exposes": "80",
    "instant_deploy": False,
}
if dest_uuid:
    app_body["destination_uuid"] = dest_uuid
st, app = call("POST", "/applications/dockerimage", app_body)
app_uuid = uid_of(app)
print("dockerimage app created:", st, app_uuid)

for key, val in [("MODE", "prod-coolify"), ("GREETING", "hello-secret-value")]:
    st, _ = call("POST", "/applications/%s/envs" % app_uuid, {"key": key, "value": val, "is_preview": False})
    print("env %s created: %s" % (key, st))

db_body = {
    "project_uuid": project_uuid,
    "server_uuid": server_uuid,
    "environment_name": env_name,
    "name": "coolpg",
    "image": "postgres:16-alpine",
    "postgres_user": "cooluser",
    "postgres_db": "coolapp",
    "postgres_password": "CoolSeedPass-123!",
    "instant_deploy": False,
}
if dest_uuid:
    db_body["destination_uuid"] = dest_uuid
st, db = call("POST", "/databases/postgresql", db_body)
db_uuid = uid_of(db)
print("postgresql created:", st, db_uuid)

_, apps = call("GET", "/applications")
apps = as_list(apps)
mine = [a for a in apps if str(a.get("uuid")) == app_uuid]
print("APP LIST entry (relevant fields):", json.dumps([{k: a.get(k) for k in
    ("uuid", "name", "environment_id", "build_pack", "docker_registry_image_name",
     "docker_registry_image_tag", "fqdn", "ports_exposes", "git_repository")} for a in mine]))
_, dbs = call("GET", "/databases")
dbs = as_list(dbs)
mydb = [d for d in dbs if str(d.get("uuid")) == db_uuid]
print("DB LIST entry (relevant fields):", json.dumps([{k: d.get(k) for k in
    ("uuid", "name", "database_type", "image", "environment_id", "postgres_user", "postgres_db")} for d in mydb]))
_, app_envs = call("GET", "/applications/%s/envs" % app_uuid)
app_envs = as_list(app_envs)
print("APP ENVS from Coolify API:", [(e.get("key"), bool(e.get("value")), bool(e.get("real_value")), e.get("is_preview"), e.get("is_coolify")) for e in app_envs])

snapshot = {
    "version": version,
    "projects": [{"uuid": p.get("uuid"), "name": p.get("name")} for p in as_list(call("GET", "/projects")[1])],
    "applications": [{"uuid": a.get("uuid"), "name": a.get("name")} for a in apps],
    "databases": [{"uuid": d.get("uuid"), "name": d.get("name")} for d in dbs],
}
with open(os.path.join(WORK, "coolify-before.json"), "w") as fh:
    json.dump(snapshot, fh, indent=1)
print("SNAPSHOT_BEFORE:", json.dumps(snapshot)[:800])
print("SEED_OK project=%s app=%s db=%s server=%s" % (project_uuid, app_uuid, db_uuid, server_uuid))
PYEOF
WORK="$WORK" python3 "$WORK/seed_coolify.py" >"$WORK/logs/seed.log" 2>&1
SEED_RC=$?
cat "$WORK/logs/seed.log"
need "Coolify seeded via its API (project+app+envs+db)" "$SEED_RC" "see seed.log above"

echo "== Oxploy postgres =="
D rm -f oxploy-proof-pg >/dev/null 2>&1
D run -d --name oxploy-proof-pg -e POSTGRES_USER=oxploy -e POSTGRES_PASSWORD=oxploy -e POSTGRES_DB=oxploy -p "127.0.0.1:$OXPG_PORT:5432" postgres:16-alpine >/dev/null
n=0; PG_OK=0
while [ $n -lt 30 ]; do
  if D exec oxploy-proof-pg pg_isready -U oxploy >/dev/null 2>&1; then PG_OK=1; break; fi
  n=$((n+1)); sleep 2
done
need "oxploy postgres ready" "$((1-PG_OK))" "pg_isready never succeeded"

echo "== swarm + overlay network (panel deploys) =="
if D swarm init --advertise-addr 127.0.0.1 >"$WORK/logs/swarm.log" 2>&1; then
  SWARM_INITED=1; echo "swarm initialised by this proof"
else
  echo "swarm init skipped/already member: $(cat $WORK/logs/swarm.log)"
fi
D network inspect oxploy-network >/dev/null 2>&1 || D network create --driver overlay --attachable oxploy-network >/dev/null
need "overlay network oxploy-network present" "$?" "network inspect/create failed"

echo "== Oxploy panel (this branch binary on the host) =="
export OXPLOY_DATA_DIR="$WORK/oxploy-data"
mkdir -p "$OXPLOY_DATA_DIR"
export OXPLOY_SECRET="$OX_SECRET"
export OXPLOY_ADMIN_URL="http://127.0.0.1:$OXPORT"
OXDB="postgres://oxploy:oxploy@127.0.0.1:$OXPG_PORT/oxploy"
export DATABASE_URL="$OXDB"
"$BIN" migrate --database-url "$OXDB" >"$WORK/logs/migrate.log" 2>&1
need "panel migrate" "$?" "$(tail -n 5 $WORK/logs/migrate.log)"
"$BIN" serve --no-setup --bind "127.0.0.1:$OXPORT" --data-dir "$OXPLOY_DATA_DIR" --database-url "$OXDB" --secret "$OX_SECRET" >"$WORK/logs/panel.log" 2>&1 &
PANEL_PID=$!
n=0; PANEL_OK=0
while [ $n -lt 60 ]; do
  code=$(curl -sS -m 5 -o /dev/null -w "%{http_code}" "http://127.0.0.1:$OXPORT/api/v1/settings" 2>/dev/null || echo 000)
  if [ "$code" = "200" ] || [ "$code" = "401" ]; then PANEL_OK=1; break; fi
  if ! kill -0 "$PANEL_PID" 2>/dev/null; then break; fi
  n=$((n+1)); sleep 2
done
need "panel healthy" "$((1-PANEL_OK))" "panel log: $(tail -n 10 $WORK/logs/panel.log)"
"$BIN" setup-admin --email admin@oxproof.test --password "OxProofPass1!" --database-url "$OXDB" >"$WORK/logs/setup-admin.log" 2>&1
need "setup-admin" "$?" "$(tail -n 5 $WORK/logs/setup-admin.log)"
JAR="$WORK/logs/cookies.txt"
curl -fsS -m 20 -c "$JAR" -H "content-type: application/json" -d '{"email":"admin@oxproof.test","password":"OxProofPass1!"}' "http://127.0.0.1:$OXPORT/api/v1/auth/login" >/dev/null 2>"$WORK/logs/login.err"
need "panel admin login" "$?" "$(cat $WORK/logs/login.err)"
COOKIE=$(awk '$6 ~ /oxploy_session/ {print $6"="$7}' "$JAR" | tail -n 1)
if [ -n "$COOKIE" ]; then echo "session cookie captured (${COOKIE%%=*})"; else echo "cookie jar: $(cat $JAR)"; fi
need "session cookie captured" "$([ -n "$COOKIE" ]; echo $?)" "$(cat $JAR)"

echo "== preview + import with deploy, then verify (python) =="
cat > "$WORK/prove_import.py" <<'PYEOF'
import json, os, subprocess, sys, time, urllib.error, urllib.parse, urllib.request

WORK = os.environ["WORK"]
COOLIFY_BASE = "http://127.0.0.1:%s" % os.environ["COOLIFY_PORT"]
TOKEN = os.environ["COOLIFY_TOKEN"]
OXBASE = "http://127.0.0.1:%s/api/v1" % os.environ["OXPORT"]
COOKIE = os.environ["OX_COOKIE"]
POSTGRES_SEED_PASSWORD = "CoolSeedPass-123!"
ENV_SECRET = "hello-secret-value"

fails = []
def note(ok, label, extra=""):
    print(("PASS: " if ok else "FAIL: ") + label + ((" :: " + str(extra)[:500]) if extra and not ok else ""))
    if not ok:
        fails.append(label)
    return ok

def req(base, method, path, body=None, headers=None, timeout=120):
    data = json.dumps(body).encode() if body is not None else None
    h = {"Accept": "application/json"}
    if data is not None:
        h["Content-Type"] = "application/json"
    if headers:
        h.update(headers)
    r = urllib.request.Request(base + path, data=data, method=method, headers=h)
    try:
        with urllib.request.urlopen(r, timeout=timeout) as resp:
            text = resp.read().decode()
            return resp.status, text, (json.loads(text) if text else {})
    except urllib.error.HTTPError as e:
        text = e.read().decode()
        try:
            parsed = json.loads(text)
        except Exception:
            parsed = {}
        return e.code, text, parsed

def ox(method, path, body=None, timeout=120):
    return req(OXBASE, method, path, body, {"Cookie": COOKIE}, timeout)

def cool(method, path):
    return req(COOLIFY_BASE + "/api/v1", method, path, None, {"Authorization": "Bearer " + TOKEN})

def as_list(v):
    if isinstance(v, list):
        return v
    if isinstance(v, dict):
        for k in ("data", "items", "deployments"):
            if isinstance(v.get(k), list):
                return v[k]
    return []

before = json.load(open(os.path.join(WORK, "coolify-before.json")))
print("COOLIFY BEFORE:", json.dumps(before)[:600])

payload = {"source_type": "coolify", "base_url": COOLIFY_BASE, "token": TOKEN}
st, text, preview = ox("POST", "/imports/preview", payload)
note(st == 200, "preview answers 200", "status=%s body=%s" % (st, text[:500]))
print("PREVIEW:", json.dumps(preview)[:1500])
projects = preview.get("projects") or []
proj = next((p for p in projects if p.get("name") == "coolshop"), projects[0] if projects else {})
note(proj.get("name") == "coolshop", "preview lists the Coolify project", proj)
apps = proj.get("applications") or []
app_p = next((a for a in apps if a.get("name") == "coolweb"), {})
note(app_p.get("source", {}).get("kind") == "docker_image" and app_p.get("source", {}).get("image") == "nginx:1.29",
     "preview lists the dockerimage app nginx:1.29", app_p)
note(sorted(app_p.get("env_names") or []) == ["GREETING", "MODE"], "preview lists env names MODE+GREETING", app_p.get("env_names"))
dbs = proj.get("databases") or []
db_p = next((d for d in dbs if d.get("name") == "coolpg"), {})
note(db_p.get("kind") == "postgres", "preview lists the Postgres database", db_p)
for secret, label in [(ENV_SECRET, "env secret value"), (TOKEN, "coolify token"), (POSTGRES_SEED_PASSWORD, "seed postgres password")]:
    note(secret not in text, "preview does not leak %s" % label)
print("PREVIEW SKIPPED:", json.dumps(preview.get("skipped"))[:600])
print("PREVIEW LIMITS visible: domains=%s (seeded app sets no fqdn, so none is promised)" % app_p.get("domains"))

st, text, imported = ox("POST", "/imports", dict(payload, deploy=True))
note(st == 200, "import answers 200", "status=%s body=%s" % (st, text[:500]))
print("IMPORT:", json.dumps(imported)[:1500])
note(imported.get("failures") == [], "import reports no failures", imported.get("failures"))
print("IMPORT SKIPPED:", json.dumps(imported.get("skipped"))[:600])
iapps = imported.get("applications") or []
idbs = imported.get("databases") or []
app_id = next((a.get("id") for a in iapps if a.get("source_name") == "coolweb"), None)
db_id = next((d.get("id") for d in idbs if d.get("source_name") == "coolpg"), None)
note(bool(app_id), "import created the application", iapps)
note(bool(db_id), "import created the database", idbs)
db_created = next((d for d in idbs if d.get("source_name") == "coolpg"), {})
note(db_created.get("password_issued") is True,
     "database password_issued=True (Coolify list gives the importer no postgres password; Oxploy issued a fresh one, data is not migrated)",
     db_created)
for secret, label in [(ENV_SECRET, "env secret value"), (TOKEN, "coolify token")]:
    note(secret not in text, "import response does not leak %s" % label)

if app_id:
    st, text, envs = ox("GET", "/applications/%s/env-vars" % app_id)
    note(st == 200 and "MODE" in text and "GREETING" in text, "imported app carries MODE+GREETING env vars", text[:400])

def newest_deployment(aid):
    st, text, body = ox("GET", "/deployments/application/%s" % aid)
    rows = [r for r in as_list(body) if isinstance(r, dict)]
    if not rows:
        return None
    return max(rows, key=lambda r: str(r.get("created_at", "")))

if app_id:
    deadline = time.time() + 600
    status = ""
    dep_id = None
    while time.time() < deadline:
        dep = newest_deployment(app_id)
        if dep:
            dep_id = dep.get("id")
            status = str(dep.get("status", ""))
            print("app deployment %s status=%s" % (dep_id, status))
            if status == "done":
                break
            if status and status != "running":
                break
        time.sleep(5)
    note(status == "done", "imported application deployment done", "status=%s id=%s" % (status, dep_id))
    if dep_id and status != "done":
        st, text, logs = ox("GET", "/deployments/%s/logs" % dep_id)
        print("APP DEPLOY LOG TAIL:", str(logs.get("logs", text))[-2000:])
    out = subprocess.run(["docker", "ps", "--format", "{{.Names}} {{.Status}}"], capture_output=True, text=True, timeout=30)
    print("containers containing coolweb:", [l for l in out.stdout.splitlines() if "coolweb" in l])

def db_status():
    if not db_id:
        return {}
    st, text, body = ox("GET", "/postgres/%s" % db_id)
    return body if isinstance(body, dict) else {}

def pg_password():
    if not db_id:
        return None
    st, text, body = ox("GET", "/postgres/%s/connection" % db_id)
    url = body.get("internal_url") or body.get("internalUrl") or ""
    if url:
        parsed = urllib.parse.urlparse(url)
        if parsed.password:
            return parsed.password
    return None

def try_psql(cid, user, password=None, tcp=False):
    cmd = ["docker", "exec"]
    if password:
        cmd += ["-e", "PGPASSWORD=%s" % password]
    cmd += [cid, "psql", "-U", user, "-d", "coolapp"]
    if tcp:
        cmd += ["-h", "127.0.0.1"]
    cmd += ["-Atc", "CREATE TABLE IF NOT EXISTS import_proof(msg text); DELETE FROM import_proof; INSERT INTO import_proof VALUES ('from-coolify-import'); SELECT msg FROM import_proof;"]
    r = subprocess.run(cmd, capture_output=True, text=True, timeout=30)
    return r.returncode == 0 and "from-coolify-import" in r.stdout, (r.stdout + r.stderr).strip()[:300]

if db_id:
    deadline = time.time() + 600
    ok = False
    last = "never tried"
    pw = pg_password()
    print("db connection password readable via panel:", bool(pw))
    while time.time() < deadline and not ok:
        body = db_status()
        st_field = body.get("application_status") or body.get("status") or ""
        out = subprocess.run(["docker", "ps", "-q", "--filter", "name=coolpg"], capture_output=True, text=True, timeout=30)
        cids = [l.strip() for l in out.stdout.splitlines() if l.strip()]
        print("db status=%s containers=%s" % (st_field, cids))
        for cid in cids:
            for user, password, tcp in [("cooluser", None, False), ("cooluser", pw, True), ("postgres", None, False)]:
                if tcp and not password:
                    continue
                good, detail = try_psql(cid, user, password, tcp)
                last = "%s user=%s tcp=%s -> %s" % (cid[:12], user, tcp, detail)
                if good:
                    ok = True
                    print("psql proof ok:", last)
                    break
            if ok:
                break
        if not ok:
            time.sleep(10)
    note(ok, "imported Postgres deployed and answers a write/read (psql in its container)", last)
    print("DB final record status fields:", {k: db_status().get(k) for k in ("status", "application_status", "name", "app_name")})

_, _, projs = cool("GET", "/projects")
_, _, apps2 = cool("GET", "/applications")
_, _, dbs2 = cool("GET", "/databases")
after = {
    "projects": [{"uuid": p.get("uuid"), "name": p.get("name")} for p in as_list(projs)],
    "applications": [{"uuid": a.get("uuid"), "name": a.get("name")} for a in as_list(apps2)],
    "databases": [{"uuid": d.get("uuid"), "name": d.get("name")} for d in as_list(dbs2)],
}
print("COOLIFY AFTER:", json.dumps(after)[:600])
for key in ("projects", "applications", "databases"):
    note(sorted(map(str, [x.get("uuid") for x in after[key]])) == sorted(map(str, [x.get("uuid") for x in before[key]])),
         "source %s unchanged by preview+import (uuids identical)" % key, (before[key], after[key]))

print("SUMMARY coolify_version=%s app_id=%s db_id=%s skipped_preview=%s failures=%s" % (
    json.dumps(before.get("version"))[:200], app_id, db_id,
    json.dumps(preview.get("skipped")), json.dumps(imported.get("failures"))))
if fails:
    print("PROVE FAILED:", fails)
    sys.exit(1)
print("PROVE OK")
PYEOF
OX_COOKIE="$COOKIE" COOLIFY_TOKEN="$COOLIFY_TOKEN" COOLIFY_PORT="$COOLIFY_PORT" OXPORT="$OXPORT" WORK="$WORK" python3 "$WORK/prove_import.py" 2>&1 | tee "$WORK/logs/prove.log"
PROVE_RC=${PIPESTATUS[0]}
check "real Coolify preview+import+deploy proof (python asserts)" "$PROVE_RC" "see prove.log above"

echo "== final summary =="
cat "$WORK/logs/coolify-version.txt" 2>/dev/null; echo
cat "$WORK/coolify-before.json" 2>/dev/null; echo
if [ "$FAILN" = "0" ]; then
  echo "COOLIFY-IMPORT-PROOF: PASS ($PASSN checks)"
else
  echo "COOLIFY-IMPORT-PROOF: FAIL ($FAILN failures, $PASSN passes)"
  dump_logs
fi