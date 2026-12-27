# P12 — Monitoring, logs and telemetry

**Depends on:** P00, P01, P02, P03, P13

**Goal:** see metrics and logs for every server, and send them elsewhere when wanted.

**Done means:** a remote server reports metrics through the agent, and logs reach each drain target in E2E.

## Feature status

| ID | Feature | Src | Status | Evidence / gap | Step |
|---|---|---|---|---|---|
| OBS-001 | Host metrics for the local server | DC | ✅ | `core/crates/oxploy-api/src/routers/monitoring.rs:37` | — |
| OBS-002 | Metrics history without a separate DB | D | ✅ | Rolling JSON sampler: `core/crates/oxploy-jobs/src/scheduler.rs:113` | — |
| OBS-003 | Container stats stream | DC | ✅ | `/ws/listen-docker-stats-monitoring/{id}` | — |
| OBS-004 | Container and deployment log streams | DC | ✅ | `core/crates/oxploy-api/src/ws.rs:469`, `core/crates/oxploy-api/src/ws.rs:690` | — |
| OBS-005 | Threshold alerts: CPU, memory | DC | ✅ | `core/crates/oxploy-jobs/src/monitoring.rs:98` | — |
| OBS-006 | Metrics for remote servers | DC | ✅ | Proven in part by `just e2e two_node_agent_metrics` PASS, 29 checks in 482s (2026-12-12): the agent binary run against node B's daemon pushes host and container readings that `GET /servers/{id}/metrics` answers with `source: "agent"` within 60 seconds, and the panel stopped for 310s loses no reading. | — |
| OBS-007 | Metrics agent install on a server | DC | ✅ | `just e2e two_node_agent_metrics` PASS, 41 checks, on CI run 49600276007 (2026-12-15, panel bound 0.0.0.0:3210): the harness builds the agent image from the runner-built binary on the daemon of node B (`OXPLOY_AGENT_IMAGE` pins the panel to it), and `POST /servers/{id}/agent/install` through `ServerContext` starts a running `oxploy-agent` container there with the panel URL at the node B network gateway, the server id and its buffer volume; the installed agent pushes readings to the panel, `POST /servers/{id}/agent/upgrade` replaces it with a new container, and `DELETE /servers/{id}/agent?confirm=true` removes the container and its volume. The agent push, the buffer across a five-minute panel stop and the token revoke are proven by the same scenario run as a process. | — |
| OBS-008 | Agent token management | D | ✅ | Proven in part by `just e2e two_node_agent_metrics` PASS (2026-12-12): `POST /servers/{id}/agent/token/rotate` answers the token once (`oag_…`), the agent's log holds no token, and after `POST /servers/{id}/agent/token/revoke` a push with that token gets 401. | — |
| OBS-009 | Per-container metrics history | DC | ✅ | `just e2e container_metrics_history` PASS, 29 checks in 150s (2026-12-12): readings posted to `POST /agent/servers/{id}/metrics` for one container of node B are answered oldest first by `GET /servers/{id}/containers/{id}/metrics` and listed by `GET /servers/{id}/containers/metrics`; they survive the container stopping and starting and the panel being killed and restarted; a soak of 5000 readings leaves `{data_dir}/metrics-history` at or under the 17,753,096-byte cap. | — |
| OBS-010 | Fleet-wide metrics | C | ✅ | `just e2e container_metrics_history` PASS (2026-12-12): in the same run `GET /monitoring/fleet` answers the remote server's row with `source: "agent"`, `reporting: true` and its pushed CPU figure, beside the totals the endpoint computes over the reporting servers. | — |
| OBS-011 | Access logs and request tracking | D | ✅ | `core/crates/oxploy-api/src/routers/monitoring.rs:241`; `POST /settings/requests/toggle` | — |
| OBS-012 | Log retention and cleanup | D | ✅ | `GET /settings/log-cleanup` | — |
| OBS-013 | Prometheus endpoint for Oxploy | O | ✅ | `just e2e panel_metrics` PASS, 19 checks in 44s on CI run 49331825858 (2026-12-14): `GET /metrics` without a token is 401; signed in it answers `oxploy_job_queue_depth` and `oxploy_http_requests_total`, the depth rises while a deploy job is queued, and `oxploy_jobs` counts the deploy job afterwards. | — |
| OBS-014 | Log drain: Axiom | C | ✅ | Proven in part by `just e2e log_drains` on CI run 49484310219 (2026-12-15): the Axiom drain saved on node B (key masked in the answer) forwards the opted-in compose service's lines to the fake sink at `/v1/ingest/drainsink` with the marker body, the unlabelled service stays out, and no key is in the panel log. | — |
| OBS-015 | Log drain: New Relic | C | ✅ | `just e2e log_drains` PASS, 37 checks, on CI run 49612075414 (2026-12-15): the `nrlogs` drain reaches a TLS fake sink at its `base_uri`, with the opted-in service marker in the POST body at `/log/v1`. The nrlogs plugin dials TLS whatever its config says, so an `http://` base_uri is refused (422) rather than saved to a plain endpoint it could never reach (it handshook TLS with the plain sink: "wrong version number"); a loopback base_uri is started with `tls.verify` and `tls.verify_hostname` off for the stand-in self-signed certificate only, a real address keeps verification, and the default stays `https://log-api.newrelic.com/log/v1`. | — |
| OBS-016 | Log drain: CloudWatch | C | ✅ | `just e2e log_drains` PASS, 37 checks, on CI run 49612075414 (2026-12-15): the `cloudwatch_logs` drain reaches a TLS fake sink as `PutLogEvents` holding the marker, its endpoint written as the bare host with the port in the plugin `Port` property (an endpoint of `host:port` made it look up that whole string as a host, and with the scheme in it no request left). Verification is off only for a loopback endpoint. An `http://` endpoint is refused (422): the plugin dials TLS through the context it hands the AWS client whichever way `tls` is set, and a `tls On` line is a config error for this plugin in Fluent Bit 5.1, so none is written. | — |
| OBS-017 | Log drain: custom Fluent Bit config | C | ✅ | Proven in part by `just e2e log_drains` on CI run 49484310219 (2026-12-15): a custom Fluent Bit config (`http` output to the fake sink at `/custom`) is saved, started and forwards the opted-in service's lines; `kind: none` then removes the drain container. | — |
| OBS-018 | Telemetry providers: create, test, deploy, remove | D | ✅ | `just e2e telemetry_provider` PASS, 30 checks on CI run 49477020488 (2026-12-15): types list answers, an `otlp` provider is created (key masked in the answer), tested, deployed to node B (`PUT /servers/{id}/telemetry` reads running), the collector forwards host metrics to a fake OTLP sink (`POST /v1/metrics` seen at the sink), no key is in the panel log, and removal reads stopped. The collector image name was wrong in the product (`opentelemetry-collector-contrib/opentelemetry-collector-contrib` does not exist; the releases name is pulled and verified), and its `docker_stats` receiver pins Docker API 1.25 which current daemons refuse, so the generated config no longer includes it. | — |
| OBS-019 | Traffic analytics with GeoIP (data) | C | ✅ | `cargo test -p oxploy-monitoring traffic_` 6/6 and `cargo test -p oxploy-jobs traffic_` 2 DB tests on real Postgres (2026-12-14): generated Traefik lines roll up per hour and day with the right totals, the default mode stores only the keyed hash (no row names the address or query), an upsert adds a second read of one hour, a day folds once, and prune deletes hourly rows past 30 days and daily past 365. The DB tests found and fixed an ambiguous `requests` column in the upsert ON CONFLICT. | — |
| OBS-020 | Overview: services, backups, domains | D | ✅ | `just e2e panel_metrics` PASS on CI run 49331825858 (2026-12-14): `GET /overview/services` answers the deployed application by name, and `/overview/backups` and `/overview/domains` answer 200 in the same run. | — |
| OBS-021 | Scheduled tasks on containers or hosts | DC | ✅ | `core/crates/oxploy-api/src/routers/schedule.rs:324` | — |
| OBS-022 | Schedule run history | DC | ✅ | `just e2e schedule_history` PASS, 12 checks in 28s on CI run 49331825858 (2026-12-14): a local-server schedule on a per-second cron leaves rows at `GET /schedules/{id}/executions` with its output and exit code 0, output kept within the limit. | — |
| OBS-023 | Per-app health monitor with history and auto-restart | TY | ✅ | `just e2e app_health_monitor` PASS, 17 checks on CI run 49477020488 (2026-12-15): an nginx application whose health path always 404s, saved with `failure_threshold: 2, max_restarts: 1`, is restarted once (a check with `restarted: true`), told on the webhook sink (`app_unhealthy`), reaches `limit_reached: true`, and is restarted exactly once across further failing checks, all listed at `GET /applications/{id}/health-monitor/results`. | — |
| OBS-024 | CPU of the panel host measured, not averaged since boot | O | ✅ | `cargo test -p oxploy-monitoring collect_host` PASS (2026-12-14): `collect_host_rises_under_a_load_and_falls_after_it` busy-loops all cores between two readings and sees `cpu_percent` rise by more than 15 points then fall back after the load stops, proving the two-sample measurement rather than the average since boot. | — |
| OBS-025 | Traffic analytics for a Caddy server | C | ✅ | `just e2e traffic_trusted_proxies` with `proxy=caddy` on CI run 49535406301 (2026-12-15): a generated Caddy line (closed hour, `request.host`/`uri`/`client_ip`) is read back through `GET /applications/{id}/traffic` with the client as its visitor; the Caddy log parsing itself is covered by `traffic_caddy_lines_read_the_requests_caddy_writes`. | — |
| OBS-026 | The access log toggle makes Traefik write the log | D | ✅ | `just e2e access_log_toggle` PASS, 28 checks on CI run 49357192371 (2026-12-14, Traefik): `POST /settings/requests/toggle` writes the `accessLog` block and restarts Traefik, a request then shows in `GET /monitoring/access-logs`, turning it off takes the block out and the next request is not logged, the switch refuses 409 while the host analytics count the log, and turning those off with the switch on leaves the block in. | — |
| OBS-027 | Visitor address behind a CDN or reverse proxy | C | ✅ | `cargo test -p oxploy-monitoring traffic_` PASS (2026-12-14): a line whose peer is a trusted proxy with a forged address in front of the client in `Request_X-Forwarded-For` resolves to the client (read from the end of the header), and the same header from any other peer is ignored (the peer is the visitor). The tests found and fixed two defects in `TrustedProxy::contains` (IPv4 mask applied in 128-bit space, so every IPv4 matched) and `client_of` (no header returned None instead of the peer). | — |
| OBS-028 | CPU of a container of the panel host measured, not averaged since its start | O | ✅ | `just e2e container_cpu_usage` PASS, 13 checks in 86s on CI run 49331825858 (2026-12-14): through `GET /swarm/apps/{service}/stats` (the `collect_one` two-sample path) an idle nginx container reads next to nothing, a container busy-looping one core reads at least 50% during the load, and under 20% again after it stops. | — |
| OBS-029 | Traffic analytics follow a switch of proxy | C | ✅ | `just e2e proxy_switch_traffic` on CI run 49449729807 (2026-12-15): generated closed-hour Traefik lines are counted before the switch (`/series-a` = 3) and generated Caddy lines after it (`/series-b` = 2) in `GET /applications/{id}/traffic`; the switch writes the new proxy's access log before its container starts and counts from its end. | — |
| OBS-030 | Access log pages and switch for a host that routes through Caddy | O | ✅ | `just e2e access_log_toggle` with `proxy=caddy` PASS, 27 checks on CI run 49535406301 (2026-12-15): after the toggle a request shows in `GET /monitoring/access-logs`, turning it off takes the log directive out, the switch refuses 409 while analytics count the log, and turning the analytics off with the switch on keeps the log in. | — |
| OBS-031 | Trusted proxies for a Caddy server | O | ✅ | `just e2e traffic_trusted_proxies` with `proxy=caddy` PASS, 41 checks on CI run 49545218684 (2026-12-15): naming the peer puts `trusted_proxies static` into the Caddyfile servers block, a request from behind it resolves `client_ip` to the forwarded client in the access log, the same header before naming is ignored (client is the peer), and a generated Caddy line counts into the application traffic with that client as its visitor. | — |
| OBS-032 | The hour of a switch of proxy is counted for the old proxy | O | ✅ | `just e2e proxy_switch_traffic` on CI run 49449729807 (2026-12-15): a line stamped in the switch hour in Traefik's log (appended before switching to Caddy), one in Caddy's log in the same hour, and one more in Traefik's after switching back are each counted exactly once in `GET /applications/{id}/traffic` once that hour has closed. | — |
| OBS-033 | No block is left in `traefik.yml` when a server leaves Traefik | O | ✅ | `just e2e proxy_switch_traffic` on CI run 49449729807 (2026-12-15): after analytics were on under Traefik and the host switches to Caddy, `{data_dir}/traefik/traefik.yml` holds no `accessLog:` block; switching to `none`/back paths in the same run leave the toggle able to turn the log on and off again. | — |
| OBS-034 | The request log follows a switch from Caddy to Traefik | O | ✅ | `just e2e proxy_switch_traffic` PASS, 52 checks on CI run 49528524184 (2026-12-15): on a Caddy host with the request-log switch on and analytics off, switching to Traefik leaves the `accessLog` block in `traefik.yml`, `GET /settings/requests/active` answers `enabled: true`, a real request shows in `GET /monitoring/access-logs`, and a generated closed-hour line is not counted into traffic while the analytics are off. | — |
| OBS-035 | Trusted proxies follow a switch of proxy | O | ✅ | `just e2e proxy_switch_traffic` on CI run 49449729807 (2026-12-15): with `10.55.0.1` named, Traefik's `forwardedHeaders.trustedIPs` names it before the switch, the Caddyfile's `servers { trusted_proxies }` names it after switching to Caddy, and Traefik names it again after switching back; `GET /servers/local/traffic` names the same list throughout. | — |
| OBS-036 | A failed start of Traefik after its trusted proxies were written is reported | O | ✅ | `cargo test -p oxploy-api traffic_both_failed_starts_warn_of_both` PASS on CI run 49617386096 (2026-12-15): against an in-process stand-in daemon answering the Traefik restart with a 500, one PUT that turns the access log on and names `10.55.0.1` answers `proxy_restarted` false, asks the daemon twice, and warns both that the configuration is saved but the proxy could not be started again and that the trusted proxies are saved and Traefik takes `X-Forwarded-For` from them when it next starts; both changes stand in `traefik.yml`. A real daemon cannot be made to refuse the restart non-404 in the e2e harness (a missing image answers 404, read as no container; a paused container restarts), hence the stand-in daemon over real Postgres. | — |
| OBS-037 | The switch of the request log on a Caddy host says of `traefik.yml` what is true | O | ✅ | `just e2e proxy_switch_traffic` PASS, 63 checks in 607s, on CI run 49579348690 (2026-12-15, dispatched 15:42 UTC on master 0d8a9b91, finishing after the 16:00 UTC hour): on a host switched to Caddy with the request log on, turning the switch off there removes the `accessLog` block from `traefik.yml` and `GET /servers/local/traffic` answers `access_log_added_by_oxploy` false, and back on Traefik the toggle answers `added`, then `removed`. With `access_log_toggle` with `proxy=caddy` PASS, 28 checks on CI run 49551703734, the flag is never set on a host on Caddy from the start. | — |
| OBS-038 | Traffic analytics turn off on a server that routes through none | O | ✅ | `cargo test -p oxploy-api traffic_none` PASS on real Postgres (2026-12-14): on a local host routing through `none` with analytics on and never a Traefik, `PUT /servers/local/traffic` with `enabled:false`, an `ip_mode` and an emptied trusted list answers 200 with `enabled:false`, `proxy_restarted:null` and the rest saved (a GET confirms); turning them on there stays 422. | — |
| OBS-039 | No trusted proxies are left in the configuration of a proxy the server left | O | ✅ | `just e2e proxy_switch_traffic` on CI run 49449729807 (2026-12-15): after naming `10.55.0.1`, switching to Caddy and emptying the list there, switching back to Traefik finds no `trustedIPs` in its `traefik.yml` and no `trusted_proxies` directive in the Caddyfile, in both directions. | — |
| OBS-040 | An emptied list of trusted proxies, sent again, reaches the proxy | O | ✅ | `just e2e traffic_trusted_proxies` PASS, 40 checks on CI run 49486786151 (2026-12-15): on the remote server, an emptied trusted list saved while its sshd is stopped answers the still-takes warning and lists none; the same PUT sent again after sshd returns reaches the proxy with no warning and its configuration names no trusted proxies; a third identical PUT reaches it for nothing (`proxy_restarted` null, no warning). | — |
| OBS-041 | The warning of a failed start after an emptied list says which proxies Traefik takes `X-Forwarded-For` from until it starts again | O | ✅ | `cargo test -p oxploy-api traffic_emptied_list_failed_start_says_who_is_taken_until_then` PASS on CI run 49617386096 (2026-12-15): after `10.55.0.1` was named with the daemon answering, an emptied list against a restart answered 500 answers `proxy_restarted` false and `no proxy is trusted now, but Traefik could not be started again, so it keeps taking X-Forwarded-For from those named before until it starts again`, with no trusted IPs left in `traefik.yml`; a list that is not empty against the same failure answers that Traefik takes them from it when it next starts. | — |
| OBS-042 | No warning of a failed start is left where the start after the trusted proxies succeeds | O | ✅ | `cargo test -p oxploy-api traffic_a_failed_start_then_a_successful_one_warns_nothing` and `traffic_both_failed_starts_warn_of_both` PASS on CI run 49617386096 (2026-12-15): the stand-in daemon answering 500 then 204 to the two starts of one PUT answers `proxy_restarted` true with no warning, the successful start having read the access log change too; answering 500 twice leaves both warnings standing. | — |
| OBS-043 | Read logs by time range | C | 🟡 | Implemented in `e5e3f5564`, not yet verified on a clean install. Tests: `compose_logs_come_from_the_labelled_container_and_take_a_range`, `until_counts_the_tail_back_from_it`, `a_time_is_rfc3339_unix_or_a_duration_ago`. | P12.S27 |
| OBS-044 | Show why a metrics agent cannot report | D | 🟡 | Implemented in `55c43e99a`, not yet verified on a clean install. Tests: `the_last_send_error_stays_until_a_batch_is_taken`. The server page was not opened in a browser. | P12.S29 |
| OBS-045 | Logs come only from the resource asked for | O | 🟡 | Implemented in `e5e3f5564`, not yet verified on a clean install. Tests: `application_logs_come_from_the_labelled_container`, `compose_logs_come_from_the_labelled_container_and_take_a_range`. | P12.S27 |
| OBS-046 | A long log tail keeps the newest lines | O | 🟡 | Implemented in `e5e3f5564`, not yet verified on a clean install. Tests: `a_long_tail_keeps_the_newest_lines`. | P12.S27 |
| OBS-047 | oxploy-agent answers --version without starting | O | 🟡 | Implemented in `e06f1adef`, not yet verified on a clean install. Test: `core/crates/oxploy-agent/tests/arguments.rs`. | P12.S29 |
| OBS-048 | Agent metrics are correct inside an LXC guest | O | 🟡 | Implemented in `b29d63628`, not yet verified on a clean install. Unit tests on sample files in `core/crates/oxploy-agent/src/guest.rs`; no real LXC guest was used, and installed agents need a reinstall. | P12.S29 |
| OBS-049 | Overview lists respect the organization and member limits | O | 🟡 | Implemented in `734010370`, not yet verified on a clean install. Tests: `lists_show_only_the_callers_organization`, `a_scoped_member_lists_only_their_environment`. | P12.S28 |

