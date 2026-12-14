#!/usr/bin/env bash
# P16.S04/S11/S15 proof on GitHub native Docker (workflow_dispatch only):
# installer compose on the signed fork image, release check via
# OXPLOY_RELEASES_URL, broken-image rollback, recreate persistence,
# conditional upgrade to the next signed release. See ci.yml job
# panel-update-proof.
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
  if [ "${P16_KEEP:-0}" = "1" ]; then echo "KEEP set: leaving stack up"; return; fi
  D compose -p p16inst -f "$WORK/installer-compose.yml" down -v --timeout 10 >/dev/null 2>&1
  D rm -f p16-reg >/dev/null 2>&1
  D rmi localhost:20063/oxploy:broken >/dev/null 2>&1
  echo "cleanup done"
}
trap cleanup EXIT
echo "== preflight: real signed images =="
D pull ghcr.io/hmziqagent/oxploy:v0.1.2 > "$WORK/pull-v010.log" 2>&1
check "pull ghcr.io/hmziqagent/oxploy:v0.1.2" "$?" "$(tail -n 3 $WORK/pull-v010.log)"
V011=0
D pull ghcr.io/hmziqagent/oxploy:v0.1.3 > "$WORK/pull-v011.log" 2>&1
if [ "$?" = "0" ]; then V011=1; echo "v0.1.3 image available"; else echo "v0.1.3 image not available yet"; fi
echo "== branch panel image (signed v0.1.2 base + this branch binary) =="
cat > "$WORK/Dockerfile.branch" <<'DEOF'
FROM rust:1.100-bookworm AS builder
WORKDIR /src
COPY core /src/core
RUN rm -rf /src/core/target && cd /src/core && cargo build -p oxploy-cli
FROM ghcr.io/hmziqagent/oxploy:v0.1.2
COPY --from=builder /src/core/target/debug/oxploy /usr/local/bin/oxploy
DEOF
D build -q -f "$WORK/Dockerfile.branch" -t localhost:20063/oxploy:branch "$WT" > "$WORK/build-branch.log" 2>&1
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
ok = d.get("latestVersion") == "0.1.3" and d.get("image") == "ghcr.io/hmziqagent/oxploy:v0.1.3" and d.get("updateAvailable") == (d.get("currentVersion") != "0.1.3")
print("update-data:", d)
sys.exit(0 if ok else 1)
PY
check "update-data reads the fork latest release (v0.1.3 from a v0.1.2 panel, fork image)" "$?" "$(cat $WORK/update-data.json)"
code=$(curl -sS -m 20 -b "$JAR" -w "%{http_code}" -o "$WORK/changelog.json" "http://127.0.0.1:20061/api/v1/settings/changelog?limit=3" 2> "$WORK/changelog.err" || true)
if [ "$code" = "200" ]; then res=0; else res=1; fi
check "GET /settings/changelog answers" "$res" "code=$code body=$(cat $WORK/changelog.json) err=$(cat $WORK/changelog.err)"
python3 - "$WORK/changelog.json" <<'PY'
import json, sys
d = json.load(open(sys.argv[1]))
entries = d.get("entries") or []
ok = bool(entries) and entries[0].get("tag_name") == "v0.1.3"
print("changelog top:", entries[0] if entries else None)
sys.exit(0 if ok else 1)
PY
check "changelog lists v0.1.3 first" "$?" "$(cat $WORK/changelog.json)"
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
    got=$(printf "%s" "$out" | python3 -c "import json,sys; d=json.load(sys.stdin); print((d.get('last') or {}).get('outcome') or '')" 2>/dev/null || true)
    echo "poll outcome=$got"
    if [ "$got" = "$want" ]; then printf "%s" "$out" > "$WORK/last-status.json"; return 0; fi
    n=$((n+1)); sleep 10
  done
  return 1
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
if [ "$V011" = "1" ]; then
  echo "== upgrade to v0.1.3 through the panel update path =="
  gh release view v0.1.3 -R hmziqagent/oxploy >/dev/null 2>&1 || gh release create v0.1.3 -R hmziqagent/oxploy --title "Oxploy v0.1.3" --generate-notes >/dev/null 2>&1
  gh release view v0.1.3 -R hmziqagent/oxploy >/dev/null 2>&1
  check "v0.1.3 GitHub release exists for the fork check" "$?" "gh release view v0.1.3 failed"
  curl -fsS -m 20 -b "$JAR" -X POST -H "content-type: application/json" -d "{}" http://127.0.0.1:20061/api/v1/settings/update-data > "$WORK/update-data2.json" 2>/dev/null
  python3 - "$WORK/update-data2.json" <<'PY'
import json, sys
d = json.load(open(sys.argv[1]))
ok = d.get("latestVersion") == "0.1.3" and d.get("image") == "ghcr.io/hmziqagent/oxploy:v0.1.3" and d.get("updateAvailable") == (d.get("currentVersion") != "0.1.3")
print("update-data2:", d)
sys.exit(0 if ok else 1)
PY
  check "update-data now offers v0.1.3 from the fork" "$?" "$(cat $WORK/update-data2.json)"
  trigger_update "{\"image\":\"ghcr.io/hmziqagent/oxploy:v0.1.3\"}" | tee "$WORK/v011-start.txt"
  grep -q "202" "$WORK/v011-start.txt"
  check "upgrade accepted (202, explicit signed image)" "$?" "$(cat $WORK/v011-start.txt)"
  poll_outcome done 60
  check "upgrade to v0.1.3 done" "$?" "outcome never became done"
  wait_health
  check "panel healthy after upgrade" "$?" "no health after upgrade"
  login "$JAR"
  code=$(curl -sS -m 15 -b "$JAR" -w "%{http_code}" -o "$WORK/project-after-upgrade.json" "http://127.0.0.1:20061/api/v1/projects/$PROJECT_ID" 2>/dev/null || true)
  if [ "$code" = "200" ]; then res=0; else res=1; fi
  check "marker project intact after upgrade" "$res" "code=$code body=$(cat $WORK/project-after-upgrade.json)"
  D exec oxploy sh -c "cat /etc/oxploy/p16-marker.txt" 2>/dev/null | grep -q p16-marker
  check "data-dir marker intact after upgrade" "$?" "marker missing after upgrade"
  V011ID=$(D inspect --format "{{.Id}}" ghcr.io/hmziqagent/oxploy:v0.1.3)
  PANELIMG=$(D inspect oxploy --format "{{.Image}}")
  if [ "$PANELIMG" = "$V011ID" ]; then res=0; else res=1; fi
  check "panel now runs the v0.1.3 image" "$res" "panel image $PANELIMG != v0.1.3 $V011ID"
else
  skip "upgrade to v0.1.3" "v0.1.3 image not pullable at script start"
  skip "panel now runs the v0.1.3 image" "v0.1.3 image not pullable at script start"
fi
echo "== SUMMARY passes=$PASSN fails=$FAILN skips=$SKIPN =="
if [ "$FAILN" = "0" ]; then exit 0; else exit 1; fi
