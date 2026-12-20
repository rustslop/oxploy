#!/usr/bin/env python3
"""Fail CI if any router under core/crates/oxploy-api/src/routers/ calls
tokio::spawn outside #[cfg(test)] and the explicit fire-and-forget allow-list
(P02.S03, JOB-002).
"""

from __future__ import annotations

import pathlib
import sys

ROUTERS_DIR = pathlib.Path("core/crates/oxploy-api/src/routers")

# Allow-listed fire-and-forget spawns: (relative_path_from_repo_root, marker_substring_in_nearby_lines)
#
# Each entry is work that is not a deploy, backup, restore or another long
# task with a job kind: a periodic background loop started at boot, a
# best-effort notification, or a request-scoped call awaited under a
# timeout. Everything else under routers/ goes through the durable queue
# (JOB-002).
ALLOW_LIST: list[tuple[str, str]] = [
    # Best-effort PR comments after a webhook: never blocks the answer.
    (
        "core/crates/oxploy-api/src/routers/github.rs",
        "post_pr_comments",
    ),
    # The self-update check loop, started once at boot.
    (
        "core/crates/oxploy-api/src/routers/update.rs",
        "spawn_auto_update",
    ),
    # The daily proxy version check loop, started once at boot.
    (
        "core/crates/oxploy-api/src/routers/proxy_ops.rs",
        "spawn_version_check",
    ),
    # The periodic image-update poller, started once at boot.
    (
        "core/crates/oxploy-api/src/routers/image_update.rs",
        "spawn_poller",
    ),
    # Throttled version-mismatch notifications after an agent ingest:
    # fire-and-forget so the ingest answer never waits on a channel.
    (
        "core/crates/oxploy-api/src/routers/agent.rs",
        "notify_firing",
    ),
    (
        "core/crates/oxploy-api/src/routers/agent.rs",
        "notify_recovery",
    ),
    # DNS records to see to after a server address changed, off the
    # request path when there are many domains.
    (
        "core/crates/oxploy-api/src/routers/managed_dns.rs",
        "see_to_records",
    ),
    # An MCP call to the API itself, awaited under a call timeout.
    (
        "core/crates/oxploy-api/src/routers/mcp.rs",
        "oneshot(request)",
    ),
]


def is_allow_listed(rel_path: str, lines: list[str], line_idx: int) -> bool:
    window = "\n".join(lines[max(0, line_idx - 2) : min(len(lines), line_idx + 12)])
    return any(
        allowed_path == rel_path and marker in window
        for allowed_path, marker in ALLOW_LIST
    )


def main() -> int:
    if not ROUTERS_DIR.is_dir():
        print(f"error: {ROUTERS_DIR} not found", file=sys.stderr)
        return 2

    violations: list[str] = []
    for path in sorted(ROUTERS_DIR.rglob("*.rs")):
        rel = path.as_posix()
        lines = path.read_text(encoding="utf-8").splitlines()
        in_test_mod = False
        for idx, line in enumerate(lines):
            stripped = line.strip()
            if stripped.startswith("#[cfg(test)]"):
                in_test_mod = True
            if in_test_mod:
                continue
            if stripped.startswith("//"):
                continue
            if "tokio::spawn" in line and not is_allow_listed(rel, lines, idx):
                violations.append(f"{rel}:{idx + 1}: {stripped}")

    if violations:
        print(
            "error: disallowed tokio::spawn found under core/crates/oxploy-api/src/routers/ "
            "(move long work onto oxploy_jobs::queue::enqueue, or allow-list true fire-and-forget work "
            "in scripts/check_router_spawns.py):",
            file=sys.stderr,
        )
        for v in violations:
            print(f"  {v}", file=sys.stderr)
        return 1

    print("check_router_spawns: ok (only allow-listed fire-and-forget spawns found)")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
