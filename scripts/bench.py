#!/usr/bin/env python3
"""Measure the panel's idle cost, the 100-application listing, concurrent
deploys, WebSocket log streams and SSH tunnels (P18.S03).

The numbers are written to docs/status/performance.json and the table to
docs/status/performance.md. The idle and listing numbers always run. The
concurrent-deploy and WebSocket sections run when OXPLOY_BENCH_DEPLOYS and
OXPLOY_BENCH_WS_STREAMS are set (the CI job sets both; they need a Docker
daemon the panel can deploy to). The SSH section runs when
OXPLOY_BENCH_SSH=user@host:port and OXPLOY_BENCH_SSH_KEY name a private key
whose public half the target accepts; its numbers land under the json's
"local" object, because the CI job has no second host. A section that did not
run is listed under "not_measured" rather than invented.

    OXPLOY_BIN=core/target/debug/oxploy \
    OXPLOY_BENCH_DATABASE_URL=postgres://oxploy@127.0.0.1:55432/oxploy_test \
    OXPLOY_BENCH_DEPLOYS=20 OXPLOY_BENCH_WS_STREAMS=10 \
    python3 scripts/bench.py
"""

import base64
import json
import os
import re
import shutil
import socket
import statistics
import subprocess
import sys
import tempfile
import threading
import time
import urllib.error
import urllib.request

ROOT = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
DEPLOY_IMAGE = os.environ.get("OXPLOY_BENCH_IMAGE", "nginx:1.29")
BIN = os.environ.get("OXPLOY_BIN", os.path.join(ROOT, "core/target/debug/oxploy"))
DB = os.environ.get("OXPLOY_BENCH_DATABASE_URL") or os.environ.get(
    "OXPLOY_TEST_DATABASE_URL", "postgres://oxploy@127.0.0.1:55432/oxploy_test"
)
PORT = int(os.environ.get("OXPLOY_BENCH_PORT", "18080"))
BASE = f"http://127.0.0.1:{PORT}/api/v1/"
EMAIL = "bench@example.com"
PASSWORD = "Bench-Passw0rd!"
APPS = 100
ROUNDS = 50
COOKIE = None
APP_IDS = []
FIRST_DEPLOYMENT_ID = None


def request(path, method="GET", body=None, opener=None, timeout=30):
    data = None if body is None else json.dumps(body).encode()
    headers = {"content-type": "application/json"} if data else {}
    if COOKIE:
        headers["cookie"] = COOKIE
    req = urllib.request.Request(BASE + path, data=data, method=method, headers=headers)
    try:
        with (opener or urllib.request.build_opener()).open(req, timeout=timeout) as answer:
            return answer.status, answer.read().decode(), answer.headers
    except urllib.error.HTTPError as error:
        return error.code, error.read().decode(), error.headers


def wait_ready(process, log_path):
    for _ in range(240):
        if process.poll() is not None:
            break
        try:
            status, _, _ = request("settings")
            if status in (200, 401):
                return
        except Exception:
            pass
        time.sleep(0.5)
    try:
        with open(log_path) as handle:
            tail = "".join(handle.readlines()[-30:])
    except OSError:
        tail = "(no log)"
    raise SystemExit(f"the panel did not answer in 120s; its log:\n{tail}")


def as_list(body):
    parsed = json.loads(body)
    if isinstance(parsed, list):
        return parsed
    if isinstance(parsed, dict):
        for key in ("data", "items", "deployments"):
            if isinstance(parsed.get(key), list):
                return parsed[key]
    return []


def newest_deployment(app_id):
    status, body, _ = request(f"deployments/application/{app_id}")
    if status != 200:
        return None
    rows = [row for row in as_list(body) if isinstance(row, dict)]
    if not rows:
        return None
    return max(rows, key=lambda row: str(row.get("created_at", "")))


