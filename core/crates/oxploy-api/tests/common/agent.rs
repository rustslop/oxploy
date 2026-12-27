//! A stand-in for a model provider and for GitHub, and the estate an AI
//! workflow run works on.

use std::sync::{Arc, Mutex};
use std::time::Duration;

use axum::Router;
use axum::body::Bytes;
use axum::extract::State;
use axum::http::{HeaderMap, Method, Uri};
use base64::Engine as _;
use oxploy_infra::db::entities::enums::{GitProviderType, SourceType};
use oxploy_infra::db::entities::{application, git_provider, github};
use sea_orm::{ActiveModelTrait, DatabaseConnection, EntityTrait, IntoActiveModel, Set};
use tokio::sync::watch;

use super::{Cast, Value, json};

pub const OLD_FILE: &str = "def handler():\n    return 1 / 0\n";
pub const NEW_FILE: &str = "def handler():\n    return 0\n";

#[derive(Clone)]
pub struct Seen {
    pub method: String,
    pub path: String,
    pub api_key: Option<String>,
    pub body: String,
}

struct Script {
    answer: Mutex<String>,
    pull_status: Mutex<u16>,
    seen: Mutex<Vec<Seen>>,
    held: watch::Sender<bool>,
}

#[derive(Clone)]
pub struct Fake {
    pub url: String,
    script: Arc<Script>,
}

impl Fake {
    pub async fn start() -> Self {
        let script = Arc::new(Script {
            answer: Mutex::new(answer("src/app.py", NEW_FILE)),
            pull_status: Mutex::new(201),
            seen: Mutex::new(Vec::new()),
            held: watch::Sender::new(false),
        });
        let app = Router::new().fallback(serve).with_state(script.clone());
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
        Self { url, script }
    }

    pub fn answers(&self, text: String) {
        *self.script.answer.lock().unwrap() = text;
    }

    pub fn refuses_pull_requests(&self) {
        *self.script.pull_status.lock().unwrap() = 403;
    }

    pub fn hold_model(&self, held: bool) {
        self.script.held.send_replace(held);
    }

    pub fn seen(&self) -> Vec<Seen> {
        self.script.seen.lock().unwrap().clone()
    }

    pub fn model_calls(&self) -> Vec<Seen> {
        self.seen().into_iter().filter(|s| s.path.starts_with("/v1/")).collect()
    }

    pub fn writes(&self) -> Vec<Seen> {
        self.seen()
            .into_iter()
            .filter(|s| s.path.starts_with("/repos/") && s.method != "GET")
            .collect()
    }

    pub fn write_to(&self, suffix: &str) -> Value {
        let found = self
            .writes()
            .into_iter()
            .find(|s| s.path.ends_with(suffix))
            .unwrap_or_else(|| panic!("nothing was sent to {suffix}"));
        serde_json::from_str(&found.body).unwrap()
    }
}

pub fn answer(path: &str, content: &str) -> String {
    json!({
        "title": "Stop dividing by zero",
        "explanation": "handler divided by zero.",
        "files": [{ "path": path, "content": content }],
    })
    .to_string()
}

fn pulls(script: &Script) -> (u16, Value) {
    let status = *script.pull_status.lock().unwrap();
    if status == 201 {
        (201, json!({ "html_url": "https://github.test/acme/app/pull/7" }))
    } else {
        (status, json!({ "message": "Resource not accessible by integration" }))
    }
}

