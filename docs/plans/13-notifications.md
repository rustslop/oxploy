# P13 — Notifications

**Depends on:** P00, P01, P02

**Goal:** every event from both projects reaches every channel, without spamming.

**Done means:** each event type is delivered to a test sink, and a flapping check produces one alert, not hundreds.

## Feature status

| ID | Feature | Src | Status | Evidence / gap | Step |
|---|---|---|---|---|---|
| NTF-001 | Channels: Slack, Telegram, Discord, Email, Resend, Gotify, Ntfy | DC | ✅ | `core/crates/oxploy-notifications/src/channels`; tests in `core/crates/oxploy-notifications/tests/channels.rs` | — |
| NTF-002 | Channels: Mattermost, Pushover, custom webhook, Lark, Teams | DC | ✅ | Same crate; 12 channels in total | — |
| NTF-003 | Channel create, edit, delete, test | DC | ✅ | Live on Linux in scripts/smoke.sh for the custom channel, including a failed test returning `502`. All channels now test through the code real events use. Other channels use fake servers in tests | — |
| NTF-004 | Test all channels | O | ✅ | `POST /notifications/test-all` | — |
| NTF-005 | Per-channel event flags | DC | ✅ | 8 flags honored in `core/crates/oxploy-notifications/src/fanout.rs` | — |
| NTF-006 | Events: deploy success, build failure | DC | ✅ | `core/crates/oxploy-jobs/src/deploy.rs:220`; live, reached a webhook | — |
| NTF-007 | Events: database, volume, server backups | DC | ✅ | `core/crates/oxploy-jobs/src/backup.rs:118`; database event live | — |
| NTF-008 | Events: Docker cleanup, server restart, threshold | DC | ✅ | `core/crates/oxploy-jobs/src/cleanup.rs:103`, `core/crates/oxploy-cli/src/serve.rs:205`, `core/crates/oxploy-jobs/src/monitoring.rs:98` | — |
| NTF-009 | Event: container status changed | C | ✅ | renders on all 12 channels (title and marker asserted per channel) in core/crates/oxploy-notifications/tests/events.rs and its flag gates delivery to a fake webhook sink on migrated Postgres; cargo test -p oxploy-notifications events_ green on real Postgres (OXPLOY_TEST_DATABASE_URL set), full crate suite green; emitter container_status_changed_message caller in core/crates/oxploy-jobs/src/reconcile.rs | — |
| NTF-010 | Event: restart limit reached | C | ✅ | renders on all 12 channels (title and marker asserted per channel) in core/crates/oxploy-notifications/tests/events.rs and its flag gates delivery to a fake webhook sink on migrated Postgres; cargo test -p oxploy-notifications events_ green on real Postgres (OXPLOY_TEST_DATABASE_URL set), full crate suite green; emitter restart_limit_reached_message caller in core/crates/oxploy-jobs/src/reconcile.rs | — |
| NTF-011 | Events: backup failed and missing | C | ✅ | renders on all 12 channels (title and marker asserted per channel) in core/crates/oxploy-notifications/tests/events.rs and its flag gates delivery to a fake webhook sink on migrated Postgres; cargo test -p oxploy-notifications events_ green on real Postgres (OXPLOY_TEST_DATABASE_URL set), full crate suite green for both backup_failed_message and backup_missing_message; emitters in core/crates/oxploy-jobs/src/backup.rs and backup_safety.rs | — |
| NTF-012 | Events: server unreachable, recovered | C | ✅ | renders on all 12 channels (title and marker asserted per channel) in core/crates/oxploy-notifications/tests/events.rs and its flag gates delivery to a fake webhook sink on migrated Postgres; cargo test -p oxploy-notifications events_ green on real Postgres (OXPLOY_TEST_DATABASE_URL set), full crate suite green for server_unreachable_message and server_recovered_message; emitter in core/crates/oxploy-jobs/src/server_health.rs | — |
| NTF-013 | Event: high disk usage | C | ✅ | renders on all 12 channels (title and marker asserted per channel) in core/crates/oxploy-notifications/tests/events.rs and its flag gates delivery to a fake webhook sink on migrated Postgres; cargo test -p oxploy-notifications events_ green on real Postgres (OXPLOY_TEST_DATABASE_URL set), full crate suite green; emitter high_disk_usage_message caller in core/crates/oxploy-jobs/src/server_health.rs | — |
| NTF-014 | Event: patches pending | C | ✅ | renders on all 12 channels (title and marker asserted per channel) in core/crates/oxploy-notifications/tests/events.rs and its flag gates delivery to a fake webhook sink on migrated Postgres; cargo test -p oxploy-notifications events_ green on real Postgres (OXPLOY_TEST_DATABASE_URL set), full crate suite green; emitter in core/crates/oxploy-jobs/src/server_patching.rs, listed in GET /notifications/events | — |
| NTF-015 | Event: Traefik outdated | C | ✅ | renders on all 12 channels (title and marker asserted per channel) in core/crates/oxploy-notifications/tests/events.rs and its flag gates delivery to a fake webhook sink on migrated Postgres; cargo test -p oxploy-notifications events_ green on real Postgres (OXPLOY_TEST_DATABASE_URL set), full crate suite green; emitter in core/crates/oxploy-api/src/routers/proxy_ops.rs, listed in GET /notifications/events | — |
| NTF-016 | Event: certificate expiring | C | ✅ | renders on all 12 channels (title and marker asserted per channel) in core/crates/oxploy-notifications/tests/events.rs and its flag gates delivery to a fake webhook sink on migrated Postgres; cargo test -p oxploy-notifications events_ green on real Postgres (OXPLOY_TEST_DATABASE_URL set), full crate suite green; emitter in core/crates/oxploy-jobs/src/acme.rs | — |
| NTF-017 | Event: API token expiring | C | ✅ | renders on all 12 channels (title and marker asserted per channel) in core/crates/oxploy-notifications/tests/events.rs and its flag gates delivery to a fake webhook sink on migrated Postgres; cargo test -p oxploy-notifications events_ green on real Postgres (OXPLOY_TEST_DATABASE_URL set), full crate suite green; the message names the token and never shows it; emitter in core/crates/oxploy-jobs/src/token_expiry.rs | — |
| NTF-018 | Events: scheduled task success and failure | C | ✅ | renders on all 12 channels (title and marker asserted per channel) in core/crates/oxploy-notifications/tests/events.rs and its flag gates delivery to a fake webhook sink on migrated Postgres; cargo test -p oxploy-notifications events_ green on real Postgres (OXPLOY_TEST_DATABASE_URL set), full crate suite green for scheduled_task_success_message and scheduled_task_failure_message; delivery from a finished run is proven in P13.S05 | — |
| NTF-019 | Alert throttling | C | ✅ | core/crates/oxploy-notifications/tests/throttle.rs on real Postgres with a fake webhook sink: 100 firings of one key deliver 1 alert, inside 6h suppressed, at 6h one re-alert (RealertIntervalElapsed), AppDeploy and DatabaseBackup bypass (3 of 3 each delivered); cargo test -p oxploy-notifications throttle_ 3 passed | — |
| NTF-020 | Alert on state change, with a recovery message | C | ✅ | Same throttle_ suite: recovery after firing delivers exactly one recovery message, repeated healthy reports are NotFiring and deliver nothing, and a new firing episode after recovery alerts again with StateChanged; state persisted in notification_throttle across a reconnect | — |
| NTF-021 | Email templates | DC | ✅ | `core/crates/oxploy-notifications/src/templates` | — |
| NTF-022 | Transactional email: invite, reset, verify | DC | ✅ | Password reset and verification in `core/crates/oxploy-api/src/routers/auth.rs` | — |
| NTF-023 | List email providers | D | 🟡 | Implemented in the commit of P13.S03 on 2026-12-08: `GET /notifications/email-providers` (`get_email_providers` in `core/crates/oxploy-api/src/routers/notification.rs`, wired in `core/crates/oxploy-api/src/routers/mod.rs`) lists SMTP and Resend notification channels with non-secret display fields (`id`, `name`, `notification_type`, `has_email`, `has_resend`, `from_address`, `smtp_server`, `smtp_port`) while never exposing passwords, usernames, or API keys. Not yet verified: that is the final pass (D-21). | P13.S03 |
| NTF-024 | Native formats for Mattermost, Lark, Teams | D | 🟡 | Implemented in the commit of P13.S03 on 2026-12-08: checked and fixed the three native webhook senders in `core/crates/oxploy-notifications/src/channels/` with pure `build_payload` helpers — Mattermost (`mattermost.rs`, valid Markdown bold/pipe tables, `url` links, normalized channel slug/`@username` overrides, plus `test_mattermost` passing `channel`/`username`), Lark (`lark.rs`, Card JSON 2.0 `schema: "2.0"` with `body.elements` markdown + `open_url` button and logical `code`/`StatusCode` error checking), and Teams (`teams.rs`, Workflows Adaptive Card v1.4 replacing retired O365 `MessageCard`). Snapshot tests still have to be written. Not yet verified: that is the final pass (D-21). | P13.S03 |
| NTF-025 | Receive alerts from the monitoring agent | D | ✅ | `POST /notifications/receiver/threshold`, token-gated | — |
| NTF-026 | Telegram topics per event | C | 🟡 | Implemented in the commit of P13.S03 on 2026-12-08: added nullable `telegram.event_thread_ids` JSONB column (`m20261208_000010_add_telegram_event_threads.rs`, entity, and DB helpers), per-event thread resolution with fallback to `message_thread_id` in `TelegramSender` / `NotificationDispatcher` / `fanout::register_and_send_for_event`, and API support in `POST`/`GET`/`PATCH /notifications/telegram` validating catalog event keys. Not yet verified: that is the final pass (D-21). | P13.S03 |
| NTF-027 | Event: newer image available | K | 🟡 | Implemented on 2026-12-03 in the commit of P05.S11: `NotificationEvent::ImageUpdateAvailable` with its `image_update_available` flag (off by default) and the `image_update_message` builder, sent by the image update check (`core/crates/oxploy-api/src/routers/image_update.rs`) when the tag of an application's image points at a new digest. Per-channel format tests remain for the verification pass. Not yet verified: that is the final pass (D-21). | P13.S04 |
| NTF-028 | Events: Swarm unhealthy, version mismatch | K | 🟡 | Implemented in the commit of P13.S04 on 2026-12-08: added `NotificationEvent::SwarmUnhealthy` and `NotificationEvent::VersionMismatch`, their `swarm_unhealthy`/`version_mismatch` channel flags (`m20261208_000011_add_alert_history_routing_and_digest.rs`), firing and recovery message builders (`core/crates/oxploy-notifications/src/fanout.rs`), and throttled emitters in `core/crates/oxploy-jobs/src/server_health.rs` and `core/crates/oxploy-api/src/routers/agent.rs`. Not yet verified: that is the final pass (D-21). | P13.S04 |
| NTF-029 | Alert history: list, inspect, close | KP | 🟡 | Implemented in the commit of P13.S04 on 2026-12-08: added `alert_history` table (`m20261208_000011_add_alert_history_routing_and_digest.rs`) and `oxploy_notifications::alert_history` (`core/crates/oxploy-notifications/src/alert_history.rs`) wired into `fanout` and `throttle` so alerts persist with state (`open`/`resolved`/`closed`), resolution, occurrence counts, and delivery counts, with `GET /notifications/alerts`, `GET /notifications/alerts/{id}`, and `POST /notifications/alerts/{id}/close` (`core/crates/oxploy-api/src/routers/notification_alerts.rs`). Not yet verified: that is the final pass (D-21). | P13.S04 |
| NTF-030 | Weekly digest | T | 🟡 | Implemented in the commit of P13.S04 on 2026-12-08: added `NotificationEvent::WeeklyDigest` with its `weekly_digest` flag, `notification_digest_settings`, `oxploy_notifications::digest` (`core/crates/oxploy-notifications/src/digest.rs`), the scheduled weekly cron job (`core/crates/oxploy-jobs/src/digest.rs`, registered and live-reschedulable in `core/crates/oxploy-jobs/src/scheduler.rs`), and `GET`/`PATCH /notifications/digest/settings`, `GET /notifications/digest/preview`, and `POST /notifications/digest/send`. Not yet verified: that is the final pass (D-21). | P13.S04 |
| NTF-031 | Route events to channels, with a coverage report | T | 🟡 | Implemented in the commit of P13.S04 on 2026-12-08: added `notification_route` and `notification_route_channel` tables and `oxploy_notifications::routing` (`core/crates/oxploy-notifications/src/routing.rs`) integrated into `fanout` dispatch alongside per-channel flags, with CRUD routes `/notifications/routes` and `GET /notifications/routing/coverage` listing every catalog event and all unrouted events. Not yet verified: that is the final pass (D-21). | P13.S04 |
| NTF-032 | Scheduled task results are sent | O | 🟡 | Implemented in the commit of P13.S05 on 2026-12-08: `finish` in `core/crates/oxploy-jobs/src/schedule_history.rs` now loads the schedule metadata and calls `oxploy_notifications::fanout::notify` with `NotificationEvent::ScheduledTask` using `scheduled_task_success_message` on exit code 0 or `scheduled_task_failure_message` with the exit code, error, and trailing output lines on failure. Not yet verified: that is the final pass (D-21). | P13.S05 |

