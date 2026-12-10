#!/usr/bin/env python3
"""Verify the third-party tool pins in core/Dockerfile against upstream.

The Dockerfile pins every tool it downloads over the network (docker CLI,
docker compose and buildx plugins, nixpacks, railpack, pack, bun) to an
exact version and a per-arch sha256, and checks those hashes again at
image-build
time. That guards the build against a corrupted or tampered download, but
not against upstream silently replacing an artifact under the same version
tag — which is exactly what this script checks: it re-downloads every pinned
artifact and compares the sha256 with the pin in the Dockerfile.

Run from anywhere; paths resolve relative to the repository root:

    python3 scripts/verify_image_pins.py            # all tools, both arches
    python3 scripts/verify_image_pins.py --arch amd64
    python3 scripts/verify_image_pins.py --tool docker_compose

Exit status is non-zero if any pin fails to match (or a pin or URL is
malformed), so it can gate the release workflow.
"""

from __future__ import annotations

import argparse
import hashlib
import re
import sys
import tempfile
import urllib.request
from pathlib import Path

REPO_ROOT = Path(__file__).resolve().parent.parent
DOCKERFILE = REPO_ROOT / "core" / "Dockerfile"

# Per-tool download URL templates. `{V}` is the pinned version; the arch
# placeholder differs per upstream naming scheme, so each template is a
# mapping of our arch names (amd64/arm64) to the concrete URL.
URL_TEMPLATES: dict[str, dict[str, str]] = {
    # Upstream publishes no checksums for static builds; these pins were
    # computed over the TLS download from download.docker.com.
    "DOCKER_CLI": {
        "amd64": "https://download.docker.com/linux/static/stable/x86_64/docker-{V}.tgz",
        "arm64": "https://download.docker.com/linux/static/stable/aarch64/docker-{V}.tgz",
    },
    # docker/compose publishes checksums.txt per release; the pins below
    # were cross-checked against it.
    "DOCKER_COMPOSE": {
        "amd64": "https://github.com/docker/compose/releases/download/v{V}/docker-compose-linux-x86_64",
        "arm64": "https://github.com/docker/compose/releases/download/v{V}/docker-compose-linux-aarch64",
    },
    # docker/buildx publishes checksums.txt per release; cross-checked.
    "DOCKER_BUILDX": {
        "amd64": "https://github.com/docker/buildx/releases/download/v{V}/buildx-v{V}.linux-amd64",
        "arm64": "https://github.com/docker/buildx/releases/download/v{V}/buildx-v{V}.linux-arm64",
    },
    # Nixpacks publishes no checksums; pins computed over the TLS download.
    "NIXPACKS": {
        "amd64": "https://github.com/railwayapp/nixpacks/releases/download/v{V}/nixpacks-v{V}-x86_64-unknown-linux-musl.tar.gz",
        "arm64": "https://github.com/railwayapp/nixpacks/releases/download/v{V}/nixpacks-v{V}-aarch64-unknown-linux-musl.tar.gz",
    },
    # railwayapp/railpack publishes checksums.txt per release; cross-checked.
    # Its arm64 Linux asset is named arm64-unknown-linux-musl, not aarch64.
    "RAILPACK": {
        "amd64": "https://github.com/railwayapp/railpack/releases/download/v{V}/railpack-v{V}-x86_64-unknown-linux-musl.tar.gz",
        "arm64": "https://github.com/railwayapp/railpack/releases/download/v{V}/railpack-v{V}-arm64-unknown-linux-musl.tar.gz",
    },
    # buildpacks/pack publishes a .sha256 next to each asset; cross-checked.
    # Its Linux assets are `linux` for amd64 and `linux-arm64`, both .tgz.
    "PACK": {
        "amd64": "https://github.com/buildpacks/pack/releases/download/v{V}/pack-v{V}-linux.tgz",
        "arm64": "https://github.com/buildpacks/pack/releases/download/v{V}/pack-v{V}-linux-arm64.tgz",
    },
    # oven-sh/bun publishes SHASUMS256.txt per release; cross-checked.
    "BUN": {
        "amd64": "https://github.com/oven-sh/bun/releases/download/bun-v{V}/bun-linux-x64.zip",
        "arm64": "https://github.com/oven-sh/bun/releases/download/bun-v{V}/bun-linux-aarch64.zip",
    },
}

