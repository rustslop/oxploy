# P18 — Release 1.0

**Depends on:** P00, P01, P02, P03, P04, P05, P06, P07, P08, P09, P10, P11, P12, P13, P14, P15, P16, P17

**Goal:** something people can trust with production servers.

**Done means:** every item in the checklist below is checked, and the scoreboard shows no ❌ or 🟡 outside P19.

## Feature status

| ID | Feature | Src | Status | Evidence / gap | Step |
|---|---|---|---|---|---|
| REL-001 | Threat model and security review | O | 🟡 | September audit fixed real issues, including unauthenticated PTY access. No threat model exists, and the surface has changed since | P18.S01 |
| REL-002 | Dependency and supply-chain checks | O | ❌ | `cargo deny` and `cargo audit` are named in old rules, and not run | P18.S02 |
| REL-003 | Signed multi-arch release images | O | 🟡 | `core/Dockerfile` exists; no release pipeline | P18.S02 |
| REL-004 | Performance budget | O | ❌ | No measurements. Pier claims 20 to 40 MB idle, and Coolify about 1 GB | P18.S03 |
| REL-005 | Data-safety tests | O | ❌ | Restore, update and crash paths need a final combined run | P18.S04 |
| REL-006 | User documentation | O | ❌ | Only plan docs exist | P18.S05 |
| REL-007 | Import from Dokploy | O | ❌ | `ref/temps/crates/temps-import-dokploy` shows the approach, and its MIT or Apache-2.0 license allows reuse | P18.S06 |
| REL-008 | Import from Coolify | O | ❌ | `ref/temps/crates/temps-import-coolify` is the same | P18.S06 |
| REL-009 | Upgrade path between releases | O | ❌ | Depends on P16.S04; needs a promise and a test | P18.S07 |
| REL-010 | Parity re-check against upstream | O | ❌ | Upstream moves daily; the check must run before release | P18.S08 |

## Steps

### P18.S01 — Security review
- **Features:** REL-001
- **Depends on:** P17.S02
- **Do:** Write a threat model covering: a user who controls an app, a leaked token, a hostile Git repo, a hostile compose file, a compromised remote server, SSRF through webhooks and notification URLs, and the Docker socket. Test each. Focus on command injection in Git URLs and branch names, compose escape through bind mounts, path traversal, tenant isolation, and secrets in logs. Get an outside review if the budget allows.
- **Acceptance:** Each threat has a written mitigation and a test, or an accepted risk signed off by the owner. No open critical or high findings.
- **Verify:** `cargo test --workspace security_`
- **Size:** L

### P18.S02 — Supply chain and release pipeline
- **Features:** REL-002, REL-003
- **Depends on:** P00.S01
- **Do:** Run `cargo deny` and `cargo audit` in CI, and add a `bun audit` equivalent. Build signed `amd64` and `arm64` images on tag, with an SBOM. Pin third-party tools in the image by checksum.
- **Acceptance:** A tag publishes signed images for both architectures. A known-vulnerable dependency fails CI.
- **Verify:** `cosign verify` on a test tag.
- **Size:** M

### P18.S03 — Performance budget
- **Features:** REL-004
- **Depends on:** P12.S03
- **Do:** Measure and record: idle RAM and CPU, 100 apps listed under 200 ms, 20 concurrent deploys, WS log streams under load, and SSH tunnel count. Set a budget from the measurements (start with panel under 150 MB idle, excluding Postgres), and add a CI check on it.
- **Acceptance:** A published table of real numbers, and CI fails on a 20% regression.
- **Verify:** `just bench`
- **Size:** M

### P18.S04 — Data-safety run
- **Features:** REL-005
- **Depends on:** P16.S04, P08.S04
- **Do:** Run a soak E2E for 24 hours with deploys, backups and restores. Kill the server, Postgres and a remote node at random. Afterwards check: no stuck jobs, no lost data, all backups restorable, and no leaked Docker objects.
- **Acceptance:** A clean 24-hour run, with results saved.
- **Verify:** `just soak`
- **Size:** M

### P18.S05 — User documentation
- **Features:** REL-006
- **Depends on:** P17.S10
- **Do:** Write: install, first deploy, domains and TLS, adding a server, backups and restore, upgrading, troubleshooting. Test each guide on a clean VM by following it literally.
- **Acceptance:** Someone who has not used Oxploy gets an app live following only the docs.
- **Verify:** Run a timed walkthrough with a new user.
- **Size:** M

### P18.S06 — Importers
- **Features:** REL-007, REL-008
- **Depends on:** P15.S02, P16.S01
- **Refs:** `ref/temps/crates/temps-import-dokploy/src/importer.rs`, `ref/temps/crates/temps-import-coolify/src/lib.rs`
- **Do:** Read projects, apps, databases, domains and variables through the source's API, and show a preview before anything is created. Never touch the source system. Report what could not be imported. Adapt the Temps code with attribution, if it fits.
- **Acceptance:** An import from a real Dokploy and a real Coolify test instance deploys at least one app and one database.
- **Verify:** `just e2e import_dokploy import_coolify`
- **Size:** L

### P18.S07 — Upgrade promise
- **Features:** REL-009
- **Depends on:** P16.S04
- **Do:** Publish a policy: migrations are forward-only, and each release upgrades from the previous minor. CI tests the upgrade with real data.
- **Acceptance:** The policy is published, and CI proves it.
- **Verify:** `just e2e update_from_previous`
- **Size:** S

### P18.S08 — Final upstream re-check
- **Features:** REL-010
- **Depends on:** P17.S10
- **Do:** Run `scripts/sync_refs.sh --latest`, then `scripts/check_plan.py`. Add a row to the coverage map for each new upstream unit, and add features where they are real. Decide what goes in 1.0 and what waits. Repeat at each minor release. Add a monthly CI job that reports new upstream units.
- **Acceptance:** The check passes against upstream's current state on release day.
- **Verify:** `scripts/sync_refs.sh --latest && python3 scripts/check_plan.py`
- **Size:** S

## 1.0 release checklist

- [ ] Every plan P00 to P18 shows 100% ✅ on the scoreboard
- [ ] `just e2e` passes on Swarm and standalone, Traefik and Caddy
- [ ] Six-distro provisioning matrix passes
- [ ] Real-world manual runs: one real Hetzner server, one real Cloudflare Tunnel, one real GitHub App, one real Let's Encrypt certificate
- [ ] Threat model has no open critical or high items
- [ ] Upgrade from the previous release passes
- [ ] A 24-hour soak passes
- [ ] License and NOTICE are correct for everything shipped
