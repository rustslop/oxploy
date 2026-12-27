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
| NTF-023 | List email providers | D | ✅ | GET /notifications/email-providers proven by core/crates/oxploy-api/tests/notification_email_providers_tests.rs on the real router and Postgres: seeded SMTP and Resend channels listed with from_address and smtp_server/port, Slack channel excluded, response contains neither password, username nor API key, and no session is 401 | — |
| NTF-024 | Native formats for Mattermost, Lark, Teams | D | ✅ | Exact payload equality tests in the channel modules (mattermost.rs, lark.rs, teams.rs in core/crates/oxploy-notifications/src/channels): Mattermost Markdown table with slug and username overrides, Lark Card 2.0 schema with open_url button, Teams Adaptive Card v1.4 attachment; Lark code and StatusCode logical errors also pinned; cargo test -p oxploy-notifications channels green | — |
| NTF-025 | Receive alerts from the monitoring agent | D | ✅ | `POST /notifications/receiver/threshold`, token-gated | — |
| NTF-026 | Telegram topics per event | C | ✅ | Fake Telegram server test channels_telegram_message_reaches_configured_thread_in_fake_server in core/crates/oxploy-notifications/tests/channels.rs: app_deploy reaches thread 42, backup_failed thread 77, an unlisted event and a message with no event fall back to thread 7; parse_event_thread_ids skips unknown names and blanks | — |
| NTF-027 | Event: newer image available | K | ✅ | image_update_message renders on all 12 channels in core/crates/oxploy-notifications/tests/events.rs (events_new_catalog_messages_render_on_all_channels); emitter in core/crates/oxploy-api/src/routers/image_update.rs | — |
| NTF-028 | Events: Swarm unhealthy, version mismatch | K | ✅ | swarm_unhealthy_message, swarm_recovered_message, version_mismatch_message and version_matched_message render on all 12 channels in the same events_ test; throttled emitters in core/crates/oxploy-jobs/src/server_health.rs and core/crates/oxploy-api/src/routers/agent.rs | — |
| NTF-029 | Alert history: list, inspect, close | KP | ✅ | alert_history tests on real Postgres (record, list with filters, inspect, close as manual with actor and note; fan-out delivery recorded open; throttle recovery resolves) plus API tests in core/crates/oxploy-api/tests/notification_alerts_tests.rs for GET list, GET one, POST close and the 404s; cargo test -p oxploy-notifications alert_history 4 passed | — |
| NTF-030 | Weekly digest | T | ✅ | Weekly digest proven against a fake webhook sink on real Postgres: disabled settings send nothing and report skipped, enabled send delivers one Weekly Digest naming weekly_digest, stamps last_sent_at and records a resolved delivered alert_history row; settings, preview and forced send endpoints answered in the oxploy-api alerts tests; weekly_digest_message renders on all 12 channels | — |
| NTF-031 | Route events to channels, with a coverage report | T | ✅ | Coverage report on real Postgres lists backup_failed unrouted with only app_deploy routed, then a created routing rule routes it (resolve_target_channels returns the channel despite its flag being off) and the report follows; GET /notifications/routing/coverage answered in the oxploy-api alerts tests including the empty-database unrouted list | — |
| NTF-032 | Scheduled task results are sent | O | ✅ | core/crates/oxploy-jobs/tests/scheduled_task_notifications.rs on real Postgres with a fake webhook sink: a run exiting 0 delivers the scheduled_task_success_message words and one exiting 1 delivers exit code 1 plus the final output line, with both schedule_execution rows stored success and failed; cargo test -p oxploy-jobs scheduled_task_ 1 passed | — |
| NTF-033 | Security event notifications for administrators | T | 🟡 | Implemented in `86d56da3c`, not yet verified on a clean install. Tests: `security_alerts_are_off_by_default_and_rate_limited`. Role changes through SCIM and admin roles from an accepted invitation raise no alert. | P13.S06 |
| NTF-034 | Notification channels limited to chosen projects | D | 🟡 | Implemented in `1aa478700`, not yet verified on a clean install. Tests: `a_channel_limited_to_a_project_gets_no_events_of_another`. | P13.S06 |
| NTF-035 | Replies from notification endpoints are size-limited | O | 🟡 | Implemented in `1aa478700`, not yet verified on a clean install. Unit tests in core/crates/oxploy-notifications. | P13.S06 |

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
- **Do:** Add the email provider listing. Check the three native formats against each service's current documentation, then fix them and pin with snapshots. Add per-event Telegram thread ids. `get_email_providers` on `implementation` (P00.S07) is the starting point. Done, 2026-12-11: exact-payload snapshot tests pin the Mattermost, Lark Card JSON 2.0 and Teams Workflows Adaptive Card v1.4 payloads (plus Lark logical error codes), a fake Telegram server test proves per-event message_thread_id routing with default fallback, and an API test proves GET /notifications/email-providers returns only non-secret fields. Verify: cargo test -p oxploy-notifications channels and the oxploy-api notification_email_providers_tests, green on real Postgres.
- **Acceptance:** Snapshot tests match documented payloads. A message reaches the configured thread in a fake Telegram server.
- **Verify:** `cargo test -p oxploy-notifications channels`
- **Size:** S

