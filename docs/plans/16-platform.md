# P16 — Platform: API docs, install, updates, AI

**Depends on:** P00, P01, P02, P03, P08, P14

**Goal:** install, upgrade and script Oxploy with confidence.

**Done means:** a fresh VM installs with one command, upgrades with a rollback path, and the published OpenAPI document matches the real API.

## Feature status

| ID | Feature | Src | Status | Evidence / gap | Step |
|---|---|---|---|---|---|
| PLT-001 | One-line installer | DC | ✅ | `install.sh`: 28 KB, compose and standalone modes | — |
| PLT-002 | Update from the CLI | DC | ✅ | `install.sh:588`; health wait and pinned images | — |
| PLT-003 | Update from the panel | DC | 🟡 | `core/crates/oxploy-api/src/routers/settings.rs:760`; unproven, and no rollback | P16.S04 |
| PLT-004 | Scheduled auto-update | C | ❌ | Coolify `is_auto_update_enabled`, `CheckForUpdatesJob` | P16.S04 |
| PLT-005 | Back up before updating | C | ❌ | Tracked as BAK-018 | P16.S04 |
| PLT-006 | Admin CLI: setup, reset password, reset 2FA, doctor | DC | ✅ | `core/crates/oxploy-cli/src/main.rs:27`. Final audit: the `doctor_expects_the_real_migration_count` guard shipped with the derive-from-Migrator fix was vacuous — it asserted `expected_migration_count()` against the identical expression that function is defined as, so it could never fail against the code it guarded and exercised none of the doctor check itself (no database, no count comparison, no message). Replaced by two real guards whose oracle is a fresh schema migrated by the production Migrator suite, driven through the real `check_migrations(url)` path: `doctor_accepts_a_database_the_migrator_fully_migrated` (doctor must pass on a database the Migrator just fully migrated) and `doctor_flags_stale_migration_counts_with_the_real_numbers` (a removed row fails with exactly "23/24 migrations applied", two planted unknown rows fail with "25/24" — real numbers both directions), in `core/crates/oxploy-cli/src/main.rs`, over `oxploy-test-support`'s new `create_test_db_with_url` (the URL carries the same search_path pin as the connection, so URL-connecting code lands in the test schema). Proven to bite by reverting `expected_migration_count` to the original hardcoded 13 (the pre-fix rot): both tests reddened with the exact original symptom "24/13 migrations applied" / "23/13 migrations applied", green after the restore. `cargo test -p oxploy-cli` 106 passed, `cargo test -p oxploy-test-support` 37 passed, `cargo clippy --workspace --all-targets -- -D warnings` and `cargo fmt --all -- --check` clean (real Postgres via `OXPLOY_TEST_DATABASE_URL`) | — |
| PLT-007 | Real OpenAPI document | DC | ❌ | No `utoipa::path` in the code. Live: both `GET /settings/openapi` and `oxploy openapi` return 0 paths | P16.S01 |
| PLT-008 | Health and version endpoints | DC | ✅ | `core/crates/oxploy-api/src/routers/health.rs`; DB checked | — |
| PLT-009 | Resource-agnostic deploy API | C | ❌ | Coolify `/deploy` by tag or uuid; `/resources` list | P16.S02 |
| PLT-010 | Tags and bulk deploy by tag | DC | 🟡 | Tags: `core/crates/oxploy-api/src/routers/tag.rs`; no deploy by tag | P16.S02 |
| PLT-011 | Onboarding | DC | ✅ | `GET /projects/onboarding/status` | — |
| PLT-012 | Project and environment CRUD, duplicate | DC | ✅ | `core/crates/oxploy-api/src/routers/project.rs` | — |
| PLT-013 | Global search | DC | 🟡 | Per-type search; no single search. Coolify `GlobalSearch` | P16.S02 |
| PLT-014 | AI: providers, models, analyze logs | D | ✅ | `core/crates/oxploy-api/src/routers/ai.rs:44` | — |
| PLT-015 | AI: suggest and deploy compose | D | ✅ | `POST /compose/ai/suggest`, `/compose/ai/deploy` | — |
| PLT-016 | AI: custom providers and enabled list | D | ✅ | `PUT/GET /ai/custom-providers` (admin-only save, stored in `organization.metadata.ai_providers`; a non-empty list is an allow-list — a provider `api_url` outside it gets 422 on create/update); `GET /ai/enabled` lists enabled providers as `{id,name,model}`; API keys encrypted at rest (`enc:` AES-256-GCM via `crypto::encrypt_value`) and absent from every response; new providers default `is_enabled:false`; the enabled gate holds on both selection paths — with no enabled provider the AI features answer 503, and an explicit `ai_id` naming a disabled provider answers 400 "AI provider is not enabled" (upstream `analyzeLogs`) with its stored key never used. Final audit: the gate used to cover only implicit selection, so `analyze-logs`/`suggest-variants` with a disabled provider's id sent logs/prompts out with its key — fixed in `load_enabled_provider` (`core/crates/oxploy-api/src/routers/ai.rs`); `/ai/models` and `/ai/test-connection` deliberately stay open to disabled providers (admin verify-before-enable tools, no user data leaves). Final audit 2: with `OXPLOY_DATA_KEY` unset or malformed, `state.rs` swallowed the parse failure (`.ok()`) and `encrypt_value(None, ..)` returned the plaintext, so "encrypted before it is stored" silently did not hold — the ai_api_tests always injected a key and never saw it; now create/update refuse the write (503 naming `OXPLOY_DATA_KEY`, nothing stored, an existing row keeps its old key) and startup warns on unset/malformed/wrong-length keys (`resolve_encryption_key` in `state.rs`); `docs/configuration.md` documents the refusal. Final audit 3: `GET /ai/custom-providers` took `organization_id` from the query behind only the instance-wide Settings:Read gate (every member holds it), so any member could enumerate ANY organization's provider names and endpoint URLs — possibly internal addresses — by supplying arbitrary org ids, while writing the list is admin-only; upstream `ai.getCustomProviders` reads `ctx.session.activeOrganizationId`, never client input. Fixed in `ensure_org_read_access` (`core/crates/oxploy-api/src/routers/ai.rs`): platform admins keep instance-wide read, anyone else must own the organization or hold a `member` row in it; unknown org ids answer 403 for non-admins (existence is not disclosed). Tests: `cargo test -p oxploy-api --test ai_api_tests` (6, real Postgres + a fake OpenAI server that records requests: the endpoint is called with the decrypted key, zero requests leave when nothing is enabled — including when a disabled provider is named explicitly — a key is never stored plaintext when no data key is configured, and a member reading an organization they neither own nor belong to gets 403 with the provider URL undisclosed) + `cargo test -p oxploy-api resolve_encryption_key` (3). OpenAPI annotations land with P16.S01. Honesty re-audit 2026-11-17: `ensure_org_read_access`, both `load_enabled_provider` call sites, the 503 refusal naming `OXPLOY_DATA_KEY`, the `enc:` prefix and the 3 `resolve_encryption_key` unit tests re-verified in code; `ai_api_tests.rs` carries exactly the claimed 6 tests but was not re-run (no Docker or Postgres on this machine) | — |
| PLT-017 | MCP server | C | ❌ | Coolify `/mcp`, Temps `temps-mcp-server` | P16.S06 |
| PLT-018 | Instance settings: IP, domain, Docker cleanup | DC | ✅ | `core/crates/oxploy-api/src/routers/settings.rs` | — |
| PLT-019 | Timezone and SMTP instance settings | C | ✅ | `web_server_settings.instance_timezone` (migration m20261107_000001); scheduler registers schedules, backups and cleanup with `Job::new_async_tz` from the setting (`core/crates/oxploy-jobs/src/scheduler.rs`); `PATCH /settings` validates IANA names (422 on garbage); schedule responses carry `timezone` + zoned `next_run_at`. Final audit: `resolve_instance_timezone` swallowed a failed `web_server_settings` query via `.ok()` (`timezone.rs`), so a transient DB error at registration time was indistinguishable from "no row" and every newly registered cron shifted to UTC wall-clock times with zero log trace; the read decision now lives in `resolve_timezone_from`, which warns and keeps UTC on a failed read (`cannot read instance timezone — using UTC`) exactly as it already did for invalid stored values, and the scheduler's shared `DatabaseConnection` clone keeps sea-orm's `mock` feature out of this crate. Final audit 2: tokio-cron-scheduler 0.15 snapshots the zone's UTC offset at registration (`offset_from_utc_datetime(&Utc::now())`, job/mod.rs:222-224) and evaluates every later tick against that fixed `FixedOffset` (scheduler.rs:183), so after a DST transition every tz-aware cron fired an hour off (a Paris `50 23 * * *` backup at 22:50/00:50 local) until each schedule was re-upserted or the server restarted — nothing re-registered on transition. Fix: each tz-aware registration records its `(zone, offset)` pair (`ZoneRegistration` in `timezone.rs`, the same snapshot math the dependency uses), `JobScheduler::refresh_tz_aware_crons` re-registers stale crons (replacements first, stale jobs retired after, so a mid-sweep failure keeps the old jobs live) and a 15-minute DST watchdog (`spawn_dst_watchdog`, wired in `serve.rs`) runs it; cleanup crons are now tracked under `cleanup:{server}` keys so a sweep replaces instead of duplicating. Tests: `cargo test -p oxploy-jobs timezone` (13, real Postgres — includes the drift repro, reddened first as a one-hour mismatch 21:50Z vs 22:50Z), `cargo test -p oxploy-jobs tz_refresh_tests` (4: DST re-registration, settings change without re-save, retirement of disabled schedules, cleanup replace-not-duplicate), `cargo test -p oxploy-api --test timezone_api_tests` (5). Final audit 3: a timezone PATCH updated the row and returned, but never told the scheduler — schedule responses resolve the new zone per request while the live crons kept firing on the old registration until the 15-minute DST watchdog swept, so displayed and actual fire times diverged for up to one interval. Fix: `update_settings` now runs `refresh_tz_aware_crons` in the same request whenever the body carried a timezone (WARN-only on failure, the watchdog stays the backstop), and `JobScheduler::registered_zone` exposes the tracked zone a key fires under so the wire test can pin it; the new `timezone_patch_reregisters_live_crons_immediately` reddened first on `Some(UTC)` vs `Some(Asia/Tokyo)` and went green after. SMTP is covered by channels. UI form: UI-020. Honesty re-audit 2026-11-17: `Job::new_async_tz` from the setting, `resolve_timezone_from`'s warn-and-UTC read, the `tz_refresh_tests` module, the 422 validation in `settings.rs` and `spawn_dst_watchdog` wired in `core/crates/oxploy-cli/src/serve.rs` all re-verified in code; the Postgres-backed tz tests themselves were not re-run (no Docker or Postgres on this machine). The 2026-11-19 final-audit-3 fix re-ran all three suites green on real Postgres (`OXPLOY_TEST_DATABASE_URL` to the shared 127.0.0.1:55432 server; the default kache/blaze JIT cannot build `libgit2-sys`'s build script on this machine, so runs use `KACHE_BLAZE=false`). Final audit 4 (2026-11-19): the DST sweep itself raced the API's live remove/upsert paths — `refresh_tz_aware_crons` re-registered crons from a DB snapshot with no coordination, so a schedule or backup deleted/disabled between the sweep's read and its add was resurrected as a live inner job under a CURRENT zone registration; the retire loop then saw only the fresh uuid and retired the old one, and because nothing compared stale any more, every later sweep early-returned `Ok(0)` before its non-qualifying-key retirement could run — the phantom kept exec'ing its captured shell command (`dispatch_local_command` / `docker exec`) on cron until process restart or the next staleness event, months away. Aggravator: the sweep re-registered ALL crons whenever ANY one was stale, widening the window to every key. Fix, both halves: a `mutation_lock` now serializes the sweep against every live mutation path (`remove_schedule`, `upsert_schedule`, `upsert_backup_cron`, `remove_backup_cron`, backup/cleanup registration), and the sweep became a per-key convergence pass — a row is registered only when its tracked key is missing (a notify that failed) or stale, and non-qualifying keys are retired even when nothing is stale, so any phantom from any interleaving is gone within one 15-minute sweep. Tests red first at the exact defects on real Postgres: `a_sweep_retires_phantoms_even_when_nothing_is_stale` (the post-race state: current registration, row deleted) and `a_sweep_registers_qualifying_rows_missing_from_the_map` both failed on the old early return; `the_sweep_and_live_removals_serialize_through_the_mutation_lock` pins the coordination. Green after: `cargo test -p oxploy-jobs --lib scheduler::tz_refresh_tests` 7/7, full `cargo test -p oxploy-jobs` 184 passed + 3 ignored, `cargo test -p oxploy-api --test timezone_api_tests` 5/5, `cargo clippy --workspace --all-targets -- -D warnings` and `cargo fmt --all -- --check` clean (same shared Postgres; runs bypass the broken wrapper via the real `~/.cargo/bin/cargo`). Final audit 5 (2026-11-19): `register_cleanup_job` swallowed the previous registration's removal error with `.ok()` while `remove_job_key` dropped the `job_ids` entry before `inner.remove` succeeded, so a failed in-memory remove leaked the old cleanup cron as live-but-untracked and the upsert added the fresh job anyway — nightly cleanup could run twice (old + new). Fix: `remove_job_key` drops the tracked entry only after the inner scheduler confirms the removal (a failed remove keeps the job tracked so the next sweep can still retire it by uuid), and `register_cleanup_job` propagates the removal error instead of `.ok()`, so a re-registration that cannot retire its predecessor fails loudly and adds nothing. Tests red first at both defects on real Postgres (`OXPLOY_TEST_DATABASE_URL` to the shared 127.0.0.1:55432 server): `a_failed_removal_fails_the_cleanup_reregistration_and_adds_nothing` failed on the swallowed error, `a_failed_removal_keeps_the_cron_tracked_for_the_next_sweep` on the dropped entry — the failure is only reproducible through a metadata store whose deletes fail (`UnremovableJobStore` in `core/crates/oxploy-jobs/src/scheduler.rs`, injected via `JobScheduler::new_with_storage_and_code`; the stock simple store cannot fail a delete at all, which is why this lived undetected). Green after: `cargo test -p oxploy-jobs` 186 passed + 3 ignored, `cargo clippy --workspace --all-targets -- -D warnings` and `cargo fmt --all -- --check` clean | — |
| PLT-020 | Release channel and changelog | DC | 🟡 | `GET /settings/release-tag`; no changelog. Coolify `ChangelogService` | P16.S04 |
| PLT-021 | Config truth: documented env vars only | O | ✅ | `docs/configuration.md` generated from the clap definitions by `oxploy config --markdown`; `cargo test -p oxploy-cli config_reference` (5 tests) fails CI when the file is stale (proven by adding a flag and watching it fail) and when an env var read in code has no row. Final audit: the env-var half of that claim was vacuous — the source scan collected only files whose whole name equals ".rs" (`name.eq_ignore_ascii_case(".rs")` in `config_reference.rs`), matched zero files, so the coverage test always passed over an empty list; fixed to compare the file extension case-insensitively (`Path::extension()` + `eq_ignore_ascii_case("rs")` — clippy's own suggested form, which the old whole-name comparison appears to have been a mangled version of), the scan now finds the 11 literals read in code (all documented, no drift), the machinery is pinned red-first by `env_literal_scan_visits_rust_sources` (an empty scan fails it), and the gate was proven to bite by deleting a row (red naming DOCKER_HOST, restored). Honesty re-audit 2026-11-17: `cargo test -p oxploy-cli config_reference` re-run, 5/5 green | — |
| PLT-022 | Rate limits on API | DC | ✅ | `core/crates/oxploy-api/src/routers/mod.rs:100` | — |
| PLT-023 | Body size limits | O | ✅ | Set per route group in `core/crates/oxploy-api/src/routers/mod.rs` | — |
| PLT-024 | Everyday CLI: list, deploy, logs, exec, ssh | KT | ❌ | The CLI only has admin commands today: `core/crates/oxploy-cli/src/main.rs`. See `ref/komodo/bin/cli/src/command`, `ref/temps/crates/temps-cli` | P16.S07 |
| PLT-025 | Generated TypeScript and Rust API clients | KT | ❌ | `ref/komodo/client`, `ref/temps/packages/api` | P16.S07 |
| PLT-026 | Stable, Beta and Experimental labels in the API, CLI and UI | T | ❌ | `ref/temps/crates/temps-core/src/feature_maturity.rs` | P16.S08 |

## Steps

### P16.S01 — Real OpenAPI
- **Features:** PLT-007
- **Depends on:** P00.S07
- **Files:** `core/crates/oxploy-api/src/routers/mod.rs`, `core/crates/oxploy-cli/src/main.rs`
- **Do:** Consider `docs.rs` from P00.S07. Annotate handlers and request and response types with `utoipa`, starting with the highest-traffic ones. Serve `/api/openapi.json`, and make `oxploy openapi` print the same. Add a test that lists every route that has no annotation, with an allow-list that must reach zero by the end of this step. Error responses use problem+json in the document.
- **Acceptance:** Every route is in the document. `oxploy openapi` output validates with an OpenAPI linter.
- **Verify:** `cargo test -p oxploy-api openapi_ && cargo run -p oxploy-cli -- openapi > /dev/null`
- **Size:** XL

### P16.S02 — Contract tests, deploy API and search
- **Features:** TST-008, PLT-009, PLT-010, PLT-013
- **Depends on:** P16.S01
- **Refs:** `ref/coolify/routes/api.php`, `ref/coolify/app/Livewire/GlobalSearch.php`
- **Do:** Generate TypeScript types from the OpenAPI document in CI. Fail the admin build if the generated file is out of date or if `admin/src/lib/api` calls a route that does not exist. Add `POST /deploy` by resource id or tag, `GET /resources`, and a single search across projects, apps, compose, databases and servers, filtered by the user's access.
- **Acceptance:** Renaming a backend field breaks the admin build. Deploy by tag starts every tagged resource the token may deploy. Search never returns a resource the user cannot see.
- **Verify:** `just gen-api && git diff --exit-code admin/src/lib/api/generated.ts && cargo test -p oxploy-api search_`
- **Size:** L

### P16.S03 — Configuration reference
- **Features:** PLT-019, PLT-021
- **Depends on:** P00.S01
- **Do:** List every env var, flag and default in one generated reference. Add a CI test that compares the reference to the `clap` definitions. Add an instance timezone used by cron and display.
- **Acceptance:** A new flag with no entry fails CI. A cron schedule uses the configured timezone.
- **Verify:** `cargo test -p oxploy-cli config_reference`
- **Size:** S

### P16.S04 — Safe updates
- **Features:** PLT-003, PLT-004, PLT-005, PLT-020, BAK-018
- **Depends on:** P08.S01, P00.S08
- **Refs:** `ref/coolify/app/Actions/Server/UpdateCoolify.php`, `ref/coolify/app/Jobs/UpdateCoolifyJob.php`, `ref/coolify/app/Jobs/CheckForUpdatesJob.php`, `ref/coolify/app/Services/ChangelogService.php`
- **Do:** Panel updates run through a detached updater container, so the panel can restart itself safely. Sequence: back up the database, pull the pinned image, run migrations, health check, and on failure restore the image and the backup. Migrations stay forward-only, so restoring the backup is the rollback. Add a schedule toggle, a window, and a changelog view. Test upgrade from the previous release in CI.
- **Acceptance:** An update to a deliberately broken image rolls back automatically, and the panel returns with data intact. An upgrade from the last release passes in CI.
- **Verify:** `just e2e update_rollback update_from_previous`
- **Size:** L

### P16.S05 — AI provider settings
- **Features:** PLT-016
- **Depends on:** P00.S01
- **Refs:** `ref/dokploy/apps/dokploy/server/api/routers/ai.ts`
- **Do:** Add custom provider saving and the enabled list. Keep API keys encrypted. AI features stay optional and off by default, and send nothing out unless configured.
- **Acceptance:** A custom OpenAI-compatible endpoint works against a fake server. With no provider set, nothing is sent.
- **Verify:** `cargo test -p oxploy-api ai_`
- **Size:** S

### P16.S06 — MCP server
- **Features:** PLT-017
- **Depends on:** P16.S01, P14.S04
- **Refs:** `ref/temps/crates/temps-mcp-server`, `ref/coolify/routes/api.php`
- **Do:** Expose read tools by default, using the same token scopes as the API. Writes need a `write` scope and an instance toggle that is off by default. The MIT/Apache Temps crate may be adapted, with attribution. Keep the tool list generated from the OpenAPI document so they cannot drift.
- **Acceptance:** An MCP client lists and calls tools. A `read` token cannot call a write tool. With the toggle off, write tools are absent.
- **Verify:** `cargo test -p oxploy-api mcp_`
- **Size:** M

### P16.S07 — Everyday CLI and clients
- **Features:** PLT-024, PLT-025
- **Depends on:** P16.S01
- **Do:** Generate clients from the OpenAPI document. Build CLI commands on the Rust client, with `--json` on every command: login, list, deploy, logs, exec and ssh.
- **Acceptance:** Each command works in the E2E suite against a real panel. A client is regenerated in CI, and a route change that breaks it fails the build.
- **Verify:** `just e2e cli_everyday`
- **Size:** L

### P16.S08 — Feature maturity labels
- **Features:** PLT-026
- **Depends on:** P16.S01
- **Do:** Add one registry that labels each feature Stable, Beta or Experimental, with a reason. Expose it through the API and CLI. Add a test that a feature marked Stable has a scenario in the E2E suite.
- **Acceptance:** A Stable feature with no scenario fails the test. The API lists each label and its reason.
- **Verify:** `cargo test -p oxploy-api feature_maturity`
- **Size:** S
