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
#   FAIL  was expected to work and did not (exit code 1); so is a check for a known bug that
#         could not judge, because the product never did what the bug would have shown in
#   BUG   a known bug is still present; the check names the fix step
#   FIXED a known bug has gone: remove its workaround and update the docs
#
# This is a stopgap until the E2E crate lands (P01.S02), which replaces it.
# The E2E crate has its checks now: `just e2e smoke`. This script stays until
# that scenario has passed on the Docker test bed (P01.S07), because it is the
# end-to-end check that is proven today.
set -u

BIN="$(cd "$(dirname "${OXPLOY_BIN:-core/target/debug/oxploy}")" && pwd)/$(basename "${OXPLOY_BIN:-core/target/debug/oxploy}")"
[ -x "$BIN" ] || { echo "Build first: cd core && cargo build -p oxploy-cli"; exit 2; }

# Not under /tmp: the dind image mounts its own empty /tmp over it, which hides
# these files from the proxy and makes every domain return 404.
BASE="${TMPDIR:-$HOME/.cache/oxploy-smoke}"
case "$BASE" in /tmp|/tmp/*) BASE="$HOME/.cache/oxploy-smoke" ;; esac
mkdir -p "$BASE"
W="$(mktemp -d "$BASE/oxs.XXXXXX")"
W="$(cd "$W" && pwd -P)"
API=http://127.0.0.1:13000/api/v1
PG_URL=postgres://oxploy:oxploy@127.0.0.1:25432/oxploy
PW='Sm0ke-Test-Passw0rd!'
# A loaded host makes an image pull and a database's first start take minutes, so the request that
# pulls and the wait for the first answer are bounded by time, not by a number of tries.
DEPLOY_SECONDS=900
READY_SECONDS=600
FAILS=0
PIDS=()

cleanup() {
  for pid in "${PIDS[@]:-}"; do [ -n "$pid" ] && kill "$pid" 2>/dev/null; done
  docker rm -fv oxs-pg oxs-dind oxs-s3 >/dev/null 2>&1
  rm -rf "$W"
}
trap cleanup EXIT
# Quiet the "Terminated" noise when background helpers stop.
set +m

pass()  { echo "PASS   $1"; }
fail()  { echo "FAIL   $1: ${2:-}"; FAILS=$((FAILS + 1)); }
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
psql_q() { dd exec -e PGPASSWORD=S3cretPw1 "$(dd ps -q -f name=pg1 | head -1)" psql -U app -d app -Atc "$1"; }
last_line() { printf '%s\n' "$1" | sed '/^[[:space:]]*$/d' | tail -1 | cut -c1-200; }
# Sends POST /KIND/ID/deploy and returns 1, failing a check of its own, when the server did not accept
# it. The request pulls the image before it answers, which took 187 s for mariadb:11 on a loaded Docker
# test bed and more than 300 s for mysql:8, so it gets DEPLOY_SECONDS. A request that gets no answer is
# a failure too: the server drops the deploy when its client goes away, so nothing would ever start.
deploy_engine() { # KIND ID
  local answer body code rc
  answer=$(curl -s -m "${DEPLOY_SECONDS:-900}" -w '\n%{http_code}' -X POST "$API/$1/$2/deploy" -H "Cookie: __Host-oxploy_session=$COOKIE" -H 'content-type: application/json' -d '{}'); rc=$?
  body=${answer%$'\n'*}; code=${answer##*$'\n'}
  [ "$rc" = 0 ] || { fail "deploy of $1" "no answer within ${DEPLOY_SECONDS:-900} s (curl exit $rc)"; return 1; }
  case "$code" in 2*) return 0 ;; esac
  fail "deploy of $1" "HTTP $code: $(last_line "$body")"
  return 1
}
# Asks the server to redeploy application APP and records LABEL from the request loop LOOP, which writes
# one `y` or `n` a request into LOOP_FILE. The redeploy comes first: a request the server did not
# answer or did not accept, a deployment that did not end `done`, or one that ended after the loop's
# last request, fails the check. The loop sees nothing fail while the old task simply serves on.
# Returns 1 after a FAIL line.
zero_downtime() { # LABEL LOOP APP LOOP_FILE
  local answer body code rc made status total failed
  answer=$(curl -s -m "${TMO:-30}" -w '\n%{http_code}' -X POST "$API/applications/$3/redeploy" -H "Cookie: __Host-oxploy_session=$COOKIE" -H 'content-type: application/json' -d '{}'); rc=$?
  body=${answer%$'\n'*}; code=${answer##*$'\n'}
  status=$(wait_deploy "application/$3" 30)
  made=$(wc -l < "$4")
  wait "$2"
  total=$(wc -l < "$4"); failed=$(grep -c n "$4")
  [ "$rc" = 0 ] || { fail "$1" "the server could not be asked to redeploy: no answer within ${TMO:-30} s (curl exit $rc)"; return 1; }
  case "$code" in 2*) ;; *) fail "$1" "the server did not accept the redeploy: HTTP $code: $(last_line "$body")"; return 1 ;; esac
  [ "$status" = done ] || { fail "$1" "the redeploy ended as $status"; return 1; }
  [ "$made" -lt "$total" ] || { fail "$1" "the redeploy ended after the loop's last request, so no request met it"; return 1; }
  [ "$failed" = 0 ] || { fail "$1" "$failed of $total requests did not answer 200"; return 1; }
  pass "$1: $total of $total requests answered 200"
}

# ---- probes for known bugs ----
# A check for a known bug says one of three things, from what the probe saw. The bug is there, or it is
# gone: the product did what the bug would have shown in. Or the product never did that, because a
# deploy was refused or never ended, an answer was neither the thing nor a refusal, or there was
# nothing to read. That third one fails the check under the name it has once the bug is gone: a bug
# nobody could look for is not a bug that is gone.
known_bug() { # BUG STEP SEEN FIXED_NAME
  case "$3" in
    present) echo "BUG    $1 -> $2" ;;
    gone) echo "FIXED  $4: remove the workaround and update docs" ;;
    *) fail "$4" "$1 ($2) was not judged: $3" ;;
  esac
}

# Sends POST /applications/ID/deploy and waits for the deployment, for a check that looks for a known
# bug in what the deploy did. Prints how the deployment ended, `timeout` when it had not after ROUNDS
# tries, or `not run: ...` when the server did not take the request, which is then not waited for.
deploy_watched() { # ID ROUNDS
  local answer body code rc
  answer=$(curl -s -m "${TMO:-30}" -w '\n%{http_code}' -X POST "$API/applications/$1/deploy" -H "Cookie: __Host-oxploy_session=$COOKIE" -H 'content-type: application/json' -d '{}'); rc=$?
  body=${answer%$'\n'*}; code=${answer##*$'\n'}
  [ "$rc" = 0 ] || { echo "not run: the server could not be asked to deploy: no answer within ${TMO:-30} s (curl exit $rc)"; return; }
  case "$code" in 2*) ;; *) echo "not run: the server did not accept the deploy: HTTP $code: $(last_line "$body")"; return ;; esac
  wait_deploy "application/$1" "$2"
}

# What deploy_watched printed, as the probes take it: SEEN is nothing when the deployment ended, however
# it ended, and why the bug could not be looked for when it did not.
deploy_seen() { # ENDING
  case "$1" in
    'not run: '*) SEEN="the deploy did not run (${1#not run: })" ;;
    timeout) SEEN="the deploy ended as timeout" ;;
    *) SEEN="" ;;
  esac
}

# Whether a container that exits at once is reported `done` (P04.S03). ENDING is what deploy_watched
# printed for its deploy and REPLICAS what its service showed. Only a deploy the server took, whose
# deployment then ended `done`, says so.
crash_reports_done() { # ENDING REPLICAS
  local text="a crash-looping container reports deployment 'done'"
  [ -n "$2" ] && text="$text (replicas $2)"
  deploy_seen "$1"
  if [ -z "$SEEN" ]; then [ "$1" = done ] && SEEN=present || SEEN=gone; fi
  known_bug "$text" P04.S03 "$SEEN" "failed deploy detection"
}

# Whether a member with no access to a project can read one of its applications by id (P14.S01), from
# the status CODE the server answered that member. Only a refusal says the bug is gone: 403, and the
# 404 that P14.S01 promises for what is not the member's. Any other answer is neither.
member_reads_app() { # CODE
  local text="a member with no project access can read an app by id"
  case "$1" in
    200) known_bug "$text" P14.S01 present "resource-level access" ;;
    403|404) known_bug "$text" P14.S01 gone "resource-level access" ;;
    *) known_bug "$text" P14.S01 "the server answered $1, neither with the application nor with a refusal" "resource-level access" ;;
  esac
}

# Whether an application assigned to a remote server was deployed to the local host (P03.S02). ENDING
# is what deploy_watched printed for its deploy and HERE `yes` when a service of it is on the local
# host. A service that is there says the bug is there, whatever became of the deployment; one that is
# not says it is gone only after a deploy that ran to its end.
remote_deploys_here() { # ENDING HERE
  local text="an app assigned to a remote server deploys to the local host"
  if [ "$2" = yes ]; then SEEN=present; else deploy_seen "$1"; [ -z "$SEEN" ] && SEEN=gone; fi
  known_bug "$text" P03.S02 "$SEEN" "remote server routing"
}

# Whether CPU and memory limits are on the whoami service (P04.S01), from what `docker service inspect`
# answered: RC is what it exited with and LIMITS what it printed of the task template's limits. Without
# the service there is nothing to read limits from.
limits_are_set() { # RC LIMITS
  local text="CPU and memory limits are never applied"
  if [ "$1" != 0 ] || [ -z "$2" ]; then known_bug "$text" P04.S01 "there is no service oxploy-whoami to read limits from (docker exit $1)" "resource limits"
  elif [ "$2" = "{}" ]; then known_bug "$text" P04.S01 present "resource limits"
  else known_bug "$text" P04.S01 gone "resource limits"; fi
}

# Asks for the OpenAPI document at URL and says whether it has no paths (P16.S01). Only a document can
# be counted: no answer, a status that is not a success, or a body that is not the document's JSON say
# nothing about the bug.
openapi_has_paths() { # URL
  local answer body code paths rc text="OpenAPI document has 0 paths"
  answer=$(curl -s -m "${TMO:-30}" -w '\n%{http_code}' "$1" -H "Cookie: __Host-oxploy_session=$COOKIE"); rc=$?
  body=${answer%$'\n'*}; code=${answer##*$'\n'}
  [ "$rc" = 0 ] || { known_bug "$text" P16.S01 "the server could not be asked for the document: no answer within ${TMO:-30} s (curl exit $rc)" "OpenAPI"; return; }
  case "$code" in 2*) ;; *) known_bug "$text" P16.S01 "the server answered HTTP $code, which is no document" "OpenAPI"; return ;; esac
  paths=$(printf '%s\n' "$body" | j "len(d.get('paths',{}))" 2>/dev/null)
  if [ -z "$paths" ]; then known_bug "$text" P16.S01 "the server answered HTTP $code with a body that is no OpenAPI document" "OpenAPI"
  elif [ "$paths" = 0 ]; then known_bug "$text" P16.S01 present "OpenAPI"
  else known_bug "$text" P16.S01 gone "OpenAPI"; fi
}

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
oxploy_env "$BIN" setup --proxy traefik --data-dir "$W/data" --database-url "$PG_URL" >/dev/null 2>&1; is "setup works on a fresh host" $? 0
is "setup started Swarm" "$(dd info --format '{{.Swarm.LocalNodeState}}')" active
is "setup created the shared network" "$(dd network ls -q -f name=^oxploy-network$ | wc -l | tr -d ' ')" 1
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
is "unknown API route is a 404" "$(status GET /does-not-exist)" 404

P=$(api POST /projects '{"name":"smoke"}' | j "d['id']"); need "project id" "$P"

echo "== Application from a Docker image"
A=$(api POST /applications "{\"name\":\"whoami\",\"project_id\":\"$P\",\"source_type\":\"docker\",\"docker_image\":\"traefik/whoami:v1.10\"}" | j "d['id']"); need "application id" "$A"
api POST /domains "{\"host\":\"whoami.smoke.test\",\"https\":false,\"port\":80,\"certificate_type\":\"none\",\"application_id\":\"$A\"}" >/dev/null
api POST "/applications/$A/deploy" '{}' >/dev/null
is "image app deploys on a clean install" "$(wait_deploy "application/$A" 30)" done
for _ in $(seq 1 15); do [ "$(dd service ls --format '{{.Replicas}}' -f name=oxploy-whoami)" = 1/1 ] && break; sleep 2; done
is "service reaches 1 replica" "$(dd service ls --format '{{.Replicas}}' -f name=oxploy-whoami)" 1/1
sleep 4
is "application domain routes through Traefik" "$(route whoami.smoke.test)" 200

echo "== Zero downtime and lifecycle"
ok=0; bad=0
( for _ in $(seq 1 40); do [ "$(route whoami.smoke.test)" = 200 ] && echo y || echo n; sleep 0.5; done > "$W/loop" ) &
loop=$!
sleep 2
zero_downtime "no failed requests during a redeploy" "$loop" "$A" "$W/loop"
api POST "/applications/$A/stop" '{}' >/dev/null
# A task can take a while to shut down, and shows as 1/0 until it has.
for _ in $(seq 1 15); do [ "$(dd service ls --format '{{.Replicas}}' -f name=oxploy-whoami)" = 0/0 ] && break; sleep 2; done
is "stop scales to zero" "$(dd service ls --format '{{.Replicas}}' -f name=oxploy-whoami)" 0/0
api POST "/applications/$A/start" '{}' >/dev/null; sleep 10
is "start restores service" "$(route whoami.smoke.test)" 200

echo "== Settings that must reach the container"
lim=$(dd service inspect oxploy-whoami --format '{{json .Spec.TaskTemplate.Resources.Limits}}'); lim_rc=$?
limits_are_set "$lim_rc" "$lim"
api POST "/applications/$A/save-environment" '{"env_vars":{"FOO":"bar"}}' >/dev/null
api POST "/applications/$A/deploy" '{}' >/dev/null; wait_deploy "application/$A" 30 >/dev/null
e=$(dd service inspect oxploy-whoami --format '{{json .Spec.TaskTemplate.ContainerSpec.Env}}')
case "$e" in *FOO=bar*) pass "env vars saved the way the admin sends them reach the container";; *) fail "env vars reach the container" "env: $e";; esac
is "saved env vars can be read back" "$(api GET "/applications/$A/environment" | j "d['env']")" FOO=bar
is "a typo in a request field is rejected" "$(status PATCH "/applications/$A" '{"descriptionn":"x"}')" 422

echo "== Failed containers"
# alpine exits immediately, so this service can never stay up.
B=$(api POST /applications "{\"name\":\"crashes\",\"project_id\":\"$P\",\"source_type\":\"docker\",\"docker_image\":\"alpine:3\"}" | j "d['id']"); need "crash application id" "$B"
s=$(deploy_watched "$B" 20); sleep 10
r=$(dd service ls --format '{{.Replicas}}' -f name=oxploy-crashes)
crash_reports_done "$s" "$r"
api DELETE "/applications/$B" >/dev/null

echo "== Build from Git"
G=$(api POST /applications "{\"name\":\"gitapp\",\"project_id\":\"$P\",\"build_type\":\"dockerfile\",\"source_type\":\"git\"}" | j "d['id']"); need "git application id" "$G"
api POST "/applications/$G/save-git-provider" '{"custom_git_url":"http://127.0.0.1:29200/","custom_git_branch":"main","custom_git_build_path":"/"}' >/dev/null
api POST "/applications/$G/deploy" '{}' >/dev/null
is "Dockerfile from a custom Git URL builds and deploys" "$(wait_deploy "application/$G" 60)" done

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
deploy_engine postgres "$PG"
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
is "a new channel receives events by default" "$(api GET "/notifications/$N" | j "d['app_deploy']")" True

TMO=60 api POST "/backups/$BK/manual/postgres" '{}' >/dev/null; sleep 12
is "backup file is listed" "$(api GET "/backups/$BK/files" | j "d['total']")" 1
psql_q 'delete from t' >/dev/null
TMO=120 api POST "/backups/$BK/restore" '{}' >/dev/null; sleep 15
is "restore brings the data back" "$(psql_q 'select x from t')" 42
is "backup event reaches the webhook" "$(grep -c database_backup "$W/sink.log")" 1

echo "== Notifications"
api POST "/applications/$A/redeploy" '{}' >/dev/null; wait_deploy "application/$A" 30 >/dev/null; sleep 3
[ "$(grep -c app_deploy "$W/sink.log")" -ge 1 ] && pass "deploy event reaches the webhook" || fail "deploy event reaches the webhook"
is "generic notification test sends" "$(status POST "/notifications/$N/test" '{}')" 200
DEAD=$(api POST /notifications/custom '{"name":"dead","endpoint":"http://127.0.0.1:9/hook"}' | j "d['notification_id']")
is "a failed notification test returns a failure status" "$(status POST "/notifications/$DEAD/test" '{}')" 502

echo "== Access control"
api POST /users "{\"email\":\"member@example.com\",\"password\":\"$PW\"}" >/dev/null
COOKIE=$(login member@example.com); need "member login cookie" "$COOKIE"
is "member cannot create a project" "$(status POST /projects '{"name":"x"}')" 403
member_reads_app "$(status GET "/applications/$A")"
COOKIE=$ADMIN_COOKIE

echo "== Database credentials are enforced"
if [ -n "${SMOKE_SKIP_DB_AUTH:-}" ]; then
  echo "SKIP   SMOKE_SKIP_DB_AUTH is set"
else
  DBPW=S3cretPw1
  container() { dd ps -q -f "name=$1" | head -1; }
  # Waits until a command in the named container exits 0: READY_SECONDS of wall clock at most, because
  # each probe takes seconds on its own under load. A refusal is waited out like silence: on a first
  # start the MongoDB image serves its port for a while before it has the user, and refuses the right
  # password then. Two things end the wait at once, since waiting cannot change them, and each prints
  # its reason for the FAIL line: the container has exited, or there is no container to ask.
  wait_ok() { # NAME COMMAND...
    local name=$1 n answer deadline; shift; deadline=$(( $(date +%s) + READY_SECONDS ))
    while :; do
      n=$(container "$name")
      if [ -z "$n" ]; then
        n=$(dd ps -aq -f "name=$name" | head -1)
        if [ -n "$n" ]; then echo "container $name $(dd inspect "$n" --format 'exited with code {{.State.ExitCode}}'); last log line: $(dd logs --tail 1 "$n" 2>&1 | head -1 | cut -c1-200)"
        else echo "there is no container named $name"; fi
        return 1
      fi
      answer=$(dd exec "$n" "$@" 2>&1) && return 0
      if [ "$(date +%s)" -ge "$deadline" ]; then echo "still not answering after ${READY_SECONDS} s: $(last_line "$answer")"; return 1; fi
      sleep 3
    done
  }
  # The check "X accepts its password", with wait_ok's reason on the FAIL line.
  accepts() { # LABEL NAME COMMAND...
    local label=$1 name=$2 reason; shift 2
    reason=$(wait_ok "$name" "$@") && pass "$label" || fail "$label" "$reason"
  }
  # Passes when the server refused a command: it ran and did not exit 0. A container that is not
  # running, or a command Docker could not start (exit 125 to 127), is a failure: nothing was refused.
  refused() { # LABEL NAME COMMAND...
    local label=$1 name=$2 n answer rc; shift 2
    n=$(container "$name")
    [ -n "$n" ] || { fail "$label" "no container named $name is running, so nothing refused anything"; return; }
    answer=$(dd exec "$n" "$@" 2>&1); rc=$?
    case "$rc" in
      0) fail "$label" "command succeeded without valid credentials" ;;
      125|126|127) fail "$label" "the command could not be run (exit $rc): $(last_line "$answer")" ;;
      *) pass "$label" ;;
    esac
  }
  # Creates a database and deploys it; DBID is its id. Returns 1, after a FAIL line, when the server
  # did not accept the deploy: the engine's other checks are then left out, because nothing could run.
  deploy_db() { # KIND CREATE-BODY
    DBID=$(api POST "/$1" "$2" | j "d['id']"); need "$1 id" "$DBID"
    deploy_engine "$1" "$DBID"
  }

  # An engine's checks run only when its deploy was accepted: with nothing started they could not
  # tell a refusal from a command that never ran.
  redis_checks() {
    RID=$DBID
    accepts "Redis accepts its password" rd1 env REDISCLI_AUTH=$DBPW redis-cli ping
    is "Redis refuses a client with no password" "$(dd exec "$(container rd1)" redis-cli ping 2>&1 | cut -c1-6)" NOAUTH
    api POST "/redis/$RID/change-password" '{"new_password":"N3wPassw0rd1"}' >/dev/null
    is "Redis password change applies to the running server" "$(dd exec -e REDISCLI_AUTH=N3wPassw0rd1 "$(container rd1)" redis-cli ping 2>&1)" PONG
  }
  mysql_checks() {
    accepts "MySQL accepts its password" my1 mysql -h127.0.0.1 -uapp -p$DBPW app -e 'select 1'
    refused "MySQL refuses a wrong password" my1 mysql -h127.0.0.1 -uapp -pwrong app -e 'select 1'
    refused "MySQL refuses root with no password" my1 mysql -h127.0.0.1 -uroot -e 'select 1'
  }
  mariadb_checks() {
    accepts "MariaDB accepts its password" ma1 mariadb -h127.0.0.1 -uapp -p$DBPW app -e 'select 1'
    refused "MariaDB refuses a wrong password" ma1 mariadb -h127.0.0.1 -uapp -pwrong app -e 'select 1'
    refused "MariaDB refuses root with no password" ma1 mariadb -h127.0.0.1 -uroot -e 'select 1'
  }
  mongo_checks() {
    accepts "MongoDB accepts its password" mo1 mongosh --quiet -u app -p $DBPW --authenticationDatabase admin --eval 'db.adminCommand({listDatabases:1})'
    refused "MongoDB refuses a client with no password" mo1 mongosh --quiet --eval 'db.adminCommand({listDatabases:1})'
  }
  libsql_checks() {
    sqlcall() { dd run --rm --network oxploy-network alpine:3 wget -q -S -O- --post-data='{"requests":[{"type":"execute","stmt":{"sql":"select 1"}},{"type":"close"}]}' --header 'Content-Type: application/json' "$@" http://li1:8080/v2/pipeline 2>&1; }
    BASIC=$(printf 'app:%s' "$DBPW" | base64)
    for _ in $(seq 1 30); do sqlcall --header "Authorization: Basic $BASIC" | grep -q ' 200 ' && break; sleep 3; done
    sqlcall --header "Authorization: Basic $BASIC" | grep -q ' 200 ' && pass "LibSQL accepts its credentials" || fail "LibSQL accepts its credentials"
    sqlcall | grep -q ' 401 ' && pass "LibSQL refuses a client with no credentials" || fail "LibSQL refuses a client with no credentials"
  }
  deploy_db redis "{\"name\":\"rd1\",\"app_name\":\"rd1\",\"database_password\":\"$DBPW\",\"environment_id\":\"$ENVID\"}" && redis_checks
  deploy_db mysql "{\"name\":\"my1\",\"app_name\":\"my1\",\"database_name\":\"app\",\"database_user\":\"app\",\"database_password\":\"$DBPW\",\"database_root_password\":\"R00tPw123\",\"environment_id\":\"$ENVID\"}" && mysql_checks
  deploy_db mariadb "{\"name\":\"ma1\",\"app_name\":\"ma1\",\"database_name\":\"app\",\"database_user\":\"app\",\"database_password\":\"$DBPW\",\"database_root_password\":\"R00tPw123\",\"environment_id\":\"$ENVID\"}" && mariadb_checks
  deploy_db mongo "{\"name\":\"mo1\",\"app_name\":\"mo1\",\"database_user\":\"app\",\"database_password\":\"$DBPW\",\"environment_id\":\"$ENVID\"}" && mongo_checks
  deploy_db libsql "{\"name\":\"li1\",\"app_name\":\"li1\",\"database_user\":\"app\",\"database_password\":\"$DBPW\",\"environment_id\":\"$ENVID\"}" && libsql_checks
fi

echo "== Multi-server"
SID=$(api POST /servers "{\"name\":\"remote\",\"ip_address\":\"203.0.113.10\",\"port\":22,\"username\":\"root\",\"organization_id\":\"$ORG\"}" | j "d['id']"); need "server id" "$SID"
R=$(api POST /applications "{\"name\":\"remoteapp\",\"project_id\":\"$P\",\"server_id\":\"$SID\",\"source_type\":\"docker\",\"docker_image\":\"traefik/whoami:v1.10\"}" | j "d['id']"); need "remote application id" "$R"
s=$(deploy_watched "$R" 30)
# A service can be a moment behind the deployment that made it, so the list is asked again before a
# missing one is believed. A deploy that did not run made nothing, so one look is enough.
here=no
for _ in 1 2 3 4 5; do
  if dd service ls --format '{{.Name}}' | grep -q remoteapp; then here=yes; break; fi
  case "$s" in 'not run: '*|timeout) break ;; *) sleep 2 ;; esac
done
remote_deploys_here "$s" "$here"

echo "== API document"
openapi_has_paths "$API/settings/openapi"

echo "== Delete"
is "application delete" "$(status DELETE "/applications/$G")" 200
sleep 6; is "delete removes the service" "$(dd service ls --format '{{.Name}}' | grep -c gitapp)" 0

echo
[ "$FAILS" = 0 ] && echo "Smoke finished: no unexpected failures." || echo "Smoke finished: $FAILS unexpected failures."
exit $((FAILS > 0))
