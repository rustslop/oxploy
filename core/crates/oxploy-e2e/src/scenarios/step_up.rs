//! Step-up confirmation (IAM-035): with the setting on, deleting a project
//! answers 403 until the password is confirmed again; the grant then lets
//! the same delete through.

use futures_util::future::BoxFuture;
use serde_json::json;

use super::steps::{accepted, project};
use crate::Failure;
use crate::env::Env;

/// The scenario: delete refused, password confirmed, delete allowed.
pub fn run(env: &mut Env) -> BoxFuture<'_, Result<(), Failure>> {
    Box::pin(async move {
        let api = env.api()?;
        let project_id = project(env, &api, "step-up-probe").await?;

        env.section("Confirmation required");
        let response = api.put("settings/step-up", json!({ "enabled": true })).await?;
        accepted("step-up turned on", &response)?;

        let response = api.delete(&format!("projects/{project_id}")).await?;
        env.eq("a delete without confirmation answers 403", &response.code(), &403);

        let response =
            api.post("auth/step-up", json!({ "password": env.admin_password() })).await?;
        accepted("password confirmed again", &response)?;
        let grant: serde_json::Value = response.decode()?;
        let grant = env.need("grant", grant["grant"].as_str().map(str::to_owned))?;

        let response = api
            .delete_with_header(&format!("projects/{project_id}"), "x-oxploy-step-up", &grant)
            .await?;
        env.eq("the same delete with the grant answers 200", &response.code(), &200);

        let response = api.get(&format!("projects/{project_id}")).await?;
        env.eq("the project is gone", &response.code(), &404);

        let response = api.put("settings/step-up", json!({ "enabled": false })).await?;
        accepted("step-up turned back off", &response)?;
        Ok(())
    })
}