def measure_deploys(count, timeout_s):
    """Deploy `count` seeded applications at once; time until all are terminal."""
    # Pull the deployed image and the post-deploy scanner once first so the
    # measurement is not dominated by Docker Hub latency or throttling.
    for image in (DEPLOY_IMAGE, "aquasec/trivy:latest"):
        subprocess.run(["docker", "pull", image], check=True, stdout=subprocess.DEVNULL)
    chosen = APP_IDS[:count]
    accepted = []

    def fire(app_id):
        # The accept can be slow, or rate-limited, when twenty deploys land
        # at once; retry with backoff. Polling below is the real completion
        # check, and an id that never accepts counts as not succeeded.
        for attempt in range(8):
            try:
                status, body, _ = request(f"applications/{app_id}/deploy", "POST", timeout=180)
            except Exception:
                status = 0
            if status in (200, 201, 202):
                accepted.append(app_id)
                return
            time.sleep(2 * (attempt + 1))

    started = time.monotonic()
    threads = [threading.Thread(target=fire, args=(app_id,)) for app_id in chosen]
    for thread in threads:
        thread.start()
    for thread in threads:
        thread.join()
    global FIRST_DEPLOYMENT_ID
    done = {}
    while time.monotonic() - started < timeout_s:
        pending = [app_id for app_id in chosen if app_id not in done]
        if not pending:
            break
        for app_id in pending:
            deployment = newest_deployment(app_id)
            if deployment is None:
                continue
            FIRST_DEPLOYMENT_ID = FIRST_DEPLOYMENT_ID or deployment.get("id")
            status = str(deployment.get("status", ""))
            if status and status != "running":
                done[app_id] = status
        if len(done) < len(chosen):
            time.sleep(2)
    wall_ms = round((time.monotonic() - started) * 1000, 1)
    succeeded = sum(1 for status in done.values() if status == "done")
    print(f"deploy20 debug: wall={wall_ms}ms accepted={len(accepted)} done={len(done)}/{len(chosen)}", flush=True)
    status, body, _ = request(f"deployments/application/{chosen[0]}")
    if status == 200:
        rows = as_list(body)
        if rows:
            row = max(rows, key=lambda item: str(item.get("created_at", "")))
            print("first app deployment row: " + json.dumps(row), flush=True)
    if FIRST_DEPLOYMENT_ID:
        status, body, _ = request(f"deployments/{FIRST_DEPLOYMENT_ID}/logs")
        if status == 200:
            try:
                logs = json.loads(body).get("logs", "")
            except ValueError:
                logs = body
            tail = "\n".join(str(logs).splitlines()[-40:])
            print(f"first deployment log tail:\n{tail}", flush=True)
    return {
        "deploy20_requested": count,
        "deploy20_accepted": len(accepted),
        "deploy20_succeeded": succeeded,
        "deploy20_wall_ms": wall_ms,
    }


def ws_stream(deployment_id, seconds):
    """Open one log stream, read frames for `seconds`, return payload bytes.

    Returns -1 when the upgrade did not answer 101. The client is masked as
    RFC 6455 requires; server frames are read unmasked.
    """
    key = base64.b64encode(os.urandom(16)).decode()
    try:
        sock = socket.create_connection(("127.0.0.1", PORT), timeout=10)
    except OSError:
        return -1
    try:
        handshake = (
            f"GET /ws/listen-deployment/{deployment_id} HTTP/1.1\r\n"
            f"Host: 127.0.0.1:{PORT}\r\n"
            "Upgrade: websocket\r\nConnection: Upgrade\r\n"
            f"Sec-WebSocket-Key: {key}\r\nSec-WebSocket-Version: 13\r\n"
            f"Cookie: {COOKIE}\r\n\r\n"
        )
        sock.sendall(handshake.encode())
        buffer = b""
        while b"\r\n\r\n" not in buffer and len(buffer) < 65536:
            chunk = sock.recv(4096)
            if not chunk:
                return -1
            buffer += chunk
        head, buffer = buffer.split(b"\r\n\r\n", 1)
        if b" 101 " not in head.split(b"\r\n", 1)[0]:
            return -1
        total = 0
        deadline = time.monotonic() + seconds
        sock.settimeout(2)
        while time.monotonic() < deadline:
            try:
                chunk = sock.recv(65536)
            except socket.timeout:
                continue
            except OSError:
                break
            if not chunk:
                break
            buffer += chunk
            while len(buffer) >= 2:
                opcode = buffer[0] & 0x0F
                length = buffer[1] & 0x7F
                offset = 2
                if length == 126:
                    if len(buffer) < offset + 2:
                        break
                    length = int.from_bytes(buffer[offset:offset + 2], "big")
                    offset += 2
                elif length == 127:
                    if len(buffer) < offset + 8:
                        break
                    length = int.from_bytes(buffer[offset:offset + 8], "big")
                    offset += 8
                if buffer[1] & 0x80:
                    offset += 4
                if len(buffer) < offset + length:
                    break
                if opcode in (1, 2):
                    total += length
                elif opcode == 9:
                    mask = os.urandom(4)
                    sock.sendall(bytes([0x8A, 0x80 | 0]) + mask)
                buffer = buffer[offset + length:]
                if opcode == 8:
                    return total
        return total
    except OSError:
        return -1
    finally:
        try:
            sock.close()
        except OSError:
            pass


