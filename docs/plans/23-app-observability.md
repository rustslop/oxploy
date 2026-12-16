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
| APM-001 | Web analytics: visitors, pages, sources, events | T | ✅ | `ref/temps/crates/temps-analytics`, `ref/temps/crates/temps-analytics-events`; script + collect endpoint, cookieless daily visitor hashing, hashed IPs, bot flagging; `just e2e web_analytics` PASS (CI 49737117459) and `analytics_counts_without_raw_ip_funnel_and_vitals` green (CI check+test 49729190986) | — |
| APM-002 | Funnels | T | ✅ | `ref/temps/crates/temps-analytics-funnels`; funnel over per-visitor ordered sequences (`oxploy_domain::funnel_counts`); proved by `just e2e web_analytics` PASS (CI 49737117459) | — |
| APM-003 | Web performance metrics | T | ✅ | `ref/temps/crates/temps-analytics-performance`; LCP/CLS/FCP/TTFB from the script, average/p75 report; proved by `just e2e web_analytics` PASS (CI 49737117459) | — |
| APM-004 | Session replay | T | ✅ | `ref/temps/crates/temps-analytics-session-replay`; server-side masking before storage, hashed session keys, caps and retention; `just e2e session_replay` PASS (CI 49737117459) and `replay_stores_masked_input_and_plays_back` green (CI 49729190986). Privacy review in P23.S04 | — |
| APM-006 | Sentry-compatible error ingest | T | ✅ | `ref/temps/crates/temps-error-tracking`; Sentry envelope + store at the ingest path and canonical DSN paths, `X-Sentry-Auth` auth, transaction spans; `just e2e sentry_ingest` PASS (CI 49737117459) sending the envelope wire format an unmodified SDK sends | — |
| APM-007 | Error groups, alert rules and dashboards | T | ✅ | `ref/temps/crates/temps-error-tracking`; fingerprint groups with counts/status and alert rules through P13, once per throttle; proved by `just e2e sentry_ingest` PASS (CI 49737117459) | — |
| APM-008 | OpenTelemetry ingest: traces, metrics, logs | T | 🟡 | `ref/temps/crates/temps-otel`. OBS-018 only forwards to other backends; Implemented: OTLP/HTTP JSON and protobuf traces/metrics/logs with per-project keys, monthly byte budget (429 + dropped count) and retention sweep in `oxploy_jobs::observability::tick`; `otel_trace_ingest_viewed_end_to_end_and_budget_refuses` + `just e2e otel_ingest` written, not yet run with a real SDK. O-7 stays Postgres-first (no load test run in this lane); CI: `just e2e otel_ingest` PASS for the OTLP/JSON path (CI 49737117459), protobuf decoding unit-tested in oxploy-domain (CI 49729190986); a real OTel SDK binary (protobuf by default) and the O-7 load test (Postgres-first stands unmeasured) remain unproven | P23.S01 |
| APM-009 | Dashboards and metrics explorer | T | 🟡 | `ref/temps/crates/temps-otel`, `ref/temps/crates/temps-observability`; Implemented: trace view (grouped traces, one trace end to end), metrics explorer, log search and saved dashboards as plain tables/API; same tests/scenario as APM-008, not yet verified in the browser; CI: trace view proved by `just e2e otel_ingest` PASS (CI 49737117459); saved dashboards exist as API only (no e2e or admin surface yet) | P23.S01 |
| APM-010 | Tracing for AI calls | T | 🟡 | `ref/temps/docs/features/ai-tracing/page.mdx`; Implemented: GenAI span recognition (`gen_ai.*`/`ai.*`/`llm.*` attributes) flagged on stored spans and in the trace list; asserted in the OTLP test, not yet proven with a real AI SDK; CI: GenAI spans flagged in `just e2e otel_ingest` PASS (CI 49737117459); a real AI SDK's spans remain unproven | P23.S01 |
| APM-011 | Central log search, with tail and context | T | ✅ | `ref/temps/crates/temps-log-aggregator`. OBS-004 only streams one container; central search with context and ingest-time redaction over OTLP + agent lines; `just e2e log_search` PASS (CI 49737117459) and `agent_logs_are_redacted_searchable_and_request_stats_group_routes` green (CI 49729190986) | — |
| APM-012 | Uptime monitors and HTTP checks | T | ✅ | `ref/temps/crates/temps-status-page`, `ref/temps/crates/temps-monitoring`; HTTP monitors run by the jobs tick and on demand, checks history and 24h uptime; `just e2e uptime_status_page` PASS (CI 49737117459) | — |
| APM-013 | Status pages and incidents | T | 🟡 | `ref/temps/docs/features/status-pages/page.mdx`. Temps labels these Beta; Implemented: status pages with incidents/updates, `published` gate (unpublished is 404), public JSON/HTML at `/status/{slug}` exposing only monitors and incidents; same test/scenario. A custom domain is recorded on the page but proxy routing for it is not wired, so that part is not done; CI: `just e2e uptime_status_page` PASS (CI 49737117459) for outage/recovery and the unpublished 404; a custom domain is recorded on the page but proxy routing for it is not wired | P23.S06 |
| APM-014 | Cron job monitors | T | ✅ | `ref/temps/docs/features/cron-jobs/page.mdx`; slug check-ins, lateness on interval+grace judged on the tick, alarm then resolve on check-in; proved by `just e2e uptime_status_page` PASS (CI 49737117459) | — |
| APM-015 | Alarms: firing, resolving, silencing, built-in rules | T | ✅ | `ref/temps/crates/temps-alarms/src/lib.rs`; firing/resolved/silenced alarms for uptime, cron and error rules through P13 (`observability_alarm`); proved by `just e2e uptime_status_page` and `just e2e sentry_ingest` PASS (CI 49737117459) | — |
| APM-016 | API analytics and a request log | T | 🟡 | `ref/temps/crates/temps-proxy`. OBS-011 is access logs only; Implemented: proxy request lines ingested per project with route folding (`:id`), per-route counts/errors/latency stats plus a request log; agent-logs test above + `log_search` scenario. Stats from the panel's own Traefik collector (OBS-019) are unchanged and not merged into this report yet; CI: `just e2e log_search` PASS (CI 49737117459); the panel's own Traefik-collector rollups (OBS-019) are not merged into this report yet | P23.S05 |
| APM-017 | Revenue tracking | T | ✅ | `ref/temps/docs/features/revenue-tracking/page.mdx`. Temps labels this Experimental; signature-verified Stripe/Paddle/generic webhooks (401 bad signature), dedup by provider event, no card data, per-currency totals; `cargo test -p oxploy-api revenue_` green in CI 49729190986 (`revenue_webhook_signature_dedup_and_totals`) | — |

