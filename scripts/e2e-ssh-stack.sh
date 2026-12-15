#!/usr/bin/env bash
# A remote `--stack` over OXPLOY_E2E_SSH, held until its caller lets go (P01.S17).
#
# Playwright ends its web server with SIGTERM to the process group. Over ssh
# that signal must not reach the ssh client: it would end the session before
# the remote stack tore itself down, and its last lines would not reach the
# caller. So this script, not the remote stack and not ssh, owns the wait:
#
#   - ssh runs in its own process group (`set -m`), out of the group the
#     caller signals;
#   - ssh's stdin is a FIFO fed by a `cat` of this script's stdin, so the
#     remote stack holds on exactly that input;
#   - SIGTERM or SIGINT to this script stops the feeder, which closes the
#     FIFO and with it the remote stack's stdin: the stack tears itself down
#     and prints `stack: PASS` through ssh;
#   - this script waits for ssh and exits with ssh's own status, so the
#     caller reads every line the remote stack printed.
#
# Usage: e2e-ssh-stack.sh <runner> <oxploy-bin> <settings> [scenarios...]
#   runner     path of the runner binary over there (copied by the recipe)
#   oxploy-bin path of the binary under test over there
#   settings   the recipe's `NAME='value'` assignments for `env`, or " "
# The ssh command prefix is $OXPLOY_E2E_SSH, word-split on purpose, as the
# recipe has always used it. Paths and settings take no single quote, which
# the recipe checks for the settings it builds.
set -euo pipefail

if [ "$#" -lt 3 ]; then
    echo "e2e-ssh-stack: usage: $0 <runner> <oxploy-bin> <settings> [scenarios...]" >&2
    exit 2
fi
runner=$1
oxploy_bin=$2
settings=$3
shift 3
remote="env$settings OXPLOY_BIN='$oxploy_bin' '$runner'"
for scenario in "$@"; do
    remote="$remote $scenario"
done
if [ -z "${OXPLOY_E2E_SSH:-}" ]; then
    echo "e2e-ssh-stack: OXPLOY_E2E_SSH must name an ssh command prefix" >&2
    exit 2
fi

stopped=0
feeder_pid=""
stop_remote() {
    stopped=1
    if [ -n "$feeder_pid" ]; then
        kill "$feeder_pid" 2>/dev/null || true
    fi
}
trap stop_remote TERM INT

fifo_dir="$(mktemp -d)"
trap 'rm -rf "$fifo_dir"' EXIT
fifo="$fifo_dir/in"
mkfifo "$fifo"
exec 3<>"$fifo"
exec 4>"$fifo"
exec 5<"$fifo"
exec 3>&-
rm -rf "$fifo_dir"
exec 6<&0
cat <&6 >&4 2>/dev/null 4>&- 5>&- 6<&- &
feeder_pid=$!
exec 4>&- 6<&-
if [ "$stopped" = 1 ]; then
    kill "$feeder_pid" 2>/dev/null || true
fi
set -m
# Word-splitting of the prefix is the point: it is a command, not a path.
# shellcheck disable=SC2086
$OXPLOY_E2E_SSH "$remote" <&5 5>&- &
ssh_pid=$!
set +m
exec 5>&-
status=0
while true; do
    set +e
    wait "$ssh_pid"
    status=$?
    set -e
    # A trapped TERM/INT interrupts wait with 128+signal even when ssh itself
    # exited 0: collect ssh's own status with one more wait when the signal
    # arrived (wait returns 127 if the child was already reaped).
    if [ "$status" -gt 128 ]; then
        set +e
        wait "$ssh_pid"
        second=$?
        set -e
        if [ "$second" -ne 127 ]; then
            status=$second
        fi
    fi
    if ! kill -0 "$ssh_pid" 2>/dev/null; then
        break
    fi
done
kill "$feeder_pid" 2>/dev/null || true
wait "$feeder_pid" 2>/dev/null || true
exit "$status"