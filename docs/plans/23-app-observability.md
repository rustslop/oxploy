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
| APM-001 | Web analytics: visitors, pages, sources, events | T | ❌ | `ref/temps/crates/temps-analytics`, `ref/temps/crates/temps-analytics-events` | P23.S03 |
| APM-002 | Funnels | T | ❌ | `ref/temps/crates/temps-analytics-funnels` | P23.S03 |
| APM-003 | Web performance metrics | T | ❌ | `ref/temps/crates/temps-analytics-performance` | P23.S03 |
| APM-004 | Session replay | T | ❌ | `ref/temps/crates/temps-analytics-session-replay` | P23.S04 |
| APM-006 | Sentry-compatible error ingest | T | ❌ | `ref/temps/crates/temps-error-tracking` | P23.S02 |
| APM-007 | Error groups, alert rules and dashboards | T | ❌ | `ref/temps/crates/temps-error-tracking` | P23.S02 |
| APM-008 | OpenTelemetry ingest: traces, metrics, logs | T | ❌ | `ref/temps/crates/temps-otel`. OBS-018 only forwards to other backends | P23.S01 |
| APM-009 | Dashboards and metrics explorer | T | ❌ | `ref/temps/crates/temps-otel`, `ref/temps/crates/temps-observability` | P23.S01 |
| APM-010 | Tracing for AI calls | T | ❌ | `ref/temps/docs/features/ai-tracing/page.mdx` | P23.S01 |
| APM-011 | Central log search, with tail and context | T | ❌ | `ref/temps/crates/temps-log-aggregator`. OBS-004 only streams one container | P23.S05 |
| APM-012 | Uptime monitors and HTTP checks | T | ❌ | `ref/temps/crates/temps-status-page`, `ref/temps/crates/temps-monitoring` | P23.S06 |
| APM-013 | Status pages and incidents | T | ❌ | `ref/temps/docs/features/status-pages/page.mdx`. Temps labels these Beta | P23.S06 |
| APM-014 | Cron job monitors | T | ❌ | `ref/temps/docs/features/cron-jobs/page.mdx` | P23.S06 |
| APM-015 | Alarms: firing, resolving, silencing, built-in rules | T | ❌ | `ref/temps/crates/temps-alarms/src/lib.rs` | P23.S06 |
| APM-016 | API analytics and a request log | T | ❌ | `ref/temps/crates/temps-proxy`. OBS-011 is access logs only | P23.S05 |
| APM-017 | Revenue tracking | T | ❌ | `ref/temps/docs/features/revenue-tracking/page.mdx`. Temps labels this Experimental | P23.S07 |

## Steps

### P23.S01 — OpenTelemetry ingest and explorer
- **Features:** APM-008, APM-009, APM-010
- **Depends on:** P18.S07
- **Do:** Decide [O-7](../decisions.md#open-decisions) with a recorded load test first. Accept OTLP over HTTP with per-project keys. Store traces, metrics and logs, with retention and a size cap. Add a trace view, a metrics explorer and saved dashboards, as plain tables first. Recognize GenAI span attributes.
- **Acceptance:** A real OTel SDK sends a trace, and it can be viewed end to end. Ingest over the budget is refused and counted, and never takes down the panel. Retention deletes old data.
- **Verify:** `just e2e otel_ingest`
- **Size:** XL

### P23.S02 — Error tracking
- **Features:** APM-006, APM-007
- **Depends on:** P23.S01
- **Do:** Implement the Sentry store and envelope ingest, with DSNs per project. Group by fingerprint. Add status, alert rules routed through P13, and stats. Temps' code may be reused with attribution.
- **Acceptance:** An unmodified Sentry SDK reports an error that groups correctly. A second occurrence increments the group. An alert rule fires once per its throttle.
- **Verify:** `just e2e sentry_ingest`
- **Size:** L

### P23.S03 — Web analytics
- **Features:** APM-001, APM-002, APM-003
- **Depends on:** P23.S01
- **Do:** Add a small script and an events API, with cookieless visitor counting and hashed IPs by default. Add page, source, event and funnel reports, and Core Web Vitals. Generated bot traffic is filtered.
- **Acceptance:** Generated traffic gives correct counts in each report. Raw IPs are not stored by default. A funnel reports correct drop-off on a fixture.
- **Verify:** `just e2e web_analytics`
- **Size:** XL

### P23.S04 — Session replay
- **Features:** APM-004
- **Depends on:** P23.S03
- **Do:** Record with an existing open-source recorder, masked by default. Store segments with a size cap and a short default retention. Add a privacy review before any code, and write its result here.
- **Acceptance:** A replay plays back. A form input is masked in the stored data, not just in the player. Retention deletes old sessions.
- **Verify:** `just e2e session_replay`
- **Size:** L

### P23.S05 — Log search and request analytics
- **Features:** APM-011, APM-016
- **Depends on:** P23.S01
- **Do:** Collect container and proxy logs from every server through the agent or Fluent Bit. Add search, tail and context around a match, with a retention limit and an ingest budget. Add request stats per route from proxy logs.
- **Acceptance:** A log line from a remote server is searchable within 10 seconds. Secrets marked for redaction are masked. Ingest over the budget is dropped and counted.
- **Verify:** `just e2e log_search`
- **Size:** L

### P23.S06 — Uptime, status pages and alarms
- **Features:** APM-012, APM-013, APM-014, APM-015
- **Depends on:** P18.S07
- **Do:** Add HTTP monitors and cron check-ins. Add alarms with firing, resolving and silencing, routed through P13. Add public status pages with incidents, updates and their own domain. Pages are served with no login and expose only what is published.
- **Acceptance:** Stopping an app opens an alarm and shows on the page, and starting it resolves both. A late cron check-in alerts. An unpublished page returns `404`.
- **Verify:** `just e2e uptime_status_page`
- **Size:** L

### P23.S07 — Revenue tracking
- **Features:** APM-017
- **Depends on:** P23.S03
- **Do:** Ingest payment provider webhooks with verified signatures, and report revenue per project. Store no card data. Run this only after real demand, since Temps itself labels it Experimental.
- **Acceptance:** A signed webhook adds revenue. A bad signature gets `401`. A replayed event is not counted twice.
- **Verify:** `cargo test -p oxploy-api revenue_`
- **Size:** M
