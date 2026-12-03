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
| NTF-009 | Event: container status changed | C | 🟡 | Implemented on 2026-12-03 in the commit of P04.S08: `NotificationEvent::ContainerStatusChanged` with its `container_status_changed` flag, sent by the status poller (`core/crates/oxploy-jobs/src/reconcile.rs`) on each status change. Still open in P13.S01: the message builder per type and the test per channel format. Not yet verified: that is the final pass (D-21). | P13.S01 |
| NTF-010 | Event: restart limit reached | C | 🟡 | Implemented on 2026-12-03 in the commit of P04.S08: `NotificationEvent::RestartLimitReached` with its `restart_limit_reached` flag, sent once by the status poller when it stops a resource at `max_restart_count`. Still open in P13.S01: the message builder per type and the test per channel format. Not yet verified: that is the final pass (D-21). | P13.S01 |
| NTF-011 | Events: backup failed and missing | C | ❌ | Coolify `BackupFailed`, `BackupMissing`; emitted by P08.S04 | P13.S01 |
| NTF-012 | Events: server unreachable, recovered | C | ❌ | Coolify `Unreachable`, `Reachable`; emitted by P11.S05 | P13.S01 |
| NTF-013 | Event: high disk usage | C | ❌ | Coolify `HighDiskUsage`; emitted by P11.S05 | P13.S01 |
| NTF-014 | Event: patches pending | C | ❌ | Coolify `ServerPatchCheck`; emitted by P11.S04 | P13.S01 |
| NTF-015 | Event: Traefik outdated | C | ❌ | Coolify `TraefikVersionOutdated`; emitted by P09.S02 | P13.S01 |
| NTF-016 | Event: certificate expiring | C | ❌ | Coolify `SslExpirationNotification`; emitted by P09.S07 | P13.S01 |
| NTF-017 | Event: API token expiring | C | ❌ | Coolify `ApiTokenExpiringNotification`; emitted by P14.S04 | P13.S01 |
| NTF-018 | Events: scheduled task success and failure | C | ❌ | Coolify `ScheduledTask/*` | P13.S01 |
| NTF-019 | Alert throttling | C | ❌ | Coolify `NotificationThrottle`; a flapping check sends every time | P13.S02 |
| NTF-020 | Alert on state change, with a recovery message | C | ❌ | Fan-out has no state | P13.S02 |
| NTF-021 | Email templates | DC | ✅ | `core/crates/oxploy-notifications/src/templates` | — |
| NTF-022 | Transactional email: invite, reset, verify | DC | ✅ | Password reset and verification in `core/crates/oxploy-api/src/routers/auth.rs` | — |
| NTF-023 | List email providers | D | ❌ | Upstream `notification.getEmailProviders` | P13.S03 |
| NTF-024 | Native formats for Mattermost, Lark, Teams | D | 🟡 | Check each against its current payload format | P13.S03 |
| NTF-025 | Receive alerts from the monitoring agent | D | ✅ | `POST /notifications/receiver/threshold`, token-gated | — |
| NTF-026 | Telegram topics per event | C | ❌ | Coolify per-event thread ids | P13.S03 |
| NTF-027 | Event: newer image available | K | 🟡 | Implemented on 2026-12-03 in the commit of P05.S11: `NotificationEvent::ImageUpdateAvailable` with its `image_update_available` flag (off by default) and the `image_update_message` builder, sent by the image update check (`core/crates/oxploy-api/src/routers/image_update.rs`) when the tag of an application's image points at a new digest. Still open in P13.S04: the test per channel format. Not yet verified: that is the final pass (D-21). | P13.S04 |
| NTF-028 | Events: Swarm unhealthy, version mismatch | K | ❌ | `ref/komodo/client/core/rs/src/entities/alert.rs` | P13.S04 |
| NTF-029 | Alert history: list, inspect, close | KP | ❌ | `ref/komodo/client/core/rs/src/api/read/alert.rs`, `ref/pier/crates/pier-core/src/api/alerts.rs` | P13.S04 |
| NTF-030 | Weekly digest | T | ❌ | `ref/temps/crates/temps-notifications` | P13.S04 |
| NTF-031 | Route events to channels, with a coverage report | T | ❌ | `ref/temps/crates/temps-notifications` | P13.S04 |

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

### P13.S02 — Throttling and state changes
- **Features:** NTF-019, NTF-020
- **Depends on:** P13.S01
- **Refs:** `ref/coolify/app/Models/NotificationThrottle.php`
- **Do:** Key alerts by event and resource. Send on a state change and when a condition persists past a re-alert interval (default 6 hours). Send one recovery message. Deployment and backup results are never throttled. Keep state in Postgres so it survives restarts.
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

### P13.S04 — Alert history, digests and routing
- **Features:** NTF-027, NTF-028, NTF-029, NTF-030, NTF-031
- **Depends on:** P13.S02
- **Do:** Store every alert with state and resolution. Add close. Add the new events to the catalog. Add a weekly digest job. Add a report listing events that reach no channel.
- **Acceptance:** An alert appears in history and can be closed. The digest reaches a test channel on schedule. The report lists an unrouted event.
- **Verify:** `cargo test -p oxploy-notifications alert_history`
- **Size:** M