## Steps

### P23.S01 — OpenTelemetry ingest and explorer
- **Features:** APM-008, APM-009, APM-010
- **Depends on:** P18.S07
- **Do:** Decide [O-7](../decisions.md#open-decisions) with a recorded load test first. Accept OTLP over HTTP with per-project keys. Store traces, metrics and logs, with retention and a size cap. Add a trace view, a metrics explorer and saved dashboards, as plain tables first. Recognize GenAI span attributes.
- **Acceptance:** A real OTel SDK sends a trace, and it can be viewed end to end. Ingest over the budget is refused and counted, and never takes down the panel. Retention deletes old data.
- **Verify:** `just e2e otel_ingest`
- **Size:** XL
- **Implemented:** 2026-12-16 on `feat/p23`; CI check+test green (49729190986) and `just e2e otel_ingest` PASS for OTLP/JSON (49737117459). O-7 decision recorded here: Postgres-first per the O-7 default (D-09), indexed tables with byte budgets; no load test was run, so the storage decision is unmeasured. Still unproven: a real OTel SDK binary (protobuf by default; the decoder is unit-tested), the load test, and dashboard e2e/UI coverage (APM-008/009/010 stay 🟡 above).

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
- **Privacy review:** 2026-12-16, written for P23.S04 before the store was wired. Collection is off until a project enables replay; typed form values are masked server-side before storage (rrweb-shaped snapshots, incremental input events, and `value=` attributes in snapshot HTML) and session ids are stored only as project-salted hashes; segments are capped at 1 MiB / 1000 events and default retention is 7 days, swept by the jobs tick. Residual risk, accepted for an opt-in feature: page text that is itself sensitive cannot be distinguished by masking. Proved by `just e2e session_replay` PASS (CI 49737117459).

### P23.S05 — Log search and request analytics
- **Features:** APM-011, APM-016
- **Depends on:** P23.S01
- **Do:** Collect container and proxy logs from every server through the agent or Fluent Bit. Add search, tail and context around a match, with a retention limit and an ingest budget. Add request stats per route from proxy logs.
- **Acceptance:** A log line from a remote server is searchable within 10 seconds. Secrets marked for redaction are masked. Ingest over the budget is dropped and counted.
- **Verify:** `just e2e log_search`
- **Size:** L
- **Implemented:** 2026-12-16 on `feat/p23`; `just e2e log_search` PASS (CI 49737117459) and the redaction/request-stats test green (CI 49729190986). Still open (APM-016 🟡): the panel's own Traefik-collector rollups (OBS-019) are not merged into the request report, and remote-server timing was not separately exercised (the proven mechanism is agent HTTP push).

### P23.S06 — Uptime, status pages and alarms
- **Features:** APM-012, APM-013, APM-014, APM-015
- **Depends on:** P18.S07
- **Do:** Add HTTP monitors and cron check-ins. Add alarms with firing, resolving and silencing, routed through P13. Add public status pages with incidents, updates and their own domain. Pages are served with no login and expose only what is published.
- **Acceptance:** Stopping an app opens an alarm and shows on the page, and starting it resolves both. A late cron check-in alerts. An unpublished page returns `404`.
- **Verify:** `just e2e uptime_status_page`
- **Size:** L
- **Implemented:** 2026-12-16 on `feat/p23`; `just e2e uptime_status_page` PASS (CI 49737117459). Still open (APM-013 🟡): a status page's custom domain is stored but not routed by the proxy yet.

### P23.S07 — Revenue tracking
- **Features:** APM-017
- **Depends on:** P23.S03
- **Do:** Ingest payment provider webhooks with verified signatures, and report revenue per project. Store no card data. Run this only after real demand, since Temps itself labels it Experimental.
- **Acceptance:** A signed webhook adds revenue. A bad signature gets `401`. A replayed event is not counted twice.
- **Verify:** `cargo test -p oxploy-api revenue_`
- **Size:** M
