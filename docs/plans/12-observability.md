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
| OBS-006 | Metrics for remote servers | DC | 🟡 | Proven in part by `just e2e two_node_agent_metrics` PASS, 29 checks in 482s (2026-12-12): the agent binary run against node B's daemon pushes host and container readings that `GET /servers/{id}/metrics` answers with `source: "agent"` within 60 seconds, and the panel stopped for 310s loses no reading. Not marked done yet: the step stays open on OBS-007 (the container install), so this feature remains yellow until that run exists. | P12.S01 |
| OBS-007 | Metrics agent install on a server | DC | 🟡 | Implemented in the commit of P12.S01 on 2026-12-07: `POST /servers/{id}/agent/install`, `/agent/upgrade` and `DELETE /servers/{id}/agent?confirm=true` go through `ServerContext` to `install`, `upgrade` and `remove` (`core/crates/oxploy-infra/src/server/agent.rs`), which pull the image (`OXPLOY_AGENT_IMAGE`, else `ghcr.io/oxploy/agent:latest`, built by `core/crates/oxploy-agent/Dockerfile`), start `oxploy-agent` with the Docker socket read-only and a named buffer volume, replace an agent that is there, and remove it with its volume; the pull-model `POST /servers/{id}/setup-monitoring` is removed. Not yet verified: the container install itself (2026-12-12) — the scenario runs the agent binary against node B's daemon, as the harness has no agent image on node B and no panel address node B can reach; `POST /servers/{id}/agent/install` through `ServerContext` still needs that run. | P12.S01 |
| OBS-008 | Agent token management | D | 🟡 | Proven in part by `just e2e two_node_agent_metrics` PASS (2026-12-12): `POST /servers/{id}/agent/token/rotate` answers the token once (`oag_…`), the agent's log holds no token, and after `POST /servers/{id}/agent/token/revoke` a push with that token gets 401. Not marked done yet: the step stays open on OBS-007 (the container install, which also issues the token), so this feature remains yellow until that run exists. | P12.S01 |
| OBS-009 | Per-container metrics history | DC | ✅ | `just e2e container_metrics_history` PASS, 29 checks in 150s (2026-12-12): readings posted to `POST /agent/servers/{id}/metrics` for one container of node B are answered oldest first by `GET /servers/{id}/containers/{id}/metrics` and listed by `GET /servers/{id}/containers/metrics`; they survive the container stopping and starting and the panel being killed and restarted; a soak of 5000 readings leaves `{data_dir}/metrics-history` at or under the 17,753,096-byte cap. | — |
| OBS-010 | Fleet-wide metrics | C | ✅ | `just e2e container_metrics_history` PASS (2026-12-12): in the same run `GET /monitoring/fleet` answers the remote server's row with `source: "agent"`, `reporting: true` and its pushed CPU figure, beside the totals the endpoint computes over the reporting servers. | — |
| OBS-011 | Access logs and request tracking | D | ✅ | `core/crates/oxploy-api/src/routers/monitoring.rs:241`; `POST /settings/requests/toggle` | — |
| OBS-012 | Log retention and cleanup | D | ✅ | `GET /settings/log-cleanup` | — |
| OBS-013 | Prometheus endpoint for Oxploy | O | ✅ | `just e2e panel_metrics` PASS, 19 checks in 44s on CI run 49331825858 (2026-12-14): `GET /metrics` without a token is 401; signed in it answers `oxploy_job_queue_depth` and `oxploy_http_requests_total`, the depth rises while a deploy job is queued, and `oxploy_jobs` counts the deploy job afterwards. | — |
| OBS-014 | Log drain: Axiom | C | 🟡 | Implemented in the commit of P12.S04 on 2026-12-07: `oxploy-log-drain` (`core/crates/oxploy-infra/src/server/log_drain.rs`), a managed Fluent Bit container per server on the host network listening on `127.0.0.1:24224`, is started from `PUT /servers/{id}/log-drain` with a generated config whose `http` output sends to `/v1/ingest/{dataset}` of Axiom, the API token kept `enc:`-encrypted in the `logDrain` column of `server` and given to the container as its environment, never written to a file or an answer. Not yet verified: that is the final pass (D-21). | P12.S04 |
| OBS-015 | Log drain: New Relic | C | 🟡 | Implemented in the commit of P12.S04 on 2026-12-07: the same container with an `nrlogs` output whose `license_key` and `base_uri` come from its environment (`log_drain::generate`), `base_uri` defaulting to `https://log-api.newrelic.com/log/v1`, saved and started as Axiom is. Not yet verified: that is the final pass (D-21). | P12.S04 |
| OBS-016 | Log drain: CloudWatch | C | 🟡 | Implemented in the commit of P12.S04 on 2026-12-07: the same container with a `cloudwatch_logs` output (`region`, `log_group_name`, `log_stream_prefix`, `auto_create_group`, an optional `endpoint`), its access key id and secret access key `enc:`-encrypted on the row and passed as `AWS_ACCESS_KEY_ID` and `AWS_SECRET_ACCESS_KEY`; unlike Coolify, which uses the `awslogs` driver of Docker, this is a generated Fluent Bit config, as the Do text asks. Not yet verified: that is the final pass (D-21). | P12.S04 |
| OBS-017 | Log drain: custom Fluent Bit config | C | 🟡 | Implemented in the commit of P12.S04 on 2026-12-07: a custom config and its parsers file are taken only if `check_custom` (a translation of Coolify `ValidFluentBitConfig`) allows them: the classic sections, plugins named literally and none of `lua`, `wasm`, `exec`, `exec_wasi` and `file`; a service of a compose file with the label `com.oxploy.log-drain=true` is given the `fluentd` logging block when its compose deploys (`add_log_drain_to_compose`), and `PUT` with `kind: none` or `DELETE /servers/{id}/log-drain?confirm=true` removes the container. The label is honoured by the deploy of a compose alone: an application or a database gets no logging block, and nothing checks a config against the Fluent Bit image. Not yet verified: that is the final pass (D-21). | P12.S04 |
| OBS-018 | Telemetry providers: create, test, deploy, remove | D | 🟡 | Implemented in the commit of P12.S05 on 2026-12-07: `telemetry_provider` (`m20261207_000012_create_telemetry_provider.rs`) holds a provider of an organization of one of ten kinds (`otlp`, `loki`, `prometheus_remote_write`, `new_relic`, `influxdb`, `datadog`, `aws_cloudwatch`, `splunk_hec`, `elasticsearch`, `betterstack`; `core/crates/oxploy-infra/src/server/telemetry.rs`) with its keys `enc:`-encrypted, `telemetryProviderIds` on `server` names those a server sends to, and the eleven operations are `POST` and `GET /telemetry/providers`, `GET`, `PATCH` and `DELETE /telemetry/providers/{id}`, `POST /telemetry/providers/test`, `POST /telemetry/providers/{id}/test`, `GET /telemetry/providers/servers`, `PUT` and `DELETE /servers/{id}/telemetry`, and `GET /telemetry/providers/types` (`core/crates/oxploy-api/src/routers/telemetry_provider.rs`). A server sends from one `oxploy-telemetry` container, an OpenTelemetry Collector started from a generated config (`OXPLOY_OTEL_COLLECTOR_IMAGE` names the image) that reads the host and the containers and tails what they wrote, listening on no port. Not done yet: the connection test of `aws_cloudwatch` answers 501, since it needs a request signed with Signature V4; the permissions are those of `server`, since a resource type of its own would change the `rbac_matrix` snapshot; and `aws_cloudwatch` takes logs alone, since the collector has no exporter for CloudWatch metrics. Not yet verified: that is the final pass (D-21). | P12.S05 |
| OBS-019 | Traffic analytics with GeoIP (data) | C | ✅ | `cargo test -p oxploy-monitoring traffic_` 6/6 and `cargo test -p oxploy-jobs traffic_` 2 DB tests on real Postgres (2026-12-14): generated Traefik lines roll up per hour and day with the right totals, the default mode stores only the keyed hash (no row names the address or query), an upsert adds a second read of one hour, a day folds once, and prune deletes hourly rows past 30 days and daily past 365. The DB tests found and fixed an ambiguous `requests` column in the upsert ON CONFLICT. | — |
| OBS-020 | Overview: services, backups, domains | D | ✅ | `just e2e panel_metrics` PASS on CI run 49331825858 (2026-12-14): `GET /overview/services` answers the deployed application by name, and `/overview/backups` and `/overview/domains` answer 200 in the same run. | — |
| OBS-021 | Scheduled tasks on containers or hosts | DC | ✅ | `core/crates/oxploy-api/src/routers/schedule.rs:324` | — |
| OBS-022 | Schedule run history | DC | ✅ | `just e2e schedule_history` PASS, 12 checks in 28s on CI run 49331825858 (2026-12-14): a local-server schedule on a per-second cron leaves rows at `GET /schedules/{id}/executions` with its output and exit code 0, output kept within the limit. | — |
| OBS-023 | Per-app health monitor with history and auto-restart | TY | 🟡 | Implemented in the commit of P12.S07 on 2026-12-08: every 15 seconds `AppHealthMonitor` (`core/crates/oxploy-jobs/src/app_health.rs`) checks each application that has a row in `application_health_monitor` (`m20261208_000001_add_application_health_monitor.rs`) and whose `interval_secs` have passed, asking the endpoint its own `health_check_*` columns describe, or its command, by running the probe `generate_health_check` makes inside a running container of the application through the `ServerContext` of its server, since the panel cannot reach the port of a container on another host (D-05); each check is a row of `application_health_result` (`healthy`, `unhealthy`, or `unknown`, which counts for nothing: a container that is missing, starting or without `curl` and `wget`), an application keeping its newest 1000, and after `failure_threshold` failures in a row it is restarted (its containers on Standalone, a forced rolling update of its service on Swarm) and the `app_unhealthy` event is sent (`appUnhealthy` on `notification`), at most `max_restarts` times while it keeps failing, when the monitor stops and tells the channels once, the counts kept in the row of the policy so a panel started again does not forget them. `PUT` and `GET /applications/{id}/health-monitor` save and answer the policy and the counts, `GET /applications/{id}/health-monitor/results` lists the checks and `DELETE /applications/{id}/health-monitor?confirm=true` forgets them (`core/crates/oxploy-api/src/routers/app_health.rs`). Not done yet: on a Swarm of several nodes an application whose task runs on a node the panel does not reach is `unknown` and never restarted, and no page edits a policy or lists the checks. Not yet verified: that is the final pass (D-21). | P12.S07 |
| OBS-024 | CPU of the panel host measured, not averaged since boot | O | ✅ | `cargo test -p oxploy-monitoring collect_host` PASS (2026-12-14): `collect_host_rises_under_a_load_and_falls_after_it` busy-loops all cores between two readings and sees `cpu_percent` rise by more than 15 points then fall back after the load stops, proving the two-sample measurement rather than the average since boot. | — |
| OBS-025 | Traffic analytics for a Caddy server | C | 🟡 | Implemented in the commit of P12.S09 on 2026-12-08: `access_log` on `ProxyAppRoutes` (`core/crates/oxploy-proxy/src/lib.rs`) says whether the server counts its access log, read from `server_traffic` where the routes are built (`access_log_on`, `core/crates/oxploy-jobs/src/proxy_routes.rs`), and the renderer of Caddy writes a `log` directive with `output file /etc/caddy/access.log`, which is `{data_dir}/caddy/access.log` on the host, in every site of such a server, the redirect and `404` sites included (`log_directive`, `core/crates/oxploy-caddy/src/routes.rs`), as JSON through `format filter { wrap json }`, which leaves the headers of the request out as the `accessLog` block of Traefik does. `PUT /servers/{id}/traffic` no longer answers `422` for Caddy: it writes every site file again with or without the directive through `write_all` of the reconcile (`set_site_logs`), has Caddy reload through its admin API (`reload_proxy`) and counts from the end of the log, and where Caddy refuses the files they are written back as they were; the collector reads that file for a Caddy server with `TrafficEvent::from_caddy_line` (`request.host`, `request.uri`, `status`, `size`, `duration`, `client_ip`, and `bytes_read` for the bytes of the request). A server switched to Traefik while its analytics are on gets its `accessLog` block since P12.S13 (OBS-029). Not yet verified: that is the final pass (D-21). | P12.S09 |
| OBS-026 | The access log toggle makes Traefik write the log | D | ✅ | `just e2e access_log_toggle` PASS, 28 checks on CI run 49357192371 (2026-12-14, Traefik): `POST /settings/requests/toggle` writes the `accessLog` block and restarts Traefik, a request then shows in `GET /monitoring/access-logs`, turning it off takes the block out and the next request is not logged, the switch refuses 409 while the host analytics count the log, and turning those off with the switch on leaves the block in. | — |
| OBS-027 | Visitor address behind a CDN or reverse proxy | C | ✅ | `cargo test -p oxploy-monitoring traffic_` PASS (2026-12-14): a line whose peer is a trusted proxy with a forged address in front of the client in `Request_X-Forwarded-For` resolves to the client (read from the end of the header), and the same header from any other peer is ignored (the peer is the visitor). The tests found and fixed two defects in `TrustedProxy::contains` (IPv4 mask applied in 128-bit space, so every IPv4 matched) and `client_of` (no header returned None instead of the peer). | — |
| OBS-028 | CPU of a container of the panel host measured, not averaged since its start | O | ✅ | `just e2e container_cpu_usage` PASS, 13 checks in 86s on CI run 49331825858 (2026-12-14): through `GET /swarm/apps/{service}/stats` (the `collect_one` two-sample path) an idle nginx container reads next to nothing, a container busy-looping one core reads at least 50% during the load, and under 20% again after it stops. | — |
| OBS-029 | Traffic analytics follow a switch of proxy | C | ✅ | `just e2e proxy_switch_traffic` on CI run 49449729807 (2026-12-15): generated closed-hour Traefik lines are counted before the switch (`/series-a` = 3) and generated Caddy lines after it (`/series-b` = 2) in `GET /applications/{id}/traffic`; the switch writes the new proxy's access log before its container starts and counts from its end. | — |
| OBS-030 | Access log pages and switch for a host that routes through Caddy | O | 🟡 | Implemented in the commit of P12.S14 on 2026-12-08: where the host of the panel routes through Caddy, `GET /monitoring/access-logs`, its `summary` and `GET /settings/stats-logs` read `{data_dir}/caddy/access.log` through `access_log_entries` (`core/crates/oxploy-api/src/routers/monitoring.rs`), each line an entry made from `TrafficEvent::from_caddy_line` (`parse_caddy_access_logs`, `core/crates/oxploy-monitoring/src/access_log.rs`), and `POST /settings/requests/toggle` no longer answers `422` there: it writes every site again with or without the `log` directive through `set_site_logs`, has Caddy read them again, and where Caddy refuses them writes them back as they were and keeps the switch as it was. The switch is kept in `server_traffic.request_log_on`, which `access_log_on` (`core/crates/oxploy-jobs/src/proxy_routes.rs`) reads together with the analytics, so the sites a reconcile or a switch of proxy writes keep the directive while it is on, and turning the analytics of the host off with the switch on takes nothing out (`set_access_log`); `GET /settings/requests/active` answers `enabled` for Caddy from what is saved, and its pages show requests only where the sites of Caddy log. A switch from Caddy to Traefik with the switch of the request log on puts the `accessLog` block in since P12.S18 (OBS-034). Not yet verified: that is the final pass (D-21). | P12.S14 |
| OBS-031 | Trusted proxies for a Caddy server | O | 🟡 | Implemented in the commit of P12.S15 on 2026-12-08: `set_trusted_proxies` (`core/crates/oxploy-jobs/src/traffic.rs`) takes the proxy of the server and, where it routes through Caddy, writes the proxies as `trusted_proxies static ...` into the `servers` block of the global options of `{data_dir}/caddy/Caddyfile` through `oxploy_caddy::with_trusted_proxies` (`core/crates/oxploy-caddy/src/lib.rs`), which replaces what the directive named, makes the block where there is none and takes out an emptied list only where it names what Oxploy wrote last. `PUT /servers/{id}/traffic` no longer answers `422` for them: it writes them, has Caddy read its Caddyfile again through `caddy reload`, and where Caddy does not take it writes the Caddyfile back as it was, saves nothing and answers an error. The trusted proxies follow a switch of proxy since P12.S19 (OBS-035). Not yet verified: that is the final pass (D-21). | P12.S15 |
| OBS-032 | The hour of a switch of proxy is counted for the old proxy | O | 🟡 | Implemented in the commit of P12.S16 on 2026-12-08: `POST /servers/{id}/proxy` (`switch_server_proxy`, `core/crates/oxploy-api/src/routers/server.rs`) calls `keep_left_log` (`core/crates/oxploy-jobs/src/traffic.rs`) in the transaction that stores the choice and before `keep_switch` moves the offset, which keeps, where the analytics of the server are on, the proxy it leaves, the offset stored for its log and the hour of the switch in `server_traffic.left_logs` (`m20261208_000004_add_server_traffic_left_logs.rs`), a switch to `none` included. The collector reads each kept log once its hour has closed, from that offset to where the next of its proxy is counted from, so that a switch back within the hour counts no line twice, and writes what it counted and takes the log out in one transaction; it reaches a server routing through `none` for a kept log alone, and turning the analytics off or on with `PUT /servers/{id}/traffic` forgets the kept logs. Until the hour has closed, the lines of a switch are in no row. Not yet verified: that is the final pass (D-21). | P12.S16 |
| OBS-033 | No block is left in `traefik.yml` when a server leaves Traefik | O | 🟡 | Implemented in the commit of P12.S17 on 2026-12-08: `follow_switch` (`core/crates/oxploy-jobs/src/traffic.rs`) takes the proxy a server leaves, and where that is Traefik, `access_log_added` is set and the switch of the request log is off, it takes the block Oxploy wrote out of `traefik.yml` through `set_access_log` before the Traefik container goes, with the analytics on or off, and `keep_switch` stores that the block is gone with the choice; `POST /servers/{id}/proxy` reaches the server for that alone where the analytics are off (`takes_out_access_log`), refuses the switch where the block cannot be taken out, and a server that comes back to Traefik with its analytics on gets the block again as before. `PUT /servers/{id}/traffic` on a Caddy server leaves `access_log_added` as it was saved, since it writes only the sites: the flag keeps saying what is in `traefik.yml`, so the toggle takes out the block Oxploy wrote and leaves one the admin configured. The switch of the request log on a host that routes through Caddy keeps that flag and takes the block out where it is turned off there since P12.S21 (OBS-037). Not yet verified: that is the final pass (D-21). | P12.S17 |
| OBS-034 | The request log follows a switch from Caddy to Traefik | O | 🟡 | Implemented in the commit of P12.S18 on 2026-12-08: `follow_switch` (`core/crates/oxploy-jobs/src/traffic.rs`) puts the `accessLog` block into the `traefik.yml` of a server that switches to Traefik where the switch of the request log keeps the log in, with the analytics on or off, after the first config of Traefik where the server never had one and before the container the switch starts reads it, and `keep_switch` stores `access_log_added` with the choice, so `POST /servers/{id}/proxy` refuses the switch where the block cannot be written. Where only the switch is on nothing is counted: no offset is read or moved, so the pages of the host are fed by Traefik and `GET /settings/requests/active` answers `enabled` true. Not yet verified: that is the final pass (D-21). | P12.S18 |
| OBS-035 | Trusted proxies follow a switch of proxy | O | 🟡 | Implemented in the commit of P12.S19 on 2026-12-08: `follow_switch` (`core/crates/oxploy-jobs/src/traffic.rs`) writes the trusted proxies a server names into the configuration of the proxy it switches to through `set_trusted_proxies`, the `servers` block of its Caddyfile or the `forwardedHeaders.trustedIPs` of its `traefik.yml`, after the first config of that proxy where the server never had one and before the container the switch starts reads it, with the analytics on or off; `POST /servers/{id}/proxy` reaches the server for that alone (`writes_trusted_proxies`) and refuses the switch where they cannot be written. Since P12.S23 what the new proxy names is kept (OBS-039), and a list Oxploy wrote into its configuration that the server names no more is taken out. Not yet verified: that is the final pass (D-21). | P12.S19 |
| OBS-036 | A failed start of Traefik after its trusted proxies were written is reported | O | 🟡 | Implemented in the commit of P12.S20 on 2026-12-08: `update_server` (`core/crates/oxploy-api/src/routers/traffic.rs`) keeps what came of the start after `forwardedHeaders.trustedIPs` was written where the access log changed in the same `PUT`: a failed one puts into `warning` that the trusted proxies are saved and Traefik takes `X-Forwarded-For` from them when it next starts, and `proxy_restarted` answers `false`. Where that start succeeds after the one for the access log failed, it answers `true` and the warning of the failed one is not given, since Traefik then read all that was written; a start that finds no container answers `false` without a warning, as before. Not yet verified: that is the final pass (D-21). | P12.S20 |
| OBS-037 | The switch of the request log on a Caddy host says of `traefik.yml` what is true | O | 🟡 | Implemented in the commit of P12.S21 on 2026-12-08: on a host that routes through Caddy, `toggle_requests` (`core/crates/oxploy-api/src/routers/settings.rs`) keeps `access_log_added` as it was saved, since `set_site_logs` writes the sites and not `traefik.yml`, and where the switch is turned off there and the flag says a block of Oxploy's is in that file, it takes the block out through `set_access_log` once Caddy took its sites again, as the toggle does under Traefik, and stores that it is gone; no Traefik is started again, since none runs there. A `traefik.yml` that is not there, or holds no block, clears the flag, and where the block cannot be taken out the switch is off all the same and `warning` says so. Not yet verified: that is the final pass (D-21). | P12.S21 |
| OBS-038 | Traffic analytics turn off on a server that routes through none | O | ✅ | `cargo test -p oxploy-api traffic_none` PASS on real Postgres (2026-12-14): on a local host routing through `none` with analytics on and never a Traefik, `PUT /servers/local/traffic` with `enabled:false`, an `ip_mode` and an emptied trusted list answers 200 with `enabled:false`, `proxy_restarted:null` and the rest saved (a GET confirms); turning them on there stays 422. | — |
| OBS-039 | No trusted proxies are left in the configuration of a proxy the server left | O | 🟡 | Implemented in the commit of P12.S23 on 2026-12-08: `server_traffic.trusted_proxies_written` (`m20261208_000005_add_server_traffic_trusted_proxies_written.rs`) keeps, for each proxy that was told a list, what its configuration names as Oxploy wrote it last (`WrittenProxies`, `core/crates/oxploy-jobs/src/traffic.rs`), written by `PUT /servers/{id}/traffic` for the proxy the server routes through and by `keep_switch` for the one it switches to, and `follow_switch` takes that list out of the configuration of the new proxy through `set_trusted_proxies` where the server names none, as the `PUT` does for an emptied list, before the container the switch starts reads it; `POST /servers/{id}/proxy` reaches the server for that alone (`writes_trusted_proxies`) and refuses the switch where the list cannot be taken out. Where nothing is kept for a proxy yet, the `PUT` takes out what is saved, as it did before; a list Oxploy wrote before this step into the configuration of the other proxy is not known, and stays. Not yet verified: that is the final pass (D-21). | P12.S23 |
| OBS-040 | An emptied list of trusted proxies, sent again, reaches the proxy | O | 🟡 | Implemented in the commit of P12.S24 on 2026-12-08: `update_server` (`core/crates/oxploy-api/src/routers/traffic.rs`) writes the trusted proxies into the configuration of the proxy the server routes through where the body sends an emptied list that equals what is saved and `server_traffic.trusted_proxies_written` says that configuration names a list (`WrittenProxies::in_config`, `core/crates/oxploy-jobs/src/traffic.rs`), as it does for a list that changed: the list is taken out through `set_trusted_proxies`, the proxy is made to read its configuration again, and nothing is kept for that proxy, so that `PUT` answers no warning and the next one reaches the server for nothing. Where the server could not be reached as the list was emptied, the `PUT` keeps what the configuration of that proxy names, where nothing was kept for it yet what would have been taken out, so that the `PUT` sent again, and a switch back to that proxy, find it. Not yet verified: that is the final pass (D-21). | P12.S24 |
| OBS-041 | The warning of a failed start after an emptied list says which proxies Traefik takes `X-Forwarded-For` from until it starts again | O | 🟡 | Implemented in the commit of P12.S25 on 2026-12-08: where `update_server` (`core/crates/oxploy-api/src/routers/traffic.rs`) takes an emptied list out of `traefik.yml` and the start of Traefik fails, `warning` says that no proxy is trusted now, but Traefik could not be started again and keeps taking `X-Forwarded-For` from those named before until it starts again, and `proxy_restarted` answers `false`; after a list that is not empty it keeps saying that Traefik takes them from it when it next starts. Not yet verified: that is the final pass (D-21). | P12.S25 |
| OBS-042 | No warning of a failed start is left where the start after the trusted proxies succeeds | O | 🟡 | Implemented in the commit of P12.S26 on 2026-12-08: `update_server` (`core/crates/oxploy-api/src/routers/traffic.rs`) forgets the warning of a start that failed after the access log was written where the start that follows the trusted proxies restarts the proxy, so that the `PUT` answers `proxy_restarted` `true` and no warning; where that start fails too, both warnings are answered, and where it finds no container the first one stands. Not yet verified: that is the final pass (D-21). | P12.S26 |

