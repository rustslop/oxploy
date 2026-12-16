//! AI gateway (P26.S01): provider/key CRUD and proxy contract.

use futures_util::future::BoxFuture;
use serde_json::{Value, json};

use super::steps::project;
use crate::Failure;
use crate::env::Env;

/// Runs the AI gateway scenario.
pub fn run(env: &mut Env) -> BoxFuture<'_, Result<(), Failure>> {
    Box::pin(async move {
        let api = env.api()?;
        let project_id = project(env, &api, "ai-gw").await?;
        env.section("Create gateway key");
        let key = api.post(&format!("projects/{project_id}/ai-gateway/keys"), json!({"name":"k1","budget_cents":100,"rate_limit_per_minute":60,"prompt_logging":false})).await?;
        env.eq("create key status", &key.code(), &200);
        let key_json: Value = key.decode()?;
        let secret =
            env.need("secret", key_json.get("secret").and_then(Value::as_str).map(str::to_owned))?;
        env.is("secret has prefix", secret.starts_with("oxk_"), || {
            "missing oxk_ prefix".to_owned()
        });
        let key_id = env.need(
            "key id",
            key_json
                .get("key")
                .and_then(|k| k.get("id"))
                .and_then(Value::as_str)
                .map(str::to_owned),
        )?;

        env.section("List keys hides secret");
        let list = api.get(&format!("projects/{project_id}/ai-gateway/keys")).await?;
        env.eq("list keys status", &list.code(), &200);
        let list_json: Value = list.decode()?;
        let text = serde_json::to_string(&list_json).unwrap_or_default();
        env.is("secret not listed", !text.contains(&secret), || "secret leaked in list".to_owned());
        env.is("key present", text.contains(&key_id), || "key missing".to_owned());
        Ok(())
    })
}