### P13.S04 — Alert history, digests and routing
- **Features:** NTF-027, NTF-028, NTF-029, NTF-030, NTF-031
- **Depends on:** P13.S02
- **Do:** Store every alert with state and resolution. Add close. Add the new events to the catalog. Add a weekly digest job. Add a report listing events that reach no channel. Done, 2026-12-11: alert_history tests on real Postgres prove an alert is recorded, listed, inspected and closed, fan-out and throttle firings appear in history and a recovery resolves them, the weekly digest reaches a fake sink on schedule and sends nothing while disabled, and the coverage report lists backup_failed unrouted until a route covers it; the image-update, swarm, version-mismatch and digest messages render on all twelve channels and the alerts, coverage and digest API endpoints answer. Verify: cargo test -p oxploy-notifications alert_history (4 passed) and the oxploy-api notification_alerts_tests.
- **Acceptance:** An alert appears in history and can be closed. The digest reaches a test channel on schedule. The report lists an unrouted event.
- **Verify:** `cargo test -p oxploy-notifications alert_history`
- **Size:** M

### P13.S05 — Scheduled task events are sent
- **Features:** NTF-032
- **Depends on:** P13.S01
- **Do:** When the run of a schedule finishes in `core/crates/oxploy-jobs/src/schedule_history.rs`, call `oxploy_notifications::fanout::notify` with `ScheduledTask` and `scheduled_task_success_message`, or with `scheduled_task_failure_message` holding the exit code and the last lines of the run. Done, 2026-12-11: the scheduled_task_ test in oxploy-jobs drives schedule_history start and finish on real Postgres with the notification delivered to a fake webhook sink: exit 0 arrives with the success message, exit 1 with the failure message holding the exit code and the trailing output lines. Verify: cargo test -p oxploy-jobs scheduled_task_ (1 passed).
- **Acceptance:** A scheduled command that exits 0 and one that exits 1 each reach a test channel with the message of their own result.
- **Verify:** `cargo test -p oxploy-jobs scheduled_task_`
- **Size:** S

### P13.S06 — Security events, project channels and reply limits
- **Features:** NTF-033, NTF-034, NTF-035
- **Depends on:** P13.S01
- **Do:** Add security events for new admins and admin keys, sign-in provider, MFA reset, security setting and channel changes, with a few that cannot be switched off. Let a channel be for all projects or a chosen list. Cap how much of a reply is read.
- **Acceptance:** Each security event reaches a test sink, a limited channel gets only its projects, and a huge reply is cut off.
- **Verify:** `cargo test -p oxploy-notifications`
- **Size:** M
- **Implemented:** 2026-12-25 (`86d56da3c`, `1aa478700`). Verification is deferred to the final pass (D-21).
