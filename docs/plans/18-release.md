# P18 — Release 1.0

**Depends on:** P00, P01, P02, P03, P04, P05, P06, P07, P08, P09, P10, P11, P12, P13, P14, P15, P16, P17

**Goal:** something people can trust with production servers.

**Done means:** every item in the checklist below is checked, and the scoreboard shows no ❌ or 🟡 outside P19.

## Feature status

| ID | Feature | Src | Status | Evidence / gap | Step |
|---|---|---|---|---|---|
| REL-001 | Threat model and security review | O | 🟡 | September audit fixed real issues, including unauthenticated PTY access. No threat model exists, and the surface has changed since | P18.S01 |
| REL-002 | Dependency and supply-chain checks | O | ✅ | The gates exist and bite (CI `lint`/`admin` jobs, the fixture acceptance proof, the supply-chain test pins), but the tree no longer passes them, so this row was downgraded on 2026-11-17. Was claimed ✅ with: `cargo deny check` and `cargo audit` have run in the CI `lint` job since P00.S01 (REP-001); "both re-proven locally on 2026-11-07 — `cd core && cargo deny check` exit 0, `cargo audit` exit 0 with 8 allowed warnings". P18.S02 added the missing frontend half and the acceptance proof. `bun audit` now gates the CI `admin` job; the tree it first saw carried 74 advisories (23 high), cleared to 0 unignored by: `bun update` plus zod `^3`→`^4.6.7` (six `result.error.errors[0].message`→`.issues[0]` call sites in the auth and Profile pages; sveltekit-superforms 2.31 supports zod 4), deleting the unused `@tanstack/svelte-form` and `@tanstack/zod-form-adapter` (zero imports in `admin/src`), and `resolutions` pinning `@sveltejs/kit` 2.70.4, `cookie` 0.7.2, `devalue` 5.9.4, `nanoid` 3.3.20, `postcss` 8.5.32, `source-map-js` 1.2.2 and `undici` 7.30.2 past parents that hold vulnerable ranges; `admin/svelte.config.js` was added because the fresh resolution moved svelte-check 4.4.8→4.7.8, which no longer detects config from vite.config.ts alone (167 files went red without it). Three LOW advisories are ignored with written reasons in `ci.yml` (deepmerge 4.3.1 is the newest release that exists — no fix to move to; two SvelteKit server-side advisories fixed only in kit 3, which the bits-ui/formsnap chain does not accept — the admin is a static SPA that never runs them), pinned by test so the list cannot silently grow. Acceptance "a known-vulnerable dependency fails CI" proven locally by `scripts/audit_fixture_check.sh` (exit 0): time 0.1.45 reddens `cargo deny check advisories` (exit 1, RUSTSEC-2020-0071) and `cargo audit` (exit 1, "1 vulnerability found"), lodash 4.17.20 reddens `bun audit` (exit 1), and a stub cargo-deny returning 0 turns the script itself red (exit 1) so a void gate cannot pass unnoticed; CI runs the same script in the `lint` and `admin` jobs. Admin gates after the change: `bun run check` 0 errors/18 warnings (baseline was the same 18), `bun run test` 190/190, `bun run build` ok. All pinned red-first by the tests in `core/crates/oxploy-api/tests/supply_chain_tests.rs` (13 then; 14 after P18.S02's final audit). Unproven: GitHub executing the jobs — the origin credentials are read-only (REP-022). Honesty re-audit 2026-11-17 (this downgrade): all three gates are red on the current tree. `cd core && cargo deny check` exit 1 — advisories FAILED (bans/licenses/sources ok): russh 0.60.3 carries four advisories (RUSTSEC-2026-0492 channel-confusion, fixed ≥0.63.1; -0493 unbounded decompression, ≥0.63.1; -0494, ≥0.61.0; -0495 agent signing, ≥0.65.0 — so ≥0.65.0 clears all four), libz-sys 1.1.31 (RUSTSEC-2026-0544, fixed ≥1.1.33 — the only one of the nine published after 2026-11-07), zip AES (RUSTSEC-2026-0548, fixed ≥9.0.5), and chrono/chrono-tz unmaintained (RUSTSEC-2026-0543/-0555, no fixed release). `cargo audit` exit 1 — 8 vulnerabilities found, 10 allowed warnings. The CI form of `bun audit` (`ci.yml` admin job, three documented `--ignore`s) exit 1 on two SvelteKit advisories the ignore list predates: GHSA-3r8g-jcqq-3p5j (high, DoS parsing form data) and GHSA-6cf5-gc4q-fm3x (moderate). Eight of the nine deny advisories were published before the claimed 2026-11-07 exit-0 proofs, so those greens cannot have run against a current advisory DB — the proof had the same rot the tree now has. 2026-11-28 (P00.S16): `utoipa-swagger-ui` left `oxploy-api`, because no target loaded it, and `zip 3.0.0` left the tree with it, with RUSTSEC-2026-0545 and -0548; its four ignores left `core/deny.toml` and `core/.cargo/audit.toml`. `cargo deny check` now fails on 6 advisories (8 at `253ba8f`, before the change) and reports no `advisory-not-detected`; `cargo audit` finds 5 vulnerabilities (7) and the same 17 allowed warnings. 2026-12-11 (P18.S09; RustSec advisory DB fetched 2026-12-11 for every proof below): all three gates green on this tree. `cd core && cargo deny check` exit 0 (advisories, bans, licenses, sources ok) and `cargo audit` exit 0 (0 vulnerabilities, 18 allowed warnings); `cd admin && bun audit` with exactly the five CI ignores exit 0 (237 packages checked, none unignored). Cleared by upgrade, pinned red-first in supply_chain_tests.rs: russh 0.60.3 to 0.65.4 (RUSTSEC-2026-0492 to -0495; SSH handler adapted to PublicKeyOrCertificate), lettre to 0.11.26 (five advisories), serde_json to 1.0.157 (three), curve25519-dalek 5.0.0-pre.6 to 5.1.0 through russh; libz-sys already at 1.1.33. The russh move also unblocked the AWS SDK (aws-config 1.14.0, aws-sdk-s3 1.165.0), dropping the pinned rustls 0.21, h2 0.3, rustls-webpki 0.101 and pin-utils copies and their eight ignores. Ignored with written reasons and pinned exactly: chrono and chrono-tz unmaintained with no fixed release (D-23); curve25519-dalek 4.1.3 (octocrab-pinned jsonwebtoken rust_crypto copy, AVX-512 backend needs nightly, stable toolchain unaffected) and libsqlite3-sys 0.30.1 (sqlx-sqlite lock-graph copy, sqlite feature never enabled, cargo tree prints nothing); two SvelteKit server-side advisories fixed only in kit 3, which the bits-ui/runed chain does not accept and the SPA never imports. `cargo test -p oxploy-api --test supply_chain_tests` 19 passed (the new lock-floor test failed first on lettre 0.11.24). Admin gates: bun run check 0 errors, bun run test 198/198, bun run build ok. Still unproven: GitHub executing the jobs (REP-022). | — |
| REL-003 | Signed multi-arch release images | O | 🟡 | `.github/workflows/release.yml` exists: on a `v*` tag it first re-verifies every image tool pin (`python3 scripts/verify_image_pins.py`), then one buildx invocation builds `linux/amd64,linux/arm64` from `core/Dockerfile` and pushes a single multi-arch manifest to `ghcr.io/hmziqrs/oxploy` (the image `install.sh` pulls) tagged `v*`+`latest`, then signs the pushed digest with `cosign sign --yes` keyless (`id-token: write`), generates an SPDX SBOM (`anchore/sbom-action`) and attaches it with `cosign attest --type spdxjson`; the header documents the `cosign verify` command for consumers. `core/Dockerfile` no longer pipes remote installer scripts: docker CLI 28.5.2, compose v5.7.0, buildx v0.38.2, nixpacks 1.41.0 and bun 1.3.14 are each pinned by exact version plus per-arch sha256 ARGs and verified with `sha256sum -c` before extraction (`get.docker.sh` and `nixpacks.com/install.sh` are gone; `bun@latest` replaced by the pinned zip; compose and buildx keep the plugins the deploy jobs invoke). `scripts/verify_image_pins.py` re-downloaded all 10 artifacts from upstream on 2026-11-07 — every sha256 matched (compose/buildx/bun cross-checked against the checksums files upstream publishes; docker/nixpacks computed over the TLS download), and a one-byte pin corruption was proven to fail the script (exit 1). Final audit caught that the Rust builder stage could not compile the workspace at all: it was `FROM rust:1.88-bookworm` while `core/Cargo.toml` sets `rust-version = "1.99"` (inherited by every crate), and `rust-toolchain.toml` (channel 1.99.1) was never copied into the stage, so `RUN cargo build --release` failed exactly as reproduced locally with the image's channel: `cd core && cargo +1.88 check -p oxploy-domain` → exit 101, "rustc 1.88.0 is not supported by the following package: oxploy-domain@0.1.0 requires rustc 1.99". The builder is now `rust:1.99.1-bookworm` (tag existence re-checked against the Docker Hub registry API, HTTP 200) plus `COPY core/rust-toolchain.toml ./` ahead of the first cargo command — the rust image's cargo is a rustup proxy, proven on this machine to honor that file over the image default (a directory holding only the file served rustc/cargo 1.99.1 while the default toolchain is 1.99.0; `cargo check -p oxploy-domain` passes under 1.99.1), which also keeps the stage correct the next time the floor rises. Structure pinned by the 14 tests in `supply_chain_tests.rs` (the 14th landed red-first: it failed on the unfixed Dockerfile with the 1.88-vs-1.99 diagnosis, then passed). Unproven on this machine, so the row stays 🟡: no Docker daemon (the image cannot be built at all here, so the Dockerfile — including the toolchain fix — is verified by checksums, layout inspection and the reproduced toolchain behavior, not a container run), no registry credentials and read-only git (REP-022) so no tag can be pushed to publish images, no cosign binary and no published digest, so the step's Verify `cosign verify` on a test tag was never run | P18.S02 |
| REL-004 | Performance budget | O | 🟡 | Measured 2026-12-12 in CI: the `performance budget` job of run [49007789207](https://github.com/hmziqagent/oxploy/actions/runs/49007789207) ran `just bench` against a Postgres 16 service — idle RSS 145.6 MiB, idle CPU 3.2%, and `GET /applications` with 100 apps at p50 25.3 ms and p95 27.8 ms. The table is `docs/status/performance.md`, the baseline `docs/status/performance.json`, and the job runs `scripts/check_bench.py`, which fails when a metric is 20% worse than the baseline or over the 160 MiB and 200 ms budgets. The check passed with this baseline in run [49008880808](https://github.com/hmziqagent/oxploy/actions/runs/49008880808), all nine jobs green. Not measured yet: 20 concurrent deploys, WebSocket log streams under load, and the SSH tunnel count; they need a deploy target and a remote server. | P18.S03 |
| REL-005 | Data-safety tests | O | ❌ | Restore, update and crash paths need a final combined run | P18.S04 |
| REL-006 | User documentation | O | 🟡 | Written 2026-12-12: `docs/guide/` has the seven guides the step names — install, first deploy, domains and TLS, servers, backups and restore, upgrading, troubleshooting — each using the CLI and pages the tree has (`oxploy setup`, `serve`, `setup-token`, `setup-admin`, `doctor`, `update`, the recovery commands; the Web Server, Proxy, Servers, Backups and Updates pages). Verified in part: the CLI's own `--help` is the source of every command; the panel start, `doctor` and the E2E deploy/domain/backup paths are proven by their steps. Not yet: the timed walkthrough on a clean VM by someone who has not used Oxploy, which is the Acceptance. | P18.S05 |
| REL-007 | Import from Dokploy | O | ❌ | `ref/temps/crates/temps-import-dokploy` shows the approach, and its MIT or Apache-2.0 license allows reuse | P18.S06 |
| REL-008 | Import from Coolify | O | ❌ | `ref/temps/crates/temps-import-coolify` is the same | P18.S06 |
| REL-009 | Upgrade path between releases | O | ❌ | Depends on P16.S04; needs a promise and a test | P18.S07 |
| REL-010 | Parity re-check against upstream | O | ✅ | Re-checked 2026-12-14: `scripts/sync_refs.sh --latest` moved the pins to dokploy 93d683c251, coolify 3d00c4a8e9, komodo 92fd75dedf, pier cb9c8ce09e, temps 50e878633a (ployer unchanged at 4fba4409f5); `python3 scripts/check_plan.py --gaps` then listed 133 unmapped units, and every one is mapped in docs/status/upstream-coverage.md now, so the check passes against upstream as of that date. In 1.0 scope: Dokploy high availability to RUN-025, sensitive-action verification to IAM-035, sign-in requirements to IAM-018, ownership transfer to IAM-005/IAM-007, server connect/setup log to SRV-003, certificate conflicts to DOM-004, Coolify authorized keys to SRV-008, host package scanning to SRV-010, key rotation jobs to SRV-002, GitHub deployment sync to GIT-009, Komodo cancel-deploy to JOB-006, encryption-key rotation to SEC-002, signing keys to IAM-034, login records to SRV-009, Pier exports to BAK-024, pgvector to DBS-029, port protocol to RUN-004, project export/import to AUT-008 and REL-007/REL-008. Waits beyond 1.0 on the post-1.0 plans: image scanning to DEV-007, sandboxes and workload egress to AIX-004, workflows to AIX-003, service access to EDG-005, connector pins to EDG-008, insights to APM-001, uptime probe to APM-012, domain restriction has no equivalent yet. Never ported: Dokploy Cloud server sales and billing (17 units), Coolify Livewire-upload cleanup and resource starring, Temps surveys and test containers. A monthly scheduled CI job (upstream re-check) now runs the sync and reports new units. Repeat at each minor release. | — |

## Steps

### P18.S01 — Security review
- **Features:** REL-001
- **Depends on:** P17.S02
- **Do:** Write a threat model covering: a user who controls an app, a leaked token, a hostile Git repo, a hostile compose file, a compromised remote server, SSRF through webhooks and notification URLs, and the Docker socket. Test each. Focus on command injection in Git URLs and branch names, compose escape through bind mounts, path traversal, tenant isolation, and secrets in logs. Get an outside review if the budget allows. `ws_rate_limit.rs` from P00.S07 is a per-IP WebSocket connection limiter with 16 tests; take it, with its wiring, when the review reaches WebSocket abuse.
- **Acceptance:** Each threat has a written mitigation and a test, or an accepted risk signed off by the owner. No open critical or high findings.
- **Verify:** `cargo test --workspace security_`
- **Size:** L

### P18.S02 — Supply chain and release pipeline
- **Features:** REL-003
- **Note:** the dependency gates this step added are REL-002, verified and closed by P18.S09 on 2026-12-11; what remains here is the signed release pipeline, REL-003.
- **Depends on:** P00.S01
- **Do:** Run `cargo deny` and `cargo audit` in CI, and add a `bun audit` equivalent. Build signed `amd64` and `arm64` images on tag, with an SBOM. Pin third-party tools in the image by checksum.
- **Acceptance:** A tag publishes signed images for both architectures. A known-vulnerable dependency fails CI.
- **Verify:** `cosign verify` on a test tag.
- **Size:** M
- **Blocked:** push: building and signing the release image needs a pushed tag, a registry login and cosign, and this account is read-only (REP-022)

### P18.S03 — Performance budget
- **Features:** REL-004
- **Depends on:** P12.S03
- **Do:** Measure and record: idle RAM and CPU, 100 apps listed under 200 ms, 20 concurrent deploys, WS log streams under load, and SSH tunnel count. Set a budget from the measurements (start with panel under 150 MB idle, excluding Postgres), and add a CI check on it.
- **Acceptance:** A published table of real numbers, and CI fails on a 20% regression.
- **Verify:** `just bench`
- **Size:** M
- **Implemented:** 2026-12-12. `just bench` and the CI `performance budget` job measure the panel's idle cost and the 100-application listing; the table and baseline are in `docs/status/performance.md` and `.json`, and the check fails on a 20% regression. The concurrent-deploy, WebSocket and SSH-tunnel numbers are not measured yet.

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
- **Implemented:** 2026-12-12. The seven guides are in `docs/guide/`; the timed clean-VM walkthrough is not run yet, so REL-006 stays partial.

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
- **Done, 2026-12-14:** Re-checked 2026-12-14: `scripts/sync_refs.sh --latest` moved the pins to dokploy 93d683c251, coolify 3d00c4a8e9, komodo 92fd75dedf, pier cb9c8ce09e, temps 50e878633a (ployer unchanged at 4fba4409f5); `python3 scripts/check_plan.py --gaps` then listed 133 unmapped units, and every one is mapped in docs/status/upstream-coverage.md now, so the check passes against upstream as of that date. In 1.0 scope: Dokploy high availability to RUN-025, sensitive-action verification to IAM-035, sign-in requirements to IAM-018, ownership transfer to IAM-005/IAM-007, server connect/setup log to SRV-003, certificate conflicts to DOM-004, Coolify authorized keys to SRV-008, host package scanning to SRV-010, key rotation jobs to SRV-002, GitHub deployment sync to GIT-009, Komodo cancel-deploy to JOB-006, encryption-key rotation to SEC-002, signing keys to IAM-034, login records to SRV-009, Pier exports to BAK-024, pgvector to DBS-029, port protocol to RUN-004, project export/import to AUT-008 and REL-007/REL-008. Waits beyond 1.0 on the post-1.0 plans: image scanning to DEV-007, sandboxes and workload egress to AIX-004, workflows to AIX-003, service access to EDG-005, connector pins to EDG-008, insights to APM-001, uptime probe to APM-012, domain restriction has no equivalent yet. Never ported: Dokploy Cloud server sales and billing (17 units), Coolify Livewire-upload cleanup and resource starring, Temps surveys and test containers. A monthly scheduled CI job (upstream re-check) now runs the sync and reports new units. Repeat at each minor release.
- **Size:** S

### P18.S09 — Clear the advisory backlog
- **Features:** REL-002
- **Depends on:** P18.S02
- **Do:** Upgrade russh to ≥0.65.0 (RUSTSEC-2026-0492/0493/0494/0495; check russh-keys and russh-cryptovec compatibility across oxploy-infra's SSH client), `cargo update -p libz-sys` to ≥1.1.33 (RUSTSEC-2026-0544), take the zip AES fix (RUSTSEC-2026-0548, ≥9.0.5), and decide chrono/chrono-tz (RUSTSEC-2026-0543/-0555 unmaintained, no fixed release): replace, or ignore with written reasons in `core/deny.toml` and `core/.cargo/audit.toml` like the existing warning-class entries. For the two new SvelteKit advisories (GHSA-3r8g-jcqq-3p5j, GHSA-6cf5-gc4q-fm3x): upgrade `@sveltejs/kit` if the bits-ui/formsnap chain allows it, else extend the CI ignore list with reasons. Pin every changed list in `supply_chain_tests.rs` so it cannot silently grow, and record the advisory-DB fetch date next to each proof so a green run is never mistaken for a current one. P00.S08's `cargo update` on 2026-11-23 already moved libz-sys to 1.1.33, lettre to 0.11.24, cookie to 0.18.3 and url to 2.5.9, clearing nine of the seventeen advisories that failed the previous lock. `cargo audit` on the new lock also reports libsqlite3-sys 0.30.1 (RUSTSEC-2026-0459, fix ≥0.39.0): it is in `core/Cargo.lock` but not compiled, since `cargo tree -i libsqlite3-sys` prints nothing, so decide it here too (out of the lock, or ignored with a reason). Done, 2026-12-11: `cargo deny check` and `cargo audit` both exit 0 against the RustSec advisory DB fetched 2026-12-11, `bun audit` with exactly the five CI ignores exits 0, and `cargo test -p oxploy-api --test supply_chain_tests` passes 19/19; russh 0.65.4 (handler adapted), lettre 0.11.26, serde_json 1.0.157, curve25519-dalek 5.1.0 via russh, AWS SDK unblocked to aws-config 1.14.0 dropping eight pinned ignores; chrono kept per D-23, dalek 4.1.3 and libsqlite3-sys ignored with reasons as lock-only copies; every changed list pinned in the test.
- **Acceptance:** `cd core && cargo deny check` and `cargo audit` both exit 0; `cd admin && bun audit` with exactly the CI ignore list exits 0. Every ignore carries a written reason; no advisory with a fixed version is ignored.
- **Verify:** those three commands, plus `cargo test -p oxploy-api --test supply_chain_tests`.
- **Size:** M

## 1.0 release checklist

- [ ] Every plan P00 to P18 shows 100% ✅ on the scoreboard
- [ ] `just e2e` passes on Swarm and standalone, Traefik and Caddy
- [ ] Six-distro provisioning matrix passes
- [ ] Real-world manual runs: one real Hetzner server, one real Cloudflare Tunnel, one real GitHub App, one real Let's Encrypt certificate
- [ ] Threat model has no open critical or high items
- [ ] Upgrade from the previous release passes
- [ ] A 24-hour soak passes
- [ ] License and NOTICE are correct for everything shipped
