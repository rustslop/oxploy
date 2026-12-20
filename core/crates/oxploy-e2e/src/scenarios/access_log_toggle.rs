//! The access log toggle (P12.S10).
//!
//! `POST /settings/requests/toggle` writes the `accessLog` block into
//! the host's `traefik.yml` (or the `log` directive into Caddy's sites)
//! and starts the proxy again: a request to an application then shows
//! in `GET /monitoring/access-logs`. Turning it off takes the log out
//! and the next request is not logged; while the traffic analytics of
//! the host count the log the switch refuses with 409, and turning the
//! analytics off with the switch on leaves the log in.
//!
//! The Caddy half is P12.S14, under this same scenario name.

use std::time::Duration;

use futures_util::future::BoxFuture;
use serde_json::{Value, json};
use tokio::time::sleep;

use super::steps::{WHOAMI, add_domain, deploy, image_app, project};
use crate::Failure;
use crate::env::Env;

/// Ask the proxy for `path` on `host` and hand back the status.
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

/// Whether `GET /monitoring/access-logs` holds a request for `path`.
async fn logged(env: &Env, api: &crate::api::ApiClient, path: &str) -> bool {
    let Ok(answer) = api.get("monitoring/access-logs?page_size=500").await else {
        return false;
    };
    let _ = env;
    answer.body.contains(path)
}

/// What node B's proxy file and Caddy's own log say, for a failure detail:
/// the log directives written into the sites, the tail of the access
/// log file, and the last lines of the Caddy container.
async fn caddy_diag(env: &Env) -> String {
    let mut out = String::new();
    let sites = env.data_dir().join("caddy/sites");
    if let Ok(entries) = std::fs::read_dir(&sites) {
        for entry in entries.flatten() {
            let text = std::fs::read_to_string(entry.path()).unwrap_or_default();
            for line in text.lines().filter(|line| line.contains("log")) {
                out.push_str(entry.file_name().to_string_lossy().as_ref());
                out.push(':');
                out.push_str(line.trim());
                out.push_str(" | ");
            }
        }
    }
    let access = env.data_dir().join("caddy/access.log");
    let content = std::fs::read_to_string(&access).unwrap_or_default();
    {
        use std::fmt::Write as _;
        let _ = write!(
            out,
            "access.log {} bytes, tail: {}",
            content.len(),
            content.chars().rev().take(800).collect::<String>().chars().rev().collect::<String>()
        );
    }
    if let Ok(inner) = env.node(crate::nodes::Node::A) {
        let logs = crate::docker::logs(inner, "oxploy-caddy", 30).await.unwrap_or_default();
        {
            use std::fmt::Write as _;
            let _ = write!(
                out,
                " caddy logs: {}",
                logs.chars().skip(logs.len().saturating_sub(1200)).collect::<String>()
            );
        }
    }
    out
}