async fn serve(
    State(script): State<Arc<Script>>,
    method: Method,
    uri: Uri,
    headers: HeaderMap,
    body: Bytes,
) -> (axum::http::StatusCode, axum::Json<Value>) {
    let path = uri.path().to_owned();
    let body = String::from_utf8_lossy(&body).into_owned();
    let api_key = headers.get("x-api-key").and_then(|v| v.to_str().ok()).map(str::to_owned);
    script.seen.lock().unwrap().push(Seen {
        method: method.to_string(),
        path: path.clone(),
        api_key,
        body,
    });
    let answer = script.answer.lock().unwrap().clone();
    if path.starts_with("/v1/") {
        let mut held = script.held.subscribe();
        held.wait_for(|held| !held).await.unwrap();
    }
    let (status, value) = match path.as_str() {
        "/v1/chat/completions" => (
            200,
            json!({
                "choices": [{ "message": { "content": answer }, "finish_reason": "stop" }],
                "usage": { "prompt_tokens": 1000, "completion_tokens": 500 },
            }),
        ),
        "/v1/messages" => (
            200,
            json!({
                "content": [{ "type": "text", "text": answer }],
                "stop_reason": "end_turn",
                "usage": { "input_tokens": 1000, "output_tokens": 500 },
            }),
        ),
        "/app/installations/99/access_tokens" => (201, json!({ "token": "ghs_fake" })),
        "/repos/acme/app/git/ref/heads/main" => (200, json!({ "object": { "sha": "headsha" } })),
        "/repos/acme/app/contents/src/app.py" => (
            200,
            json!({
                "type": "file",
                "encoding": "base64",
                "content": base64::engine::general_purpose::STANDARD.encode(OLD_FILE),
            }),
        ),
        "/repos/acme/app/git/commits/headsha" => (200, json!({ "tree": { "sha": "roottree" } })),
        "/repos/acme/app/git/trees/roottree" => {
            (200, json!({ "tree": [{ "path": "src", "mode": "040000", "sha": "srctree" }] }))
        }
        "/repos/acme/app/git/trees/srctree" => {
            (200, json!({ "tree": [{ "path": "app.py", "mode": "100755", "sha": "blob" }] }))
        }
        "/repos/acme/app/git/trees" => (201, json!({ "sha": "newtree" })),
        "/repos/acme/app/git/commits" => (201, json!({ "sha": "newcommit" })),
        "/repos/acme/app/git/refs" => (201, json!({ "ref": "made" })),
        "/repos/acme/app/pulls" => pulls(&script),
        deleted if deleted.starts_with("/repos/acme/app/git/refs/heads/") => (200, json!({})),
        _ => (404, json!({ "message": "Not Found" })),
    };
    (axum::http::StatusCode::from_u16(status).unwrap(), axum::Json(value))
}

/// A provider of `kind` in the project, served by the fake.
pub async fn add_provider(c: &Cast, fake: &Fake, kind: &str) {
    oxploy_infra::db::services::ai_gateway::create_provider(
        &c.state.db,
        c.p1.clone(),
        c.org1.clone(),
        "fake".to_owned(),
        kind.to_owned(),
        format!("{}/v1", fake.url),
        "sk-fake".to_owned(),
        "claude-sonnet-5-6".to_owned(),
    )
    .await
    .unwrap();
}

/// Give `app` the source `acme/app` on `main`, through a GitHub App on the fake.
pub async fn github_source(c: &Cast, fake: &Fake, app: &str) {
    let db: &DatabaseConnection = &c.state.db;
    git_provider::ActiveModel {
        git_provider_id: Set("gp-agent".to_owned()),
        name: Set("gh".to_owned()),
        provider_type: Set(GitProviderType::Github),
        created_at: Set("2026-01-01T00:00:00Z".to_owned()),
        organization_id: Set(c.org1.clone()),
        user_id: Set(c.owner1_id.clone()),
        shared_with_organization: Set(true),
        broken_reason: Set(None),
        broken_at: Set(None),
    }
    .insert(db)
    .await
    .unwrap();
    github::ActiveModel {
        github_id: Set("gh-agent".to_owned()),
        github_app_name: Set(None),
        github_app_id: Set(Some(12345)),
        github_client_id: Set(None),
        github_client_secret: Set(None),
        github_installation_id: Set(Some("99".to_owned())),
        github_private_key: Set(Some(TEST_RSA_PEM.to_owned())),
        github_webhook_secret: Set(None),
        git_provider_id: Set("gp-agent".to_owned()),
        github_url: Set(fake.url.clone()),
        github_app_permissions: Set(None),
        github_app_events: Set(None),
        github_missing_permissions: Set(None),
        github_permissions_synced_at: Set(None),
        github_permissions_sync_error: Set(None),
    }
    .insert(db)
    .await
    .unwrap();
    let row = application::Entity::find_by_id(app.to_owned()).one(db).await.unwrap().unwrap();
    let mut row = row.into_active_model();
    row.source_type = Set(SourceType::Github);
    row.owner = Set(Some("acme".to_owned()));
    row.repository = Set(Some("app".to_owned()));
    row.branch = Set(Some("main".to_owned()));
    row.github_id = Set(Some("gh-agent".to_owned()));
    row.update(db).await.unwrap();
}

/// An error event whose stack trace names `src/app.py` under the image's `/app`.
pub fn event() -> Value {
    json!({
        "kind": "error_group",
        "exception_value": "division by zero, password=hunter2",
        "stacktrace": { "values": [{ "stacktrace": { "frames": [
            { "filename": "/usr/lib/python3/runpy.py", "in_app": false },
            { "filename": "/app/src/app.py", "lineno": 2, "vars": { "key": "hunter3" } },
        ] } }] },
    })
}

