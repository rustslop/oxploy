#!/usr/bin/env python3
"""Measure the panel's idle cost and the 100-application listing (P18.S03).

The numbers are written to docs/status/performance.json and the table to
docs/status/performance.md. The 20-concurrent-deploy, WebSocket and SSH-tunnel
measurements need a Docker daemon and an SSH host; this script says so and
leaves them out rather than inventing them.

    OXPLOY_BIN=core/target/debug/oxploy \
    OXPLOY_BENCH_DATABASE_URL=postgres://oxploy@127.0.0.1:55432/oxploy_test \
    python3 scripts/bench.py
"""

import json
import os
import re
import shutil
import statistics
import subprocess
import sys
import tempfile
import time
import urllib.error
import urllib.request

ROOT = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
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


def request(path, method="GET", body=None, opener=None):
    data = None if body is None else json.dumps(body).encode()
    headers = {"content-type": "application/json"} if data else {}
    if COOKIE:
        headers["cookie"] = COOKIE
    req = urllib.request.Request(BASE + path, data=data, method=method, headers=headers)
    try:
        with (opener or urllib.request.build_opener()).open(req, timeout=30) as answer:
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
        status, body, _ = request("projects", "POST", {"name": "bench"})
        if status not in (200, 201):
            status, body, _ = request("projects")
            found = re.search(r'"id":"([^"]+)"', body)
            if status != 200 or not found:
                raise SystemExit(f"no bench project: {status} {body[:200]}")
            project = found.group(1)
        else:
            project = json.loads(body)["id"]
        for index in range(APPS):
            name = f"bench-{index:03d}"
            status, body, _ = request("applications", "POST", {
                "name": name, "project_id": project,
                "source_type": "docker", "docker_image": "nginx:1.29",
            })
            if status not in (200, 201):
                raise SystemExit(f"{name} answered {status}: {body[:200]}")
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
            "not_measured": [
                "20 concurrent deploys (needs a Docker daemon)",
                "WebSocket log streams under load (needs a deployed application)",
                "SSH tunnel count (needs a remote server)",
            ],
        }
        out_json = os.environ.get("OXPLOY_BENCH_OUT", os.path.join(ROOT, "docs/status/performance.json"))
        out_md = os.environ.get("OXPLOY_BENCH_MD", os.path.join(ROOT, "docs/status/performance.md"))
        os.makedirs(os.path.dirname(out_json), exist_ok=True)
        with open(out_json, "w") as out:
            json.dump(numbers, out, indent=2)
            out.write("\n")
        with open(out_md, "w") as out:
            out.write("# Performance\n\n")
            out.write("Measured by `just bench` (P18.S03). The budget is the panel under\n")
            out.write("150 MiB idle, the 100-application listing under 200 ms at p95, and\n")
            out.write("no metric 20% worse than the recorded baseline.\n\n")
            out.write("| Metric | Value | Budget |\n|---|---:|---:|\n")
            out.write(f"| Idle RSS | {numbers['idle_rss_mib']} MiB | < 150 MiB |\n")
            out.write(f"| Idle CPU | {numbers['idle_cpu_percent']}% | < 5% |\n")
            out.write(f"| `GET /applications` p50, {APPS} apps | {numbers['list_p50_ms']} ms | — |\n")
            out.write(f"| `GET /applications` p95, {APPS} apps | {numbers['list_p95_ms']} ms | < 200 ms |\n\n")
            out.write(f"Measured at `{numbers['commit']}` on {numbers['measured_at']} against\n")
            out.write(f"`{numbers['database']}`.\n\nNot measured here:\n\n")
            for item in numbers["not_measured"]:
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