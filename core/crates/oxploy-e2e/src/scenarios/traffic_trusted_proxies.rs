//! Trusted proxies (P12.S15, P12.S20, P12.S24-P12.S26).
//!
//! Behind a trusted proxy the visitor is the client's address, and from
//! anywhere else the forwarded header is ignored: on a Caddy server
//! (the `caddy` run of this scenario) the `servers { trusted_proxies }`
//! block goes into its Caddyfile and Caddy resolves `client_ip` in its
//! access log; on Traefik the header is kept in the access log and the
//! collector reads the client from it.
//!
//! The failed-start warnings are proven by taking the Traefik image
//! away (tagged aside, then removed) so its restart fails with a daemon
//! error while its configuration files are still written: a start that
//! fails after the access log and after the trusted proxies both warn,
//! an emptied list warns that the proxies named before are still taken
//! until it starts again, and the same emptied list sent again after
//! the image is back reaches the proxy.

use std::time::{Duration, SystemTime, UNIX_EPOCH};

use futures_util::future::BoxFuture;
use serde_json::{Value, json};
use tokio::time::sleep;

use super::steps::{WHOAMI, add_domain, deploy, image_app, project};
use crate::Failure;
use crate::api::ApiClient;
use crate::env::Env;
use crate::nodes::Node;

/// The Traefik container the panel manages on the local host.
const TRAEFIK: &str = "oxploy-traefik";

/// Where the image is tagged aside while it is taken away.
const BACKUP_REPO: &str = "oxploy-e2e-traefik-backup";
const BACKUP_TAG: &str = "saved";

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

/// The peer address the proxy saw on its last logged request: Traefik's
/// `ClientHost`, Caddy's `request.remote_ip`.
async fn peer_of(env: &Env, relative: &str, caddy: bool) -> Option<String> {
    env.wait_for(15, Duration::from_secs(2), || async {
        let lines = data_lines(env, relative);
        lines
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
            .is_some()
    })
    .await;
    let lines = data_lines(env, relative);
    lines.iter().rev().find_map(|line| {
        let value: Value = serde_json::from_str(line).ok()?;
        let peer = if caddy {
            value["request"]["remote_ip"].as_str()
        } else {
            value["ClientHost"].as_str()
        };
        peer.filter(|peer| !peer.is_empty()).map(str::to_owned)
    })
}