## Steps

### P12.S01 — Oxploy agent for metrics
- **Features:** OBS-006, OBS-007, OBS-008
- **Depends on:** P03.S01
- **Refs:** `ref/dokploy/apps/monitoring`, `ref/coolify/app/Actions/Server/StartSentinel.php`, `ref/coolify/app/Jobs/CheckAndStartSentinelJob.php`, `ref/temps/crates/temps-node-agent`
- **Do:** Per [D-04](../decisions.md#locked-decisions), build `oxploy-agent`: a small static Rust binary and container that samples host and container metrics, buffers locally and pushes them to the panel over HTTPS with a per-server token. A push design works through NAT and needs no open port. Install, upgrade and remove through `ServerContext`. The agent is optional: every other feature works without it. Komodo's and Pier's agent code is copyleft and is not used. A draft of the token endpoint is on `implementation` (P00.S07). Partly verified, 2026-12-12: `just e2e two_node_agent_metrics` PASS (29 checks, 482s) proves the agent push and the token revoke; OBS-007's container install is not yet proven, so OBS-006 and OBS-008 stay yellow and this step stays open (see its row).
- **Acceptance:** With the agent on node B, its CPU and memory appear within 60 seconds. Stopping the panel for 5 minutes loses no samples, within the buffer limit. A revoked token gets 401.
- **Verify:** `just e2e two_node_agent_metrics`
- **Size:** L
- **Implemented:** 2026-12-07. Verification is deferred to the final pass (D-21). Check first that the `two_node_agent_metrics` scenario, not written yet, builds the agent image from `core/crates/oxploy-agent/Dockerfile` and names it in `OXPLOY_AGENT_IMAGE`, then that the CPU and memory of node B reach `GET /servers/{id}/metrics` within 60 seconds, that five minutes without the panel lose no sample, and that a revoked token gets 401. Partially verified 2026-12-12: the agent push and token revoke are proven; OBS-007's container install remains, so OBS-006 and OBS-008 stay yellow.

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
- **Features:** OBS-014, OBS-015, OBS-016, OBS-017
- **Depends on:** P03.S04
- **Refs:** `ref/coolify/app/Actions/Server/StartLogDrain.php`, `ref/coolify/app/Actions/Server/StopLogDrain.php`
- **Do:** Run a managed Fluent Bit container per server, generating config for Axiom, New Relic, CloudWatch and a custom config. Encrypt keys at rest. Add a per-resource enable toggle using labels.
- **Acceptance:** Logs reach a fake HTTP sink for each generated config. Disabling removes the container. Keys never appear in logs.
- **Verify:** `just e2e log_drains`
- **Size:** M
- **Implemented:** 2026-12-07. Verification is deferred to the final pass (D-21). Not done yet: the label `com.oxploy.log-drain=true` is honoured by the deploy of a compose alone, so an application or a database gets no logging block, and no page edits the settings. Check first that the `log_drains` scenario, not written yet, saves each of the four kinds to a server that reaches a fake HTTP sink (`OXPLOY_FLUENT_BIT_IMAGE` names the image, `cloudwatch.endpoint` the sink of CloudWatch), that a container of a service that opted in reaches it and one that did not stays out, that `kind: none` removes the container, and that no key is in the log of the panel or of a drain that stops at once.

### P12.S05 — Telemetry providers
- **Features:** OBS-018
- **Depends on:** P12.S04
- **Refs:** `ref/dokploy/apps/dokploy/server/api/routers/telemetry-provider.ts`
- **Do:** Add the provider table and the 11 operations: CRUD, test connection before and after saving, per-server status, deploy, remove, and list types. Deploy an OpenTelemetry Collector container per server.
- **Acceptance:** A collector deployed on a server forwards metrics to a fake OTLP endpoint.
- **Verify:** `just e2e telemetry_provider`
- **Size:** M
- **Implemented:** 2026-12-07. Verification is deferred to the final pass (D-21). Check first that the `telemetry_provider` scenario, not written yet, starts a collector from an `otlp` provider whose endpoint is a fake OTLP sink and sees a `POST` on its `/v1/metrics`; the generated config (`telemetry::generate`) has never been run through a collector, so `validate` it for each kind before anything else, then that no key is in the log of the panel or of a collector that stops at once.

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
- **Do:** Poll each app's health endpoint from the panel. Store results with a retention limit. After a configurable number of failures, restart the app and raise an alert, with a limit so it cannot restart forever.
- **Acceptance:** A failing app restarts once per policy, then stops and alerts at the limit. Results are listed through the API.
- **Verify:** `just e2e app_health_monitor`
- **Size:** M
- **Implemented:** 2026-12-08. Verification is deferred to the final pass (D-21). Check first that the `app_health_monitor` scenario, not written yet, deploys on Standalone an application with curl in its image whose path fails, saves `failure_threshold: 2, max_restarts: 1`, and reads one check with `restarted: true` and one `app_unhealthy` message, then a check with `limit_reached: true` and the message of the limit, and no second restart.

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
- **Do:** Render a `log` directive with `output file` and `format json` in each site of a Caddy server whose traffic analytics are on, read its lines from `{data_dir}/caddy/access.log` (Caddy names its fields `request.host`, `request.uri`, `status`, `size`, `duration` and `client_ip`), and make `PUT /servers/{id}/traffic` turn it on and off with a reload where it answers `422` now.
- **Acceptance:** Traffic to an application on a Caddy server shows in `GET /applications/{id}/traffic`.
- **Verify:** `cargo test -p oxploy-monitoring traffic_`
- **Size:** M
- **Implemented:** 2026-12-08. Verification is deferred to the final pass (D-21). Check first that Caddy 2.8 or later takes a site file with the `log` directive as written, then that a request to an application on a Caddy server reaches `GET /applications/{id}/traffic` once its hour has closed.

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
- **Do:** Where the host of the panel routes through Caddy, make `GET /monitoring/access-logs`, its `summary` and `GET /settings/stats-logs` read `{data_dir}/caddy/access.log` and turn its lines into entries as `TrafficEvent::from_caddy_line` reads them, and make `POST /settings/requests/toggle` turn the `log` directive on and off in each site through `set_site_logs` instead of answering `422`.
- **Acceptance:** On a host that routes through Caddy, after the toggle a request to an application shows in `GET /monitoring/access-logs`.
- **Verify:** `just e2e access_log_toggle`
- **Size:** S
- **Implemented:** 2026-12-08. Verification is deferred to the final pass (D-21). Check first that the `access_log_toggle` scenario, not written yet, on a host that routes through Caddy turns the switch on, waits for Caddy to read its sites again, sends a request to an application and finds it in `GET /monitoring/access-logs` and `GET /settings/stats-logs`, then that a reconcile and turning the traffic analytics of the host off keep the `log` directive while the switch is on, that turning the switch off takes it out, and that the switch is refused with `409` while the analytics are on.

### P12.S15 — Trusted proxies for a Caddy server
- **Features:** OBS-031
- **Depends on:** P12.S09, P12.S11
- **Do:** Write the `trusted_proxies` a server names into the global options of its Caddyfile (`servers { trusted_proxies static ... }`), with a reload, where it routes through Caddy, as `set_trusted_proxies` does for `traefik.yml`, so that Caddy resolves `client_ip` from `X-Forwarded-For` there, and make `PUT /servers/{id}/traffic` stop answering `422` for them.
- **Acceptance:** On a Caddy server, behind a trusted proxy the visitor is the client's address, and from anywhere else the header is ignored.
- **Verify:** `just e2e traffic_trusted_proxies`
- **Size:** S
- **Implemented:** 2026-12-08. Verification is deferred to the final pass (D-21). Check first that the `traffic_trusted_proxies` scenario, not written yet, on a Caddy server names a proxy, sends a request with `X-Forwarded-For` from behind it and finds the client's address in `GET /applications/{id}/traffic`, then sends one from any other peer with the same header and finds that peer, and that Caddy takes the `servers { trusted_proxies static ... }` block as written into the global options of its Caddyfile from a reload.

### P12.S16 — The hour of a switch of proxy is counted for the old proxy
- **Features:** OBS-032
- **Depends on:** P12.S13
- **Do:** When a server whose traffic analytics are on changes its proxy, keep where the log of the old proxy was left, and have the collector read that log once more when the hour of the switch has closed and write what it counted, before it forgets it. Until then the lines of that hour are lost.
- **Acceptance:** Requests sent in the hour of a switch show in `GET /applications/{id}/traffic` once that hour has closed, those the old proxy logged as those the new one did.
- **Verify:** `just e2e proxy_switch_traffic`
- **Size:** S
- **Implemented:** 2026-12-08. Verification is deferred to the final pass (D-21). Check first that the `proxy_switch_traffic` scenario, not written yet, turns the analytics of a server on, sends requests to an application, switches its proxy and sends more, then finds in `GET /applications/{id}/traffic`, for the hour of the switch once it has closed, both what the old proxy logged before the switch and what the new one logged after, and that a switch back within that hour counts nothing twice.

### P12.S17 — No block is left in `traefik.yml` when a server leaves Traefik
- **Features:** OBS-033
- **Depends on:** P12.S13
- **Do:** Make `PUT /servers/{id}/traffic` keep `access_log_added` for what is in the `traefik.yml` of a server when it turns analytics off on a Caddy server, and make a switch of proxy take the block Oxploy wrote out of `traefik.yml` where the server leaves Traefik and the switch of the request log is off, so that no Traefik logs a file nobody counts and the toggle never calls one the admin configured.
- **Acceptance:** After analytics were turned off on Caddy, a switch back to Traefik finds no `accessLog` block in `traefik.yml`, and `POST /settings/requests/toggle` turns the log on and off again.
- **Verify:** `just e2e proxy_switch_traffic`
- **Size:** S
- **Implemented:** 2026-12-08. Verification is deferred to the final pass (D-21). Check first that the `proxy_switch_traffic` scenario, not written yet, turns the analytics of a host on under Traefik, switches to Caddy and finds no `accessLog` block in its `traefik.yml`, then that after turning them off there and switching back to Traefik the file still has none and `POST /settings/requests/toggle` turns the log on and off, and that a switch to `none` with the analytics on takes the block out while the hour of the switch is still counted.

### P12.S18 — The request log follows a switch from Caddy to Traefik
- **Features:** OBS-034
- **Depends on:** P12.S13, P12.S14
- **Do:** Make `follow_switch` put the `accessLog` block into the `traefik.yml` a switch to Traefik writes where the switch of the request log of the host is on, though its traffic analytics are off, as it does where they are on, so that the Requests and Access Logs pages keep their entries across the switch.
- **Acceptance:** On a host that routes through Caddy with the switch of the request log on and the analytics off, a switch to Traefik leaves `GET /settings/requests/active` answering `enabled` true, and a request to an application shows in `GET /monitoring/access-logs`.
- **Verify:** `just e2e proxy_switch_traffic`
- **Size:** S
- **Implemented:** 2026-12-08. Verification is deferred to the final pass (D-21). Check first that the `proxy_switch_traffic` scenario, not written yet, turns the switch of the request log of a host on under Caddy with its analytics off, switches to Traefik and finds `GET /settings/requests/active` answering `enabled` true, the `accessLog` block in its `traefik.yml` and a request to an application in `GET /monitoring/access-logs`, and that none of it is counted into `GET /applications/{id}/traffic`.

### P12.S19 — Trusted proxies follow a switch of proxy
- **Features:** OBS-035
- **Depends on:** P12.S15, P12.S13
- **Do:** When a server that names trusted proxies changes its proxy, write them into the configuration of the new one, the `servers` block of its Caddyfile or the `forwardedHeaders.trustedIPs` of its `traefik.yml`, before its container starts, as the access log follows the switch.
- **Acceptance:** After a switch with proxies named, behind a trusted proxy the visitor is the client's address on the new proxy, and `GET /servers/{id}/traffic` names the same proxies before and after.
- **Verify:** `just e2e proxy_switch_traffic`
- **Size:** S
- **Implemented:** 2026-12-08. Verification is deferred to the final pass (D-21). Check first that the `proxy_switch_traffic` scenario, not written yet, names trusted proxies on a server, switches to the other proxy and finds them in the `servers` block of its Caddyfile or the `forwardedHeaders.trustedIPs` of its `traefik.yml`, `GET /servers/{id}/traffic` naming the same proxies before and after, and a request from behind a trusted proxy counted with the client's address.

### P12.S20 — A failed start of Traefik after its trusted proxies were written is reported
- **Features:** OBS-036
- **Depends on:** P12.S11
- **Do:** In `PUT /servers/{id}/traffic`, where the access log and the trusted proxies both change, keep what came of the start of Traefik after the proxies were written: a failed one is a `warning`, and `proxy_restarted` answers `false`.
- **Acceptance:** A `PUT` that turns the access log on and names proxies on a server whose Traefik cannot be started answers `proxy_restarted` false, with a warning that says the trusted proxies were saved.
- **Verify:** `just e2e traffic_trusted_proxies`
- **Size:** S
- **Implemented:** 2026-12-08. Verification is deferred to the final pass (D-21). Check first that the `traffic_trusted_proxies` scenario, not written yet, makes the start of Traefik fail with an error from the daemon and not by taking its container away, since a container that is not there answers `proxy_restarted` false without a warning, then sends one `PUT /servers/{id}/traffic` that turns the access log on and names proxies and finds `proxy_restarted` false and a warning that says the trusted proxies were saved.

### P12.S21 — The switch of the request log on a Caddy host says of `traefik.yml` what is true
- **Features:** OBS-037
- **Depends on:** P12.S14, P12.S17
- **Do:** In `POST /settings/requests/toggle` on a host that routes through Caddy, keep `access_log_added` as it was saved, since `set_site_logs` writes the sites and not `traefik.yml`, and where the switch is turned off there and a block of Oxploy's is in `traefik.yml`, take it out as the toggle does under Traefik, since nothing keeps that log in from then on.
- **Acceptance:** On a host that routes through Caddy, after the switch of the request log is turned off `traefik.yml` holds no `accessLog` block of Oxploy's, and after a switch to Traefik the toggle turns the log on and off.
- **Verify:** `just e2e access_log_toggle`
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
- **Do:** Keep in `server_traffic` which trusted proxies Oxploy wrote into the configuration of each proxy, written by `PUT /servers/{id}/traffic` and by a switch, and make `follow_switch` take that list out of the configuration of the new proxy through `set_trusted_proxies` where the server names none now, as the `PUT` does for an emptied list, so that a proxy the server comes back to takes `X-Forwarded-For` from what is saved and from nothing else.
- **Acceptance:** After a list was emptied under one proxy, a switch to the other finds its configuration naming no trusted proxies, and a request from the proxy that was taken out is counted with the proxy's own address, whatever its `X-Forwarded-For` says.
- **Verify:** `just e2e proxy_switch_traffic`
- **Size:** S
- **Implemented:** 2026-12-08. Verification is deferred to the final pass (D-21). Check first that the `proxy_switch_traffic` scenario, not written yet, names trusted proxies on a server, switches to the other proxy, empties the list there and switches back, and finds its configuration naming no trusted proxies (no `forwardedHeaders.trustedIPs` of Oxploy's in its `traefik.yml`, or no `trusted_proxies` directive of Oxploy's in the `servers` block of its Caddyfile), then that a request from the proxy that was taken out, whatever its `X-Forwarded-For` says, is counted with the proxy's own address; and that a list emptied where the server could not be reached is taken out by the switch back to that proxy.


### P12.S24 — An emptied list of trusted proxies, sent again, reaches the proxy
- **Features:** OBS-040
- **Depends on:** P12.S23
- **Do:** Make `PUT /servers/{id}/traffic` write an emptied list into the configuration of the proxy the server routes through where it equals what is saved and `server_traffic.trusted_proxies_written` says that configuration names a list, so that a `PUT` sent again after the server could not be reached has the proxy told, as the first meant to.
- **Acceptance:** After an emptied list was saved on a server that could not be reached, the same `PUT` sent again has the configuration of its proxy name no trusted proxies and answers no warning.
- **Verify:** `just e2e traffic_trusted_proxies`
- **Size:** S
- **Implemented:** 2026-12-08. Verification is deferred to the final pass (D-21). Check first that the `traffic_trusted_proxies` scenario, not written yet, makes a server that names trusted proxies unreachable in a way that leaves its proxy's files where they are, sends `PUT /servers/{id}/traffic` with an emptied list and finds the warning that says the proxy still takes `X-Forwarded-For` from those named before and `GET /servers/{id}/traffic` listing none, then makes the server reachable again, sends the same `PUT` and finds no `forwardedHeaders.trustedIPs` of Oxploy's in its `traefik.yml` or no `trusted_proxies` directive of Oxploy's in the `servers` block of its Caddyfile, `proxy_restarted` true and no `warning`, and that a third `PUT` with the same body reaches the server for nothing.

### P12.S25 — The warning of a failed start after an emptied list says which proxies Traefik takes `X-Forwarded-For` from until it starts again
- **Features:** OBS-041
- **Depends on:** P12.S24, P12.S20
- **Do:** In `PUT /servers/{id}/traffic`, where an emptied list was written into `traefik.yml` and the start of Traefik failed, make `warning` say that Traefik keeps taking `X-Forwarded-For` from those named before until it starts again, as it says of a list that is not empty that Traefik takes them from it when it next starts.
- **Acceptance:** A `PUT` that empties the list on a server whose Traefik cannot be started answers `proxy_restarted` false and a warning that says the proxies named before are taken until Traefik starts again.
- **Verify:** `just e2e traffic_trusted_proxies`
- **Size:** S
- **Implemented:** 2026-12-08. Verification is deferred to the final pass (D-21). Check first that the `traffic_trusted_proxies` scenario, not written yet, names trusted proxies on a server whose Traefik cannot be started by an error of the daemon, sends one `PUT /servers/{id}/traffic` with an emptied list and finds `proxy_restarted` false and a warning that says Traefik keeps taking `X-Forwarded-For` from those named before until it starts again and no `forwardedHeaders.trustedIPs` of Oxploy's in its `traefik.yml`, then that a `PUT` with a list that is not empty on that server answers `proxy_restarted` false and the warning that says Traefik takes them from it when it next starts.

### P12.S26 — No warning of a failed start is left where the start after the trusted proxies succeeds
- **Features:** OBS-042
- **Depends on:** P12.S20
- **Do:** In `PUT /servers/{id}/traffic`, where the start of Traefik after the access log was written failed and the one after the trusted proxies were written restarted it, put no warning of the failed one into `warning`, since Traefik then read all that was written: that warning stands only where no later start restarts the proxy.
- **Acceptance:** A `PUT` that turns the access log on and names proxies on a server whose Traefik fails to start once and is restarted by the second start answers `proxy_restarted` true and no warning; where both starts fail, both warnings are answered.
- **Verify:** `just e2e traffic_trusted_proxies`
- **Size:** S
- **Implemented:** 2026-12-08. Verification is deferred to the final pass (D-21). Check first that the `traffic_trusted_proxies` scenario, not written yet, makes the start of Traefik fail once by an error of the daemon and succeed on the start after the trusted proxies were written, sends one `PUT /servers/{id}/traffic` that turns the access log on and names proxies and finds `proxy_restarted` true and no `warning`, then that a `PUT` where both starts fail answers `proxy_restarted` false and a warning that holds both, that of the access log and that of the trusted proxies.