## Steps

### P13.S01 — Event catalog
- **Features:** NTF-009, NTF-010, NTF-011, NTF-012, NTF-013, NTF-014, NTF-015, NTF-016, NTF-017, NTF-018
- **Depends on:** P02.S01
- **Files:** `core/crates/oxploy-notifications/src/types.rs`, `core/crates/oxploy-notifications/src/fanout.rs`
- **Refs:** `ref/coolify/app/Notifications`
- **Do:** Add the 10 event types to `NotificationEvent`, with a message builder per type and a test per channel format. Add a settings flag for each, with a forward migration, rather than one boolean column each if a JSON set is simpler. The emitting code lives in the listed steps; this step provides the event, the flag and a stable function to call. An unknown or disabled event never fails the caller. Done, 2026-12-11: the events_ table test renders all 13 builders of the ten events on all 12 channels and a Postgres test delivers all ten to a fake webhook sink, stopping when the flags go off and sending nothing for an unknown event; it went red first on unescaped Email HTML, fixed in EmailSender::build_html_body. Verify: cargo test -p oxploy-notifications events_ (4 passed) and the full crate suite.
- **Acceptance:** Each event renders correctly for all 12 channels in a table test. Disabling a flag stops delivery.
- **Verify:** `cargo test -p oxploy-notifications events_`
- **Size:** M

