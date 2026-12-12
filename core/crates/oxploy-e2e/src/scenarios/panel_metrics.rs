//! The panel's own Prometheus metrics (P12.S03).
//!
//! `GET /metrics` refuses an anonymous scrape, answers a signed-in one in
//! the Prometheus text format with the queue depth in it, and the depth
//! rises while a deploy job is in the queue. The three overview views are
//! read as well.

use std::time::Duration;

use futures_util::future::BoxFuture;
use serde_json::Value;
use tokio::time::sleep;

use super::steps::{WHOAMI, accepted, image_app, project};
use crate::Failure;
use crate::api::{ApiClient, ApplicationAction, DeploymentKind};
use crate::env::Env;

/// The queue depth a scrape reports: the values of every
/// `oxploy_job_queue_depth` series, added up. A scrape with no such line
/// reports nothing, which `depth_of` reads as zero: the check before it
/// holds the line to be there.
fn depth_of(text: &str) -> f64 {
    text.lines()
        .filter(|line| line.starts_with("oxploy_job_queue_depth"))
        .filter_map(|line| line.rsplit(' ').next())
        .filter_map(|value| value.parse::<f64>().ok())
        .sum()
}

/// Scrape `/metrics` as `api`'s session. `None` where the panel does not
/// answer 200.
async fn scrape(api: &ApiClient) -> Option<String> {
    let answer = api.get_root("/metrics").await.ok()?;
    (answer.code() == 200).then_some(answer.body)
}

/// The scenario: refuse anonymous, scrape signed in, watch the depth rise
/// under a deploy, read the overview views.
pub fn run(env: &mut Env) -> BoxFuture<'_, Result<(), Failure>> {
    Box::pin(async move {
        let api = env.api()?;
        let anonymous = env.anonymous()?;
        let refused = anonymous.get_root("/metrics").await?;
        env.eq("an anonymous scrape is refused", &refused.code(), &401);

        env.section("The scrape");
        let text = scrape(&api).await.unwrap_or_default();
        env.is(
            "a signed-in scrape answers the queue depth",
            text.contains("oxploy_job_queue_depth"),
            || "oxploy_job_queue_depth is not in the scrape".to_owned(),
        );
        env.is(
            "a signed-in scrape answers the request counters",
            text.contains("oxploy_http_requests_total"),
            || "oxploy_http_requests_total is not in the scrape".to_owned(),
        );
        let before = depth_of(&text);

        env.section("The depth rises under a deploy");
        let project = project(env, &api, "panel-metrics").await?;
        let app = image_app(env, &api, &project, "metricapp", WHOAMI).await?;
        let queued = api.application(&app.id, ApplicationAction::Deploy).await?;
        accepted("deploy", &queued)?;
        // The job is in the queue from the answer until its deployment
        // ends: scrape often enough to see it there.
        let mut deepest = before;
        for _ in 0..150 {
            if let Some(text) = scrape(&api).await {
                deepest = deepest.max(depth_of(&text));
            }
            if deepest > before {
                break;
            }
            sleep(Duration::from_millis(200)).await;
        }
        env.is("the queue depth rises with a queued job", deepest > before, || {
            format!("the depth stayed at the {before} it read before the deploy")
        });
        let status = env.wait_deploy(DeploymentKind::Application, &app.id, 30).await?;
        env.eq("the deploy ends done", status.as_str(), "done");
        let after = scrape(&api).await.unwrap_or_default();
        env.is("the scrape counts the job the deploy made", after.contains("oxploy_jobs{"), || {
            "oxploy_jobs is not in the scrape after a deploy".to_owned()
        });

        env.section("The overview views");
        for (view, needle) in [
            ("overview/services", app.name.as_str()),
            ("overview/backups", ""),
            ("overview/domains", ""),
        ] {
            let answer = api.get(view).await?;
            let body: Value = answer.decode()?;
            let found =
                answer.code() == 200 && (needle.is_empty() || body.to_string().contains(needle));
            env.is(&format!("GET /{view} answers"), found, || {
                format!("it answered {} with {body}", answer.code())
            });
        }
        Ok(())
    })
}
