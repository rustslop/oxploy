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
| NTF-009 | Event: container status changed | C | 🟡 | Implemented in the commit of P13.S01 on 2026-12-08: `container_status_changed_message` (`core/crates/oxploy-notifications/src/fanout.rs`) builds, with the words it had, the message that the status poller of P04.S08 now sends for the event and the flag that step made (`core/crates/oxploy-jobs/src/reconcile.rs`). No test per channel format is written. Not yet verified: that is the final pass (D-21). | P13.S01 |
| NTF-010 | Event: restart limit reached | C | 🟡 | Implemented in the commit of P13.S01 on 2026-12-08: `restart_limit_reached_message` (`core/crates/oxploy-notifications/src/fanout.rs`) builds, with the words it had, the message that the status poller of P04.S08 sends once at the limit, for the event and the flag that step made (`core/crates/oxploy-jobs/src/reconcile.rs`). No test per channel format is written. Not yet verified: that is the final pass (D-21). | P13.S01 |
| NTF-011 | Events: backup failed and missing | C | 🟡 | Implemented in the commit of P13.S01 on 2026-12-08: `NotificationEvent::BackupFailed`, one event for both, with its `backup_failed` flag (`core/crates/oxploy-infra/src/db/migrations/m20261208_000006_add_event_catalog_flags.rs`, off until a channel turns it on) and the builders `backup_failed_message` and `backup_missing_message` in `core/crates/oxploy-notifications/src/fanout.rs`. Nothing sends it yet: that is P08.S04. Not yet verified: that is the final pass (D-21). | P13.S01 |
| NTF-012 | Events: server unreachable, recovered | C | 🟡 | Implemented in the commit of P13.S01 on 2026-12-08: `NotificationEvent::ServerUnreachable`, one event whose recovery is its second message, with its `server_unreachable` flag (`core/crates/oxploy-infra/src/db/migrations/m20261208_000006_add_event_catalog_flags.rs`, off until a channel turns it on) and the builders `server_unreachable_message` and `server_recovered_message` in `core/crates/oxploy-notifications/src/fanout.rs`. Nothing sends it yet: that is P11.S05. Not yet verified: that is the final pass (D-21). | P13.S01 |
| NTF-013 | Event: high disk usage | C | 🟡 | Implemented in the commit of P13.S01 on 2026-12-08: `NotificationEvent::HighDiskUsage` with its `high_disk_usage` flag (`core/crates/oxploy-infra/src/db/migrations/m20261208_000006_add_event_catalog_flags.rs`, off until a channel turns it on) and `high_disk_usage_message` in `core/crates/oxploy-notifications/src/fanout.rs`. Nothing sends it yet: that is P11.S05. Not yet verified: that is the final pass (D-21). | P13.S01 |
| NTF-014 | Event: patches pending | C | 🟡 | No new event: `NotificationEvent::ServerUpdatesPending` with its `server_updates_pending` flag and `server_updates_pending_message` (`core/crates/oxploy-notifications/src/fanout.rs`) has been sent by the daily check of P11.S04 since `9dd4f810` (`core/crates/oxploy-jobs/src/server_patching.rs`), and the catalog of P13.S01 lists it in `GET /notifications/events` instead of adding a second one. Not yet verified: that is the final pass (D-21). | P13.S01 |
| NTF-015 | Event: Traefik outdated | C | 🟡 | No new event: `NotificationEvent::ProxyOutdated` with its `proxy_outdated` flag and `proxy_outdated_message` (`core/crates/oxploy-notifications/src/fanout.rs`) has been raised by the daily check of P09.S02 since `cb4eca7d` (`core/crates/oxploy-api/src/routers/proxy_ops.rs`), and the catalog of P13.S01 lists it instead of adding a second one. The migration of that step made the column `proxy_outdated`, but the entity read `proxyOutdated`, so P13.S01 put the entity back on the name of the column (the same for `proxy_down`). Not yet verified: that is the final pass (D-21). | P13.S01 |
| NTF-016 | Event: certificate expiring | C | 🟡 | Implemented in the commit of P13.S01 on 2026-12-08: `NotificationEvent::CertificateExpiring` with its `certificate_expiring` flag (`core/crates/oxploy-infra/src/db/migrations/m20261208_000006_add_event_catalog_flags.rs`, off until a channel turns it on) and `certificate_expiring_message` in `core/crates/oxploy-notifications/src/fanout.rs`. Nothing sends it yet: that is P09.S07. Not yet verified: that is the final pass (D-21). | P13.S01 |
| NTF-017 | Event: API token expiring | C | 🟡 | Implemented in the commit of P13.S01 on 2026-12-08: `NotificationEvent::ApiTokenExpiring` with its `api_token_expiring` flag (`core/crates/oxploy-infra/src/db/migrations/m20261208_000006_add_event_catalog_flags.rs`, off until a channel turns it on) and `api_token_expiring_message` in `core/crates/oxploy-notifications/src/fanout.rs`, which names the token and never shows it. Nothing sends it yet: that is P14.S04. Not yet verified: that is the final pass (D-21). | P13.S01 |
| NTF-018 | Events: scheduled task success and failure | C | 🟡 | Implemented in the commit of P13.S01 on 2026-12-08: `NotificationEvent::ScheduledTask`, one event for both, with its `scheduled_task` flag (`core/crates/oxploy-infra/src/db/migrations/m20261208_000006_add_event_catalog_flags.rs`, off until a channel turns it on) and the builders `scheduled_task_success_message` and `scheduled_task_failure_message` in `core/crates/oxploy-notifications/src/fanout.rs`. Nothing sends it and no step was listed for that: NTF-032. Not yet verified: that is the final pass (D-21). | P13.S01 |
| NTF-019 | Alert throttling | C | 🟡 | Implemented in the commit of P13.S02 on 2026-12-08: `oxploy_notifications::throttle` (`core/crates/oxploy-notifications/src/throttle.rs`) keys alerts by `(event, resource_type, resource_id)` in Postgres (`notification_throttle`, `m20261208_000009_create_notification_throttle.rs`) under `FOR UPDATE` row locks, suppressing duplicates while firing until the re-alert interval elapses (default 6 hours) and bypassing throttling for deployment and backup result events (`NotificationEvent::is_throttle_exempt`). Periodic threshold sampling (`core/crates/oxploy-jobs/src/monitoring.rs`), the threshold webhook receiver (`core/crates/oxploy-api/src/routers/notification.rs`), and the proxy watchdog (`core/crates/oxploy-jobs/src/proxy_watchdog.rs`) now dispatch through it. Not yet verified: that is the final pass (D-21). | P13.S02 |
| NTF-020 | Alert on state change, with a recovery message | C | 🟡 | Implemented in the commit of P13.S02 on 2026-12-08: `dispatch_firing`/`dispatch_recovery` and their infallible `notify_firing`/`notify_recovery` wrappers (`core/crates/oxploy-notifications/src/throttle.rs`) persist `ok`/`firing` state transitions in Postgres so state survives restarts, emitting one alert on `ok`→`firing` and one recovery message on `firing`→`ok` via builders such as `recovery_message`, `server_threshold_recovered_message`, and `proxy_recovered_message` (`core/crates/oxploy-notifications/src/fanout.rs`). Healthy observations while already `ok` send nothing. Not yet verified: that is the final pass (D-21). | P13.S02 |
| NTF-021 | Email templates | DC | ✅ | `core/crates/oxploy-notifications/src/templates` | — |
| NTF-022 | Transactional email: invite, reset, verify | DC | ✅ | Password reset and verification in `core/crates/oxploy-api/src/routers/auth.rs` | — |
| NTF-023 | List email providers | D | 🟡 | Implemented in the commit of P13.S03 on 2026-12-08: `GET /notifications/email-providers` (`get_email_providers` in `core/crates/oxploy-api/src/routers/notification.rs`, wired in `core/crates/oxploy-api/src/routers/mod.rs`) lists SMTP and Resend notification channels with non-secret display fields (`id`, `name`, `notification_type`, `has_email`, `has_resend`, `from_address`, `smtp_server`, `smtp_port`) while never exposing passwords, usernames, or API keys. Not yet verified: that is the final pass (D-21). | P13.S03 |
| NTF-024 | Native formats for Mattermost, Lark, Teams | D | 🟡 | Implemented in the commit of P13.S03 on 2026-12-08: checked and fixed the three native webhook senders in `core/crates/oxploy-notifications/src/channels/` with pure `build_payload` helpers — Mattermost (`mattermost.rs`, valid Markdown bold/pipe tables, `url` links, normalized channel slug/`@username` overrides, plus `test_mattermost` passing `channel`/`username`), Lark (`lark.rs`, Card JSON 2.0 `schema: "2.0"` with `body.elements` markdown + `open_url` button and logical `code`/`StatusCode` error checking), and Teams (`teams.rs`, Workflows Adaptive Card v1.4 replacing retired O365 `MessageCard`). Snapshot tests still have to be written. Not yet verified: that is the final pass (D-21). | P13.S03 |
| NTF-025 | Receive alerts from the monitoring agent | D | ✅ | `POST /notifications/receiver/threshold`, token-gated | — |
| NTF-026 | Telegram topics per event | C | 🟡 | Implemented in the commit of P13.S03 on 2026-12-08: added nullable `telegram.event_thread_ids` JSONB column (`m20261208_000010_add_telegram_event_threads.rs`, entity, and DB helpers), per-event thread resolution with fallback to `message_thread_id` in `TelegramSender` / `NotificationDispatcher` / `fanout::register_and_send_for_event`, and API support in `POST`/`GET`/`PATCH /notifications/telegram` validating catalog event keys. Not yet verified: that is the final pass (D-21). | P13.S03 |
| NTF-027 | Event: newer image available | K | 🟡 | Implemented on 2026-12-03 in the commit of P05.S11: `NotificationEvent::ImageUpdateAvailable` with its `image_update_available` flag (off by default) and the `image_update_message` builder, sent by the image update check (`core/crates/oxploy-api/src/routers/image_update.rs`) when the tag of an application's image points at a new digest. Still open in P13.S04: the test per channel format. Not yet verified: that is the final pass (D-21). | P13.S04 |
| NTF-028 | Events: Swarm unhealthy, version mismatch | K | ❌ | `ref/komodo/client/core/rs/src/entities/alert.rs` | P13.S04 |
| NTF-029 | Alert history: list, inspect, close | KP | ❌ | `ref/komodo/client/core/rs/src/api/read/alert.rs`, `ref/pier/crates/pier-core/src/api/alerts.rs` | P13.S04 |
| NTF-030 | Weekly digest | T | ❌ | `ref/temps/crates/temps-notifications` | P13.S04 |
| NTF-031 | Route events to channels, with a coverage report | T | ❌ | `ref/temps/crates/temps-notifications` | P13.S04 |
| NTF-032 | Scheduled task results are sent | O | ❌ | The catalog of P13.S01 gives the `scheduled_task` event, its flag and its two builders, but no step sends them: NTF-018 names no emitting step and `finish` in `core/crates/oxploy-jobs/src/schedule_history.rs` raises no event when a run ends. Found while P13.S01 was implemented | P13.S05 |

