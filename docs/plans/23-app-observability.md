# P23 — Application observability

**Depends on:** P18

**Goal:** see what deployed apps are doing, without separate analytics, error tracking, tracing and uptime services. All of this comes from Temps.

**Scope:** these are separate products bundled by Temps. They are in the plan because you asked for them, and they come after 1.0 so they do not delay a working platform. See [O-6](../decisions.md#open-decisions).

**Storage:** see [O-7](../decisions.md#open-decisions). Start with Postgres, per [D-09](../decisions.md#locked-decisions), and measure before adding another store.

**Privacy:** collection is off until enabled per project. Inputs are masked by default in session replay. IP addresses are hashed by default.

**Done means:** an app using an unmodified Sentry SDK and an OpenTelemetry SDK shows errors, traces and logs in Oxploy, and a public status page reflects a real outage.

## Feature status

| ID | Feature | Src | Status | Evidence / gap | Step |
|---|---|---|---|---|---|
| APM-001 | Web analytics: visitors, pages, sources, events | T | 🟡 | `ref/temps/crates/temps-analytics`, `ref/temps/crates/temps-analytics-events` | Implemented: analytics script + collect endpoint, cookieless daily visitor hash, hashed IPs, bot flagging; summary/pages/sources/events in `observability::analytics_report`, tested in `analytics_counts_without_raw_ip_funnel_and_vitals`; `just e2e web_analytics` written, not yet run (no Docker in this lane, D-21) | P23.S03 |
| APM-002 | Funnels | T | 🟡 | `ref/temps/crates/temps-analytics-funnels` | Implemented: funnel report over per-visitor ordered event/page sequences (`oxploy_domain::funnel_counts`), same test and scenario as APM-001, not yet run end to end | P23.S03 |
| APM-003 | Web performance metrics | T | 🟡 | `ref/temps/crates/temps-analytics-performance` | Implemented: performance entries carry LCP/CLS/FCP/TTFB metrics from the script's PerformanceObserver, aggregated average/p75 in the performance report; same test and scenario, not yet run end to end | P23.S03 |
| APM-004 | Session replay | T | 🟡 | `ref/temps/crates/temps-analytics-session-replay` | Implemented: replay ingest with server-side masking (`oxploy_domain::mask_replay_events`), session-key hashing, 1 MiB/1000-event caps, short retention; `replay_stores_masked_input_and_plays_back` + `just e2e session_replay` written, not yet run. Privacy review in P23.S04 below | P23.S04 |
| APM-006 | Sentry-compatible error ingest | T | 🟡 | `ref/temps/crates/temps-error-tracking` | Implemented: Sentry envelope + store ingest at the ingest path and canonical DSN paths (`/api/{settings}/envelope|store/`), `X-Sentry-Auth` key auth, transaction spans to OTLP; `sentry_envelope_groups_counts_and_fires_rule_once_per_throttle` + `just e2e sentry_ingest` written, not yet run against an unmodified SDK binary | P23.S02 |
| APM-007 | Error groups, alert rules and dashboards | T | 🟡 | `ref/temps/crates/temps-error-tracking` | Implemented: fingerprint groups with counts/status, error alert rules evaluated at ingest and on the jobs tick through P13 throttling, firing once per throttle; same test and scenario, not yet run end to end | P23.S02 |
| APM-008 | OpenTelemetry ingest: traces, metrics, logs | T | 🟡 | `ref/temps/crates/temps-otel`. OBS-018 only forwards to other backends | Implemented: OTLP/HTTP JSON and protobuf traces/metrics/logs with per-project keys, monthly byte budget (429 + dropped count) and retention sweep in `oxploy_jobs::observability::tick`; `otel_trace_ingest_viewed_end_to_end_and_budget_refuses` + `just e2e otel_ingest` written, not yet run with a real SDK. O-7 stays Postgres-first (no load test run in this lane) | P23.S01 |
| APM-009 | Dashboards and metrics explorer | T | 🟡 | `ref/temps/crates/temps-otel`, `ref/temps/crates/temps-observability` | Implemented: trace view (grouped traces, one trace end to end), metrics explorer, log search and saved dashboards as plain tables/API; same tests/scenario as APM-008, not yet verified in the browser | P23.S01 |
| APM-010 | Tracing for AI calls | T | 🟡 | `ref/temps/docs/features/ai-tracing/page.mdx` | Implemented: GenAI span recognition (`gen_ai.*`/`ai.*`/`llm.*` attributes) flagged on stored spans and in the trace list; asserted in the OTLP test, not yet proven with a real AI SDK | P23.S01 |
| APM-011 | Central log search, with tail and context | T | 🟡 | `ref/temps/crates/temps-log-aggregator`. OBS-004 only streams one container | Implemented: central log search over OTLP + agent-pushed lines with substring/severity/service search, match context, ingest-time secret redaction and retention; `agent_logs_are_redacted_searchable_and_request_stats_group_routes` + `just e2e log_search` written, not yet run from a remote server (the 10-second line is unproven) | P23.S05 |
| APM-012 | Uptime monitors and HTTP checks | T | 🟡 | `ref/temps/crates/temps-status-page`, `ref/temps/crates/temps-monitoring` | Implemented: HTTP monitors with interval/timeout/expected status, checks history and 24h uptime, run by the jobs tick and on demand; `uptime_alarm_status_page_and_late_cron_lifecycle` + `just e2e uptime_status_page` written, not yet run | P23.S06 |
| APM-013 | Status pages and incidents | T | 🟡 | `ref/temps/docs/features/status-pages/page.mdx`. Temps labels these Beta | Implemented: status pages with incidents/updates, `published` gate (unpublished is 404), public JSON/HTML at `/status/{slug}` exposing only monitors and incidents; same test/scenario. A custom domain is recorded on the page but proxy routing for it is not wired, so that part is not done | P23.S06 |
| APM-014 | Cron job monitors | T | 🟡 | `ref/temps/docs/features/cron-jobs/page.mdx` | Implemented: cron monitors with slug check-ins, interval+grace lateness judged on the tick, alarm on late and resolve on check-in; same test/scenario, not yet run | P23.S06 |
| APM-015 | Alarms: firing, resolving, silencing, built-in rules | T | 🟡 | `ref/temps/crates/temps-alarms/src/lib.rs` | Implemented: alarms (firing/resolved/silenced, silencing endpoint) for uptime, cron and error rules, notified through P13 (`observability_alarm` event + persistent throttle); same test/scenario, not yet run end to end | P23.S06 |
| APM-016 | API analytics and a request log | T | 🟡 | `ref/temps/crates/temps-proxy`. OBS-011 is access logs only | Implemented: proxy request lines ingested per project with route folding (`:id`), per-route counts/errors/latency stats plus a request log; agent-logs test above + `log_search` scenario. Stats from the panel's own Traefik collector (OBS-019) are unchanged and not merged into this report yet | P23.S05 |
| APM-017 | Revenue tracking | T | 🟡 | `ref/temps/docs/features/revenue-tracking/page.mdx`. Temps labels this Experimental | `cargo test -p oxploy-api revenue_` is the verify line: signature-verified Stripe/Paddle/generic webhooks (401 bad signature), provider-event dedup, whitelisted payload (no card data), per-currency totals; `revenue_webhook_signature_dedup_and_totals` written, not yet run (needs the CI database; this lane had no Docker) | P23.S07 |

## Steps

### P23.S01 — OpenTelemetry ingest and explorer
- **Features:** APM-008, APM-009, APM-010
- **Depends on:** P18.S07
- **Do:** Decide [O-7](../decisions.md#open-decisions) with a recorded load test first. Accept OTLP over HTTP with per-project keys. Store traces, metrics and logs, with retention and a size cap. Add a trace view, a metrics explorer and saved dashboards, as plain tables first. Recognize GenAI span attributes.
- **Acceptance:** A real OTel SDK sends a trace, and it can be viewed end to end. Ingest over the budget is refused and counted, and never takes down the panel. Retention deletes old data.
- **Verify:** `just e2e otel_ingest`
- **Size:** XL
- **Implemented:** Implemented 2026-12-16 on `feat/p23`: OTLP/HTTP JSON+protobuf ingest, per-project keys, budgets, retention, trace/metrics/dashboards, GenAI recognition. O-7 decision recorded here: Postgres-first per the O-7 default (D-09), indexed tables with byte budgets; no load test was run in this lane (no Docker while the soak held the lock), so the storage decision is unmeasured and the `otel_ingest` scenario is written but unrun. Verification deferred to the final pass (D-21).

### P23.S02 — Error tracking
- **Features:** APM-006, APM-007
- **Depends on:** P23.S01
- **Do:** Implement the Sentry store and envelope ingest, with DSNs per project. Group by fingerprint. Add status, alert rules routed through P13, and stats. Temps' code may be reused with attribution.
- **Acceptance:** An unmodified Sentry SDK reports an error that groups correctly. A second occurrence increments the group. An alert rule fires once per its throttle.
- **Verify:** `just e2e sentry_ingest`
- **Size:** L
- **Implemented:** Implemented 2026-12-16 on `feat/p23`: Sentry envelope/store (ingest and canonical DSN paths), DSN-shaped keys, fingerprint grouping, group status, alert rules through P13. `just e2e sentry_ingest` written but unrun; an unmodified SDK binary has not been driven against it yet. Verification deferred (D-21).

### P23.S03 — Web analytics
- **Features:** APM-001, APM-002, APM-003
- **Depends on:** P23.S01
- **Do:** Add a small script and an events API, with cookieless visitor counting and hashed IPs by default. Add page, source, event and funnel reports, and Core Web Vitals. Generated bot traffic is filtered.
- **Acceptance:** Generated traffic gives correct counts in each report. Raw IPs are not stored by default. A funnel reports correct drop-off on a fixture.
- **Verify:** `just e2e web_analytics`
- **Size:** XL
- **Implemented:** Implemented 2026-12-16 on `feat/p23`: embeddable script, collect endpoint, cookieless daily visitor hashing, hashed IPs by default, bot flagging, page/source/event reports, funnel, Core Web Vitals. `just e2e web_analytics` written but unrun. Verification deferred (D-21).

### P23.S04 — Session replay
- **Features:** APM-004
- **Depends on:** P23.S03
- **Do:** Record with an existing open-source recorder, masked by default. Store segments with a size cap and a short default retention. Add a privacy review before any code, and write its result here.
- **Acceptance:** A replay plays back. A form input is masked in the stored data, not just in the player. Retention deletes old sessions.
- **Verify:** `just e2e session_replay`
- **Size:** L
- **Implemented:** Implemented 2026-12-16 on `feat/p23`: snapshot recorder in the analytics script, masked-at-ingest segments with size/event caps, 7-day default retention swept by the jobs tick, playback from stored events. Privacy review (2026-12-16, before the store was wired): collection is off until a project enables replay; typed form values are masked server-side before storage (rrweb-shaped snapshots and incremental input events, plus `value=` attributes in snapshot HTML) and session ids are stored only as project-salted hashes; segments are capped at 1 MiB and retention deletes by default at 7 days; the residual risk is page text that is itself sensitive, which masking cannot distinguish, recorded here as accepted for an opt-in feature. `just e2e session_replay` written but unrun. Verification deferred (D-21).

### P23.S05 — Log search and request analytics
- **Features:** APM-011, APM-016
- **Depends on:** P23.S01
- **Do:** Collect container and proxy logs from every server through the agent or Fluent Bit. Add search, tail and context around a match, with a retention limit and an ingest budget. Add request stats per route from proxy logs.
- **Acceptance:** A log line from a remote server is searchable within 10 seconds. Secrets marked for redaction are masked. Ingest over the budget is dropped and counted.
- **Verify:** `just e2e log_search`
- **Size:** L
- **Implemented:** Implemented 2026-12-16 on `feat/p23`: agent log push and OTLP logs into one searchable store with redaction, context, retention and budget; proxy request lines with per-route stats. Remote-server collection within 10 seconds is unproven (no Docker in this lane); `just e2e log_search` written but unrun. Verification deferred (D-21).

### P23.S06 — Uptime, status pages and alarms
- **Features:** APM-012, APM-013, APM-014, APM-015
- **Depends on:** P18.S07
- **Do:** Add HTTP monitors and cron check-ins. Add alarms with firing, resolving and silencing, routed through P13. Add public status pages with incidents, updates and their own domain. Pages are served with no login and expose only what is published.
- **Acceptance:** Stopping an app opens an alarm and shows on the page, and starting it resolves both. A late cron check-in alerts. An unpublished page returns `404`.
- **Verify:** `just e2e uptime_status_page`
- **Size:** L
- **Implemented:** Implemented 2026-12-16 on `feat/p23`: HTTP monitors, cron check-ins, alarms through P13 with silencing, public status pages with incidents (unpublished 404). A status page's custom domain is stored but not routed by the proxy yet. `just e2e uptime_status_page` written but unrun. Verification deferred (D-21).

### P23.S07 — Revenue tracking
- **Features:** APM-017
- **Depends on:** P23.S03
- **Do:** Ingest payment provider webhooks with verified signatures, and report revenue per project. Store no card data. Run this only after real demand, since Temps itself labels it Experimental.
- **Acceptance:** A signed webhook adds revenue. A bad signature gets `401`. A replayed event is not counted twice.
- **Verify:** `cargo test -p oxploy-api revenue_`
- **Size:** M
- **Implemented:** Implemented 2026-12-16 on `feat/p23`: Stripe/Paddle/generic signature-verified revenue webhooks, dedup by provider event id, no card data stored, per-currency totals. The verify test needs the CI database and has not run in this lane. Verification deferred (D-21).