## Steps

### P12.S01 — Oxploy agent for metrics
- **Features:** OBS-007
- **Depends on:** P03.S01
- **Refs:** `ref/dokploy/apps/agent`, `ref/coolify/app/Actions/Server/StartSentinel.php`, `ref/coolify/app/Jobs/CheckAndStartSentinelJob.php`, `ref/temps/crates/temps-node-agent`
- **Do:** Per [D-04](../decisions.md#locked-decisions), build `oxploy-agent`: a small static Rust binary and container that samples host and container metrics, buffers locally and pushes them to the panel over HTTPS with a per-server token. A push design works through NAT and needs no open port. Install, upgrade and remove through `ServerContext`. The agent is optional: every other feature works without it. Komodo's and Pier's agent code is copyleft and is not used. A draft of the token endpoint is on `implementation` (P00.S07). Done, 2026-12-15: `just e2e two_node_agent_metrics` PASS (41 checks) on CI run 49600276007 proves the agent push and token revoke as a process and the container install, upgrade and removal through `ServerContext` on node B.
- **Acceptance:** With the agent on node B, its CPU and memory appear within 60 seconds. Stopping the panel for 5 minutes loses no samples, within the buffer limit. A revoked token gets 401.
- **Verify:** `just e2e two_node_agent_metrics`
- **Size:** L
- **Implemented:** 2026-12-07. Verification is deferred to the final pass (D-21). Check first that the `two_node_agent_metrics` scenario, not written yet, builds the agent image from `core/crates/oxploy-agent/Dockerfile` and names it in `OXPLOY_AGENT_IMAGE`, then that the CPU and memory of node B reach `GET /servers/{id}/metrics` within 60 seconds, that five minutes without the panel lose no sample, and that a revoked token gets 401. Partially verified 2026-12-12: the agent push and token revoke are proven; OBS-007's container install remains.

### P12.S02 — Container and fleet metrics
- **Features:** OBS-009, OBS-010
- **Depends on:** P12.S01
- **Refs:** `ref/coolify/app/Services/SentinelMetricsClient.php`, `ref/coolify/app/Services/FleetMetricsAggregator.php`
- **Do:** Store per-container history with retention, in a compact form with a size cap. Add a fleet endpoint that returns totals and per-server values. Plain tables only in the UI for now. Drafts of the container and server metrics routes are on `implementation` (P00.S07). Done, 2026-12-12: `just e2e container_metrics_history` PASS (29 checks, 150s) — history by the container's short id survives its stop/start and a panel restart, the fleet row reports, and 5000 soak readings stay under the file cap.
- **Acceptance:** A container's history survives restarts. Storage stays under its cap in a soak test.
- **Verify:** `just e2e container_metrics_history`
- **Size:** M

### P12.S03 — Panel metrics, overview and schedule history
- **Features:** OBS-013, OBS-020, OBS-022
- **Depends on:** P02.S03
- **Do:** Add an authenticated Prometheus endpoint with request, job and queue metrics, or remove the dependency if it is not worth it. Split the overview into the three upstream views. Add a `schedule_execution` table, written for each run, with output truncated at a limit. `prometheus_endpoint.rs` and `collector.rs` from P00.S07 are the starting point; add the token gate and a queue-depth metric. Done, 2026-12-14: `just e2e panel_metrics schedule_history` PASS on CI run 49331825858 (19 + 12 checks).
- **Acceptance:** `/metrics` needs a token and reports queue depth. A schedule run leaves a row with its output.
- **Verify:** `just e2e panel_metrics schedule_history`
- **Size:** S

### P12.S04 — Log drains
- **Features:** OBS-015, OBS-016
- **Depends on:** P03.S04
- **Refs:** `ref/coolify/app/Actions/Server/StartLogDrain.php`, `ref/coolify/app/Actions/Server/StopLogDrain.php`
- **Do:** Run a managed Fluent Bit container per server, generating config for Axiom, New Relic, CloudWatch and a custom config. Encrypt keys at rest. Add a per-resource enable toggle using labels. Done, 2026-12-15: `just e2e log_drains` PASS (37 checks) on CI run 49612075414 — Axiom and custom over plain HTTP, New Relic and CloudWatch over TLS to a TLS fake sink, both plugins dialling TLS whatever the config says, so `http://` addresses for them are refused at save.
- **Acceptance:** Logs reach a fake HTTP sink for each generated config. Disabling removes the container. Keys never appear in logs.
- **Verify:** `just e2e log_drains`
- **Size:** M
- **Implemented:** 2026-12-07. Verification is deferred to the final pass (D-21). Not done yet: the label `com.oxploy.log-drain=true` is honoured by the deploy of a compose alone, so an application or a database gets no logging block, and no page edits the settings. Check first that the `log_drains` scenario, not written yet, saves each of the four kinds to a server that reaches a fake HTTP sink (`OXPLOY_FLUENT_BIT_IMAGE` names the image, `cloudwatch.endpoint` the sink of CloudWatch), that a container of a service that opted in reaches it and one that did not stays out, that `kind: none` removes the container, and that no key is in the log of the panel or of a drain that stops at once.

### P12.S05 — Telemetry providers
- **Features:** OBS-018
- **Depends on:** P12.S04
- **Refs:** `ref/dokploy/apps/dokploy/server/api/routers/telemetry-provider.ts`
- **Do:** Add the provider table and the 11 operations: CRUD, test connection before and after saving, per-server status, deploy, remove, and list types. Deploy an OpenTelemetry Collector container per server. Done, 2026-12-15: `just e2e telemetry_provider` PASS (30 checks) on CI run 49477020488; the collector image name and the docker_stats API version were fixed along the way.
- **Acceptance:** A collector deployed on a server forwards metrics to a fake OTLP endpoint.
- **Verify:** `just e2e telemetry_provider`
- **Size:** M

### P12.S06 — Traffic analytics data
- **Features:** OBS-019
- **Depends on:** P12.S01
- **Refs:** `ref/coolify/app/Actions/Server/ConfigureTrafficAnalytics.php`, `ref/coolify/app/Services/TrafficAnalyticsAggregator.php`, `ref/coolify/app/Enums/TrafficIpMode.php`
- **Do:** Aggregate proxy access logs per resource into hourly and daily rollups: requests, status codes, top paths, top countries. GeoIP is optional, and the database is downloaded by the user because of its license. Respect an IP-privacy mode, with hashing as the default. API only for now. Done, 2026-12-14: `cargo test -p oxploy-monitoring traffic_` (6 tests, incl. rollup/hashing/daily folding) and `cargo test -p oxploy-jobs traffic_` (2 DB tests on real Postgres: upsert adds, day folds once, prune) pass; the upsert conflict-column bug they found is fixed.
- **Acceptance:** Generated traffic shows correct rollups. Raw IPs are not stored in the default mode. Retention prunes old rows.
- **Verify:** `cargo test -p oxploy-monitoring traffic_`
- **Size:** L

### P12.S07 — Application health monitor
- **Features:** OBS-023
- **Depends on:** P03.S02
- **Do:** Poll each app's health endpoint from the panel. Store results with a retention limit. After a configurable number of failures, restart the app and raise an alert, with a limit so it cannot restart forever. Done, 2026-12-15: `just e2e app_health_monitor` PASS (17 checks) on CI run 49477020488.
- **Acceptance:** A failing app restarts once per policy, then stops and alerts at the limit. Results are listed through the API.
- **Verify:** `just e2e app_health_monitor`
- **Size:** M

### P12.S08 — CPU of the panel host from two samples
- **Features:** OBS-024
- **Depends on:** P12.S02
- **Do:** `collect_host` builds a fresh `sysinfo::System` and refreshes its CPU once, which measures the average since boot. Keep one `System` in the panel and read it from two samples `MINIMUM_CPU_UPDATE_INTERVAL` apart, as the agent's sampler does, so that `GET /monitoring/host`, the threshold check and the local row of the fleet answer the CPU in use. Done, 2026-12-14: `cargo test -p oxploy-monitoring collect_host` passes with a load test that busy-loops every core between readings and sees the reading rise and fall.
- **Acceptance:** `GET /monitoring/host` answers a CPU usage that rises and falls with a load started and stopped between two calls.
- **Verify:** `cargo test -p oxploy-monitoring collect_host`
- **Size:** S

### P12.S10 — The access log toggle configures Traefik
- **Features:** OBS-026
- **Depends on:** P12.S06
- **Do:** Make `POST /settings/requests/toggle` turn the access log of Traefik on and off on the host of the panel, as `oxploy_jobs::traffic::set_access_log` does for a server: write the `accessLog` block into `traefik.yml`, start Traefik again, and answer what became of it. Creating an empty file alone answers `501` until then. Done, 2026-12-14: `just e2e access_log_toggle` PASS (28 checks) on CI run 49357192371 under Traefik; the Caddy half is P12.S14 under the same scenario name.
- **Acceptance:** After the toggle, a request to an application shows in `GET /monitoring/access-logs`.
- **Verify:** `just e2e access_log_toggle`
- **Size:** S

### P12.S11 — Visitor address behind a CDN or reverse proxy
- **Features:** OBS-027
- **Depends on:** P12.S06
- **Refs:** `ref/coolify/app/Enums/TrafficIpMode.php`
- **Do:** Let the admin name the trusted proxies of a server, make Traefik take the forwarded address from them alone (`forwardedHeaders.trustedIPs`) and keep that header in its access log, and read the visitor from it where the peer is one of them. Until then the peer is the visitor. Done, 2026-12-14: `cargo test -p oxploy-monitoring traffic_` trusted-proxy tests pass; they found and fixed the IPv4 mask (every IPv4 matched a /8) and the missing-header case in `client_of`.
- **Acceptance:** Behind a trusted proxy the visitor is the client's address, and from anywhere else the header is ignored.
- **Verify:** `cargo test -p oxploy-monitoring traffic_`
- **Size:** S

### P12.S09 — Traffic analytics for a Caddy server
- **Features:** OBS-025
- **Depends on:** P12.S06
- **Refs:** `ref/coolify/app/Actions/Server/ConfigureTrafficAnalytics.php`
- **Do:** Render a `log` directive with `output file` and `format json` in each site of a Caddy server whose traffic analytics are on, read its lines from `{data_dir}/caddy/access.log` (Caddy names its fields `request.host`, `request.uri`, `status`, `size`, `duration` and `client_ip`), and make `PUT /servers/{id}/traffic` turn it on and off with a reload where it answers `422` now. Done, 2026-12-15: `cargo test -p oxploy-monitoring traffic_` caddy-line test passes and `just e2e traffic_trusted_proxies` with `proxy=caddy` (CI run 49535406301) counts a generated Caddy line into the application traffic once its hour has closed.
- **Acceptance:** Traffic to an application on a Caddy server shows in `GET /applications/{id}/traffic`.
- **Verify:** `cargo test -p oxploy-monitoring traffic_`
- **Size:** M

### P12.S12 — CPU of a container of the panel host from two samples
- **Features:** OBS-028
- **Depends on:** P12.S01
- **Do:** Read the containers of the panel host as the agent's `Sampler` reads them: `collect_one` asks Docker for a reading of two samples (`stream(false)` without `one_shot`, about a second a container), and `calculate_cpu_percent` keeps the difference against `precpu_stats` alone and no longer divides the whole time of a container by the whole time of the host, so that the rolling samples, the history of the local server and the stats of the tasks of a Swarm service answer the CPU in use. Done, 2026-12-14: `just e2e container_cpu_usage` PASS on CI run 49331825858 (13 checks, 86s).
- **Acceptance:** A container that is idle after a minute of load shows the load in a reading taken during it and next to nothing in one taken after.
- **Verify:** `just e2e container_cpu_usage`
- **Size:** S

### P12.S13 — Traffic analytics follow a switch of proxy
- **Features:** OBS-029
- **Depends on:** P12.S09
- **Do:** When a server whose traffic analytics are on changes its proxy, write the access log into the configuration of the new one as `PUT /servers/{id}/traffic` does, before its container starts, and count the log of the new proxy from its end, so no offset into the log of the other is kept. Done, 2026-12-15: `just e2e proxy_switch_traffic` on CI run 49449729807 — fabricated closed-hour lines count under Traefik before the switch and under Caddy after it, with none of the old log counted from the new proxy's offset.
- **Acceptance:** After a switch with analytics on, requests show in `GET /applications/{id}/traffic` for the new proxy, and none of the old proxy's log is counted.
- **Verify:** `just e2e proxy_switch_traffic`
- **Size:** S

### P12.S14 — Access log pages for a host that routes through Caddy
- **Features:** OBS-030
- **Depends on:** P12.S09, P12.S10
- **Do:** Where the host of the panel routes through Caddy, make `GET /monitoring/access-logs`, its `summary` and `GET /settings/stats-logs` read `{data_dir}/caddy/access.log` and turn its lines into entries as `TrafficEvent::from_caddy_line` reads them, and make `POST /settings/requests/toggle` turn the `log` directive on and off in each site through `set_site_logs` instead of answering `422`. Done, 2026-12-15: `just e2e access_log_toggle` with `proxy=caddy` PASS (27 checks) on CI run 49535406301.
- **Acceptance:** On a host that routes through Caddy, after the toggle a request to an application shows in `GET /monitoring/access-logs`.
- **Verify:** `just e2e access_log_toggle`
- **Size:** S

### P12.S15 — Trusted proxies for a Caddy server
- **Features:** OBS-031
- **Depends on:** P12.S09, P12.S11
- **Do:** Write the `trusted_proxies` a server names into the global options of its Caddyfile (`servers { trusted_proxies static ... }`), with a reload, where it routes through Caddy, as `set_trusted_proxies` does for `traefik.yml`, so that Caddy resolves `client_ip` from `X-Forwarded-For` there, and make `PUT /servers/{id}/traffic` stop answering `422` for them. Done, 2026-12-15: `just e2e traffic_trusted_proxies` with `proxy=caddy` PASS (41 checks) on CI run 49545218684.
- **Acceptance:** On a Caddy server, behind a trusted proxy the visitor is the client's address, and from anywhere else the header is ignored.
- **Verify:** `just e2e traffic_trusted_proxies`
- **Size:** S

### P12.S16 — The hour of a switch of proxy is counted for the old proxy
- **Features:** OBS-032
- **Depends on:** P12.S13
- **Do:** When a server whose traffic analytics are on changes its proxy, keep where the log of the old proxy was left, and have the collector read that log once more when the hour of the switch has closed and write what it counted, before it forgets it. Until then the lines of that hour are lost. Done, 2026-12-15: `just e2e proxy_switch_traffic` on CI run 49449729807 — lines stamped in the switch hour are counted for both proxies once that hour closes, each exactly once.
- **Acceptance:** Requests sent in the hour of a switch show in `GET /applications/{id}/traffic` once that hour has closed, those the old proxy logged as those the new one did.
- **Verify:** `just e2e proxy_switch_traffic`
- **Size:** S

### P12.S17 — No block is left in `traefik.yml` when a server leaves Traefik
- **Features:** OBS-033
- **Depends on:** P12.S13
- **Do:** Make `PUT /servers/{id}/traffic` keep `access_log_added` for what is in the `traefik.yml` of a server when it turns analytics off on a Caddy server, and make a switch of proxy take the block Oxploy wrote out of `traefik.yml` where the server leaves Traefik and the switch of the request log is off, so that no Traefik logs a file nobody counts and the toggle never calls one the admin configured. Done, 2026-12-15: `just e2e proxy_switch_traffic` on CI run 49449729807 — no accessLog block remains in traefik.yml after leaving Traefik.
- **Acceptance:** After analytics were turned off on Caddy, a switch back to Traefik finds no `accessLog` block in `traefik.yml`, and `POST /settings/requests/toggle` turns the log on and off again.
- **Verify:** `just e2e proxy_switch_traffic`
- **Size:** S

### P12.S18 — The request log follows a switch from Caddy to Traefik
- **Features:** OBS-034
- **Depends on:** P12.S13, P12.S14
- **Do:** Make `follow_switch` put the `accessLog` block into the `traefik.yml` a switch to Traefik writes where the switch of the request log of the host is on, though its traffic analytics are off, as it does where they are on, so that the Requests and Access Logs pages keep their entries across the switch. Done, 2026-12-15: `just e2e proxy_switch_traffic` PASS (52 checks) on CI run 49528524184.
- **Acceptance:** On a host that routes through Caddy with the switch of the request log on and the analytics off, a switch to Traefik leaves `GET /settings/requests/active` answering `enabled` true, and a request to an application shows in `GET /monitoring/access-logs`.
- **Verify:** `just e2e proxy_switch_traffic`
- **Size:** S

### P12.S19 — Trusted proxies follow a switch of proxy
- **Features:** OBS-035
- **Depends on:** P12.S15, P12.S13
- **Do:** When a server that names trusted proxies changes its proxy, write them into the configuration of the new one, the `servers` block of its Caddyfile or the `forwardedHeaders.trustedIPs` of its `traefik.yml`, before its container starts, as the access log follows the switch. Done, 2026-12-15: `just e2e proxy_switch_traffic` on CI run 49449729807 — named trusted proxies are written into both proxies' configurations across switches.
- **Acceptance:** After a switch with proxies named, behind a trusted proxy the visitor is the client's address on the new proxy, and `GET /servers/{id}/traffic` names the same proxies before and after.
- **Verify:** `just e2e proxy_switch_traffic`
- **Size:** S

### P12.S20 — A failed start of Traefik after its trusted proxies were written is reported
- **Features:** OBS-036
- **Depends on:** P12.S11
- **Do:** In `PUT /servers/{id}/traffic`, where the access log and the trusted proxies both change, keep what came of the start of Traefik after the proxies were written: a failed one is a `warning`, and `proxy_restarted` answers `false`. Done, 2026-12-15: `cargo test -p oxploy-api traffic_both_failed_starts_warn_of_both` PASS on CI run 49617386096 against an in-process stand-in daemon answering the restart 500 (a real daemon cannot be made to refuse non-404 in the e2e harness).
- **Acceptance:** A `PUT` that turns the access log on and names proxies on a server whose Traefik cannot be started answers `proxy_restarted` false, with a warning that says the trusted proxies were saved.
- **Verify:** `cargo test -p oxploy-api traffic_both_failed_starts_warn_of_both`
- **Size:** S
- **Implemented:** 2026-12-08. Verification is deferred to the final pass (D-21). Check first that the `traffic_trusted_proxies` scenario, not written yet, makes the start of Traefik fail with an error from the daemon and not by taking its container away, since a container that is not there answers `proxy_restarted` false without a warning, then sends one `PUT /servers/{id}/traffic` that turns the access log on and names proxies and finds `proxy_restarted` false and a warning that says the trusted proxies were saved.

### P12.S21 — The switch of the request log on a Caddy host says of `traefik.yml` what is true
- **Features:** OBS-037
- **Depends on:** P12.S14, P12.S17
- **Do:** In `POST /settings/requests/toggle` on a host that routes through Caddy, keep `access_log_added` as it was saved, since `set_site_logs` writes the sites and not `traefik.yml`, and where the switch is turned off there and a block of Oxploy's is in `traefik.yml`, take it out as the toggle does under Traefik, since nothing keeps that log in from then on. Done, 2026-12-15: `just e2e proxy_switch_traffic` PASS (63 checks) on CI run 49579348690, with `access_log_toggle` with `proxy=caddy` PASS (28 checks, run 49551703734) for the never-set flag.
- **Acceptance:** On a host that routes through Caddy, after the switch of the request log is turned off `traefik.yml` holds no `accessLog` block of Oxploy's, and after a switch to Traefik the toggle turns the log on and off.
- **Verify:** `just e2e proxy_switch_traffic access_log_toggle`
- **Size:** S
- **Implemented:** 2026-12-08. Verification is deferred to the final pass (D-21). Check first that the `access_log_toggle` scenario, not written yet, turns the switch of the request log on under Traefik, switches the host to Caddy and turns the switch off there, and finds no `accessLog` block in its `traefik.yml` and `GET /servers/local/traffic` answering `access_log_added_by_oxploy` false, then that a switch to Traefik has the toggle answer `change` `added` and, turned off, `removed`, and that a host on Caddy from the start turns the switch on and off without that flag ever being set.

### P12.S22 — Traffic analytics turn off on a server that routes through none
- **Features:** OBS-038
- **Depends on:** P12.S06
- **Do:** Make `PUT /servers/{id}/traffic` turn the analytics of a server that routes through `none` off without asking for a `traefik.yml`: `set_access_log` is not called for `ProxyType::None`, which has no configuration of Oxploy's, so the rest of the request is saved. Done, 2026-12-14: `cargo test -p oxploy-api traffic_none` passes on real Postgres (the first traffic PUT now inserts its row instead of answering 500, fixed in 6127b769).
- **Acceptance:** On a server that switched to `none` with its analytics on and never had Traefik, `PUT /servers/{id}/traffic` with `enabled` false answers `200` and `enabled` false.
- **Verify:** `cargo test -p oxploy-api traffic_none`
- **Size:** S

### P12.S23 — No trusted proxies are left in the configuration of a proxy the server left
- **Features:** OBS-039
- **Depends on:** P12.S19, P12.S15
- **Do:** Keep in `server_traffic` which trusted proxies Oxploy wrote into the configuration of each proxy, written by `PUT /servers/{id}/traffic` and by a switch, and make `follow_switch` take that list out of the configuration of the new proxy through `set_trusted_proxies` where the server names none now, as the `PUT` does for an emptied list, so that a proxy the server comes back to takes `X-Forwarded-For` from what is saved and from nothing else. Done, 2026-12-15: `just e2e proxy_switch_traffic` on CI run 49449729807 — an emptied trusted list is taken out of both proxies' configurations across switches back.
- **Acceptance:** After a list was emptied under one proxy, a switch to the other finds its configuration naming no trusted proxies, and a request from the proxy that was taken out is counted with the proxy's own address, whatever its `X-Forwarded-For` says.
- **Verify:** `just e2e proxy_switch_traffic`
- **Size:** S


### P12.S24 — An emptied list of trusted proxies, sent again, reaches the proxy
- **Features:** OBS-040
- **Depends on:** P12.S23
- **Do:** Make `PUT /servers/{id}/traffic` write an emptied list into the configuration of the proxy the server routes through where it equals what is saved and `server_traffic.trusted_proxies_written` says that configuration names a list, so that a `PUT` sent again after the server could not be reached has the proxy told, as the first meant to. Done, 2026-12-15: `just e2e traffic_trusted_proxies` PASS (40 checks) on CI run 49486786151 — the emptied-list resend behaviour is proven against the remote server with its sshd stopped and restarted.
- **Acceptance:** After an emptied list was saved on a server that could not be reached, the same `PUT` sent again has the configuration of its proxy name no trusted proxies and answers no warning.
- **Verify:** `just e2e traffic_trusted_proxies`
- **Size:** S

### P12.S25 — The warning of a failed start after an emptied list says which proxies Traefik takes `X-Forwarded-For` from until it starts again
- **Features:** OBS-041
- **Depends on:** P12.S24, P12.S20
- **Do:** In `PUT /servers/{id}/traffic`, where an emptied list was written into `traefik.yml` and the start of Traefik failed, make `warning` say that Traefik keeps taking `X-Forwarded-For` from those named before until it starts again, as it says of a list that is not empty that Traefik takes them from it when it next starts. Done, 2026-12-15: `cargo test -p oxploy-api traffic_emptied_list_failed_start_says_who_is_taken_until_then` PASS on CI run 49617386096 against the stand-in daemon answering the restart 500.
- **Acceptance:** A `PUT` that empties the list on a server whose Traefik cannot be started answers `proxy_restarted` false and a warning that says the proxies named before are taken until Traefik starts again.
- **Verify:** `cargo test -p oxploy-api traffic_emptied_list_failed_start_says_who_is_taken_until_then`
- **Size:** S
- **Implemented:** 2026-12-08. Verification is deferred to the final pass (D-21). Check first that the `traffic_trusted_proxies` scenario, not written yet, names trusted proxies on a server whose Traefik cannot be started by an error of the daemon, sends one `PUT /servers/{id}/traffic` with an emptied list and finds `proxy_restarted` false and a warning that says Traefik keeps taking `X-Forwarded-For` from those named before until it starts again and no `forwardedHeaders.trustedIPs` of Oxploy's in its `traefik.yml`, then that a `PUT` with a list that is not empty on that server answers `proxy_restarted` false and the warning that says Traefik takes them from it when it next starts.

### P12.S26 — No warning of a failed start is left where the start after the trusted proxies succeeds
- **Features:** OBS-042
- **Depends on:** P12.S20
- **Do:** In `PUT /servers/{id}/traffic`, where the start of Traefik after the access log was written failed and the one after the trusted proxies were written restarted it, put no warning of the failed one into `warning`, since Traefik then read all that was written: that warning stands only where no later start restarts the proxy. Done, 2026-12-15: `cargo test -p oxploy-api traffic_a_failed_start_then_a_successful_one_warns_nothing` PASS on CI run 49617386096 (500 then 204: restarted true, no warning), with the both-fail pair in `traffic_both_failed_starts_warn_of_both`.
- **Acceptance:** A `PUT` that turns the access log on and names proxies on a server whose Traefik fails to start once and is restarted by the second start answers `proxy_restarted` true and no warning; where both starts fail, both warnings are answered.
- **Verify:** `cargo test -p oxploy-api traffic_a_failed_start_then_a_successful_one_warns_nothing`
- **Size:** S
- **Implemented:** 2026-12-08. Verification is deferred to the final pass (D-21). Check first that the `traffic_trusted_proxies` scenario, not written yet, makes the start of Traefik fail once by an error of the daemon and succeed on the start after the trusted proxies were written, sends one `PUT /servers/{id}/traffic` that turns the access log on and names proxies and finds `proxy_restarted` true and no `warning`, then that a `PUT` where both starts fail answers `proxy_restarted` false and a warning that holds both, that of the access log and that of the trusted proxies.

### P12.S27 — Correct and time-bounded logs
- **Features:** OBS-043, OBS-045, OBS-046
- **Depends on:** —
- **Do:** Select containers by the Oxploy or compose project label. Accept `since` and `until` as RFC 3339, Unix time or a duration on application, compose and database logs, and keep the newest lines.
- **Acceptance:** A similarly named resource is never returned, and a range returns only its lines.
- **Verify:** `cargo test -p oxploy-api logs`
- **Size:** M
- **Implemented:** 2026-12-25 (`e5e3f5564`). Verification is deferred to the final pass (D-21).

### P12.S28 — Scope the overview
- **Features:** OBS-049
- **Depends on:** —
- **Do:** Force the organization of the caller and filter each list by the projects and services the member may see.
- **Acceptance:** A scoped member sees only their own services, domains and backups.
- **Verify:** `cargo test -p oxploy-api overview`
- **Size:** S
- **Implemented:** 2026-12-25 (`734010370`). Verification is deferred to the final pass (D-21).

### P12.S29 — Agent diagnostics
- **Features:** OBS-044, OBS-047, OBS-048
- **Depends on:** P12.S01
- **Do:** Keep and show the last send error of an agent. Handle `--version`. Run the agent in an LXC guest and, if the figures are the host ones, read the guest limits.
- **Acceptance:** A failing agent shows its error, `--version` exits 0, and the LXC result is recorded.
- **Verify:** `cargo test -p oxploy-agent` and a run on an LXC host
- **Size:** S
- **Implemented:** 2026-12-25 (`55c43e99a`, `e06f1adef`, `b29d63628`). Verification is deferred to the final pass (D-21).
