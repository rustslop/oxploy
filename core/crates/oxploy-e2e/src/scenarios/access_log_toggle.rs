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

/// The scenario: toggle on, see the request, toggle off, see it stop,
/// then the analytics interplay.
pub fn run(env: &mut Env) -> BoxFuture<'_, Result<(), Failure>> {
    Box::pin(async move {
        let api = env.api()?;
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
        env.eq(
            "the request to the marker path answers",
            &fetch_path(env, &app.host(), "/logged-marker-1").await,
            &200,
        );
        let seen = env
            .wait_for(15, Duration::from_secs(2), || async {
                logged(env, &api, "/logged-marker-1").await
            })
            .await;
        env.is("the request shows in the access logs", seen, || {
            "no entry for /logged-marker-1".to_owned()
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
            .wait_for(15, Duration::from_secs(2), || async {
                logged(env, &api, "/logged-marker-3").await
            })
            .await;
        env.is("the request is logged with the analytics off", seen, || {
            "no entry for /logged-marker-3".to_owned()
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
