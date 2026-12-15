//! Trusted proxies (P12.S15, P12.S24).
//!
//! Behind a trusted proxy the visitor is the client's address, and
//! from anywhere else the forwarded header is ignored. Generated log
//! lines in a closed hour are appended before any real request of the
//! still-open hour, so the collector reads them first.
//!
//! The restart-failure warnings (P12.S20, P12.S25, P12.S26) are not
//! proven here: a restart that cannot find its image answers 404,
//! which the panel reads as “no container” with no warning, and a
//! paused container restarts happily — the harness has no way to make
//! the daemon refuse a start with a non-404 error.

use std::time::{Duration, SystemTime, UNIX_EPOCH};

use futures_util::future::BoxFuture;
use serde_json::{Value, json};

use super::steps::{WHOAMI, add_domain, deploy, image_app, project};
use crate::Failure;
use crate::api::ApiClient;
use crate::env::Env;
use crate::nodes::Node;

/// The trusted proxy named on the remote server for the emptied-list
/// rounds.
const REMOTE_PROXY: &str = "10.55.0.1";

/// Seconds since the epoch.
fn now_secs() -> i64 {
    i64::try_from(SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |since| since.as_secs()))
        .unwrap_or(i64::MAX)
}

/// The RFC 3339 time of `epoch_secs`, in UTC.
fn rfc3339(epoch_secs: i64) -> String {
    let days = epoch_secs.div_euclid(86_400);
    let secs = epoch_secs.rem_euclid(86_400);
    let (hour, minute, second) = (secs / 3600, (secs % 3600) / 60, secs % 60);
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let year = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = if month <= 2 { year + 1 } else { year };
    format!("{year:04}-{month:02}-{day:02}T{hour:02}:{minute:02}:{second:02}Z")
}

/// Ask the proxy for `path` on `host`, with `forwarded` as the
/// `X-Forwarded-For` header where one is given.
async fn fetch_with_xff(env: &Env, host: &str, path: &str, forwarded: Option<&str>) -> u16 {
    let Some(proxy) = env.traefik() else { return 0 };
    let mut request = env
        .http()
        .get(format!("http://{proxy}{path}"))
        .header(reqwest::header::HOST, host)
        .timeout(Duration::from_secs(8));
    if let Some(forwarded) = forwarded {
        request = request.header("x-forwarded-for", forwarded);
    }
    request.send().await.map_or(0, |answer| answer.status().as_u16())
}

/// The lines of a file of the data dir, newest last.
fn data_lines(env: &Env, relative: &str) -> Vec<String> {
    std::fs::read_to_string(env.data_dir().join(relative))
        .map_or_else(|_| Vec::new(), |text| text.lines().map(str::to_owned).collect())
}

/// Write `lines` as the whole of a data-dir file (truncating it in
/// place): generated lines stamped in a closed hour must stand ahead
/// of any real line of the still-open hour, or the collector stops at
/// the real line and never reaches them this pass.
fn append_lines(env: &Env, relative: &str, lines: &[String]) -> bool {
    use std::io::Write as _;
    let path = env.data_dir().join(relative);
    if let Some(parent) = path.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    let Ok(mut file) = std::fs::OpenOptions::new().create(true).append(true).open(&path) else {
        return false;
    };
    lines.iter().all(|line| writeln!(file, "{line}").is_ok())
}

/// The traffic summary of an application, as the API answers it now.
async fn summary(api: &ApiClient, app_id: &str) -> Value {
    let Ok(answer) =
        api.get(&format!("applications/{app_id}/traffic?grain=hourly&limit=100")).await
    else {
        return Value::Null;
    };
    answer.decode().unwrap_or_default()
}

/// How many requests the summary counts for a visitor value.
fn visitor_requests(summary: &Value, visitor: &str) -> i64 {
    summary["top_visitors"].as_array().map_or(0, |visitors| {
        visitors
            .iter()
            .find(|entry| entry["value"] == visitor)
            .and_then(|entry| entry["requests"].as_i64())
            .unwrap_or(0)
    })
}

/// Run `cmd` in node B's container itself, over the host daemon.
async fn on_node_b(env: &Env, cmd: &[&str]) -> Result<crate::docker::ExecResult, Failure> {
    let remote = env.need("node B container name", env.remote_container())?;
    env.host_exec(&remote, &[], cmd).await
}