/// Wait until the run `id` is no longer running.
pub async fn ended(c: &Cast, id: &str) -> Value {
    let uri = format!("/projects/{}/ai-agents/runs/{id}", c.p1);
    for _ in 0..600 {
        let run =
            super::expect(&c.state, "GET", &uri, &c.owner1_token, None, super::StatusCode::OK)
                .await;
        if run["status"] != "running" {
            return run;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    panic!("the run {id} did not end");
}

const TEST_RSA_PEM: &str = "-----BEGIN PRIVATE KEY-----\nMIIEvQIBADANBgkqhkiG9w0BAQEFAASCBKcwggSjAgEAAoIBAQDK2VWWCHxcDWQv\nJSwpfOvHburILOWs5wWnQ0GziZ1P3nWU1IKZnTEmByI0mILn3sYLk4dk9t0vu9HS\njwMm+98Aj/FSQh2bTpxm5EsZ2NuRBIkOSgvWysJC1AjchKQWgbyDclq76I2DsXuM\n6ZKYx3Vcn12DEwVLSLZCO+hEy5p3PV2lOHnDolA9usbfTj6BbKdupauQwAZGqAoT\njeVj3573b0G15Zw+3CwSLxsNQG28j1/P1hcH0jClz+E0583wwG0TgXgwYLTK8Ikj\nFwNy5ngtDozOtrtWGnC8lHsjgjq25j09q1AeflXDAAQSjxyMkQ1R1qarzL6k1b+e\n3yuz5M0lAgMBAAECggEAL9AVh9U9NtdjN2ecJrVOwAXpakCG7H/RydClEmQMA/Ds\nJyYGGJ5AIPYKfno6VNwiM0VVYxt7HE65kNdrx0sUD8Zd++UgpGRdojUKbK+8ZUy7\n33Xdn4XQTz86TXwoTzPKUvNn5qXUgWeatyaxCrjs9WWM/aHEnC+p4ifLwjd5k8Qj\nu3JQQd0AFCoUF2Aw0eHReO4EHMY772Iity85BRhT9IOnM0fyEjLL2bbcTzhhbirp\nGrcZI/qXq2RNNoXEMrYUBgkKuw7dcjbTHZIZgWpailiHKn4J0bkj4F/IOrZffidW\nz801cMxY9rcevqTXyvvvyigYQZHi9He0Ru7udPaN0QKBgQD64dWCsxORWqSw1MQf\n0FqRnFn/4Gm7V0M03WoESgWsHk0dkJB27ERLfwJvYs3781FyTikl4PeBCJp9rs9A\n/gm0zdKg13hsoj3tVNO+OPIaSaJLdLV1u7bukRs+CkZwo30HzHOkYAd1cjXq14UJ\nQHZTypuS5YybHyVLZWKDokEFqQKBgQDO/KjY0T9OtwjbcUINWxuoe1uSMAVGl1xh\nHhQIZ7XaeRZHukG9++GQo2/Jr2QGLF8b9N2xEufZpl+c91fA5wrUFB0/3exK02dw\njcjqiNDlAcpYFqCGsdBz7xtDkfPWZZh5MhOp40ZdaQZlu2o4bAkLvd8WCKc54XBf\nkKDzm2WBHQKBgE+6UxrtA+vubWYQx58AnLeng2Zwj8lMavwy3Q0t5O2U15bsqSxR\n20ZOv5xcPu+xnJGBy0vRWXZ1IHuOgSi7UqRVwHkC4K9NQ/bXPU83U6ENA3mNRll6\n5SCdlpW5uDb1jbdbvuhe6B/nwsC16v5MsQ3h1lzxfCST2ktClfMVLiq5AoGBAK4V\nY7DO8+6xFDrzm3j+KlnePhrKVnWTcbegg3q6NwFjG7EB3q75fDGYs7kt0PM8OFWb\n8SQvYV31hq7OfDiaWMobjKodbNFV0cahCNzwarhgdBz4EtSWElqfPA/tXeXwlnc/\n/bfBlXmUjjPbly+S9VyxuUGfz31ntIo7apLYHFulAoGARpirTs79eNaTFst7ElXe\naiXYd7zjhgxtC4I83fZDWELndAuntoDsLJs8HDrsKpgRpHpJbOgGMOfr4ZWCfjwc\n4u3tCM1dB4Axr5WcKs4tlpEKyP9a8RPhDi/kJ0i4xW4CYwnrUAoa9KyjCxAraGPD\nCJirYEeD3ugcDFER5i+iU5k=\n-----END PRIVATE KEY-----\n";