/// Append `lines` to a data-dir file.
fn append_lines(env: &Env, relative: &str, lines: &[String]) {
    use std::io::Write as _;
    let path = env.data_dir().join(relative);
    if let Ok(mut file) = std::fs::OpenOptions::new().create(true).append(true).open(&path) {
        for line in lines {
            let _ = writeln!(file, "{line}");
        }
    }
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

/// Take the Traefik image away: tag it aside, remove the original and
/// stop the container, so starting it fails with a daemon error while
/// its configuration files stay writable. Returns the image id.
async fn break_traefik(env: &Env) -> Result<String, Failure> {
    let inner = env.node(Node::A)?.clone();
    let inspected = inner
        .inspect_container(TRAEFIK, None::<bollard::query_parameters::InspectContainerOptions>)
        .await
        .map_err(|error| Failure::new(format!("Traefik could not be read: {error}")))?;
    let image = inspected.image.clone().unwrap_or_default();
    inner
        .tag_image(
            &image,
            Some(bollard::query_parameters::TagImageOptions {
                repo: Some(BACKUP_REPO.to_owned()),
                tag: Some(BACKUP_TAG.to_owned()),
            }),
        )
        .await
        .map_err(|error| Failure::new(format!("the image could not be tagged aside: {error}")))?;
    inner
        .stop_container(TRAEFIK, None::<bollard::query_parameters::StopContainerOptions>)
        .await
        .map_err(|error| Failure::new(format!("Traefik could not be stopped: {error}")))?;
    let mut removed = inner
        .remove_image(
            &image,
            Some(
                bollard::query_parameters::RemoveImageOptionsBuilder::default().force(true).build(),
            ),
            None,
        )
        .await
        .map_err(|error| Failure::new(format!("the image could not be taken away: {error}")))?;
    let _ = removed.drain(..);
    Ok(image)
}

/// Put the Traefik image back under its name and start its container.
async fn restore_traefik(env: &Env) -> Result<(), Failure> {
    let inner = env.node(Node::A)?.clone();
    inner
        .tag_image(
            &format!("{BACKUP_REPO}:{BACKUP_TAG}"),
            Some(bollard::query_parameters::TagImageOptions {
                repo: Some("traefik".to_owned()),
                tag: Some("v3".to_owned()),
            }),
        )
        .await
        .map_err(|error| Failure::new(format!("the image could not be put back: {error}")))?;
    inner
        .start_container(TRAEFIK, None::<bollard::query_parameters::StartContainerOptions>)
        .await
        .map_err(|error| Failure::new(format!("Traefik could not be started again: {error}")))?;
    Ok(())
}

/// The scenario: name the peer as trusted, see the client resolved,
/// then the failed-start warnings under a taken-away image.
pub fn run(env: &mut Env) -> BoxFuture<'_, Result<(), Failure>> {
    Box::pin(async move {
        let api = env.api()?;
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

        env.section("The peer the proxy sees");
        let analytics = api.put("servers/local/traffic", json!({ "enabled": true })).await?;
        env.eq("the analytics turn on", &analytics.code(), &200);
        env.eq("the application answers", &env.wait_route(&app.host(), 200, 15).await, &200);
        env.eq(
            "a probe request answers",
            &fetch_with_xff(env, &app.host(), "/peer-probe", None).await,
            &200,
        );
        let peer = env.need("the peer the proxy logged", peer_of(env, log_file, caddy).await)?;
        let now = now_secs();
        let closed_at = now - now.rem_euclid(3600) - 7200 + 300;

        env.section("The peer is trusted");
        let named = api
            .put("servers/local/traffic", json!({ "ip_mode": "full", "trusted_proxies": [peer] }))
            .await?;
        env.eq("the trusted proxy is named", &named.code(), &200);
        env.eq("the application answers", &env.wait_route(&app.host(), 200, 15).await, &200);
        if caddy {
            let config =
                std::fs::read_to_string(env.data_dir().join("caddy/Caddyfile")).unwrap_or_default();
            env.is(
                "the Caddyfile names the trusted proxy (P12.S15)",
                config.contains("trusted_proxies") && config.contains(&peer),
                || "the servers block does not name it".to_owned(),
            );
            env.eq(
                "a forwarded request answers",
                &fetch_with_xff(env, &app.host(), "/xff-real", Some("9.9.9.9, 203.0.113.99")).await,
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
            env.is("Caddy resolves the client behind the trusted proxy", resolved, || {
                "no access log line has the client as its client_ip".to_owned()
            });
            append_lines(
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
            env.is("Traefik keeps the forwarded header in its access log", kept, || {
                "no access log line for /xff-real holds the forwarded address".to_owned()
            });
            append_lines(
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
        }
        let counted = env
            .wait_for(40, Duration::from_secs(3), || async {
                visitor_requests(&summary(&api, &app.id).await, "203.0.113.99") == 1
            })
            .await;
        let seen_now = summary(&api, &app.id).await;
        env.is("the forwarded client is the visitor that is counted", counted, || {
            format!("the summary is {seen_now}")
        });
        if !caddy {
            let untrusted = env
                .wait_for(10, Duration::from_secs(3), || async {
                    visitor_requests(&summary(&api, &app.id).await, "198.51.100.4") == 1
                })
                .await;
            env.is("from any other peer the header is ignored", untrusted, || {
                "the untrusted peer was not counted as itself".to_owned()
            });
        }

        if caddy {
            env.section("The failed-start warnings are Traefik's");
            env.pass("skipped on a host that routes through Caddy (run with the default proxy)");
            return Ok(());
        }

        env.section("An emptied list under a failed start (P12.S25)");
        break_traefik(env).await?;
        let emptied = api.put("servers/local/traffic", json!({ "trusted_proxies": [] })).await?;
        let emptied: Value = emptied.decode()?;
        env.is(
            "an emptied list under a failed start warns who is still trusted",
            emptied["proxy_restarted"] == false
                && emptied["warning"].as_str().is_some_and(|warning| {
                    warning.contains("keeps taking X-Forwarded-For from those named before")
                }),
            || format!("the answer is {emptied}"),
        );
        let named_again =
            api.put("servers/local/traffic", json!({ "trusted_proxies": [peer] })).await?;
        let named_again: Value = named_again.decode()?;
        env.is(
            "a named list under a failed start warns when it is taken",
            named_again["proxy_restarted"] == false
                && named_again["warning"].as_str().is_some_and(|warning| {
                    warning.contains("takes X-Forwarded-For from them when it next starts")
                }),
            || format!("the answer is {named_again}"),
        );
        restore_traefik(env).await?;
        env.eq("the application answers again", &env.wait_route(&app.host(), 200, 15).await, &200);

        env.section("An emptied list sent again (P12.S24)");
        break_traefik(env).await?;
        let emptied = api.put("servers/local/traffic", json!({ "trusted_proxies": [] })).await?;
        let emptied: Value = emptied.decode()?;
        env.is(
            "the emptied list is saved while the start fails",
            emptied["trusted_proxies"] == json!([])
                && emptied["warning"]
                    .as_str()
                    .is_some_and(|warning| warning.contains("still takes X-Forwarded-For")),
            || format!("the answer is {emptied}"),
        );
        restore_traefik(env).await?;
        let resent = api.put("servers/local/traffic", json!({ "trusted_proxies": [] })).await?;
        let resent: Value = resent.decode()?;
        env.is(
            "the same PUT again reaches the proxy with no warning",
            resent["proxy_restarted"] == true && resent["warning"].is_null(),
            || format!("the answer is {resent}"),
        );
        let third = api.put("servers/local/traffic", json!({ "trusted_proxies": [] })).await?;
        let third: Value = third.decode()?;
        env.is(
            "a third identical PUT reaches the proxy for nothing",
            third["proxy_restarted"].is_null() && third["warning"].is_null(),
            || format!("the answer is {third}"),
        );
        let config =
            std::fs::read_to_string(env.data_dir().join("traefik/traefik.yml")).unwrap_or_default();
        env.is("the configuration names no trusted proxies", !config.contains(&peer), || {
            "forwardedHeaders.trustedIPs still names the peer".to_owned()
        });

        env.section("Both starts fail in one PUT (P12.S20, both-failed half of P12.S26)");
        let off = api.put("servers/local/traffic", json!({ "enabled": false })).await?;
        env.eq("the analytics turn off", &off.code(), &200);
        env.eq("the application answers", &env.wait_route(&app.host(), 200, 15).await, &200);
        break_traefik(env).await?;
        let both = api
            .put(
                "servers/local/traffic",
                json!({ "enabled": true, "trusted_proxies": ["10.55.0.2"] }),
            )
            .await?;
        let both: Value = both.decode()?;
        let warning = both["warning"].as_str().unwrap_or_default();
        env.is(
            "a failed start after the trusted proxies is reported",
            both["proxy_restarted"] == false
                && warning.contains("the trusted proxies are saved")
                && warning.contains("could not be started again"),
            || format!("the answer is {both}"),
        );
        env.is(
            "both failed starts are warned",
            warning
                .contains("the configuration is saved, but the proxy could not be started again"),
            || format!("the warning is {warning}"),
        );
        restore_traefik(env).await?;
        env.eq("the application answers again", &env.wait_route(&app.host(), 200, 15).await, &200);
        sleep(Duration::from_secs(2)).await;
        Ok(())
    })
}
