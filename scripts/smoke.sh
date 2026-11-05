#!/usr/bin/env bash
# Throwaway end-to-end check of a real Oxploy binary on real Docker and Postgres.
#
# Everything runs inside containers prefixed `oxs-`. Swarm, networks and services
# live inside a Docker-in-Docker container, so your Docker host stays untouched.
# All containers are removed on exit.
#
# Usage:
#   cd core && cargo build -p oxploy-cli && cd ..
#   OXPLOY_BIN=core/target/debug/oxploy scripts/smoke.sh
#
# Output lines:
#   PASS  works
#   FAIL  was expected to work and did not (exit code 1)
#   BUG   a known bug is still present; the check names the fix step
#   FIXED a known bug has gone: remove its workaround and update the docs
#
# This is a stopgap until the E2E crate lands (P01.S02), which replaces it.
set -u

BIN="$(cd "$(dirname "${OXPLOY_BIN:-core/target/debug/oxploy}")" && pwd)/$(basename "${OXPLOY_BIN:-core/target/debug/oxploy}")"
[ -x "$BIN" ] || { echo "Build first: cd core && cargo build -p oxploy-cli"; exit 2; }

W="$(mktemp -d "${TMPDIR:-/tmp}/oxs.XXXXXX")"
W="$(cd "$W" && pwd -P)"
API=http://127.0.0.1:13000/api/v1
PG_URL=postgres://oxploy:oxploy@127.0.0.1:25432/oxploy
PW='Sm0ke-Test-Passw0rd!'
FAILS=0
PIDS=()

cleanup() {
  for pid in "${PIDS[@]:-}"; do [ -n "$pid" ] && kill "$pid" 2>/dev/null; done
  docker rm -f oxs-pg oxs-dind oxs-s3 >/dev/null 2>&1
  rm -rf "$W"
}
trap cleanup EXIT
# Quiet the "Terminated" noise when background helpers stop.
set +m

pass()  { echo "PASS   $1"; }
fail()  { echo "FAIL   $1: ${2:-}"; FAILS=$((FAILS + 1)); }
bug()   { echo "BUG    $1 -> $2"; }
fixed() { echo "FIXED  $1: remove the workaround and update docs"; }
is()    { [ "$2" = "$3" ] && pass "$1" || fail "$1" "expected '$3', got '$2'"; }
# A missing prerequisite stops the run. Carrying on would report false results.
need()  { [ -n "$2" ] || { echo "ABORT  $1 is empty. Server log tail:"; tail -5 "$W/server.log" | cut -c1-200; exit 1; }; }
login() { curl -s -i -m 20 -X POST "$API/auth/login" -H 'content-type: application/json' -d "{\"email\":\"$1\",\"password\":\"$PW\"}" | tr -d '\r' | sed -n -E 's/^[Ss]et-[Cc]ookie: __Host-oxploy_session=([^;]+);.*/\1/p' | head -1; }