/// The scenario: toggle on, see the request, toggle off, see it stop,
/// then the analytics interplay.
pub fn run(env: &mut Env) -> BoxFuture<'_, Result<(), Failure>> {
    Box::pin(async move {
        let api = env.api()?;
        let caddy = env.proxy() == "caddy";
        let project = project(env, &api, "accesslog").await?;
        let app = image_app(env, &api, &project, "logapp", WHOAMI).await?;
        let status = deploy(env, &api, &app).await?;
        if status != "done" {
            return Err(env.abort(format!("the deploy of {} ended as {status}", app.name)));
        }
        let _ = env.wait_service(&app.service(), "1/1", 15).await?;
        add_domain(&api, &app, &app.host()).await?;
        env.eq(
            "the application answers through the proxy",
            &env.wait_route(&app.host(), 200, 15).await,
            &200,
        );

        env.section("The switch turns the log on");
        let toggled = api.post("settings/requests/toggle", json!({ "enabled": true })).await?;
        let toggled: Value = toggled.decode()?;
        env.is(
            "the toggle turns the access log on",
            toggled["enabled"] == true && toggled["change"] == "added",
            || format!("the answer is {toggled}"),
        );
        env.eq("the application still answers", &env.wait_route(&app.host(), 200, 15).await, &200);
        // Fetch until logged: a reload/reconcile may take a pass to
        // carry the directive into the running proxy.
        let seen = env
            .wait_for(18, Duration::from_secs(5), || async {
                let _ = fetch_path(env, &app.host(), "/logged-marker-1").await;
                logged(env, &api, "/logged-marker-1").await
            })
            .await;
        let diag1 = if seen { String::new() } else { caddy_diag(env).await };
        env.is("the request shows in the access logs", seen, || {
            format!("no entry for /logged-marker-1; {diag1}")
        });

        env.section("The switch turns the log off");
        let toggled = api.post("settings/requests/toggle", json!({ "enabled": false })).await?;
        let toggled: Value = toggled.decode()?;
        env.is(
            "the toggle takes the access log out",
            toggled["enabled"] == false && toggled["change"] == "removed",
            || format!("the answer is {toggled}"),
        );
        env.eq("the application still answers", &env.wait_route(&app.host(), 200, 15).await, &200);
        env.eq(
            "the request to the second marker answers",
            &fetch_path(env, &app.host(), "/logged-marker-2").await,
            &200,
        );
        if caddy {
            let traffic = api.get("servers/local/traffic").await?;
            let traffic: Value = traffic.decode()?;
            env.is(
                "on a host on Caddy from the start the traefik flag was never set",
                traffic["access_log_added_by_oxploy"] == false,
                || format!("the traffic settings are {traffic}"),
            );
        }
        sleep(Duration::from_secs(5)).await;
        let seen = logged(env, &api, "/logged-marker-2").await;
        env.is("the next request is not logged", !seen, || {
            "an entry for /logged-marker-2 appeared after the switch off".to_owned()
        });

        env.section("The analytics interplay");
        let toggled = api.post("settings/requests/toggle", json!({ "enabled": true })).await?;
        env.eq("the switch turns on again", &toggled.code(), &200);
        let analytics = api.put("servers/local/traffic", json!({ "enabled": true })).await?;
        env.eq("the analytics of the host turn on", &analytics.code(), &200);
        let refused = api.post("settings/requests/toggle", json!({ "enabled": false })).await?;
        env.eq("the switch is refused while the analytics count the log", &refused.code(), &409);
        let analytics = api.put("servers/local/traffic", json!({ "enabled": false })).await?;
        env.eq("the analytics turn off", &analytics.code(), &200);
        let active = api.get("settings/requests/active").await?;
        let active: Value = active.decode()?;
        env.is(
            "the block stays in while the switch is on",
            active["enabled"] == true && active["request_log_on"] == true,
            || format!("the switch answers {active}"),
        );
        env.eq("the application answers", &env.wait_route(&app.host(), 200, 15).await, &200);
        let answered = env
            .wait_for(15, Duration::from_secs(2), || async {
                fetch_path(env, &app.host(), "/logged-marker-3").await == 200
            })
            .await;
        env.is("the request to the third marker answers", answered, || {
            "it never answered 200".to_owned()
        });
        let seen = env
            .wait_for(18, Duration::from_secs(5), || async {
                let _ = fetch_path(env, &app.host(), "/logged-marker-3").await;
                logged(env, &api, "/logged-marker-3").await
            })
            .await;
        let diag3 = if seen { String::new() } else { caddy_diag(env).await };
        env.is("the request is logged with the analytics off", seen, || {
            format!("no entry for /logged-marker-3; {diag3}")
        });
        let toggled = api.post("settings/requests/toggle", json!({ "enabled": false })).await?;
        let toggled: Value = toggled.decode()?;
        env.is(
            "the switch turns the log off again",
            toggled["enabled"] == false && toggled["change"] == "removed",
            || format!("the answer is {toggled}"),
        );
        Ok(())
    })
}
