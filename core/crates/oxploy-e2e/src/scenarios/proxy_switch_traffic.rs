//! Traffic analytics across a switch of proxy (P12.S13, P12.S16-P12.S19,
//! P12.S23).
//!
//! The analytics follow the switch: the new proxy's log is written and
//! counted from its end, the hour of the switch is counted for the proxy
//! it was left on once that hour has closed, no `accessLog` block is left
//! in the `traefik.yml` of a server that leaves Traefik, the request-log
//! switch follows a switch from Caddy to Traefik, and the trusted
//! proxies a server names are written into the configuration of the
//! proxy it switches to — and taken out of the one it comes back to
//! where the list was emptied.
//!
//! Traffic is made two ways: real requests through the proxy, and
//! generated log lines stamped in hours that have closed (appended to
//! the log the proxy writes, which the collector then reads), so the
//! counting is proven without waiting for the wall-clock hour to close
//! except for the hour of the switch itself, which is waited out.

use std::time::{Duration, SystemTime, UNIX_EPOCH};

use futures_util::future::BoxFuture;
use serde_json::{Value, json};
use tokio::time::sleep;

use super::steps::{WHOAMI, add_domain, deploy, image_app, project};
use crate::Failure;
use crate::api::ApiClient;
use crate::env::Env;

/// The trusted proxy the scenario names.
const PROXY_IP: &str = "10.55.0.1";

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
    // Civil-from-days (Howard Hinnant's algorithm).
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

/// One generated Traefik access log line for `host` and `path` at `at`.
fn traefik_line(at: i64, host: &str, path: &str) -> String {
    json!({
        "StartUTC": rfc3339(at),
        "ClientHost": "203.0.113.7",
        "RequestHost": host,
        "RequestPath": path,
        "DownstreamStatus": 200,
        "RequestContentSize": 10,
        "DownstreamContentSize": 100,
        "Duration": 1_000_000,
    })
    .to_string()
}

/// One generated Caddy access log line for `host` and `path` at `at`.
fn caddy_line(at: i64, host: &str, path: &str) -> String {
    json!({
        "ts": at,
        "request": {
            "remote_ip": "203.0.113.7",
            "client_ip": "203.0.113.7",
            "host": host,
            "uri": path,
            "method": "GET",
        },
        "status": 200,
        "size": 100,
        "duration": 0.01,
        "bytes_read": 10,
    })
    .to_string()
}

/// Append `lines` to the file at `path`, making it where there is none.
fn append_lines(path: &std::path::Path, lines: &[String]) -> Result<(), Failure> {
    use std::io::Write as _;
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let mut file = std::fs::OpenOptions::new().create(true).append(true).open(path)?;
    for line in lines {
        writeln!(file, "{line}")?;
    }
    Ok(())
}