ARCHES = ("amd64", "arm64")
SHA_RE = re.compile(r"^[0-9a-f]{64}$")
ARG_RE = re.compile(r"^ARG\s+([A-Z0-9_]+)=(\S+)\s*$", re.MULTILINE)


def parse_pins(text: str) -> dict[str, dict[str, str]]:
    """Extract {TOOL: {version, sha_amd64, sha_arm64}} from ARG lines."""
    args = dict(ARG_RE.findall(text))
    pins: dict[str, dict[str, str]] = {}
    for tool in URL_TEMPLATES:
        version = args.get(f"{tool}_VERSION")
        sha_amd64 = args.get(f"{tool}_SHA_AMD64")
        sha_arm64 = args.get(f"{tool}_SHA_ARM64")
        if version and sha_amd64 and sha_arm64:
            pins[tool] = {
                "version": version,
                "sha_amd64": sha_amd64,
                "sha_arm64": sha_arm64,
            }
    return pins


def sha256_of(url: str, dest_dir: Path) -> str:
    """Download `url` into `dest_dir` and return its sha256 hex digest."""
    dest = dest_dir / url.rsplit("/", 1)[-1]
    with urllib.request.urlopen(url, timeout=300) as resp, dest.open("wb") as out:
        while chunk := resp.read(1 << 20):
            out.write(chunk)
    digest = hashlib.sha256()
    with dest.open("rb") as fh:
        while chunk := fh.read(1 << 20):
            digest.update(chunk)
    return digest.hexdigest()


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument(
        "--tool",
        choices=[t.lower() for t in sorted(URL_TEMPLATES)],
        help="verify one tool only (e.g. docker_compose)",
    )
    parser.add_argument("--arch", choices=ARCHES, help="verify one arch only")
    opts = parser.parse_args()

    try:
        text = DOCKERFILE.read_text()
    except OSError as exc:
        print(f"error: cannot read {DOCKERFILE}: {exc}", file=sys.stderr)
        return 1

    pins = parse_pins(text)
    missing = sorted(set(URL_TEMPLATES) - set(pins))
    if missing:
        print(
            "error: core/Dockerfile is missing version/sha pins for: "
            + ", ".join(missing),
            file=sys.stderr,
        )
        return 1

    tools = [opts.tool.upper()] if opts.tool else sorted(pins)
    arches = [opts.arch] if opts.arch else list(ARCHES)

    failures = 0
    with tempfile.TemporaryDirectory(prefix="oxploy-pins-") as tmp:
        dest_dir = Path(tmp)
        for tool in tools:
            for arch in arches:
                version = pins[tool]["version"]
                pinned = pins[tool][f"sha_{arch}"]
                if not SHA_RE.match(pinned):
                    print(f"FAIL {tool} {arch}: pin is not a 64-hex sha256: {pinned}")
                    failures += 1
                    continue
                url = URL_TEMPLATES[tool][arch].format(V=version)
                try:
                    actual = sha256_of(url, dest_dir)
                except Exception as exc:  # noqa: BLE001 - report and keep going
                    print(f"FAIL {tool} {arch}: download error for {url}: {exc}")
                    failures += 1
                    continue
                if actual == pinned:
                    print(f"ok   {tool} v{version} {arch}: {actual}")
                else:
                    print(f"FAIL {tool} v{version} {arch}: pinned {pinned}, upstream {actual}")
                    failures += 1

    if failures:
        print(f"\n{failures} pin(s) failed; upstream moved or the pin is wrong.", file=sys.stderr)
        return 1
    print("\nall pins match upstream")
    return 0


if __name__ == "__main__":
    sys.exit(main())
