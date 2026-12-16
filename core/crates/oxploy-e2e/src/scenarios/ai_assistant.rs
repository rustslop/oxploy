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

        env.section("Skills CRUD (AIX-007)");
        let upsert = api.put(&format!("projects/{project_id}/ai-assistant/skills"), json!({"name":"deploy-fix","content":"When asked to fix deploy errors, propose action only."})).await?;
        env.eq("upsert skill", &upsert.code(), &200);
        let skills = api.get(&format!("projects/{project_id}/ai-assistant/skills")).await?;
        env.eq("list skills", &skills.code(), &200);
        let skills_json: Value = skills.decode()?;
        let skills_text = serde_json::to_string(&skills_json).unwrap_or_default();
        env.is("skill present", skills_text.contains("deploy-fix"), || {
            format!("missing skill: {skills_json}")
        });

        env.section("Agent setup guidance (AIX-007)");
        let setup = api.get(&format!("projects/{project_id}/ai-assistant/setup")).await?;
        env.eq("setup status", &setup.code(), &200);
        let setup_json: Value = setup.decode()?;
        env.eq(
            "setup project",
            setup_json.get("project_id").and_then(Value::as_str).unwrap_or_default(),
            project_id.as_str(),
        );
        env.is(
            "setup has gateway base url",
            setup_json
                .get("gateway_base_url")
                .and_then(Value::as_str)
                .is_some_and(|s| s.contains("ai-gateway")),
            || format!("bad setup: {setup_json}"),
        );
        env.is(
            "setup has scoped key guidance",
            setup_json
                .get("note")
                .and_then(Value::as_str)
                .is_some_and(|s| s.to_lowercase().contains("dedicated")),
            || format!("missing note: {setup_json}"),
        );
        Ok(())
    })
}