dd() { docker exec oxs-dind docker "$@"; }
oxploy_env() { DOCKER_HOST=tcp://127.0.0.1:23750 DATABASE_URL=$PG_URL OXPLOY_DATA_KEY=$KEY OXPLOY_SECRET=$SECRET OXPLOY_DATA_DIR=$W/data "$@"; }

api() { # METHOD PATH [JSON]; prints the body
  local args=(-s -m "${TMO:-30}" -X "$1" "$API$2" -H "Cookie: __Host-oxploy_session=$COOKIE")
  [ -n "${3:-}" ] && args+=(-H 'content-type: application/json' -d "$3")
  curl "${args[@]}"
}
status() { # METHOD PATH [JSON]; prints the HTTP code
  local args=(-s -o /dev/null -w '%{http_code}' -m "${TMO:-30}" -X "$1" "$API$2" -H "Cookie: __Host-oxploy_session=${COOKIE:-}")
  [ -n "${3:-}" ] && args+=(-H 'content-type: application/json' -d "$3")
  curl "${args[@]}"
}
j() { python3 -I -c "import json,sys; d=json.load(sys.stdin); print(eval(sys.argv[1]))" "$1"; }
route() { curl -s -m 8 -o /dev/null -w '%{http_code}' -H "Host: $1" http://127.0.0.1:18080/; }
wait_deploy() { # deployments-path; waits for the newest deployment, prints its status
  local s
  sleep 2
  for _ in $(seq 1 "${2:-60}"); do
    s=$(api GET "/deployments/$1" | j "sorted(d,key=lambda x:x['created_at'])[-1]['status']")
    [ "$s" != running ] && { echo "$s"; return; }
    sleep 3
  done
  echo timeout
}
# Workaround for bug P00.S09 (Traefik keys): rewrite generated files to the keys Traefik accepts.
fix_yaml() { for f in "$W"/data/traefik/dynamic/*.yml; do sed -i.bak -e 's/load_balancer:/loadBalancer:/' -e 's/entrypoints:/entryPoints:/' "$f"; rm -f "$f.bak"; done; }
psql_q() { dd exec -e PGPASSWORD=S3cretPw1 "$(dd ps -q -f name=pg1 | head -1)" psql -U app -d app -Atc "$1"; }

# Stop early if a port is taken: talking to a stale server gives false results.
for port in 13000 18080 23750 25432 28333 29100 29200; do
  if lsof -nP -iTCP:"$port" -sTCP:LISTEN -t >/dev/null 2>&1; then
    echo "ABORT  port $port is already in use. Stop whatever holds it and retry."
    exit 2
  fi
done

echo "== Starting throwaway environment in $W"
mkdir -p "$W/data"
KEY=$(openssl rand -hex 32); SECRET=$(openssl rand -hex 32)
docker rm -f oxs-pg oxs-dind oxs-s3 >/dev/null 2>&1
docker run -d --name oxs-pg -e POSTGRES_USER=oxploy -e POSTGRES_PASSWORD=oxploy -e POSTGRES_DB=oxploy -p 127.0.0.1:25432:5432 postgres:16-alpine >/dev/null
docker run -d --privileged --name oxs-dind -e DOCKER_TLS_CERTDIR= -p 127.0.0.1:23750:2375 -p 127.0.0.1:18080:80 -v "$W/data:$W/data" docker:29-dind >/dev/null
docker run -d --name oxs-s3 -p 127.0.0.1:28333:8333 chrislusf/seaweedfs:latest server -s3 -dir=/data >/dev/null
for _ in $(seq 1 40); do dd info >/dev/null 2>&1 && docker exec oxs-pg pg_isready -U oxploy >/dev/null 2>&1 && break; sleep 2; done

cat > "$W/sink.py" <<'EOF'
import http.server,sys
class H(http.server.BaseHTTPRequestHandler):
    def do_POST(self):
        b=self.rfile.read(int(self.headers.get('content-length',0)))
        open(sys.argv[1],'ab').write(b+b'\n'); self.send_response(200); self.end_headers()
    def log_message(self,*a): pass
http.server.HTTPServer(('127.0.0.1',29100),H).serve_forever()
EOF
cat > "$W/git.py" <<'EOF'
import http.server,subprocess,sys
repo=sys.argv[1]
def pkt(s):
    b=s.encode(); return ('%04x'%(len(b)+4)).encode()+b
class H(http.server.BaseHTTPRequestHandler):
    protocol_version='HTTP/1.1'
    def out(self,t,b):
        self.send_response(200); self.send_header('Content-Type',t); self.send_header('Content-Length',str(len(b))); self.end_headers(); self.wfile.write(b)
    def do_GET(self):
        o=subprocess.run(['git','upload-pack','--stateless-rpc','--advertise-refs',repo],capture_output=True).stdout
        self.out('application/x-git-upload-pack-advertisement',pkt('# service=git-upload-pack\n')+b'0000'+o)
    def do_POST(self):
        d=self.rfile.read(int(self.headers.get('content-length',0)))
        self.out('application/x-git-upload-pack-result',subprocess.run(['git','upload-pack','--stateless-rpc',repo],input=d,capture_output=True).stdout)
    def log_message(self,*a): pass
http.server.ThreadingHTTPServer(('127.0.0.1',29200),H).serve_forever()
EOF
: > "$W/sink.log"
python3 -I "$W/sink.py" "$W/sink.log" & PIDS+=($!)
# A tiny repo written here, so nothing third-party is cloned or built.
git init -q -b main "$W/repo"
printf 'FROM traefik/whoami:v1.10\nLABEL smoke=1\n' > "$W/repo/Dockerfile"
git -C "$W/repo" add . && git -C "$W/repo" -c user.email=s@s -c user.name=s commit -qm init
python3 -I "$W/git.py" "$W/repo" & PIDS+=($!)

echo "== Install"
oxploy_env "$BIN" migrate >/dev/null 2>&1; is "migrations apply to an empty Postgres" $? 0
if oxploy_env "$BIN" setup --proxy traefik --data-dir "$W/data" --database-url "$PG_URL" >/dev/null 2>&1; then
  fixed "setup on a fresh host"
else
  bug "'oxploy setup' fails on a host with Swarm inactive (is_swarm_active)" "P00.S09"
  dd swarm init >/dev/null 2>&1
  dd rm -f oxploy-traefik >/dev/null 2>&1
  oxploy_env "$BIN" setup --proxy traefik --data-dir "$W/data" --database-url "$PG_URL" >/dev/null 2>&1; is "setup after a manual 'swarm init'" $? 0
fi
# exec, so that killing this PID on cleanup stops the server itself and not only a wrapper shell.
(cd "$W" && exec env RUST_LOG=warn DOCKER_HOST=tcp://127.0.0.1:23750 DATABASE_URL="$PG_URL" OXPLOY_DATA_KEY="$KEY" OXPLOY_SECRET="$SECRET" OXPLOY_DATA_DIR="$W/data" "$BIN" serve --bind 127.0.0.1:13000 --data-dir "$W/data" --admin-url http://127.0.0.1:13000 > "$W/server.log" 2>&1) & PIDS+=($!)
for _ in $(seq 1 30); do curl -sf -m 2 "$API/health" >/dev/null && break; sleep 1; done
is "server boots and reports healthy" "$(curl -s -m 3 "$API/health" | j "d['status']")" ok

echo "== Auth"
COOKIE=
# Build JSON in a variable: bash 3.2 (macOS) mangles \" inside "$(...)".
SETUP_BODY="{\"email\":\"admin@example.com\",\"password\":\"$PW\",\"name\":\"admin\"}"
is "admin setup" "$(status POST /admin/setup "$SETUP_BODY")" 200
COOKIE=$(login admin@example.com)
need "login cookie" "$COOKIE"; pass "login sets a session cookie"
ADMIN_COOKIE=$COOKIE
SAVED=$COOKIE; COOKIE=; is "anonymous request is rejected" "$(status GET /projects)" 401; COOKIE=$SAVED
c=$(status GET /does-not-exist)
[ "$c" = 404 ] && fixed "unknown API routes" || bug "unknown API route returns $c (HTML fallback)" "P00.S09"

P=$(api POST /projects '{"name":"smoke"}' | j "d['id']"); need "project id" "$P"

echo "== Application from a Docker image"
A=$(api POST /applications "{\"name\":\"whoami\",\"project_id\":\"$P\",\"source_type\":\"docker\",\"docker_image\":\"traefik/whoami:v1.10\"}" | j "d['id']"); need "application id" "$A"
api POST /domains "{\"host\":\"whoami.smoke.test\",\"https\":false,\"port\":80,\"certificate_type\":\"none\",\"application_id\":\"$A\"}" >/dev/null
api POST "/applications/$A/deploy" '{}' >/dev/null
s=$(wait_deploy "application/$A" 30)
if [ "$s" = done ]; then
  fixed "deploy on a clean install"
else
  bug "deploy on a clean install fails: oxploy-network vs dokploy-network" "P00.S09"
  dd network create --driver overlay --attachable dokploy-network >/dev/null
  dd network connect dokploy-network oxploy-traefik
  api POST "/applications/$A/deploy" '{}' >/dev/null
  is "image app deploys (after creating the network by hand)" "$(wait_deploy "application/$A" 30)" done
fi
for _ in $(seq 1 15); do [ "$(dd service ls --format '{{.Replicas}}' -f name=oxploy-whoami)" = 1/1 ] && break; sleep 2; done
is "service reaches 1 replica" "$(dd service ls --format '{{.Replicas}}' -f name=oxploy-whoami)" 1/1
sleep 4
c=$(route whoami.smoke.test)
if [ "$c" = 200 ]; then
  fixed "domain routing"
else
  bug "domain returns $c: generated YAML uses load_balancer and entrypoints" "P00.S09"
  fix_yaml; sleep 4
  is "domain routes after correcting the generated file by hand" "$(route whoami.smoke.test)" 200
fi

echo "== Zero downtime and lifecycle"
ok=0; bad=0
( for _ in $(seq 1 40); do [ "$(route whoami.smoke.test)" = 200 ] && echo y || echo n; sleep 0.5; done > "$W/loop" ) &
loop=$!
sleep 2; api POST "/applications/$A/redeploy" '{}' >/dev/null; wait "$loop"
is "no failed requests during a redeploy" "$(grep -c n "$W/loop")" 0
wait_deploy "application/$A" 30 >/dev/null; fix_yaml
api POST "/applications/$A/stop" '{}' >/dev/null; sleep 4
is "stop scales to zero" "$(dd service ls --format '{{.Replicas}}' -f name=oxploy-whoami)" 0/0
api POST "/applications/$A/start" '{}' >/dev/null; sleep 8; fix_yaml; sleep 2
is "start restores service" "$(route whoami.smoke.test)" 200

echo "== Settings that must reach the container"
lim=$(dd service inspect oxploy-whoami --format '{{json .Spec.TaskTemplate.Resources.Limits}}')
[ "$lim" = "{}" ] && bug "CPU and memory limits are never applied" "P04.S01" || fixed "resource limits"
api POST "/applications/$A/save-environment" '{"env_vars":{"FOO":"bar"}}' >/dev/null
api POST "/applications/$A/deploy" '{}' >/dev/null; wait_deploy "application/$A" 30 >/dev/null
e=$(dd service inspect oxploy-whoami --format '{{json .Spec.TaskTemplate.ContainerSpec.Env}}')
case "$e" in *FOO=bar*) fixed "env vars from the admin";; *) bug "env vars saved as the admin sends them never reach the container (env: $e)" "P00.S09";; esac
fix_yaml

echo "== Failed containers"
# alpine exits immediately, so this service can never stay up.
B=$(api POST /applications "{\"name\":\"crashes\",\"project_id\":\"$P\",\"source_type\":\"docker\",\"docker_image\":\"alpine:3\"}" | j "d['id']"); need "crash application id" "$B"
api POST "/applications/$B/deploy" '{}' >/dev/null
s=$(wait_deploy "application/$B" 20); sleep 10
r=$(dd service ls --format '{{.Replicas}}' -f name=oxploy-crashes)
if [ "$s" = done ]; then bug "a crash-looping container reports deployment 'done' (replicas $r)" "P04.S03"; else fixed "failed deploy detection"; fi
api DELETE "/applications/$B" >/dev/null

echo "== Build from Git"
G=$(api POST /applications "{\"name\":\"gitapp\",\"project_id\":\"$P\",\"build_type\":\"dockerfile\",\"source_type\":\"git\"}" | j "d['id']"); need "git application id" "$G"
api POST "/applications/$G/save-git-provider" '{"custom_git_url":"http://127.0.0.1:29200/","custom_git_branch":"main","custom_git_build_path":"/"}' >/dev/null
api POST "/applications/$G/deploy" '{}' >/dev/null
if [ "$(wait_deploy "application/$G" 20)" = done ]; then
  fixed "custom Git URL"
else
  bug "custom Git URL saved by save-git-provider is ignored by application deploys" "P00.S09"
  api PATCH "/applications/$G" '{"repo_url":"http://127.0.0.1:29200/","branch":"main"}' >/dev/null
  api POST "/applications/$G/deploy" '{}' >/dev/null
  is "Dockerfile from Git builds and deploys (URL set through repo_url)" "$(wait_deploy "application/$G" 60)" done
fi

echo "== Compose"
Y=$(python3 -I -c 'import json;print(json.dumps("services:\n  web:\n    image: traefik/whoami:v1.10\n"))')
CP=$(api POST /compose "{\"name\":\"stack1\",\"project_id\":\"$P\",\"compose_source_type\":\"raw\"}" | j "d['id']")
api PATCH "/compose/$CP" "{\"compose_content\":$Y}" >/dev/null
api POST /domains "{\"host\":\"stack.smoke.test\",\"https\":false,\"port\":80,\"certificate_type\":\"none\",\"compose_id\":\"$CP\",\"service_name\":\"web\"}" >/dev/null
api POST "/compose/$CP/deploy" '{}' >/dev/null
is "raw compose deploys" "$(wait_deploy "compose/$CP" 30)" done
sleep 4; is "compose domain routes through labels" "$(route stack.smoke.test)" 200

echo "== Database, backup and restore"
ENVID=$(api GET "/applications/$A" | j "d['environment_id']")
PG=$(api POST /postgres "{\"name\":\"pg1\",\"app_name\":\"pg1\",\"database_name\":\"app\",\"database_user\":\"app\",\"database_password\":\"S3cretPw1\",\"environment_id\":\"$ENVID\"}" | j "d['id']")
TMO=120 api POST "/postgres/$PG/deploy" '{}' >/dev/null
for _ in $(seq 1 40); do n=$(dd ps -q -f name=pg1 | head -1); [ -n "$n" ] && dd exec "$n" pg_isready -U app >/dev/null 2>&1 && break; sleep 3; done
sleep 3; psql_q 'create table t(x int); insert into t values (42);' >/dev/null
TMO=120 api POST "/postgres/$PG/rebuild" '{}' >/dev/null; sleep 12
for _ in $(seq 1 30); do n=$(dd ps -q -f name=pg1 | head -1); [ -n "$n" ] && dd exec "$n" pg_isready -U app >/dev/null 2>&1 && break; sleep 3; done
sleep 3; is "Postgres data survives a rebuild" "$(psql_q 'select x from t')" 42
for _ in $(seq 1 20); do c=$(curl -s -m 2 -o /dev/null -w '%{http_code}' http://127.0.0.1:28333/); [ "$c" != 000 ] && break; sleep 2; done
curl -s -m 5 -X PUT http://127.0.0.1:28333/smoke-bucket -o /dev/null
ORG=$(api GET /projects | j "d['data'][0]['organization_id']")
DST=$(api POST /destinations "{\"name\":\"s3\",\"access_key\":\"any\",\"secret_access_key\":\"any\",\"bucket\":\"smoke-bucket\",\"region\":\"us-east-1\",\"endpoint\":\"http://127.0.0.1:28333\",\"organization_id\":\"$ORG\"}" | j "d['id']"); need "destination id" "$DST"
is "S3 destination test" "$(status POST "/destinations/$DST/test" '{}')" 200
BK=$(api POST /backups "{\"service_type\":\"postgres\",\"service_id\":\"$PG\",\"database\":\"app\",\"schedule\":\"0 3 * * *\",\"retention\":3,\"destination_id\":\"$DST\"}" | j "d['id']")

N=$(api POST /notifications/custom '{"name":"sink","endpoint":"http://127.0.0.1:29100/hook"}' | j "d['notification_id']")
flags=$(api GET "/notifications/$N" | j "d['app_deploy']")
api PATCH "/notifications/$N" '{"app_deploy":true,"database_backup":true}' >/dev/null

TMO=60 api POST "/backups/$BK/manual/postgres" '{}' >/dev/null; sleep 12
is "backup file is listed" "$(api GET "/backups/$BK/files" | j "d['total']")" 1
psql_q 'delete from t' >/dev/null
TMO=120 api POST "/backups/$BK/restore" '{}' >/dev/null; sleep 15
is "restore brings the data back" "$(psql_q 'select x from t')" 42
is "backup event reaches the webhook" "$(grep -c database_backup "$W/sink.log")" 1

echo "== Notifications"
api POST "/applications/$A/redeploy" '{}' >/dev/null; wait_deploy "application/$A" 30 >/dev/null; sleep 3
[ "$(grep -c app_deploy "$W/sink.log")" -ge 1 ] && pass "deploy event reaches the webhook" || fail "deploy event reaches the webhook"
t=$(api POST "/notifications/$N/test" '{}' | j "d.get('message','')")
case "$t" in *"not implemented"*) bug "generic notification test says '$t' with HTTP 200" "P00.S09";; *) fixed "generic notification test";; esac

echo "== Access control"
api POST /users "{\"email\":\"member@example.com\",\"password\":\"$PW\",\"name\":\"m\"}" >/dev/null
COOKIE=$(login member@example.com); need "member login cookie" "$COOKIE"
is "member cannot create a project" "$(status POST /projects '{"name":"x"}')" 403
c=$(status GET "/applications/$A")
[ "$c" = 200 ] && bug "a member with no project access can read an app by id" "P14.S01" || fixed "resource-level access"
COOKIE=$ADMIN_COOKIE

echo "== Multi-server"
SID=$(api POST /servers "{\"name\":\"remote\",\"ip_address\":\"203.0.113.10\",\"port\":22,\"username\":\"root\",\"organization_id\":\"$ORG\"}" | j "d['id']"); need "server id" "$SID"
R=$(api POST /applications "{\"name\":\"remoteapp\",\"project_id\":\"$P\",\"server_id\":\"$SID\",\"source_type\":\"docker\",\"docker_image\":\"traefik/whoami:v1.10\"}" | j "d['id']"); need "remote application id" "$R"
api POST "/applications/$R/deploy" '{}' >/dev/null; sleep 14
if dd service ls --format '{{.Name}}' | grep -q remoteapp; then
  bug "an app assigned to a remote server deploys to the local host" "P03.S02"
else
  fixed "remote server routing"
fi

echo "== API document"
p=$(api GET /settings/openapi | j "len(d.get('paths',{}))")
[ "$p" = 0 ] && bug "OpenAPI document has 0 paths" "P16.S01" || fixed "OpenAPI"

echo "== Delete"
is "application delete" "$(status DELETE "/applications/$G")" 200
sleep 6; is "delete removes the service" "$(dd service ls --format '{{.Name}}' | grep -c gitapp)" 0

echo
[ "$FAILS" = 0 ] && echo "Smoke finished: no unexpected failures." || echo "Smoke finished: $FAILS unexpected failures."
exit $((FAILS > 0))
