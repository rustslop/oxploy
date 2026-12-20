#!/usr/bin/env bash
# P16.S04/S11/S15 proof on GitHub native Docker (workflow_dispatch only):
# installer compose on the signed fork image, release check via
# OXPLOY_RELEASES_URL, broken-image rollback, recreate persistence,
# a live scheduled auto-update firing against a local releases stand-in
# (PLT-004: the panel recreated on stand-in env, auto-update enabled with
# a window covering now, and its own 5-minute first tick must start the
# update with no manual POST), conditional upgrade to the signed
# v0.1.4 release. See ci.yml job panel-update-proof.
set -u
WT=$(cd "$(dirname "$0")/.." && pwd)
WORK=$(mktemp -d /tmp/p16-upd2.XXXXXX)
mkdir -p "$WORK"
PASSN=0
FAILN=0
SKIPN=0
check() {
  if [ "$2" = "0" ]; then echo "PASS: $1"; PASSN=$((PASSN+1)); else echo "FAIL: $1 ($3)"; FAILN=$((FAILN+1)); fi
}
skip() { echo "SKIP: $1 ($2)"; SKIPN=$((SKIPN+1)); }
D() { docker "$@"; }
cleanup() {
  if [ -n "${LIVELOG_PID:-}" ]; then kill "$LIVELOG_PID" >/dev/null 2>&1 || true; fi
  if [ "${P16_KEEP:-0}" = "1" ]; then echo "KEEP set: leaving stack up"; return; fi
  D compose -p p16inst -f "$WORK/installer-compose.yml" down -v --timeout 10 >/dev/null 2>&1
  D rm -f p16-reg >/dev/null 2>&1
  D rm -f p16-releases >/dev/null 2>&1
  D rmi localhost:20063/oxploy:broken >/dev/null 2>&1
  echo "cleanup done"
}
trap cleanup EXIT
echo "== preflight: real signed images =="
D pull ghcr.io/hmziqagent/oxploy:v0.1.2 > "$WORK/pull-v010.log" 2>&1
check "pull ghcr.io/hmziqagent/oxploy:v0.1.2" "$?" "$(tail -n 3 $WORK/pull-v010.log)"
V014=0
BRANCH_VERSION=$(sed -n 's/^version = "\(.*\)"/\1/p' "$WT/core/crates/oxploy-cli/Cargo.toml" | head -n 1)
D pull ghcr.io/hmziqagent/oxploy:v0.1.4 > "$WORK/pull-v014.log" 2>&1
if [ "$?" = "0" ] && [ "$BRANCH_VERSION" != "0.1.4" ]; then
  V014=1; echo "v0.1.4 image available"
elif [ "$BRANCH_VERSION" = "0.1.4" ]; then
  echo "branch already runs 0.1.4 with newer migrations than the signed v0.1.4 tag; skipping the signed-image upgrade clause"
else
  echo "v0.1.4 image not available yet"
fi
echo "== branch panel image (signed v0.1.2 base + this branch binary) =="
cat > "$WORK/Dockerfile.branch" <<'DEOF'
FROM rust:1.100-bookworm AS builder
WORKDIR /src
COPY core /src/core
RUN rm -rf /src/core/target && cd /src/core && cargo build -p oxploy-cli
FROM ghcr.io/hmziqagent/oxploy:v0.1.2
COPY --from=builder /src/core/target/debug/oxploy /usr/local/bin/oxploy
COPY p16-admin-dist /usr/local/share/oxploy/admin
DEOF
rm -rf "$WT/p16-admin-dist"
cp -r "$WT/admin/dist" "$WT/p16-admin-dist"
D build -q -f "$WORK/Dockerfile.branch" -t localhost:20063/oxploy:branch "$WT" > "$WORK/build-branch.log" 2>&1
rm -rf "$WT/p16-admin-dist"
check "build branch panel image" "$?" "$(tail -n 3 $WORK/build-branch.log)"
D rm -f p16-reg >/dev/null 2>&1
D run -d --name p16-reg -p 20063:5000 registry:2 >/dev/null 2>&1
sleep 2
D push localhost:20063/oxploy:branch > "$WORK/push-branch.log" 2>&1
check "push branch panel image" "$?" "$(tail -n 3 $WORK/push-branch.log)"
echo "== compose renders (S11/S15 mount) =="
cat > "$WORK/extract-compose.py" <<'PYEOF'
import os, pathlib, re, sys
wt = pathlib.Path(sys.argv[1])
src = (wt / "core/install.sh").read_text()
m = re.search(r"<<COMPOSE\n(.*?)\nCOMPOSE\n", src, re.S)
assert m, "install.sh compose heredoc not found"
rendered = m.group(1)
rendered = rendered.replace("$" + "{IMAGE}", "localhost:20063/oxploy:branch")
rendered = rendered.replace("$" + "{PORT}", "20061")
rendered = rendered.replace("$" + "{SECRET}", "p16-test-secret-value")
rendered = rendered.replace("$" + "{POSTGRES_PASSWORD}", "p16pw")
assert "oxploy-config:/etc/oxploy" in rendered
lines = rendered.splitlines()
out = []
for line in lines:
    out.append(line)
    if line.strip().startswith("- OXPLOY_SECRET="):
        out.append("      - OXPLOY_RELEASES_URL=https://api.github.com/repos/hmziqagent/oxploy/releases")
        out.append("      - OXPLOY_UPDATE_IMAGE_REPOSITORY=ghcr.io/hmziqagent/oxploy")
        if os.environ.get("GH_TOKEN"):
            out.append("      - OXPLOY_GITHUB_TOKEN=" + os.environ["GH_TOKEN"])
    if line.strip() == "container_name: oxploy":
        out.append('    command: ["--no-setup"]')