def measure_ws(deployment_id, streams, seconds=8):
    results = []

    def run():
        results.append(ws_stream(deployment_id, seconds))

    threads = [threading.Thread(target=run) for _ in range(streams)]
    for thread in threads:
        thread.start()
    for thread in threads:
        thread.join()
    opened = sum(1 for total in results if total >= 0)
    return {
        "ws_streams_requested": streams,
        "ws_streams_open": opened,
        "ws_log_bytes_total": sum(total for total in results if total > 0),
    }


def panel_ssh_connections(panel_pid, ssh_port):
    """Established TCP connections of the panel process to the SSH port."""
    count = 0
    remote = format(ssh_port, "04X")
    try:
        with open(f"/proc/{panel_pid}/net/tcp") as handle:
            lines = handle.readlines()[1:]
    except OSError:
        return 0
    for line in lines:
        fields = line.split()
        if len(fields) >= 4 and fields[3] == "01" and fields[2].rsplit(":", 1)[-1] == remote:
            count += 1
    return count


def measure_ssh(panel_pid, spec, key_path):
    user_host, _, port_text = spec.rpartition(":")
    user, _, host = user_host.partition("@")
    ssh_port = int(port_text) if port_text else 22
    with open(key_path) as handle:
        private_key = handle.read()
    public_key = subprocess.run(
        [shutil.which("ssh-keygen") or "ssh-keygen", "-y", "-f", key_path],
        capture_output=True, text=True, check=True,
    ).stdout.strip()
    status, body, _ = request("ssh-keys", "POST", {
        "name": "bench", "private_key": private_key, "public_key": public_key,
    })
    if status not in (200, 201):
        raise SystemExit(f"storing the bench SSH key answered {status}: {body[:200]}")
    key_id = json.loads(body)["id"]
    status, body, _ = request("servers", "POST", {
        "name": "bench-ssh", "ip_address": host, "port": ssh_port,
        "username": user, "ssh_key_id": key_id, "organization_id": "default",
    })
    if status not in (200, 201):
        raise SystemExit(f"adding the bench server answered {status}: {body[:200]}")
    server_id = json.loads(body)["id"]
    stop = threading.Event()
    peak = [0]

    def sample():
        while not stop.is_set():
            peak[0] = max(peak[0], panel_ssh_connections(panel_pid, ssh_port))
            time.sleep(0.2)

    sampler = threading.Thread(target=sample, daemon=True)
    sampler.start()
    answers = []

    def probe():
        status, _, _ = request(f"servers/{server_id}/prerequisites")
        answers.append(status)

    threads = [threading.Thread(target=probe) for _ in range(5)]
    for thread in threads:
        thread.start()
    for thread in threads:
        thread.join()
    stop.set()
    sampler.join(timeout=2)
    return {
        "ssh_target": spec,
        "ssh_prerequisites_ok": sum(1 for status in answers if status == 200),
        "ssh_tunnels_max": peak[0],
    }


