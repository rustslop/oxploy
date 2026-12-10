#!/usr/bin/env bash
# Prove that a known-vulnerable dependency turns the supply-chain checks
# red (P18.S02 acceptance: "A known-vulnerable dependency fails CI").
#
# CI runs `cargo deny check` + `cargo audit` (lint job) and `bun audit`
# (admin job). Those only protect anything if they actually fail on a bad
# dependency, so this script builds throwaway fixtures with a known
# vulnerable dependency each and asserts that the SAME commands CI runs
# exit non-zero on them:
#
#   rust: time 0.1.45 — RUSTSEC-2020-0071, a real vulnerability advisory
#         (potential segfault) with no fixed 0.1.x release
#   bun:  lodash 4.17.20 — command/code-injection advisories, fixed in
#         4.17.21
#
# Usage:
#   scripts/audit_fixture_check.sh          # both fixtures
#   scripts/audit_fixture_check.sh rust     # cargo deny + cargo audit
#   scripts/audit_fixture_check.sh bun      # bun audit
#
# Exits 0 only if every tool went red on its fixture. A green (or missing)
# tool here means the CI gate is void: a vulnerable dependency would pass.

set -euo pipefail

readonly RUST_FIXTURE_DEP='time = "=0.1.45"'
readonly BUN_FIXTURE_DEP_VERSION="4.17.20"

log() { printf 'audit_fixture: %s\n' "$*"; }
fail() { printf 'audit_fixture: FAIL: %s\n' "$*" >&2; exit 1; }

# Run a command, expect a non-zero exit, and show the decisive output line.
expect_red() {
    local label="$1"
    shift
    local out
    if out="$("$@" 2>&1)"; then
        printf '%s\n' "$out" | sed 's/^/    /'
        fail "${label} exited 0 on a known-vulnerable dependency; the CI gate would not catch it"
    fi
    printf '%s\n' "$out" | grep -m1 -E 'RUSTSEC|GHSA|vulnerabilit|Vulnerabilit' | sed 's/^/    /' || true
    log "ok: ${label} went red on its fixture"
}

rust_fixture() {
    command -v cargo >/dev/null 2>&1 || fail "cargo not found"
    command -v cargo-deny >/dev/null 2>&1 || fail "cargo-deny not found"
    command -v cargo-audit >/dev/null 2>&1 || fail "cargo-audit not found"

    local tmp
    tmp="$(mktemp -d)"

    mkdir -p "${tmp}/src"
    cat > "${tmp}/Cargo.toml" <<EOF
[package]
name = "audit-fixture"
version = "0.0.0"
edition = "2021"

[dependencies]
${RUST_FIXTURE_DEP}
EOF
    echo 'fn main() {}' > "${tmp}/src/main.rs"

    log "rust fixture: ${RUST_FIXTURE_DEP} (RUSTSEC-2020-0071)"
    (cd "$tmp" && cargo generate-lockfile --quiet) \
        || fail "could not generate a lockfile for the rust fixture"

    (cd "$tmp" && expect_red "cargo deny check advisories" \
        cargo deny --manifest-path Cargo.toml check advisories)
    (cd "$tmp" && expect_red "cargo audit" cargo audit --file Cargo.lock)
    rm -rf "$tmp"
}

bun_fixture() {
    command -v bun >/dev/null 2>&1 || fail "bun not found"

    local tmp
    tmp="$(mktemp -d)"

    cat > "${tmp}/package.json" <<EOF
{
  "name": "audit-fixture",
  "version": "0.0.0",
  "dependencies": {
    "lodash": "${BUN_FIXTURE_DEP_VERSION}"
  }
}
EOF

    log "bun fixture: lodash ${BUN_FIXTURE_DEP_VERSION} (fixed in 4.17.21)"
    (cd "$tmp" && bun install --silent) \
        || fail "could not install the bun fixture"

    (cd "$tmp" && expect_red "bun audit" bun audit)
    rm -rf "$tmp"
}

main() {
    local what="${1:-all}"
    case "$what" in
        rust) rust_fixture ;;
        bun) bun_fixture ;;
        all) rust_fixture; bun_fixture ;;
        *) fail "unknown target '${what}'; use rust, bun or all" ;;
    esac
    log "every supply-chain check went red on its known-vulnerable fixture"
}

main "$@"