rendered = "\n".join(out) + "\n"
assert "OXPLOY_RELEASES_URL" in rendered and "--no-setup" in rendered
pathlib.Path(sys.argv[2]).write_text(rendered)
print("installer compose rendered (fork image, fork release env, --no-setup)")
dev = (wt / "docker-compose.dev.yml").read_text()
assert "oxploy-config:/etc/oxploy" in dev
print("docker-compose.dev.yml carries oxploy-config:/etc/oxploy")
PYEOF
python3 "$WORK/extract-compose.py" "$WT" "$WORK/installer-compose.yml"
check "installer compose renders with mounts and fork env" "$?" "extractor failed"
D compose -f "$WT/docker-compose.dev.yml" config > "$WORK/devcompose-render.yml" 2> "$WORK/devcompose.err"
check "docker-compose.dev.yml renders" "$?" "$(cat $WORK/devcompose.err)"
grep -q "oxploy-config" "$WORK/devcompose-render.yml"
check "dev compose names oxploy-config volume" "$?" "grep found nothing"
echo "== broken image from the real v0.1.2 =="
rm -rf "$WORK/broken"
mkdir -p "$WORK/broken"
printf '%s\n' '#!/bin/sh' 'if [ "$1" = "serve" ]; then' '  echo "deliberately broken panel: serve refuses to start" >&2' '  exit 1' 'fi' 'exec /usr/local/bin/oxploy-real "$@"' > "$WORK/broken/oxploy"
printf '%s\n' 'FROM localhost:20063/oxploy:branch' 'RUN mv /usr/local/bin/oxploy /usr/local/bin/oxploy-real' 'COPY oxploy /usr/local/bin/oxploy' 'RUN chmod +x /usr/local/bin/oxploy' > "$WORK/broken/Dockerfile"
D rm -f p16-reg >/dev/null 2>&1
D run -d --name p16-reg -p 20063:5000 registry:2 >/dev/null 2>&1
sleep 2
D build -q -t localhost:20063/oxploy:broken "$WORK/broken" > "$WORK/build-broken.log" 2>&1
check "build broken image from real v0.1.2" "$?" "$(tail -n 3 $WORK/build-broken.log)"
D push localhost:20063/oxploy:broken > "$WORK/push-broken.log" 2>&1
check "push broken image to local registry" "$?" "$(tail -n 3 $WORK/push-broken.log)"
echo "== scheduled auto-update image: branch copy with a v9.9.9 marker, tagged v9.9.9 =="
mkdir -p "$WORK/v99"
printf '%s\n' 'FROM localhost:20063/oxploy:branch' 'LABEL oxploy.sched-proof="v9.9.9"' 'RUN echo sched-proof-v9.9.9 > /etc/oxploy-sched-proof.txt' > "$WORK/v99/Dockerfile"
D build -q -t localhost:20063/oxploy:v9.9.9 "$WORK/v99" > "$WORK/build-v99.log" 2>&1
check "build the v9.9.9 image (branch copy plus the sched-proof marker file)" "$?" "$(tail -n 3 $WORK/build-v99.log)"
rm -rf "$WORK/v99"
D push localhost:20063/oxploy:v9.9.9 > "$WORK/push-v99.log" 2>&1
check "push the v9.9.9 image to the local registry (the scheduled pass pulls it by that tag)" "$?" "$(tail -n 3 $WORK/push-v99.log)"
rm -rf "$WORK/broken"
echo "== installer stack up =="
D compose -p p16inst -f "$WORK/installer-compose.yml" up -d > "$WORK/up.log" 2>&1
check "installer compose up" "$?" "$(tail -n 5 $WORK/up.log)"
wait_health() {
  n=0
  while [ $n -lt 75 ]; do
    if curl -fsS -m 5 http://127.0.0.1:20061/api/v1/health >/dev/null 2>&1; then return 0; fi
    n=$((n+1)); sleep 4
  done
  return 1
}
wait_health
check "panel healthy" "$?" "no health answer; logs: $(D logs --tail 15 oxploy 2>&1 | tail -n 5)"
D exec oxploy oxploy setup-admin --email admin@p16.test --password "P16Secret1" > "$WORK/setupadmin.log" 2>&1
check "setup-admin creates the admin" "$?" "$(tail -n 3 $WORK/setupadmin.log)"
JAR="$WORK/cookies.txt"
login() {
  curl -fsS -m 15 -c "$1" -H "content-type: application/json" -d "{\"email\":\"admin@p16.test\",\"password\":\"P16Secret1\"}" http://127.0.0.1:20061/api/v1/auth/login >/dev/null 2>&1
}
login "$JAR"
check "admin login" "$?" "login curl failed"
echo "== release check against the fork (OXPLOY_RELEASES_URL) =="
code=$(curl -sS -m 20 -b "$JAR" -X POST -H "content-type: application/json" -d "{}" -w "%{http_code}" -o "$WORK/update-data.json" http://127.0.0.1:20061/api/v1/settings/update-data 2> "$WORK/update-data.err" || true)
if [ "$code" = "200" ]; then res=0; else res=1; fi
check "POST /settings/update-data answers" "$res" "code=$code body=$(cat $WORK/update-data.json) err=$(cat $WORK/update-data.err) panel-log: $(D logs --tail 15 oxploy 2>&1 | tail -n 5)"
python3 - "$WORK/update-data.json" <<'PY'
import json, sys
d = json.load(open(sys.argv[1]))
ok = d.get("latestVersion") == "0.1.4" and d.get("image") == "ghcr.io/hmziqagent/oxploy:v0.1.4" and d.get("updateAvailable") == (d.get("currentVersion") != "0.1.4")
print("update-data:", d)
sys.exit(0 if ok else 1)
PY
check "update-data reads the fork latest release (v0.1.4 from a v0.1.2 panel, fork image)" "$?" "$(cat $WORK/update-data.json)"
code=$(curl -sS -m 20 -b "$JAR" -w "%{http_code}" -o "$WORK/changelog.json" "http://127.0.0.1:20061/api/v1/settings/changelog?limit=3" 2> "$WORK/changelog.err" || true)
if [ "$code" = "200" ]; then res=0; else res=1; fi
check "GET /settings/changelog answers" "$res" "code=$code body=$(cat $WORK/changelog.json) err=$(cat $WORK/changelog.err)"
python3 - "$WORK/changelog.json" <<'PY'
import json, sys
d = json.load(open(sys.argv[1]))
entries = d.get("entries") or []
ok = bool(entries) and entries[0].get("tag_name") == "v0.1.4"
print("changelog top:", entries[0] if entries else None)
sys.exit(0 if ok else 1)
PY
check "changelog lists v0.1.4 first" "$?" "$(cat $WORK/changelog.json)"
echo "== update to the v9.9.9 image from the Updates page in a browser =="
( cd "$WT/admin" && OXPLOY_UPDATE_URL=http://127.0.0.1:20061 OXPLOY_UPDATE_EMAIL=admin@p16.test OXPLOY_UPDATE_PASSWORD=P16Secret1 OXPLOY_UPDATE_IMAGE=localhost:20063/oxploy:v9.9.9 bunx playwright test --config playwright.update.config.ts )
check "the Updates page started a real panel update and followed it to done" "$?" "browser update test failed"
wait_health
check "panel healthy after the browser-driven update" "$?" "no health after browser update"
D exec oxploy sh -c "cat /etc/oxploy-sched-proof.txt" 2>/dev/null | grep -q sched-proof-v9.9.9
check "panel carries the v9.9.9 marker after the browser-driven update" "$?" "marker missing after browser update"
login "$JAR"
check "re-login after the browser-driven update" "$?" "login failed after browser update"

echo "== marker project and data-dir file =="
python3 - "$JAR" <<'PY' > "$WORK/marker.env"
import json, sys, urllib.request
cookie_token = ""
for _line in open(sys.argv[1]):
    if "__Host-oxploy_session" in _line:
        cookie_token = _line.rstrip().split("\t")[-1]
opener = urllib.request.build_opener()
def call(method, path, body=None):
    data = json.dumps(body).encode() if body is not None else None
    req = urllib.request.Request("http://127.0.0.1:20061/api/v1" + path, data=data, method=method, headers={"content-type":"application/json", "Cookie": "__Host-oxploy_session=" + cookie_token})
    with opener.open(req, timeout=30) as r:
        return json.loads(r.read() or b"{}")
users = call("GET", "/users?limit=50")["data"]
me = [u for u in users if u.get("email") == "admin@p16.test"][0]
orgs = call("GET", "/organizations?limit=50").get("data") or []
mine = [o for o in orgs if o.get("owner_id") == me["id"]]
org = next((o for o in mine if "Default" in o.get("name", "")), mine[0] if mine else call("POST", "/organizations", {"name":"P16 Org","owner_id":me["id"]}))
proj = call("POST", "/projects", {"name":"P16 Marker","organization_id":org["id"]})
print("PROJECT_ID=" + proj["id"])
PY
check "marker project created over the API" "$?" "marker flow failed"
. "$WORK/marker.env"
PROJECT_ID=${PROJECT_ID:-}
echo "marker project: $PROJECT_ID"
D exec oxploy sh -c "echo p16-marker > /etc/oxploy/p16-marker.txt"
check "marker file written in data dir" "$?" "exec write failed"
D inspect oxploy --format "{{json .Mounts}}" > "$WORK/mounts.json"
grep -q "/etc/oxploy" "$WORK/mounts.json"
check "panel container mounts a volume at /etc/oxploy" "$?" "$(cat $WORK/mounts.json)"
trigger_update() {
  curl -sS -m 30 -b "$JAR" -H "content-type: application/json" -d "$1" -w "\n%{http_code}" http://127.0.0.1:20061/api/v1/settings/update-server
}
poll_outcome() {
  want="$1"; tries="$2"; n=0
  while [ $n -lt $tries ]; do
    out=$(curl -fsS -m 10 -b "$JAR" http://127.0.0.1:20061/api/v1/settings/update-status 2>/dev/null || true)
    printf "%s" "$out" > "$WORK/last-poll-status.json"
    got=$(printf "%s" "$out" | python3 -c "import json,sys; d=json.load(sys.stdin); print((d.get('last') or {}).get('outcome') or '')" 2>/dev/null || true)
    echo "poll outcome=$got"
    if [ "$got" = "$want" ]; then printf "%s" "$out" > "$WORK/last-status.json"; return 0; fi
    n=$((n+1)); sleep 10
  done
  return 1
}
fail_detail() {
  python3 -c "import json,sys; d=json.load(open(sys.argv[1])); l=d.get('last') or {}; print('error=%s' % l.get('error')); print('log-tail=%s' % (d.get('log') or '')[-1200:])" "$WORK/last-poll-status.json" 2>/dev/null || echo "no poll status captured"
}
echo "== update to the deliberately broken image (expect rolled_back) =="
trigger_update "{\"image\":\"localhost:20063/oxploy:broken\"}" | tee "$WORK/broken-start.txt"
grep -q "202" "$WORK/broken-start.txt"
check "broken update accepted (202)" "$?" "$(cat $WORK/broken-start.txt)"
poll_outcome rolled_back 90
check "broken update rolled back" "$?" "outcome never became rolled_back"
wait_health
check "panel healthy again after rollback" "$?" "no health after rollback"
login "$JAR"
check "re-login after rollback" "$?" "login failed after rollback; panel log: $(D logs --tail 20 oxploy 2>&1 | tail -n 8)"
code=$(curl -sS -m 15 -b "$JAR" -w "%{http_code}" -o "$WORK/project-after-rollback.json" "http://127.0.0.1:20061/api/v1/projects/$PROJECT_ID" 2>/dev/null || true)
if [ "$code" = "200" ]; then res=0; else res=1; fi
check "marker project intact after rollback" "$res" "code=$code body=$(cat $WORK/project-after-rollback.json) updater-log=$(python3 -c "import json; d=json.load(open('$WORK/last-status.json')); print((d.get('last') or {}).get('error')); print(d.get('log','')[-800:])" 2>/dev/null) panel-log: $(D logs --tail 20 oxploy 2>&1 | tail -n 8)"
D exec oxploy sh -c "cat /etc/oxploy/p16-marker.txt" 2>/dev/null | grep -q p16-marker
check "data-dir marker intact after rollback" "$?" "marker missing after rollback"
grep -q "before-update.dump" "$WORK/last-status.json" 2>/dev/null
check "status names the pre-update dump" "$?" "$(cat $WORK/last-status.json 2>/dev/null)"
curl -fsS -m 15 -b "$JAR" http://127.0.0.1:20061/api/v1/settings/update-status > "$WORK/status-after-rollback.json" 2>/dev/null
check "GET /settings/update-status reads the rolled-back update from the data dir" "$?" "status endpoint failed"
echo "== force-recreate keeps the data dir (S15) =="
D compose -p p16inst -f "$WORK/installer-compose.yml" up -d --force-recreate oxploy > "$WORK/recreate.log" 2>&1
check "compose force-recreate oxploy" "$?" "$(tail -n 3 $WORK/recreate.log)"
wait_health
check "panel healthy after recreate" "$?" "no health after recreate"
D exec oxploy sh -c "cat /etc/oxploy/p16-marker.txt" 2>/dev/null | grep -q p16-marker
check "data-dir marker survives container recreate" "$?" "marker missing after recreate"
echo "== scheduled auto-update: a live scheduled pass starts an update (PLT-004) =="
echo "no POST /settings/update-server happens in this phase: the only update trigger allowed here is spawn_auto_update's own tick"
mkdir -p "$WORK/standin"
cat > "$WORK/standin/state.json" <<'JSONEOF'
{"tag_name":"v9.9.9","name":"Oxploy v9.9.9 (stand-in)","body":"Scheduled auto-update proof release.","published_at":"2026-12-15T00:00:00Z","html_url":"https://example.invalid/oxploy/releases/v9.9.9","prerelease":false,"draft":false}
JSONEOF
cat > "$WORK/standin/standin.py" <<'PYEOF'
import json, time
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from urllib.parse import urlparse

class Handler(BaseHTTPRequestHandler):
    def log_message(self, format, *args):
        pass
    def do_GET(self):
        with open("/standin/state.json") as f:
            state = json.load(f)
        path = urlparse(self.path).path.rstrip("/") or "/"
        ts = time.strftime("%Y-%m-%dT%H:%M:%SZ", time.gmtime())
        print(ts + " GET " + self.path + " from " + self.client_address[0] + " tag=" + str(state.get("tag_name")), flush=True)
        if path.endswith("/releases/latest"):
            body, code = json.dumps(state).encode(), 200
        elif path.endswith("/releases"):
            body, code = json.dumps([state]).encode(), 200
        else:
            body, code = b"{}", 404
        self.send_response(code)
        self.send_header("content-type", "application/json")
        self.send_header("content-length", str(len(body)))
        self.end_headers()
        self.wfile.write(body)

ThreadingHTTPServer(("0.0.0.0", 18081), Handler).serve_forever()
PYEOF
PANEL_NET=$(D inspect oxploy --format '{{range $k,$v := .NetworkSettings.Networks}}{{$k}} {{end}}' 2>/dev/null | awk '{print $1}')
echo "panel network for the releases stand-in: ${PANEL_NET:-unknown}"
if [ -n "$PANEL_NET" ]; then res=0; else res=1; fi
check "panel container is on a named network the stand-in can join" "$res" "inspect found no network"
D pull python:3-alpine > "$WORK/pull-python.log" 2>&1
check "pull python:3-alpine for the releases stand-in" "$?" "$(tail -n 2 $WORK/pull-python.log)"
D rm -f p16-releases >/dev/null 2>&1
D run -d --name p16-releases --network "$PANEL_NET" -v "$WORK/standin:/standin:ro" -p 18081:18081 python:3-alpine python3 /standin/standin.py > "$WORK/standin-up.log" 2>&1
check "releases stand-in container up on the panel network" "$?" "$(cat $WORK/standin-up.log)"
n=0; standin_ok=1
while [ $n -lt 30 ]; do
  if curl -fsS -m 3 http://127.0.0.1:18081/releases/latest > "$WORK/standin-latest.json" 2>/dev/null; then standin_ok=0; break; fi
  n=$((n+1)); sleep 2
done
check "releases stand-in answers /releases/latest" "$standin_ok" "$(D logs --tail 10 p16-releases 2>&1)"
python3 - "$WORK/standin-latest.json" <<'PY'
import json, sys
d = json.load(open(sys.argv[1]))
print("stand-in latest:", d.get("tag_name"))
sys.exit(0 if d.get("tag_name") == "v9.9.9" else 1)
PY
check "releases stand-in reports v9.9.9 (newer than the running 0.1.3 panel)" "$?" "$(cat $WORK/standin-latest.json 2>/dev/null)"
cp "$WORK/installer-compose.yml" "$WORK/installer-compose.fork.yml"
python3 - "$WORK/installer-compose.yml" <<'PY'
import pathlib, sys
p = pathlib.Path(sys.argv[1])
t = p.read_text()
old_url = "OXPLOY_RELEASES_URL=https://api.github.com/repos/hmziqagent/oxploy/releases"
old_repo = "OXPLOY_UPDATE_IMAGE_REPOSITORY=ghcr.io/hmziqagent/oxploy"
assert t.count(old_url) == 1 and t.count(old_repo) == 1, "fork env lines not found exactly once"
t = t.replace(old_url, "OXPLOY_RELEASES_URL=http://p16-releases:18081/releases")
t = t.replace(old_repo, "OXPLOY_UPDATE_IMAGE_REPOSITORY=localhost:20063/oxploy")
p.write_text(t)
print("compose env now: stand-in releases URL + local image repository")
PY
check "compose env pointed at the stand-in releases and the local image repository" "$?" "env swap failed"
BOOT_EPOCH=$(date +%s)
echo "recreating the panel at epoch $BOOT_EPOCH; spawn_auto_update's first tick is due 5 minutes after this panel boots"
D compose -p p16inst -f "$WORK/installer-compose.yml" up -d --force-recreate oxploy > "$WORK/recreate-sched.log" 2>&1
check "panel recreated on the stand-in env (fresh scheduler clock)" "$?" "$(tail -n 3 $WORK/recreate-sched.log)"
wait_health
check "panel healthy on the stand-in env" "$?" "no health; panel log: $(D logs --tail 15 oxploy 2>&1 | tail -n 5)"
login "$JAR"
check "re-login on the stand-in panel" "$?" "login failed"
curl -fsS -m 15 -b "$JAR" http://127.0.0.1:20061/api/v1/settings/update-status > "$WORK/status-before-sched.json" 2>/dev/null
check "update-status readable before the scheduled pass" "$?" "status endpoint failed"
PREV_STARTED=$(python3 -c "import json,sys; d=json.load(open(sys.argv[1])); l=d.get('last') or {}; print(l.get('startedAt') or 0)" "$WORK/status-before-sched.json" 2>/dev/null)
if [ -z "$PREV_STARTED" ]; then PREV_STARTED=0; fi
echo "before the scheduled pass: last update started_at=$PREV_STARTED (the manual broken-image update, automatic=false); this phase POSTs no update"
curl -fsS -m 15 -b "$JAR" http://127.0.0.1:20061/api/v1/settings/auto-update > "$WORK/auto-before.json" 2>/dev/null
cat "$WORK/auto-before.json"; echo
python3 - "$WORK/auto-before.json" > "$WORK/window.env" <<'PY'
import json, sys
from datetime import datetime, timedelta, timezone
d = json.load(open(sys.argv[1]))
tzname = (d.get("timezone") or "UTC").strip() or "UTC"
tz = None
try:
    from zoneinfo import ZoneInfo
    tz = ZoneInfo(tzname)
except Exception as e:
    print(f"WARN: zone {tzname} unavailable ({e}); falling back to UTC", file=sys.stderr)
    tz = timezone.utc
    tzname = "UTC"
now = datetime.now(tz)
start = (now - timedelta(hours=1)).replace(second=0, microsecond=0)
end = (now + timedelta(hours=2)).replace(second=0, microsecond=0)
window = start.strftime("%H:%M") + "-" + end.strftime("%H:%M")
print("WINDOW=" + window)
print("WINDOW_TZ=" + tzname)
print(f"now in {tzname}: {now.isoformat()}; window {window} covers the tick 5 minutes after boot (an overnight window wraps, Window::contains handles from>to)", file=sys.stderr)
PY
. "$WORK/window.env"
echo "computed auto-update window: $WINDOW in $WINDOW_TZ at boot+$(( $(date +%s) - BOOT_EPOCH ))s (first tick at boot+300s)"
printf '{"enabled":true,"window":"%s"}' "$WINDOW" > "$WORK/auto-put.json"
code=$(curl -sS -m 15 -b "$JAR" -X PUT -H "content-type: application/json" -d @"$WORK/auto-put.json" -w "%{http_code}" -o "$WORK/auto-after-put.json" http://127.0.0.1:20061/api/v1/settings/auto-update || true)
if [ "$code" = "200" ]; then res=0; else res=1; fi
check "PUT /settings/auto-update enables the schedule with a window covering now (still no manual update POST)" "$res" "code=$code body=$(cat $WORK/auto-after-put.json 2>/dev/null)"
python3 - "$WORK/auto-after-put.json" "$WINDOW" <<'PY'
import json, sys
d = json.load(open(sys.argv[1]))
print("auto-update after PUT:", d)
sys.exit(0 if d.get("enabled") is True and d.get("window") == sys.argv[2] else 1)
PY
check "auto-update reads back enabled with the computed window and timezone" "$?" "$(cat $WORK/auto-after-put.json 2>/dev/null)"
PANEL_ID=$(D inspect oxploy --format '{{.Id}}' 2>/dev/null || true)
: > "$WORK/panel-live.log"
D logs -f "$PANEL_ID" > "$WORK/panel-live.log" 2>/dev/null &
LIVELOG_PID=$!
echo "following the panel logs by container id $PANEL_ID (follower pid $LIVELOG_PID) from before enabling, so the scheduled trigger line is captured even though the swap renames and then removes this container"
PREV_STANDIN_LINES=$(D logs p16-releases 2>/dev/null | wc -l)
echo "stand-in log lines before enabling: $PREV_STANDIN_LINES; waiting for the scheduled tick (poll cap 12 minutes at 3s cadence, expected at boot+~300s plus the updater run; the updater itself took 14s in run 49445202516, so the panel log is grepped every iteration before the container swap replaces it)..."
SCHED_OK=1
LOGFOUND=1
n=0
while [ $n -lt 240 ]; do
  out=$(curl -fsS -m 10 -b "$JAR" http://127.0.0.1:20061/api/v1/settings/update-status 2>/dev/null || true)
  info=$(printf "%s" "$out" | python3 -c "import json,sys; d=json.load(sys.stdin); l=d.get('last') or {}; print('%s %s %s %s %s' % (l.get('startedAt') or 0, 'True' if l.get('automatic') else 'False', l.get('outcome') or '-', l.get('toImage') or '-', d.get('running')))" 2>/dev/null || true)
  S_START=0; S_AUTO=False; S_OUTCOME=-; S_TO=-; S_RUN=False
  if [ -n "$info" ]; then set -- $info; S_START=$1; S_AUTO=$2; S_OUTCOME=$3; S_TO=$4; S_RUN=$5; fi
  if [ "$LOGFOUND" != "0" ]; then
    if D logs oxploy 2>/dev/null | grep -a -q -E "started an update of itself|an update of the panel was started"; then
      LOGFOUND=0
      echo "panel log line seen: the panel started an update of itself (scheduled tick, captured before the swap replaces this container)"
      D logs oxploy > "$WORK/panel-sched-trigger.log" 2>/dev/null || true
    fi
  fi
  echo "scheduled poll $n at boot+$(( $(date +%s) - BOOT_EPOCH ))s: started_at=$S_START automatic=$S_AUTO outcome=$S_OUTCOME to_image=$S_TO running=$S_RUN"
  if [ "$S_AUTO" = "True" ] && [ "$S_OUTCOME" != "-" ] && [ "$S_TO" = "localhost:20063/oxploy:v9.9.9" ]; then
    printf "%s" "$out" > "$WORK/sched-status.json"
    SCHED_OK=0
    break
  fi
  n=$((n+1)); sleep 3
done
kill "$LIVELOG_PID" >/dev/null 2>&1 || true
sleep 1
if grep -a -q -E "started an update of itself|an update of the panel was started" "$WORK/panel-live.log"; then
  LOGFOUND=0
  echo "panel live-log trigger lines (captured by container id, before the swap removed that container):"
  grep -a -E "started an update of itself|an update of the panel was started" "$WORK/panel-live.log" | head -n 4
fi
check "scheduled pass started an update on its own (automatic=true to localhost:20063/oxploy:v9.9.9, no manual POST /settings/update-server in this phase)" "$SCHED_OK" "last poll info=$info; status-before=$(cat $WORK/status-before-sched.json 2>/dev/null); panel log: $(D logs --tail 20 oxploy 2>&1 | tail -n 8); stand-in log: $(D logs --tail 20 p16-releases 2>&1 | tail -n 8)"
python3 - "$WORK/sched-status.json" "$BOOT_EPOCH" "$PREV_STARTED" <<'PY'
import json, sys
d = json.load(open(sys.argv[1]))
l = d.get("last") or {}
boot, prev = int(sys.argv[2]), int(sys.argv[3])
print("scheduled last:", l)
ok = (l.get("automatic") is True and l.get("startedAt", 0) >= boot and l.get("startedAt", 0) > prev
      and l.get("toImage") == "localhost:20063/oxploy:v9.9.9" and l.get("outcome") == "done")
sys.exit(0 if ok else 1)
PY
check "scheduled update-status: automatic, started_at after this boot and after the manual update, outcome done" "$?" "$(cat $WORK/sched-status.json 2>/dev/null)"
if [ "$LOGFOUND" = "0" ]; then echo "EVIDENCE: panel log trigger line captured in the live log (lines above)"; else echo "EVIDENCE: panel trigger log line not captured (auto_update_pass warns after start() returns while the updater is already stopping this panel, so the line races the container stop); the scheduled tick is proven by automatic=true + startedAt after this boot + the stand-in GET recorded above, with no manual POST in this phase"; fi
D logs p16-releases > "$WORK/standin-after.log" 2>/dev/null || true
tail -n +$((PREV_STANDIN_LINES+1)) "$WORK/standin-after.log" > "$WORK/standin-new.log" 2>/dev/null || true
echo "stand-in requests since enabling:"; cat "$WORK/standin-new.log"
grep -q "GET /releases/latest" "$WORK/standin-new.log"
check "releases stand-in recorded the scheduled pass's own GET /releases/latest after enabling" "$?" "no new stand-in request; log: $(cat $WORK/standin-new.log 2>/dev/null)"
wait_health
check "panel healthy after the scheduled update (on the v9.9.9 image)" "$?" "no health after scheduled update"
login "$JAR"
code=$(curl -sS -m 15 -b "$JAR" -w "%{http_code}" -o "$WORK/project-after-sched.json" "http://127.0.0.1:20061/api/v1/projects/$PROJECT_ID" 2>/dev/null || true)
if [ "$code" = "200" ]; then res=0; else res=1; fi
check "marker project intact after the scheduled update" "$res" "code=$code body=$(cat $WORK/project-after-sched.json 2>/dev/null)"
D exec oxploy sh -c "cat /etc/oxploy/p16-marker.txt" 2>/dev/null | grep -q p16-marker
check "data-dir marker intact after the scheduled update" "$?" "marker missing after scheduled update"
V99ID=$(D inspect --format "{{.Id}}" localhost:20063/oxploy:v9.9.9 2>/dev/null || true)
PANELIMG=$(D inspect oxploy --format "{{.Image}}" 2>/dev/null || true)
if [ -n "$V99ID" ] && [ "$PANELIMG" = "$V99ID" ]; then res=0; else res=1; fi
check "panel now runs the v9.9.9 image the scheduled pass pulled" "$res" "panel image $PANELIMG != v9.9.9 $V99ID"
D exec oxploy sh -c "cat /etc/oxploy-sched-proof.txt" 2>/dev/null | grep -q sched-proof-v9.9.9
check "the running panel carries the v9.9.9 marker file (not the branch image it booted from)" "$?" "marker file missing in the running panel"
echo "== scheduled phase done: disable auto-update, restore the fork env =="
printf '{"enabled":false}' > "$WORK/auto-off.json"
code=$(curl -sS -m 15 -b "$JAR" -X PUT -H "content-type: application/json" -d @"$WORK/auto-off.json" -w "%{http_code}" -o "$WORK/auto-off-resp.json" http://127.0.0.1:20061/api/v1/settings/auto-update || true)
if [ "$code" = "200" ]; then res=0; else res=1; fi
check "auto-update disabled again (before the fork env is restored, so the restored panel's fresh tick cannot fire mid-upgrade)" "$res" "code=$code body=$(cat $WORK/auto-off-resp.json 2>/dev/null)"
D rm -f p16-releases >/dev/null 2>&1
cp "$WORK/installer-compose.fork.yml" "$WORK/installer-compose.yml"
echo "removing the updater-created panel container so compose recreates it from the restored fork env (its data lives in the named volumes, untouched)"
D rm -f oxploy >/dev/null 2>&1
D compose -p p16inst -f "$WORK/installer-compose.yml" up -d oxploy > "$WORK/recreate-fork2.log" 2>&1
check "panel recreated on the fork env after the scheduled proof" "$?" "$(tail -n 3 $WORK/recreate-fork2.log)"
wait_health
check "panel healthy on the restored fork env" "$?" "no health after restore"
login "$JAR"
curl -fsS -m 15 -b "$JAR" http://127.0.0.1:20061/api/v1/settings/auto-update > "$WORK/auto-restored.json" 2>/dev/null
python3 - "$WORK/auto-restored.json" <<'PY'
import json, sys
d = json.load(open(sys.argv[1]))
print("auto-update on restored panel:", d)
sys.exit(0 if d.get("enabled") is False else 1)
PY
check "auto-update stays disabled on the restored panel (persisted in the database)" "$?" "$(cat $WORK/auto-restored.json 2>/dev/null)"
if [ "$V014" = "1" ]; then
  echo "== upgrade to v0.1.4 through the panel update path =="
  gh release view v0.1.4 -R hmziqagent/oxploy >/dev/null 2>&1 || gh release create v0.1.4 -R hmziqagent/oxploy --title "Oxploy v0.1.4" --generate-notes >/dev/null 2>&1
  gh release view v0.1.4 -R hmziqagent/oxploy >/dev/null 2>&1
  check "v0.1.4 GitHub release exists for the fork check" "$?" "gh release view v0.1.4 failed"
  curl -fsS -m 20 -b "$JAR" -X POST -H "content-type: application/json" -d "{}" http://127.0.0.1:20061/api/v1/settings/update-data > "$WORK/update-data2.json" 2>/dev/null
  python3 - "$WORK/update-data2.json" <<'PY'
import json, sys
d = json.load(open(sys.argv[1]))
ok = d.get("latestVersion") == "0.1.4" and d.get("image") == "ghcr.io/hmziqagent/oxploy:v0.1.4" and d.get("updateAvailable") == (d.get("currentVersion") != "0.1.4")
print("update-data2:", d)
sys.exit(0 if ok else 1)
PY
  check "update-data now offers v0.1.4 from the fork" "$?" "$(cat $WORK/update-data2.json)"
  trigger_update "{\"image\":\"ghcr.io/hmziqagent/oxploy:v0.1.4\"}" | tee "$WORK/v014-start.txt"
  grep -q "202" "$WORK/v014-start.txt"
  check "upgrade accepted (202, explicit signed image)" "$?" "$(cat $WORK/v014-start.txt)"
  poll_outcome done 60
  check "upgrade to v0.1.4 done" "$?" "outcome never became done; $(fail_detail)"
  wait_health
  check "panel healthy after upgrade" "$?" "no health after upgrade"
  login "$JAR"
  code=$(curl -sS -m 15 -b "$JAR" -w "%{http_code}" -o "$WORK/project-after-upgrade.json" "http://127.0.0.1:20061/api/v1/projects/$PROJECT_ID" 2>/dev/null || true)
  if [ "$code" = "200" ]; then res=0; else res=1; fi
  check "marker project intact after upgrade" "$res" "code=$code body=$(cat $WORK/project-after-upgrade.json)"
  D exec oxploy sh -c "cat /etc/oxploy/p16-marker.txt" 2>/dev/null | grep -q p16-marker
  check "data-dir marker intact after upgrade" "$?" "marker missing after upgrade"
  V014ID=$(D inspect --format "{{.Id}}" ghcr.io/hmziqagent/oxploy:v0.1.4)
  PANELIMG=$(D inspect oxploy --format "{{.Image}}")
  if [ "$PANELIMG" = "$V014ID" ]; then res=0; else res=1; fi
  check "panel now runs the v0.1.4 image" "$res" "panel image $PANELIMG != v0.1.4 $V014ID"
else
  skip "upgrade to v0.1.4" "v0.1.4 image not pullable at script start"
  skip "panel now runs the v0.1.4 image" "v0.1.4 image not pullable at script start"
fi
echo "== SUMMARY passes=$PASSN fails=$FAILN skips=$SKIPN =="
if [ "$FAILN" = "0" ]; then exit 0; else exit 1; fi