### P13.S02 — Throttling and state changes
- **Features:** NTF-019, NTF-020
- **Depends on:** P13.S01
- **Refs:** `ref/coolify/app/Models/NotificationThrottle.php`
- **Do:** Key alerts by event and resource. Send on a state change and when a condition persists past a re-alert interval (default 6 hours). Send one recovery message. Deployment and backup results are never throttled. Keep state in Postgres so it survives restarts. Done, 2026-12-11: throttle_ tests on real Postgres with a fake webhook sink prove 100 firings send one alert, the 6-hour re-alert sends once more, recovery sends one message and repeats send none, state survives a reconnect without re-sending, and AppDeploy and DatabaseBackup results bypass throttling. Verify: cargo test -p oxploy-notifications throttle_ (3 passed).
- **Acceptance:** 100 failures in a row send one alert. Recovery sends one message. A restart in between does not re-send.
- **Verify:** `cargo test -p oxploy-notifications throttle_`
- **Size:** S

### P13.S03 — Channel gaps
- **Features:** NTF-023, NTF-024, NTF-026
- **Depends on:** P13.S01
- **Refs:** `ref/dokploy/packages/server/src/utils/notifications/utils.ts`, `ref/coolify/app/Notifications/Channels/SendsTelegram.php`
- **Do:** Add the email provider listing. Check the three native formats against each service's current documentation, then fix them and pin with snapshots. Add per-event Telegram thread ids. `get_email_providers` on `implementation` (P00.S07) is the starting point.
- **Acceptance:** Snapshot tests match documented payloads. A message reaches the configured thread in a fake Telegram server.
- **Verify:** `cargo test -p oxploy-notifications channels`
- **Size:** S
- **Implemented:** 2026-12-08. Verification is deferred to the final pass (D-21). Check first by writing and running snapshot tests for Mattermost, Lark Card JSON 2.0, and Teams Workflows Adaptive Card v1.4 payloads, wiremock tests confirming per-event Telegram `message_thread_id` routing and default fallback against a fake Telegram server, `migrations_run_up_and_down_and_entities_match_the_live_schema` for `telegram.event_thread_ids`, and an API test of `GET /notifications/email-providers` verifying non-secret output.

