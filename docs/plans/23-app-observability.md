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
| APM-008 | OpenTelemetry ingest: traces, metrics, logs | T | ✅ | Verified 2026-12-17 in CI: `just e2e otel_ingest` PASS 22/0 in workflow_dispatch run 49995252579 (`verify/p23d` at dd9c7dbf) on native Docker. The real `opentelemetry-otlp` 0.27 SDK probe binary (`oxploy-otel-probe`) is built beside the runner by the e2e recipe, runs and exports a protobuf trace whose service `real-otel-sdk-probe` is listed and viewed end to end with GenAI model `sdk-probe-model`, 120/30/150 tokens and cost 0.0042; OTLP/JSON, manual protobuf, wrong-key 401 and monthly-budget 429 checks pass; retention deletion is proven by `retention_deletes_old_spans_on_tick` in `observability_p23_tests`. O-7 load measurement in the same run: 2000 spans over 20 OTLP/JSON batches accepted in 0.425 s (4702.2 spans/s); see `docs/decisions.md` O-7 for the staging caveat. | — |
| APM-009 | Dashboards and metrics explorer | T | ✅ | `ref/temps/crates/temps-otel`, `ref/temps/crates/temps-observability`; Implemented: trace view (grouped traces, one trace end to end), metrics explorer, log search and saved dashboards (plain tables/API + admin Observability UI create/list/load/delete via shared components). CI: `just e2e otel_ingest` PASS (49948653080, verify/p23c 0f86ee09) proves trace view end-to-end; admin PASS 49950933674 (5c4734b6); browser PASS 49955316838 (a30e631f, 62 passed) proves `admin/e2e/observability.spec.ts` trace+log-search and saved-dashboard create/load (definition visible) in the real stack. | — |
| APM-010 | Tracing for AI calls | T | ✅ | `ref/temps/docs/features/ai-tracing/page.mdx`; Implemented: GenAI span recognition (`gen_ai.*`/`ai.*`/`llm.*`) plus model/tokens/cost extraction (`GenAiInfo` in `oxploy-domain`: model, input/output/total tokens, cost) surfaced on trace list/span API and Observability UI. CI: `just e2e otel_ingest` PASS (49948653080, verify/p23c 0f86ee09, 16 passed/0 failed) proves OTLP/protobuf GenAI span end-to-end with `genai_model=gpt-4.1`, input/output/total tokens, cost; admin PASS 49950933674; browser PASS 49955316838 (62 passed) proves model/tokens/cost visible in `admin/e2e/observability.spec.ts`. Residual (honest): proven with standard OTel GenAI-semconv fixture (SDK-default OTLP/protobuf wire format), not a vendor AI SDK binary executed in CI; standalone real OTel SDK probe source added (`core/crates/oxploy-otel-probe/`). | — |
| APM-011 | Central log search, with tail and context | T | ✅ | `ref/temps/crates/temps-log-aggregator`. OBS-004 only streams one container; central search with context and ingest-time redaction over OTLP + agent lines; `just e2e log_search` PASS (CI 49737117459) and `agent_logs_are_redacted_searchable_and_request_stats_group_routes` green (CI 49729190986) | — |
| APM-012 | Uptime monitors and HTTP checks | T | ✅ | `ref/temps/crates/temps-status-page`, `ref/temps/crates/temps-monitoring`; HTTP monitors run by the jobs tick and on demand, checks history and 24h uptime; `just e2e uptime_status_page` PASS (CI 49737117459) | — |
| APM-013 | Status pages and incidents | T | ✅ | `ref/temps/docs/features/status-pages/page.mdx`. Temps labels these Beta; Implemented: status pages with incidents/updates, `published` gate (unpublished 404), public JSON/HTML at `/status/{slug}`, and custom-domain routing via edge/proxy mechanism (published status-page domains included in on-demand TLS ask + panel proxy routes; panel serves by Host). CI: `just e2e uptime_status_page` PASS (49879665149, 0a69e479) proves outage shows on page, unpublished 404, recovery resolves, and custom domain served by Host + `/tls/ask` allows the domain; check+test+admin PASS (49875053296). | — |
| APM-014 | Cron job monitors | T | ✅ | `ref/temps/docs/features/cron-jobs/page.mdx`; slug check-ins, lateness on interval+grace judged on the tick, alarm then resolve on check-in; proved by `just e2e uptime_status_page` PASS (CI 49737117459) | — |
| APM-015 | Alarms: firing, resolving, silencing, built-in rules | T | ✅ | `ref/temps/crates/temps-alarms/src/lib.rs`; firing/resolved/silenced alarms for uptime, cron and error rules through P13 (`observability_alarm`); proved by `just e2e uptime_status_page` and `just e2e sentry_ingest` PASS (CI 49737117459) | — |
| APM-016 | API analytics and a request log | T | ✅ | `ref/temps/crates/temps-proxy`. OBS-011 is access logs only; Implemented: proxy request lines ingested per project with route folding (`:id`), per-route counts/errors/latency stats plus a request log, and OBS-019 Traefik collector path/hourly rollups merged into the request report (`collector_stats_by_route`, collector-only routes folded into `stats_by_route` without double-counting). CI: `just e2e log_search` PASS (49879665149, 0a69e479) asserts folded route stats + collector rollup field; `agent_logs_are_redacted_searchable_and_request_stats_group_routes` PASS in CI 49875053296 asserts collector rollup merge. | — |
| APM-017 | Revenue tracking | T | ✅ | `ref/temps/docs/features/revenue-tracking/page.mdx`. Temps labels this Experimental; signature-verified Stripe/Paddle/generic webhooks (401 bad signature), dedup by provider event, no card data, per-currency totals; `cargo test -p oxploy-api revenue_` green in CI 49729190986 (`revenue_webhook_signature_dedup_and_totals`) | — |
| APM-018 | Uptime failure threshold and cron alarm severity | T | 🟡 | Implemented in `130705b31`, not yet verified on a clean install. Tests: `an_outage_opens_only_after_the_threshold_of_failures`, `a_cron_monitor_raises_the_severity_it_was_given`. The form was not used in a browser. | P23.S08 |
| APM-019 | Outbound URL checks cover every address form and redirect | O | 🟡 | Implemented in `130705b31`, not yet verified on a clean install. Tests: `metadata_addresses_are_refused_however_they_are_written`, `a_screenshot_of_a_refused_address_is_not_taken`. | P23.S08 |
| APM-020 | Monitors run on time and do not delay each other | O | 🟡 | Implemented in `130705b31`, not yet verified on a clean install. Tests: `slow_targets_are_checked_side_by_side_and_stamped_when_they_were_due`. Application health checks have no slow-target test. | P23.S08 |

