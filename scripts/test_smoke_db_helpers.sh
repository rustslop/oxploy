#!/usr/bin/env bash
# Tests of helpers in scripts/smoke.sh, with a stand-in for Docker and for the server: the database
# ones, and the zero-downtime check of a redeploy.
#
# Nothing here needs Docker or the oxploy binary, so it runs on any machine with bash, curl and
# python3:
#
#   scripts/test_smoke_db_helpers.sh [path to another smoke.sh]
#
# It prints PASS and FAIL lines as the smoke does, and exits 1 when an expectation failed.
# It goes when scripts/smoke.sh goes (P01.S07).

set -u
SMOKE="${1:-$(cd "$(dirname "$0")" && pwd)/smoke.sh}"
T="$(mktemp -d)"
FAKE_SERVER_PID=
cleanup() { [ -n "$FAKE_SERVER_PID" ] && kill "$FAKE_SERVER_PID" 2>/dev/null; rm -rf "$T"; }
trap cleanup EXIT

# The helpers under test, lifted out by name, so the smoke itself never runs here.
python3 -I - "$SMOKE" > "$T/helpers.sh" <<'PY' || { echo "ABORT  could not read the helpers"; exit 2; }
import re, sys
lines = open(sys.argv[1]).read().splitlines()
wanted = {"last_line", "deploy_engine", "container", "wait_ok", "accepts", "refused", "zero_downtime"}
out, i = [], 0
while i < len(lines):
    match = re.match(r"^(\s*)([a-z_]+)\(\) \{", lines[i])
    if match and match.group(2) in wanted:
        if lines[i].rstrip().endswith("}"):
            out.append(lines[i])
            i += 1
            continue
        end = i
        while lines[end] != match.group(1) + "}":
            end += 1
        out += lines[i:end + 1]
        i = end
    i += 1
print("\n".join(out))
PY
[ -s "$T/helpers.sh" ] || { echo "ABORT  no helpers found in $SMOKE"; exit 2; }

FAILS=0
pass()  { echo "PASS   $1"; }
fail()  { echo "FAIL   $1: ${2:-}"; FAILS=$((FAILS + 1)); }

# The stand-in server: a POST whose path has /ok/ in it answers 200, /bad/ answers 502, anything else
# never answers.
cat > "$T/server.py" <<'PY'
import http.server, sys, time

class Handler(http.server.BaseHTTPRequestHandler):
    def do_POST(self):
        self.rfile.read(int(self.headers.get("content-length", 0)))
        if "/ok/" in self.path:
            status, body = 200, b'{"status":"ok"}'
        elif "/bad/" in self.path:
            status, body = 502, b'{"title":"Upstream Error","detail":"failed to deploy"}'
        else:
            time.sleep(60)
            status, body = 200, b""
        self.send_response(status)
        self.send_header("Content-Type", "application/json")
        self.send_header("Content-Length", str(len(body)))
        self.end_headers()
        self.wfile.write(body)

    def log_message(self, *args):
        pass

http.server.ThreadingHTTPServer(("127.0.0.1", int(sys.argv[1])), Handler).serve_forever()
PY
PORT=$(python3 -I -c 'import socket; s = socket.socket(); s.bind(("127.0.0.1", 0)); print(s.getsockname()[1])')
python3 -I "$T/server.py" "$PORT" &
FAKE_SERVER_PID=$!
for _ in $(seq 1 50); do curl -s -o /dev/null -m 1 "http://127.0.0.1:$PORT/" && break; sleep 0.1; done

API="http://127.0.0.1:$PORT/api/v1"
COOKIE=test
# Seconds, not the smoke's minutes: the test must end quickly.
DEPLOY_SECONDS=2
READY_SECONDS=2
TMO=2
# shellcheck disable=SC1090
. "$T/helpers.sh"
# A sleep is 50 ms here, so a wait that gives up after READY_SECONDS does not take long.
sleep() { command sleep 0.05; }

DENIED="ERROR 1045 (28000): Access denied for user 'app'@'localhost' (using password: YES)"
DENIED_ON_START="MongoServerError: Authentication failed."
STARTING="ERROR 2002 (HY000): Can't connect to server on '127.0.0.1' (115)"
LAST_LOG="2026-11-24 15:13:24+00:00 [ERROR] [Entrypoint]: Unable to start server."
EXECS="$T/execs"

