//! AI assistant (P26.S02): read-only chat over project data, pending actions.

use futures_util::future::BoxFuture;
use serde_json::{Value, json};

use super::steps::project;
use crate::Failure;
use crate::env::Env;

/// Runs the AI assistant scenario.
pub fn run(env: &mut Env) -> BoxFuture<'_, Result<(), Failure>> {
    Box::pin(async move {
        let api = env.api()?;
        let project_id = project(env, &api, "ai-assistant").await?;
        env.section("Chat is read-only and cites data shape");
        let chat = api
            .post(
                &format!("projects/{project_id}/ai-assistant/chat"),
                json!({"question":"What errors happened?"}),
            )
            .await?;
        env.eq("chat status", &chat.code(), &200);
        let body: Value = chat.decode()?;
        env.is(
            "answer present",
            !body.get("answer").and_then(Value::as_str).unwrap_or("").is_empty(),
            || "empty answer".to_owned(),
        );
        env.is("citations array", body.get("citations").is_some_and(Value::is_array), || {
            "missing citations".to_owned()
        });

        env.section("Action request creates pending action");
        let chat2 = api
            .post(
                &format!("projects/{project_id}/ai-assistant/chat"),
                json!({"question":"Please restart the service now"}),
            )
            .await?;
        env.eq("chat2 status", &chat2.code(), &200);
        let body2: Value = chat2.decode()?;
        let action = body2.get("pending_action").cloned().unwrap_or(Value::Null);
        env.is(
            "pending action created",
            action.get("status").and_then(Value::as_str) == Some("pending"),
            || format!("no pending action: {body2}"),
        );
        let action_id =
            env.need("action id", action.get("id").and_then(Value::as_str).map(str::to_owned))?;

        let actions = api.get(&format!("projects/{project_id}/ai-assistant/actions")).await?;
        env.eq("list actions", &actions.code(), &200);

        let approve = api
            .post(
                &format!("projects/{project_id}/ai-assistant/actions/{action_id}/approve"),
                json!({}),
            )
            .await?;
        env.eq("approve status", &approve.code(), &200);
        let approved: Value = approve.decode()?;
        env.eq(
            "approved",
            approved.get("status").and_then(Value::as_str).unwrap_or_default(),
            "approved",
        );
        Ok(())
    })
}