/// Read a file of the data dir to a string, empty where there is none.
fn read_data(env: &Env, relative: &str) -> String {
    std::fs::read_to_string(env.data_dir().join(relative)).unwrap_or_default()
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

/// How many requests for `path` the summary counts.
fn path_requests(summary: &Value, path: &str) -> i64 {
    summary["top_paths"].as_array().map_or(0, |paths| {
        paths
            .iter()
            .find(|entry| entry["value"] == path)
            .and_then(|entry| entry["requests"].as_i64())
            .unwrap_or(0)
    })
}

/// Whether the summary counts exactly `want` requests for `path`.
async fn wait_path_requests(
    env: &Env,
    api: &ApiClient,
    app_id: &str,
    path: &str,
    want: i64,
) -> bool {
    env.wait_for(40, Duration::from_secs(3), || async {
        path_requests(&summary(api, app_id).await, path) == want
    })
    .await
}

/// Ask the proxy for `path` on `host`.
async fn fetch_path(env: &Env, host: &str, path: &str) -> u16 {
    let Some(proxy) = env.traefik() else { return 0 };
    env.http()
        .get(format!("http://{proxy}{path}"))
        .header(reqwest::header::HOST, host)
        .timeout(Duration::from_secs(8))
        .send()
        .await
        .map_or(0, |answer| answer.status().as_u16())
}

/// Switch the local server's proxy to `to` and wait until the app answers
/// through it again.
async fn switch_to(env: &mut Env, host: &str, to: &str) -> Result<(), Failure> {
    let api = env.api()?;
    let switched =
        api.post("servers/local/proxy", json!({ "proxy_type": to, "confirm": true })).await?;
    let switched: Value = switched.decode()?;
    env.is(
        &format!("the proxy switches to {to}"),
        switched["changed"] == true && switched["proxy_type"] == to,
        || format!("the answer is {switched}"),
    );
    let status = env.wait_route(host, 200, 45).await;
    let detail = if status == 200 {
        String::new()
    } else {
        let proxy_logs = match env.node(crate::nodes::Node::A) {
            Ok(inner) => crate::docker::logs(inner, "oxploy-traefik", 60).await.unwrap_or_default(),
            Err(_) => String::new(),
        };
        let config = read_data(env, "traefik/traefik.yml");
        format!(
            "traefik logs: {}; traefik.yml: {}",
            proxy_logs.chars().take(1500).collect::<String>(),
            config.chars().take(1500).collect::<String>()
        )
    };
    env.eq(&format!("the application answers through {to}"), &status, &200);
    env.is(&format!("the {to} container logs are clean"), status == 200, || detail);
    Ok(())
}

/// Switch the local server's proxy to `to` without asking it a request
/// yet: generated lines for the new proxy are appended first, so the
/// collector reads them ahead of any line of the still-open hour.
async fn switch_to_nowait(env: &mut Env, to: &str) -> Result<(), Failure> {
    let api = env.api()?;
    let switched =
        api.post("servers/local/proxy", json!({ "proxy_type": to, "confirm": true })).await?;
    let switched: Value = switched.decode()?;
    env.is(
        &format!("the proxy switches to {to}"),
        switched["changed"] == true && switched["proxy_type"] == to,
        || format!("the answer is {switched}"),
    );
    Ok(())
}

/// The scenario: analytics on under Traefik, switch to Caddy and back,
/// the hour of the switches counted, then the request-log switch.
pub fn run(env: &mut Env) -> BoxFuture<'_, Result<(), Failure>> {
    Box::pin(async move {
        let api = env.api()?;
        let starting_proxy = env.proxy().to_owned();
        env.eq("the environment starts on traefik", starting_proxy.as_str(), "traefik");
        let project = project(env, &api, "switchtraffic").await?;
        let app = image_app(env, &api, &project, "switchapp", WHOAMI).await?;
        let status = deploy(env, &api, &app).await?;
        if status != "done" {
            return Err(env.abort(format!("the deploy of {} ended as {status}", app.name)));
        }
        let _ = env.wait_service(&app.service(), "1/1", 15).await?;
        add_domain(&api, &app, &app.host()).await?;
        env.eq("the application answers", &env.wait_route(&app.host(), 200, 15).await, &200);
        let now = now_secs();
        let hour = now - now.rem_euclid(3600);
        let closed_hour_at = hour - 7200 + 300;

        env.section("Analytics on under Traefik");
        let analytics = api.put("servers/local/traffic", json!({ "enabled": true })).await?;
        env.eq("the analytics turn on", &analytics.code(), &200);
        // Generated lines in a closed hour go in before any real request
        // of the still-open hour: the collector reads the log in order
        // and stops at the first line of the hour that is still open.
        let traefik_log = env.data_dir().join("traefik/dynamic/access.log");
        append_lines(
            &traefik_log,
            &[
                traefik_line(closed_hour_at, &app.host(), "/series-a"),
                traefik_line(closed_hour_at + 60, &app.host(), "/series-a"),
                traefik_line(closed_hour_at + 120, &app.host(), "/series-a"),
            ],
        )?;
        env.eq("the application answers", &env.wait_route(&app.host(), 200, 15).await, &200);
        let counted = wait_path_requests(env, &api, &app.id, "/series-a", 3).await;
        let seen_now = summary(&api, &app.id).await;
        env.is("generated Traefik traffic is counted", counted, || {
            format!("the summary is {seen_now}")
        });

        env.section("The switch to Caddy");
        // A line of the hour that is still open: counted for Traefik only
        // once that hour has closed, after the switch (P12.S16).
        append_lines(&traefik_log, &[traefik_line(hour + 300, &app.host(), "/switch-hour-old")])?;
        let named =
            api.put("servers/local/traffic", json!({ "trusted_proxies": [PROXY_IP] })).await?;
        env.eq("the trusted proxy is named", &named.code(), &200);
        env.is(
            "Traefik names the trusted proxy",
            read_data(env, "traefik/traefik.yml").contains(PROXY_IP),
            || "forwardedHeaders.trustedIPs does not name it".to_owned(),
        );
        switch_to_nowait(env, "caddy").await?;
        let config = read_data(env, "traefik/traefik.yml");
        env.is(
            "no accessLog block is left in traefik.yml (P12.S17)",
            !config.contains("accessLog:"),
            || format!("traefik.yml still holds a block:\n{config}"),
        );
        env.is(
            "Caddy names the trusted proxy (P12.S19)",
            read_data(env, "caddy/Caddyfile").contains(PROXY_IP),
            || "the servers block of the Caddyfile does not name it".to_owned(),
        );
        let caddy_log = env.data_dir().join("caddy/access.log");
        append_lines(
            &caddy_log,
            &[
                caddy_line(closed_hour_at, &app.host(), "/series-b"),
                caddy_line(closed_hour_at + 60, &app.host(), "/series-b"),
            ],
        )?;
        append_lines(&caddy_log, &[caddy_line(hour + 300, &app.host(), "/switch-hour-new")])?;
        env.eq(
            "the application answers through caddy",
            &env.wait_route(&app.host(), 200, 20).await,
            &200,
        );
        let counted = wait_path_requests(env, &api, &app.id, "/series-b", 2).await;
        let seen_now = summary(&api, &app.id).await;
        env.is("generated Caddy traffic is counted after the switch", counted, || {
            format!("the summary is {seen_now}")
        });

        env.section("Back to Traefik, and the list emptied");
        switch_to(env, &app.host(), "traefik").await?;
        env.is(
            "Traefik names the trusted proxy again (P12.S19)",
            read_data(env, "traefik/traefik.yml").contains(PROXY_IP),
            || "forwardedHeaders.trustedIPs does not name it".to_owned(),
        );
        let emptied = api.put("servers/local/traffic", json!({ "trusted_proxies": [] })).await?;
        env.eq("the list is emptied", &emptied.code(), &200);
        env.is(
            "Traefik names no trusted proxy after the list is emptied",
            !read_data(env, "traefik/traefik.yml").contains(PROXY_IP),
            || "forwardedHeaders.trustedIPs still names it".to_owned(),
        );
        // The log Traefik holds open is its own (root, 0600): make it
        // appendable from here first, or the generated line silently
        // never lands and the hour of the switches counts short.
        let chmodded = env
            .exec_in(
                "oxploy-traefik",
                &[],
                &["chmod", "666", "/etc/oxploy/traefik/dynamic/access.log"],
            )
            .await?;
        env.is("the traefik access log can be appended to", chmodded.succeeded(), || {
            chmodded.output()
        });
        append_lines(&traefik_log, &[traefik_line(hour + 600, &app.host(), "/switch-hour-old2")])?;
        let old2_landed =
            read_data(env, "traefik/dynamic/access.log").contains("/switch-hour-old2");
        env.is("the second switch-hour line landed in the log", old2_landed, || {
            "the access log holds no /switch-hour-old2 line".to_owned()
        });
        switch_to(env, &app.host(), "caddy").await?;
        env.is(
            "Caddy names no trusted proxy after the switch back (P12.S23)",
            !read_data(env, "caddy/Caddyfile").contains(PROXY_IP),
            || "the Caddyfile still names it".to_owned(),
        );
        switch_to(env, &app.host(), "traefik").await?;
        env.is(
            "Traefik names no trusted proxy on the way back (P12.S23)",
            !read_data(env, "traefik/traefik.yml").contains(PROXY_IP),
            || "forwardedHeaders.trustedIPs names it again".to_owned(),
        );

        env.section("The hour of the switches closes");
        // The lines stamped in the hour of the switches are counted once
        // that hour has closed: the old proxy's from the log it left
        // behind, the new one's from its own, none of them twice.
        let to_boundary = (hour + 3600 - now_secs()).max(0);
        let rounds = usize::try_from(to_boundary / 5 + 120).unwrap_or(200);
        let closed = env
            .wait_for(rounds, Duration::from_secs(5), || async {
                let seen = summary(&api, &app.id).await;
                path_requests(&seen, "/switch-hour-old") == 1
                    && path_requests(&seen, "/switch-hour-new") == 1
                    && path_requests(&seen, "/switch-hour-old2") == 1
            })
            .await;
        let seen_closed = summary(&api, &app.id).await;
        env.is(
            "the hour of the switch is counted for both proxies, once (P12.S16)",
            closed,
            || {
                format!(
                    "old {} new {} old2 {}",
                    path_requests(&seen_closed, "/switch-hour-old"),
                    path_requests(&seen_closed, "/switch-hour-new"),
                    path_requests(&seen_closed, "/switch-hour-old2"),
                )
            },
        );

        env.section("The request log follows to Traefik (P12.S18)");
        let toggled = api.post("settings/requests/toggle", json!({ "enabled": true })).await?;
        env.eq("the request-log switch turns on", &toggled.code(), &200);
        let analytics = api.put("servers/local/traffic", json!({ "enabled": false })).await?;
        env.eq("the analytics turn off", &analytics.code(), &200);
        switch_to(env, &app.host(), "caddy").await?;
        switch_to(env, &app.host(), "traefik").await?;
        env.is(
            "traefik.yml holds the accessLog block after the switch",
            read_data(env, "traefik/traefik.yml").contains("accessLog:"),
            || "no accessLog block was written".to_owned(),
        );
        let active = api.get("settings/requests/active").await?;
        let active: Value = active.decode()?;
        env.is(
            "the switch still answers enabled after the switch",
            active["enabled"] == true,
            || format!("it answers {active}"),
        );
        env.eq(
            "a real request answers",
            &fetch_path(env, &app.host(), "/request-log-only").await,
            &200,
        );
        let seen = env
            .wait_for(15, Duration::from_secs(2), || async {
                let Ok(answer) = api.get("monitoring/access-logs?page_size=500").await else {
                    return false;
                };
                answer.body.contains("/request-log-only")
            })
            .await;
        env.is("the request shows in the access logs", seen, || {
            "no entry for /request-log-only".to_owned()
        });
        append_lines(
            &traefik_log,
            &[traefik_line(closed_hour_at, &app.host(), "/must-not-count")],
        )?;
        sleep(Duration::from_secs(75)).await;
        let seen = summary(&api, &app.id).await;
        env.is(
            "nothing is counted while the analytics are off",
            path_requests(&seen, "/must-not-count") == 0,
            || "a line stamped in a closed hour was counted with the analytics off".to_owned(),
        );

        env.section("The switch off on a Caddy host (P12.S21)");
        switch_to(env, &app.host(), "caddy").await?;
        let toggled = api.post("settings/requests/toggle", json!({ "enabled": false })).await?;
        let toggled: Value = toggled.decode()?;
        env.is("the switch turns off on the Caddy host", toggled["enabled"] == false, || {
            format!("the answer is {toggled}")
        });
        env.is(
            "traefik.yml holds no accessLog block after the switch off there",
            !read_data(env, "traefik/traefik.yml").contains("accessLog:"),
            || "an accessLog block is still in traefik.yml".to_owned(),
        );
        let traffic = api.get("servers/local/traffic").await?;
        let traffic: Value = traffic.decode()?;
        env.is(
            "the saved flag says no block of Oxploy's is in traefik.yml",
            traffic["access_log_added_by_oxploy"] == false,
            || format!("the traffic settings are {traffic}"),
        );
        switch_to(env, &app.host(), "traefik").await?;
        let toggled = api.post("settings/requests/toggle", json!({ "enabled": true })).await?;
        let toggled: Value = toggled.decode()?;
        env.is(
            "back on Traefik the toggle adds the log again",
            toggled["change"] == "added",
            || format!("the answer is {toggled}"),
        );
        let toggled = api.post("settings/requests/toggle", json!({ "enabled": false })).await?;
        let toggled: Value = toggled.decode()?;
        env.is("and takes it out again", toggled["change"] == "removed", || {
            format!("the answer is {toggled}")
        });
        Ok(())
    })
}