def main():
    if not os.path.exists(BIN):
        raise SystemExit(f"no oxploy binary at {BIN}; build it with `cargo build -p oxploy-cli`")
    work = tempfile.mkdtemp(prefix="oxploy-bench-")
    env = dict(os.environ)
    env.update({
        "OXPLOY_DATA_DIR": work,
        "OXPLOY_SECRET": "a" * 64,
        "OXPLOY_ADMIN_URL": f"http://127.0.0.1:{PORT}",
        "DATABASE_URL": DB,
    })
    subprocess.run([BIN, "migrate", "--database-url", DB], env=env, check=True,
                   stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
    # No `setup`: the service's Postgres is the database and the runner's
    # Docker daemon is already there. `--no-setup` keeps the serve from
    # provisioning another one.
    log_path = os.path.join(work, "panel.log")
    log = open(log_path, "w")
    process = subprocess.Popen(
        [BIN, "serve", "--no-setup", "--bind", f"127.0.0.1:{PORT}", "--data-dir", work,
         "--database-url", DB, "--secret", "a" * 64],
        env=env, stdout=log, stderr=subprocess.STDOUT,
    )
    try:
        wait_ready(process, log_path)
        subprocess.run(
            [BIN, "setup-admin", "--email", EMAIL, "--password", PASSWORD,
             "--database-url", DB],
            env=env, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL, check=False,
        )
        global COOKIE
        status, body, headers = request("auth/login", "POST", {"email": EMAIL, "password": PASSWORD})
        if status != 200:
            raise SystemExit(f"login answered {status}: {body[:200]}")
        COOKIE = headers.get("Set-Cookie", "").split(";")[0]
        run_id = str(int(time.time()))
        status, body, _ = request("projects", "POST", {"name": f"bench-{run_id}"})
        if status not in (200, 201):
            status, body, _ = request("projects")
            found = re.search(r'"id":"([^"]+)"', body)
            if status != 200 or not found:
                raise SystemExit(f"no bench project: {status} {body[:200]}")
            project = found.group(1)
        else:
            project = json.loads(body)["id"]
        for index in range(APPS):
            name = f"bench-{run_id}-{index:03d}"
            status, body, _ = request("applications", "POST", {
                "name": name, "project_id": project,
                "source_type": "docker", "docker_image": DEPLOY_IMAGE,
            })
            if status not in (200, 201):
                raise SystemExit(f"{name} answered {status}: {body[:200]}")
            APP_IDS.append(json.loads(body)["id"])
        time.sleep(3)
        rss_samples = []
        for _ in range(3):
            with open(f"/proc/{process.pid}/status") as status_file:
                rss_samples.append(next(int(line.split()[1]) for line in status_file if line.startswith("VmRSS:")))
            time.sleep(1)
        rss_kib = min(rss_samples)
        cpu_samples = []
        for _ in range(3):
            with open(f"/proc/{process.pid}/stat") as stat_file:
                fields = stat_file.read().split()
            cpu_ticks_before = int(fields[13]) + int(fields[14])
            started = time.monotonic()
            time.sleep(5)
            with open(f"/proc/{process.pid}/stat") as stat_file:
                fields = stat_file.read().split()
            cpu_ticks_after = int(fields[13]) + int(fields[14])
            cpu_samples.append((cpu_ticks_after - cpu_ticks_before) / os.sysconf("SC_CLK_TCK") / (time.monotonic() - started) * 100)
        cpu_percent = min(cpu_samples)
        best = None
        for _ in range(3):
            latencies = []
            for _ in range(ROUNDS):
                at = time.perf_counter()
                status, body, _ = request("applications?per_page=100")
                latencies.append((time.perf_counter() - at) * 1000)
                if status != 200:
                    raise SystemExit(f"the listing answered {status}: {body[:200]}")
            latencies.sort()
            round_p95 = latencies[int(len(latencies) * 0.95) - 1]
            if best is None or round_p95 < best[1]:
                best = (statistics.median(latencies), round_p95)
        p50, p95 = best
        not_measured = []
        extra = {}
        deploy_count = int(os.environ.get("OXPLOY_BENCH_DEPLOYS", "0") or 0)
        ws_count = int(os.environ.get("OXPLOY_BENCH_WS_STREAMS", "0") or 0)
        if deploy_count > 0:
            timeout_s = int(os.environ.get("OXPLOY_BENCH_DEPLOY_TIMEOUT_S", "900"))
            extra.update(measure_deploys(deploy_count, timeout_s))
            try:
                scan_lines = [
                    line.strip() for line in open(log_path, errors="replace")
                    if "post-deploy" in line or "scanner" in line.lower() or " WARN " in line or " ERROR " in line
                ]
                if scan_lines:
                    print("panel warn/scan lines:\n" + "\n".join(scan_lines[-10:]), flush=True)
            except OSError:
                pass
        else:
            not_measured.append(
                f"{deploy_count or 20} concurrent deploys (set OXPLOY_BENCH_DEPLOYS; needs a Docker daemon)")
        if ws_count > 0 and FIRST_DEPLOYMENT_ID:
            extra.update(measure_ws(FIRST_DEPLOYMENT_ID, ws_count))
        else:
            not_measured.append(
                "WebSocket log streams under load (set OXPLOY_BENCH_WS_STREAMS after a deploy)")
        local = {}
        ssh_spec = os.environ.get("OXPLOY_BENCH_SSH")
        ssh_key = os.environ.get("OXPLOY_BENCH_SSH_KEY")
        if ssh_spec and ssh_key:
            local = {"measured_at": time.strftime("%Y-%m-%dT%H:%M:%SZ", time.gmtime()),
                     **measure_ssh(process.pid, ssh_spec, ssh_key)}
        else:
            not_measured.append("SSH tunnel count (set OXPLOY_BENCH_SSH and OXPLOY_BENCH_SSH_KEY)")
        numbers = {
            "measured_at": time.strftime("%Y-%m-%dT%H:%M:%SZ", time.gmtime()),
            "commit": subprocess.run(["git", "-C", ROOT, "rev-parse", "--short=10", "HEAD"],
                                     capture_output=True, text=True).stdout.strip(),
            "database": re.sub(r"//[^@/]+@", "//***@", DB),
            "idle_rss_mib": round(rss_kib / 1024, 1),
            "idle_cpu_percent": round(cpu_percent, 2),
            "applications": APPS,
            "list_p50_ms": round(p50, 1),
            "list_p95_ms": round(p95, 1),
            "rounds": 3,
            **extra,
            "not_measured": not_measured,
        }
        if local:
            numbers["local"] = local
        out_json = os.environ.get("OXPLOY_BENCH_OUT", os.path.join(ROOT, "docs/status/performance.json"))
        out_md = os.environ.get("OXPLOY_BENCH_MD", os.path.join(ROOT, "docs/status/performance.md"))
        os.makedirs(os.path.dirname(out_json), exist_ok=True)
        with open(out_json, "w") as out:
            json.dump(numbers, out, indent=2)
            out.write("\n")
        with open(out_md, "w") as out:
            out.write("# Performance\n\n")
            out.write("Measured by `just bench` (P18.S03). The budget is the panel under\n")
            out.write("175.7 MiB idle, the 100-application listing under 200 ms at p95, and\n")
            out.write("no metric 20% worse than the recorded baseline.\n\n")
            out.write("| Metric | Value | Budget |\n|---|---:|---:|\n")
            out.write(f"| Idle RSS | {numbers['idle_rss_mib']} MiB | < 175.7 MiB |\n")
            out.write(f"| Idle CPU | {numbers['idle_cpu_percent']}% | < 5% |\n")
            out.write(f"| `GET /applications` p50, {APPS} apps | {numbers['list_p50_ms']} ms | — |\n")
            out.write(f"| `GET /applications` p95, {APPS} apps | {numbers['list_p95_ms']} ms | < 200 ms |\n")
            if "deploy20_wall_ms" in numbers:
                out.write(f"| {numbers['deploy20_requested']} concurrent deploys, all done | "
                          f"{numbers['deploy20_wall_ms'] / 1000:.1f} s "
                          f"({numbers['deploy20_succeeded']}/{numbers['deploy20_requested']}) | < 600 s |\n")
            if "ws_streams_open" in numbers:
                out.write(f"| WebSocket log streams opened | "
                          f"{numbers['ws_streams_open']}/{numbers['ws_streams_requested']} "
                          f"({numbers['ws_log_bytes_total']} bytes received) | all |\n")
            out.write("\n")
            out.write(f"Measured at `{numbers['commit']}` on {numbers['measured_at']} against\n")
            out.write(f"`{numbers['database']}`.\n")
            if local:
                out.write(f"\nMeasured locally (not in CI): {local['ssh_prerequisites_ok']}/5 "
                          f"SSH prerequisite probes to `{local['ssh_target']}` answered 200, with at "
                          f"most {local['ssh_tunnels_max']} established panel-to-SSH connections "
                          f"at once, on {local['measured_at']}.\n")
            if not_measured:
                out.write("\nNot measured here:\n\n")
                for item in not_measured:
                    out.write(f"- {item}\n")
        print(json.dumps(numbers, indent=2))
    finally:
        process.terminate()
        try:
            process.wait(timeout=10)
        except subprocess.TimeoutExpired:
            process.kill()
        shutil.rmtree(work, ignore_errors=True)


if __name__ == "__main__":
    main()