## Steps

### P23.S01 — OpenTelemetry ingest and explorer
- **Features:** APM-008, APM-009, APM-010
- **Depends on:** P18.S07
- **Do:** Decide [O-7](../decisions.md#open-decisions) with a recorded load test first. Accept OTLP over HTTP with per-project keys. Store traces, metrics and logs, with retention and a size cap. Add a trace view, a metrics explorer and saved dashboards, as plain tables first. Recognize GenAI span attributes.
- **Acceptance:** A real OTel SDK sends a trace, and it can be viewed end to end. Ingest over the budget is refused and counted, and never takes down the panel. Retention deletes old data.
- **Verify:** `just e2e otel_ingest`
- **Size:** XL
- **Implemented:** 2026-12-16 on `feat/p23`; CI check+test green (49729190986) and `just e2e otel_ingest` PASS. Done 2026-12-17: real `opentelemetry-otlp` SDK probe built and run in `otel_ingest` (22/0, run 49995252579), GenAI trace viewed end to end, 2000-span O-7 load measurement recorded in `docs/decisions.md`; APM-008 is green, APM-009/010 were already green.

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

### P23.S08 — Monitor timing, thresholds and outbound guard
- **Features:** APM-018, APM-019, APM-020
- **Depends on:** P23.S06
- **Do:** Use one guard that parses the URL and checks every resolved address and redirect, shared with notifications and the AI routes. Run checks concurrently and stamp the pass time. Add a failure threshold and a cron severity.
- **Acceptance:** A monitor keeps its interval beside a slow one, alarms only after the threshold, and refused addresses stay refused.
- **Verify:** `cargo test -p oxploy-domain outbound` and `cargo test -p oxploy-jobs observability`
- **Size:** M
- **Implemented:** 2026-12-25 (`130705b31`). Verification is deferred to the final pass (D-21).
