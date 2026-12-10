//! A deploy of an application reaches the webhook sink, and says which
//! application it was.

use std::time::Duration;

use futures_util::future::BoxFuture;
use serde_json::Value;

use super::steps::{WHOAMI, deploy, image_app, project};
use crate::Failure;
use crate::env::Env;

/// The event the product sends after a deploy succeeded.
const DEPLOY_EVENT: &str = "app_deploy";

/// The application's name: the webhook has to name it.
const NAME: &str = "notified";

/// The bodies the sink got for `event`, in the order they arrived.
fn events<'a>(sink: &'a [Value], event: &str) -> Vec<&'a Value> {
    sink.iter().filter(|body| body["fields"]["event"] == event).collect()
}

/// The scenario: deploy with a webhook listening, read what arrived.
pub fn run(env: &mut Env) -> BoxFuture<'_, Result<(), Failure>> {
    Box::pin(async move {
        let api = env.api()?;
        let project = project(env, &api, "notifications").await?;
        // The channel exists before anything deploys, so nothing is missed.
        let notification = env.need_id(
            "notification id",
            api.create_custom_notification("sink", &format!("{}/hook", env.sink_url()))
                .await
                .map(|notification| notification.notification_id),
        )?;
        let channel = api.get_notification(&notification).await?;
        env.eq("a new channel receives deploys by default", &channel.app_deploy, &true);
        let app = image_app(env, &api, &project, NAME, WHOAMI).await?;

        env.section("Notifications");
        let status = deploy(env, &api, &app).await?;
        env.eq("the application deploys", status.as_str(), "done");
        // The webhook goes out once the deployment has ended.
        let arrived = env
            .wait_for(10, Duration::from_secs(2), || async {
                !events(&env.sink_json(), DEPLOY_EVENT).is_empty()
            })
            .await;
        let bodies = env.sink_count("");
        env.is("a deploy reaches the webhook sink", arrived, || {
            format!("{bodies} bodies reached the sink, none of them a {DEPLOY_EVENT} event")
        });
        let sink = env.sink_json();
        let deploys = events(&sink, DEPLOY_EVENT);
        let named = deploys.iter().all(|body| body["fields"]["app"] == NAME);
        env.is("the webhook names the application that was deployed", named, || {
            format!("the deploy events say: {deploys:?}")
        });
        let titled = deploys.iter().all(|body| body["title"] == "App Deploy");
        env.is("the webhook says what happened", titled, || {
            format!("the deploy events say: {deploys:?}")
        });
        Ok(())
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn only_the_bodies_of_one_event_count() {
        let sink = [
            json!({"title": "Server Restart", "fields": {"event": "server_restart"}}),
            json!({"title": "App Deploy", "fields": {"app": "notified", "event": "app_deploy"}}),
            json!({"title": "Build Error", "fields": {"app": "other", "event": "app_build_error"}}),
            json!("not json"),
        ];
        let deploys = events(&sink, DEPLOY_EVENT);
        assert_eq!(deploys.len(), 1);
        assert_eq!(deploys[0]["fields"]["app"], "notified");
        assert_eq!(events(&sink, "does_not_happen"), Vec::<&Value>::new());
    }
}