# The stand-in for `docker exec oxs-dind docker ...`. FAKE says what the engine in the container does;
# execs are counted in a file, because each one runs in a subshell of its own.
dd() { # FAKE=starting|refusing-while-starting|denied|exited|gone|hung|ok|docker-error
  case "$1" in
    ps)
      case "$FAKE" in
        exited) [ "$2" = -aq ] && echo c3 ;;
        gone) : ;;
        *) [ "$2" = -q ] && echo c1 ;;
      esac
      ;;
    exec)
      echo x >> "$EXECS"
      case "$FAKE" in
        starting)
          if [ "$(wc -l < "$EXECS")" -ge 3 ]; then echo 1; return 0; fi
          echo "$STARTING" >&2; return 1
          ;;
        refusing-while-starting)
          if [ "$(wc -l < "$EXECS")" -ge 4 ]; then echo 1; return 0; fi
          echo "$DENIED_ON_START" >&2; return 1
          ;;
        denied) echo "$DENIED" >&2; return 1 ;;
        hung) echo "$STARTING" >&2; return 1 ;;
        ok) echo 1; return 0 ;;
        docker-error) echo "Error response from daemon: Container c1 is not running" >&2; return 125 ;;
        gone) echo "Error: No such container: " >&2; return 1 ;;
      esac
      ;;
    inspect) echo "exited with code 1" ;;
    logs) echo "$LAST_LOG" ;;
  esac
}

reset() { : > "$EXECS"; FAKE=$1; }

echo "== deploy_engine"
out=$(deploy_engine ok 1); rc=$?
if [ "$rc" = 0 ] && [ -z "$out" ]; then pass "an accepted deploy returns 0 and prints nothing"
else fail "an accepted deploy" "exit $rc, printed '$out'"; fi

out=$(deploy_engine bad 1); rc=$?
want="FAIL   deploy of bad: HTTP 502: {\"title\":\"Upstream Error\",\"detail\":\"failed to deploy\"}"
if [ "$rc" = 1 ] && [ "$out" = "$want" ]; then pass "a refused deploy fails and names the status and the answer"
else fail "a refused deploy" "exit $rc, printed '$out'"; fi

started=$(date +%s)
out=$(deploy_engine slow 1); rc=$?
took=$(( $(date +%s) - started ))
if [ "$rc" = 1 ] && [ "$out" = "FAIL   deploy of slow: no answer within 2 s (curl exit 28)" ] && [ "$took" -le 8 ]; then
  pass "a deploy nobody answers fails once its time is up"
else
  fail "a deploy nobody answers" "exit $rc after ${took}s, printed '$out'"
fi

echo "== accepts"
reset starting
out=$(accepts "X accepts its password" x1 cmd)
if [ "$out" = "PASS   X accepts its password" ]; then pass "a server that is still starting is waited for"
else fail "a server that is still starting" "printed '$out'"; fi

# MongoDB's image refuses the right password while it starts: that must be waited out, not reported.
reset refusing-while-starting
out=$(accepts "X accepts its password" x1 cmd)
if [ "$out" = "PASS   X accepts its password" ]; then pass "a server that refuses the credentials while it starts is waited for"
else fail "a server that refuses the credentials while it starts" "printed '$out'"; fi

for fake in denied exited gone hung; do
  reset "$fake"
  started=$(date +%s)
  out=$(accepts "X accepts its password" x1 cmd)
  took=$(( $(date +%s) - started ))
  case "$fake" in
    denied) want="FAIL   X accepts its password: still not answering after 2 s: $DENIED"; soon=0 ;;
    exited) want="FAIL   X accepts its password: container x1 exited with code 1; last log line: $LAST_LOG"; soon=1 ;;
    gone) want="FAIL   X accepts its password: there is no container named x1"; soon=1 ;;
    hung) want="FAIL   X accepts its password: still not answering after 2 s: $STARTING"; soon=0 ;;
  esac
  # Exited or gone: nothing can change, so the wait ends at once. Denied for good or hung: with the time limit,
  # and the answer on the FAIL line.
  in_time=0
  if [ "$soon" = 1 ] && [ "$took" -le 1 ]; then in_time=1; fi
  if [ "$soon" = 0 ] && [ "$took" -ge 2 ] && [ "$took" -le 8 ]; then in_time=1; fi
  if [ "$out" = "$want" ] && [ "$in_time" = 1 ]; then
    pass "a server that is $fake fails the check, saying why (after ${took}s)"
  else
    fail "a server that is $fake" "after ${took}s, printed '$out'"
  fi
done

