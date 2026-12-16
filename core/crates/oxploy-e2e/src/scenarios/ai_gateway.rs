//! AI gateway (P26.S01/AIX-009): provider/key CRUD and proxy contract.

use axum::routing::post;
use axum::{Json, Router};
use futures_util::future::BoxFuture;
use serde_json::{Value, json};
use tokio::net::TcpListener;

use super::steps::project;
use crate::Failure;
use crate::env::Env;

async fn fake_embeddings(Json(_body): Json<Value>) -> Json<Value> {
    Json(json!({
        "object":"list",
        "data":[{"object":"embedding","index":0,"embedding":[0.1,0.2,0.3]}],
        "model":"fake-embed",
        "usage":{"prompt_tokens":3,"total_tokens":3}
    }))
}

async fn fake_chat(Json(_body): Json<Value>) -> Json<Value> {
    Json(json!({
        "id":"chatcmpl-test",
        "object":"chat.completion",
        "choices":[{"index":0,"message":{"role":"assistant","content":"ok"},"finish_reason":"stop"}],
        "usage":{"prompt_tokens":2,"completion_tokens":1,"total_tokens":3}
    }))
}

/// Runs the AI gateway scenario.
pub fn run(env: &mut Env) -> BoxFuture<'_, Result<(), Failure>> {
    Box::pin(async move {
        // Fake OpenAI-compatible provider.
        let app = Router::new()
            .route("/embeddings", post(fake_embeddings))
            .route("/chat/completions", post(fake_chat));
        let listener = TcpListener::bind("127.0.0.1:0")
            .await
            .map_err(|e| Failure::new(format!("bind: {e}")))?;
        let addr = listener.local_addr().map_err(|e| Failure::new(format!("addr: {e}")))?;
        let _handle = tokio::spawn(async move {
            let _ = axum::serve(listener, app).await;
        });
        let provider_url = format!("http://{addr}");

        let api = env.api()?;
        let project_id = project(env, &api, "ai-gw").await?;

        env.section("Create provider");
        let prov = api.post(&format!("projects/{project_id}/ai-gateway/providers"), json!({"name":"fake","api_base_url":provider_url,"api_key":"sk-test","default_model":"fake-embed","kind":"openai_compatible"})).await?;
        env.eq("create provider", &prov.code(), &200);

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

        env.section("Embeddings proxy response (AIX-009)");
        let http = reqwest::Client::new();
        let emb = http
            .post(format!("{}/ai-gateway/v1/embeddings", env.api_base().trim_end_matches('/')))
            .bearer_auth(&secret)
            .json(&json!({"model":"fake-embed","input":"hello"}))
            .send()
            .await
            .map_err(|e| Failure::new(format!("embeddings: {e}")))?;
        env.eq("embeddings status", &emb.status().as_u16(), &200u16);
        let emb_json: Value =
            emb.json().await.map_err(|e| Failure::new(format!("emb json: {e}")))?;
        env.is(
            "embedding vector present",
            emb_json
                .get("data")
                .and_then(|d| d.get(0))
                .and_then(|d| d.get("embedding"))
                .is_some_and(Value::is_array),
            || format!("bad embeddings: {emb_json}"),
        );
        env.is("embeddings usage present", emb_json.get("usage").is_some(), || {
            "missing usage".to_owned()
        });

        env.section("Chat completions proxy still works");
        let chat = http
            .post(format!(
                "{}/ai-gateway/v1/chat/completions",
                env.api_base().trim_end_matches('/')
            ))
            .bearer_auth(&secret)
            .json(&json!({"model":"fake-chat","messages":[{"role":"user","content":"hi"}]}))
            .send()
            .await
            .map_err(|e| Failure::new(format!("chat: {e}")))?;
        env.eq("chat status", &chat.status().as_u16(), &200u16);
        let chat_json: Value =
            chat.json().await.map_err(|e| Failure::new(format!("chat json: {e}")))?;
        env.is(
            "chat choice present",
            chat_json.get("choices").is_some_and(Value::is_array),
            || format!("bad chat: {chat_json}"),
        );

        env.section("Usage recorded");
        let usage =
            api.get(&format!("projects/{project_id}/ai-gateway/keys/{key_id}/usage")).await?;
        env.eq("usage status", &usage.code(), &200);
        let usage_json: Value = usage.decode()?;
        env.is("usage has records", usage_json.as_array().is_some_and(|a| !a.is_empty()), || {
            format!("no usage: {usage_json}")
        });
        Ok(())
    })
}