/// The scenario: the local trusted proxy, then the remote emptied list.
pub fn run(env: &mut Env) -> BoxFuture<'_, Result<(), Failure>> {
    Box::pin(async move {
        let api = env.api()?;
        let server = env.need("remote server id", env.remote_server())?;
        let proxy_kind = env.proxy().to_owned();
        let caddy = proxy_kind == "caddy";
        let log_file = if caddy { "caddy/access.log" } else { "traefik/dynamic/access.log" };
        let project = project(env, &api, "trusted").await?;
        let app = image_app(env, &api, &project, "trustapp", WHOAMI).await?;
        let status = deploy(env, &api, &app).await?;
        if status != "done" {
            return Err(env.abort(format!("the deploy of {} ended as {status}", app.name)));
        }
        let _ = env.wait_service(&app.service(), "1/1", 15).await?;
        add_domain(&api, &app, &app.host()).await?;
        env.eq("the application answers", &env.wait_route(&app.host(), 200, 15).await, &200);
        let now = now_secs();
        let closed_at = now - now.rem_euclid(3600) - 7200 + 300;

        env.section("The peer is trusted");
        let analytics = api.put("servers/local/traffic", json!({ "enabled": true })).await?;
        env.eq("the analytics turn on", &analytics.code(), &200);
        // Learn the peer from a real logged request, then turn the
        // analytics off and on again with the peer named: turning them
        // on counts from the end of the log, so the generated lines
        // appended next are read ahead of any real line of the
        // still-open hour.
        let probed = env
            .wait_for(15, Duration::from_secs(2), || async {
                fetch_with_xff(env, &app.host(), "/peer-probe", Some("203.0.113.99")).await == 200
            })
            .await;
        env.is("a probe request answers", probed, || "it never answered 200".to_owned());
        let peer_found = env
            .wait_for(15, Duration::from_secs(2), || async {
                data_lines(env, log_file).iter().rev().any(|line| {
                    serde_json::from_str::<Value>(line).is_ok_and(|value| {
                        let peer = if caddy {
                            value["request"]["remote_ip"].as_str()
                        } else {
                            value["ClientHost"].as_str()
                        };
                        peer.is_some_and(|peer| !peer.is_empty())
                    })
                })
            })
            .await;
        env.is("the peer the proxy logged is found", peer_found, || {
            "no access log line named a peer".to_owned()
        });
        let peer = data_lines(env, log_file)
            .iter()
            .rev()
            .find_map(|line| {
                let value: Value = serde_json::from_str(line).ok()?;
                let peer = if caddy {
                    value["request"]["remote_ip"].as_str()
                } else {
                    value["ClientHost"].as_str()
                };
                peer.filter(|peer| !peer.is_empty()).map(str::to_owned)
            })
            .unwrap_or_default();
        let peer = env.need("the peer the proxy sees", (!peer.is_empty()).then_some(peer))?;
        let off = api.put("servers/local/traffic", json!({ "enabled": false })).await?;
        env.eq("the analytics turn off", &off.code(), &200);
        let named = api
            .put(
                "servers/local/traffic",
                json!({ "enabled": true, "ip_mode": "full", "trusted_proxies": [peer] }),
            )
            .await?;
        env.eq("the trusted proxy is named", &named.code(), &200);
        // The log file Traefik made is root-owned (644): open it for
        // appending from the proxy container's own shell first.
        let proxy_container = if caddy { "oxploy-caddy" } else { "oxploy-traefik" };
        let log_path_in_container =
            if caddy { "/etc/caddy/access.log" } else { "/etc/oxploy/traefik/dynamic/access.log" };
        let chmodded =
            env.exec_in(proxy_container, &[], &["chmod", "666", log_path_in_container]).await?;
        env.is("the access log can be appended to", chmodded.succeeded(), || chmodded.output());
        // Generated lines in a closed hour go in before any real request
        // of the still-open hour (the collector reads in order and stops
        // at the first line of the open hour).
        if caddy {
            let config =
                std::fs::read_to_string(env.data_dir().join("caddy/Caddyfile")).unwrap_or_default();
            env.is(
                "the Caddyfile names the trusted proxy (P12.S15)",
                config.contains("trusted_proxies") && config.contains(&peer),
                || "the servers block does not name it".to_owned(),
            );
            let _appended = append_lines(
                env,
                log_file,
                &[json!({
                    "ts": closed_at,
                    "request": {
                        "remote_ip": peer,
                        "client_ip": "203.0.113.99",
                        "host": app.host(),
                        "uri": "/xff-counted",
                        "method": "GET",
                    },
                    "status": 200,
                    "size": 100,
                    "duration": 0.01,
                    "bytes_read": 10,
                })
                .to_string()],
            );
        } else {
            let _appended = append_lines(
                env,
                log_file,
                &[
                    json!({
                        "StartUTC": rfc3339(closed_at),
                        "ClientHost": peer,
                        "Request_X-Forwarded-For": "9.9.9.9, 203.0.113.99",
                        "RequestHost": app.host(),
                        "RequestPath": "/xff-counted",
                        "DownstreamStatus": 200,
                        "RequestContentSize": 10,
                        "DownstreamContentSize": 100,
                        "Duration": 1_000_000,
                    })
                    .to_string(),
                    json!({
                        "StartUTC": rfc3339(closed_at + 60),
                        "ClientHost": "198.51.100.4",
                        "Request_X-Forwarded-For": "9.9.9.9, 203.0.113.99",
                        "RequestHost": app.host(),
                        "RequestPath": "/xff-ignored",
                        "DownstreamStatus": 200,
                        "RequestContentSize": 10,
                        "DownstreamContentSize": 100,
                        "Duration": 1_000_000,
                    })
                    .to_string(),
                ],
            );
            let untrusted = env
                .wait_for(10, Duration::from_secs(3), || async {
                    visitor_requests(&summary(&api, &app.id).await, "198.51.100.4") == 1
                })
                .await;
            env.is("from any other peer the header is ignored", untrusted, || {
                "the untrusted peer was not counted as itself".to_owned()
            });
            env.eq(
                "a forwarded request answers",
                &fetch_with_xff(env, &app.host(), "/xff-real", Some("9.9.9.9, 203.0.113.99")).await,
                &200,
            );
            let kept = env
                .wait_for(15, Duration::from_secs(2), || async {
                    data_lines(env, log_file)
                        .iter()
                        .any(|line| line.contains("/xff-real") && line.contains("203.0.113.99"))
                })
                .await;
            let log_tail: String = data_lines(env, log_file)
                .iter()
                .filter(|line| line.contains("xff-real"))
                .cloned()
                .collect::<Vec<_>>()
                .join(" | ");
            env.is("Traefik keeps the forwarded header in its access log", kept, || {
                format!(
                    "the last access log lines are: {}",
                    log_tail
                        .chars()
                        .rev()
                        .take(1500)
                        .collect::<String>()
                        .chars()
                        .rev()
                        .collect::<String>()
                )
            });
        }
        if caddy {
            // Before the peer was named, that same header was ignored:
            // the probe line's client is the peer itself.
            let ignored_before = data_lines(env, log_file).iter().any(|line| {
                serde_json::from_str::<Value>(line).is_ok_and(|value| {
                    value["request"]["uri"] == "/peer-probe"
                        && value["request"]["client_ip"] == peer
                })
            });
            env.is("before naming, the forwarded header is ignored", ignored_before, || {
                "the probe line already took its client from the header".to_owned()
            });
            // Caddy takes the leftmost forwarded entry from a trusted
            // peer, so the client travels without a forged prefix here.
            env.eq(
                "a forwarded request answers",
                &fetch_with_xff(env, &app.host(), "/xff-real", Some("203.0.113.99")).await,
                &200,
            );
            let resolved = env
                .wait_for(15, Duration::from_secs(2), || async {
                    data_lines(env, log_file).iter().any(|line| {
                        serde_json::from_str::<Value>(line).is_ok_and(|value| {
                            value["request"]["uri"] == "/xff-real"
                                && value["request"]["client_ip"] == "203.0.113.99"
                        })
                    })
                })
                .await;
            let xff_lines: String = data_lines(env, log_file)
                .iter()
                .filter(|line| line.contains("xff-real"))
                .cloned()
                .collect::<Vec<_>>()
                .join(" | ");
            env.is("Caddy resolves the client behind the trusted proxy", resolved, || {
                format!("no access log line has the client as its client_ip; the xff-real lines are: {}", xff_lines.chars().rev().take(1200).collect::<String>().chars().rev().collect::<String>())
            });
        }
        let landed = data_lines(env, log_file).iter().any(|line| line.contains("/xff-counted"));
        env.is("the generated lines landed in the access log", landed, || {
            "the access log holds no /xff-counted line".to_owned()
        });
        env.eq("the application answers", &env.wait_route(&app.host(), 200, 15).await, &200);
        let counted = env
            .wait_for(40, Duration::from_secs(3), || async {
                visitor_requests(&summary(&api, &app.id).await, "203.0.113.99") == 1
            })
            .await;
        let seen_now = summary(&api, &app.id).await;
        let panel_traffic: String = std::fs::read_to_string(env.work_dir().join("server.log"))
            .unwrap_or_default()
            .lines()
            .filter(|line| line.contains("traffic"))
            .take(20)
            .collect::<Vec<_>>()
            .join(" | ");
        let settings_now =
            api.get("servers/local/traffic").await.map_or_else(|_| String::new(), |r| r.body);
        let log_head: String =
            data_lines(env, log_file).iter().take(3).cloned().collect::<Vec<_>>().join(" | ");
        env.is("the forwarded client is the visitor that is counted", counted, || {
            format!("the summary is {seen_now}; the traffic settings are {settings_now}; the access log starts: {}; panel traffic lines: {}", log_head.chars().take(900).collect::<String>(), panel_traffic)
        });

        env.section("An emptied list, sent again (P12.S24)");
        // The remote server's config directory, made on node B itself:
        // the panel writes there over SFTP.
        let remote_traefik_dir = env.data_dir().join("traefik").to_string_lossy().into_owned();
        let made = on_node_b(env, &["mkdir", "-p", &remote_traefik_dir]).await?;
        env.is("node B holds the config dir", made.succeeded(), || made.output());
        // Seed both candidate locations: the panel's data dir on the
        // runner and the canonical /etc/oxploy on the server itself.
        let seed_cmd = format!(
            "mkdir -p /etc/oxploy/traefik && printf '%s\n' 'entryPoints:' '  web:' '    address: \":80\"' > {remote_traefik_dir}/traefik.yml && cp {remote_traefik_dir}/traefik.yml /etc/oxploy/traefik/traefik.yml"
        );
        let seeded = on_node_b(env, &["sh", "-c", &seed_cmd]).await?;
        env.is("node B holds a traefik.yml to name proxies in", seeded.succeeded(), || {
            seeded.output()
        });
        // A pooled SSH session gone stale answers the first PUT with
        // 502: send it again until the server is reached.
        let mut named_remote_code = 0;
        let mut named_remote_body = String::new();
        for _ in 0..5 {
            let answer = api
                .put(
                    &format!("servers/{}/traffic", server.id),
                    json!({ "trusted_proxies": [REMOTE_PROXY] }),
                )
                .await?;
            named_remote_code = answer.code();
            named_remote_body = answer.body.clone();
            if named_remote_code == 200 {
                break;
            }
            tokio::time::sleep(Duration::from_secs(3)).await;
        }
        env.is("the remote server names a trusted proxy", named_remote_code == 200, || {
            named_remote_body.clone()
        });
        let killed = on_node_b(env, &["pkill", "sshd"]).await?;
        env.is("node B's sshd stops", killed.succeeded(), || killed.output());
        let emptied = api
            .put(&format!("servers/{}/traffic", server.id), json!({ "trusted_proxies": [] }))
            .await?;
        let emptied: Value = emptied.decode()?;
        env.is(
            "the emptied list is saved while the server is unreachable, with the warning",
            emptied["trusted_proxies"] == json!([])
                && emptied["warning"]
                    .as_str()
                    .is_some_and(|warning| warning.contains("still takes X-Forwarded-For")),
            || format!("the answer is {emptied}"),
        );
        let _restarted = on_node_b(env, &["/usr/sbin/sshd", "-E", "/var/log/sshd.log"]).await?;
        // Give the panel's pooled SSH session a moment to be reaped: the
        // resent PUT resolves the server afresh.
        tokio::time::sleep(Duration::from_secs(3)).await;
        // The reconnected SSH session can still be settling: send the
        // same PUT again until it reaches the proxy without a warning.
        let mut resent = Value::Null;
        for _ in 0..6 {
            let answer = api
                .put(&format!("servers/{}/traffic", server.id), json!({ "trusted_proxies": [] }))
                .await?;
            resent = answer.decode()?;
            if resent["warning"].is_null() {
                break;
            }
            tokio::time::sleep(Duration::from_secs(5)).await;
        }
        env.is(
            "the same PUT again reaches the proxy with no warning",
            resent["warning"].is_null(),
            || format!("the answer is {resent}"),
        );
        let config = on_node_b(env, &["cat", &format!("{remote_traefik_dir}/traefik.yml")]).await?;
        let config_canonical = on_node_b(env, &["cat", "/etc/oxploy/traefik/traefik.yml"]).await?;
        env.is(
            "the configuration names no trusted proxies",
            !config.stdout.contains(REMOTE_PROXY)
                && !config_canonical.stdout.contains(REMOTE_PROXY),
            || format!("the configs are: {} // {}", config.stdout, config_canonical.stdout),
        );
        let third = api
            .put(&format!("servers/{}/traffic", server.id), json!({ "trusted_proxies": [] }))
            .await?;
        let third: Value = third.decode()?;
        env.is(
            "a third identical PUT reaches the proxy for nothing",
            third["proxy_restarted"].is_null() && third["warning"].is_null(),
            || format!("the answer is {third}"),
        );
        let _ = env.node(Node::B);
        Ok(())
    })
}