### P13.S04 — Alert history, digests and routing
- **Features:** NTF-027, NTF-028, NTF-029, NTF-030, NTF-031
- **Depends on:** P13.S02
- **Do:** Store every alert with state and resolution. Add close. Add the new events to the catalog. Add a weekly digest job. Add a report listing events that reach no channel.
- **Acceptance:** An alert appears in history and can be closed. The digest reaches a test channel on schedule. The report lists an unrouted event.
- **Verify:** `cargo test -p oxploy-notifications alert_history`
- **Size:** M
- **Implemented:** 2026-12-08. Verification is deferred to the final pass (D-21). Check first by running `migrations_run_up_and_down_and_entities_match_the_live_schema` and `every_migration_file_is_frozen_in_the_ledger`, then writing and running `alert_history` tests in `oxploy-notifications` against real Postgres proving alert persistence/recovery/close, weekly digest delivery to a test channel on schedule, routing rules plus unrouted-event coverage reports, and per-channel format tests for `image_update_available`, `swarm_unhealthy`, `version_mismatch`, and `weekly_digest`.

### P13.S05 — Scheduled task events are sent
- **Features:** NTF-032
- **Depends on:** P13.S01
- **Do:** When the run of a schedule finishes in `core/crates/oxploy-jobs/src/schedule_history.rs`, call `oxploy_notifications::fanout::notify` with `ScheduledTask` and `scheduled_task_success_message`, or with `scheduled_task_failure_message` holding the exit code and the last lines of the run.
- **Acceptance:** A scheduled command that exits 0 and one that exits 1 each reach a test channel with the message of their own result.
- **Verify:** `cargo test -p oxploy-jobs scheduled_task_`
- **Size:** S
- **Implemented:** 2026-12-08. Verification is deferred to the final pass (D-21). Check first by writing and running `scheduled_task_` tests in `oxploy-jobs` confirming a scheduled command exiting 0 and one exiting 1 each reach a test channel with their respective success and failure messages (including exit code and trailing output lines).