echo "== refused"
for fake in denied ok docker-error gone; do
  reset "$fake"
  out=$(refused "X refuses a wrong password" x1 cmd)
  case "$fake" in
    denied) want="PASS   X refuses a wrong password" ;;
    ok) want="FAIL   X refuses a wrong password: command succeeded without valid credentials" ;;
    docker-error) want="FAIL   X refuses a wrong password: the command could not be run (exit 125): Error response from daemon: Container c1 is not running" ;;
    gone) want="FAIL   X refuses a wrong password: no container named x1 is running, so nothing refused anything" ;;
  esac
  if [ "$out" = "$want" ]; then pass "refusal with a container that is $fake is judged as it should be"
  else fail "refusal with a container that is $fake" "printed '$out'"; fi
done

echo "== zero_downtime"
# The request loop is a file here. MADE lines are in it when the helper asks for the redeploy, UNTIL by
# the time the redeploy has ended, and TOTAL once the loop is over: a loop that went on asking while the
# redeploy ran. The stand-in for wait_deploy ends as ENDED and brings the file up to UNTIL lines, and the
# stand-in for wait stands for the loop running on to TOTAL.
LOOP="$T/loop"
more_lines() { # TO: what the loop writes until its file has TO lines, which is nothing once it has
  local left=$(( $1 - $(wc -l < "$LOOP") ))
  [ "$left" -gt 0 ] && printf 'y\n%.0s' $(seq 1 "$left") >> "$LOOP"
}
wait_deploy() { more_lines "$UNTIL"; echo "$ENDED"; }
wait() { more_lines "$TOTAL"; }
loop_so_far() { # MADE UNTIL TOTAL ENDED [FAILED: the requests, counted from 1, that got no 200]
  local n; : > "$LOOP"
  for n in $(seq 1 "$1"); do case ",${5:-}," in *",$n,"*) echo n ;; *) echo y ;; esac; done > "$LOOP"
  UNTIL=$2; TOTAL=$3; ENDED=$4
}
L="no failed requests during a redeploy"

loop_so_far 4 12 40 done
out=$(zero_downtime "$L" 0 ok "$LOOP"); rc=$?
want="PASS   $L: 40 of 40 requests answered 200"
if [ "$rc" = 0 ] && [ "$out" = "$want" ]; then pass "a redeploy the server accepted, that ended done while requests still went through, passes with the count"
else fail "a redeploy the loop saw through" "exit $rc, printed '$out'"; fi

loop_so_far 4 12 40 done
out=$(zero_downtime "$L" 0 bad "$LOOP"); rc=$?
want="FAIL   $L: the server did not accept the redeploy: HTTP 502: {\"title\":\"Upstream Error\",\"detail\":\"failed to deploy\"}"
if [ "$rc" = 1 ] && [ "$out" = "$want" ]; then pass "a redeploy the server refused fails the check and names the status and the answer"
else fail "a refused redeploy" "exit $rc, printed '$out'"; fi

started=$(date +%s)
loop_so_far 4 12 40 done
out=$(zero_downtime "$L" 0 slow "$LOOP"); rc=$?
took=$(( $(date +%s) - started ))
want="FAIL   $L: the server could not be asked to redeploy: no answer within 2 s (curl exit 28)"
if [ "$rc" = 1 ] && [ "$out" = "$want" ] && [ "$took" -le 8 ]; then pass "a redeploy nobody answers fails once its time is up"
else fail "a redeploy nobody answers" "exit $rc after ${took}s, printed '$out'"; fi

loop_so_far 4 12 40 error
out=$(zero_downtime "$L" 0 ok "$LOOP"); rc=$?
want="FAIL   $L: the redeploy ended as error"
if [ "$rc" = 1 ] && [ "$out" = "$want" ]; then pass "a redeploy that ended in an error fails the check"
else fail "a redeploy that ended in an error" "exit $rc, printed '$out'"; fi

# The loop had made its last request by the time the redeploy ended: none met it.
loop_so_far 4 40 40 done
out=$(zero_downtime "$L" 0 ok "$LOOP"); rc=$?
want="FAIL   $L: the redeploy ended after the loop's last request, so no request met it"
if [ "$rc" = 1 ] && [ "$out" = "$want" ]; then pass "a redeploy that ended after the last request fails the check"
else fail "a redeploy that ended after the last request" "exit $rc, printed '$out'"; fi

loop_so_far 4 12 40 done 2,4
out=$(zero_downtime "$L" 0 ok "$LOOP"); rc=$?
want="FAIL   $L: 2 of 40 requests did not answer 200"
if [ "$rc" = 1 ] && [ "$out" = "$want" ]; then pass "a request that got no 200 during the redeploy fails the check with its count"
else fail "a failed request during a redeploy" "exit $rc, printed '$out'"; fi

[ "$FAILS" = 0 ] && echo "Smoke helpers: all expectations held." || echo "Smoke helpers: $FAILS expectations failed."
exit $((FAILS > 0))