## Steps

### P13.S01 — Event catalog
- **Features:** NTF-009, NTF-010, NTF-011, NTF-012, NTF-013, NTF-014, NTF-015, NTF-016, NTF-017, NTF-018
- **Depends on:** P02.S01
- **Files:** `core/crates/oxploy-notifications/src/types.rs`, `core/crates/oxploy-notifications/src/fanout.rs`
- **Refs:** `ref/coolify/app/Notifications`
- **Do:** Add the 10 event types to `NotificationEvent`, with a message builder per type and a test per channel format. Add a settings flag for each, with a forward migration, rather than one boolean column each if a JSON set is simpler. The emitting code lives in the listed steps; this step provides the event, the flag and a stable function to call. An unknown or disabled event never fails the caller.
- **Acceptance:** Each event renders correctly for all 12 channels in a table test. Disabling a flag stops delivery.
- **Verify:** `cargo test -p oxploy-notifications events_`
- **Size:** M
- **Implemented:** 2026-12-08. Verification is deferred to the final pass (D-21). Check first that `migrations_run_up_and_down_and_entities_match_the_live_schema` passes with the six new columns and the two proxy flags, since the test per channel format still has to be written.

### P13.S02 — Throttling and state changes
- **Features:** NTF-019, NTF-020
- **Depends on:** P13.S01
- **Refs:** `ref/coolify/app/Models/NotificationThrottle.php`
- **Do:** Key alerts by event and resource. Send on a state change and when a condition persists past a re-alert interval (default 6 hours). Send one recovery message. Deployment and backup results are never throttled. Keep state in Postgres so it survives restarts.
- **Acceptance:** 100 failures in a row send one alert. Recovery sends one message. A restart in between does not re-send.
- **Verify:** `cargo test -p oxploy-notifications throttle_`
- **Size:** S
- **Implemented:** 2026-12-08. Verification is deferred to the final pass (D-21). Check first by writing and running `throttle_` tests in `oxploy-notifications` against real Postgres confirming 100 consecutive failures send one alert, persistence past the 6-hour re-alert interval re-alerts once, recovery sends one message (and repeats send none), state survives restarts without re-sending, and deployment/backup result events are never throttled.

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

### P13.S05 — Scheduled task events are sent
- **Features:** NTF-032
- **Depends on:** P13.S01
- **Do:** When the run of a schedule finishes in `core/crates/oxploy-jobs/src/schedule_history.rs`, call `oxploy_notifications::fanout::notify` with `ScheduledTask` and `scheduled_task_success_message`, or with `scheduled_task_failure_message` holding the exit code and the last lines of the run.
- **Acceptance:** A scheduled command that exits 0 and one that exits 1 each reach a test channel with the message of their own result.
- **Verify:** `cargo test -p oxploy-jobs scheduled_task_`
- **Size:** S
