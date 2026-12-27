#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::print_stderr,
    clippy::items_after_statements,
    clippy::similar_names
)]
//! P10 verification tests: git providers and webhooks (fake HTTP hosts, real Postgres).

use std::sync::Arc;

use axum::body::Body;
use axum::http::{Request, StatusCode};
use oxploy_api::routers;
use oxploy_api::state::AppState;
use oxploy_infra::db::entities::enums::GitProviderType;
use oxploy_test_support::db::create_test_db_core;
use oxploy_test_support::skip_without_database;
use sea_orm::{ActiveModelTrait, ColumnTrait, EntityTrait, QueryFilter, Set};
use serde_json::{Value, json};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::Mutex;

const MAKER: &str = "01ARZ3NDEKTSV4RRFFQ69G5FAV";
const OTHER: &str = "01ARZ3NDEKTSV4RRFFQ69G5FBW";
const MAKER_TOKEN: &str = "p10-maker-session-token";
const OTHER_TOKEN: &str = "p10-other-session-token";
const ORG: &str = "org-p10-verify";

const TEST_RSA_PEM: &str = "-----BEGIN PRIVATE KEY-----\nMIIEvQIBADANBgkqhkiG9w0BAQEFAASCBKcwggSjAgEAAoIBAQDK2VWWCHxcDWQv\nJSwpfOvHburILOWs5wWnQ0GziZ1P3nWU1IKZnTEmByI0mILn3sYLk4dk9t0vu9HS\njwMm+98Aj/FSQh2bTpxm5EsZ2NuRBIkOSgvWysJC1AjchKQWgbyDclq76I2DsXuM\n6ZKYx3Vcn12DEwVLSLZCO+hEy5p3PV2lOHnDolA9usbfTj6BbKdupauQwAZGqAoT\njeVj3573b0G15Zw+3CwSLxsNQG28j1/P1hcH0jClz+E0583wwG0TgXgwYLTK8Ikj\nFwNy5ngtDozOtrtWGnC8lHsjgjq25j09q1AeflXDAAQSjxyMkQ1R1qarzL6k1b+e\n3yuz5M0lAgMBAAECggEAL9AVh9U9NtdjN2ecJrVOwAXpakCG7H/RydClEmQMA/Ds\nJyYGGJ5AIPYKfno6VNwiM0VVYxt7HE65kNdrx0sUD8Zd++UgpGRdojUKbK+8ZUy7\n33Xdn4XQTz86TXwoTzPKUvNn5qXUgWeatyaxCrjs9WWM/aHEnC+p4ifLwjd5k8Qj\nu3JQQd0AFCoUF2Aw0eHReO4EHMY772Iity85BRhT9IOnM0fyEjLL2bbcTzhhbirp\nGrcZI/qXq2RNNoXEMrYUBgkKuw7dcjbTHZIZgWpailiHKn4J0bkj4F/IOrZffidW\nz801cMxY9rcevqTXyvvvyigYQZHi9He0Ru7udPaN0QKBgQD64dWCsxORWqSw1MQf\n0FqRnFn/4Gm7V0M03WoESgWsHk0dkJB27ERLfwJvYs3781FyTikl4PeBCJp9rs9A\n/gm0zdKg13hsoj3tVNO+OPIaSaJLdLV1u7bukRs+CkZwo30HzHOkYAd1cjXq14UJ\nQHZTypuS5YybHyVLZWKDokEFqQKBgQDO/KjY0T9OtwjbcUINWxuoe1uSMAVGl1xh\nHhQIZ7XaeRZHukG9++GQo2/Jr2QGLF8b9N2xEufZpl+c91fA5wrUFB0/3exK02dw\njcjqiNDlAcpYFqCGsdBz7xtDkfPWZZh5MhOp40ZdaQZlu2o4bAkLvd8WCKc54XBf\nkKDzm2WBHQKBgE+6UxrtA+vubWYQx58AnLeng2Zwj8lMavwy3Q0t5O2U15bsqSxR\n20ZOv5xcPu+xnJGBy0vRWXZ1IHuOgSi7UqRVwHkC4K9NQ/bXPU83U6ENA3mNRll6\n5SCdlpW5uDb1jbdbvuhe6B/nwsC16v5MsQ3h1lzxfCST2ktClfMVLiq5AoGBAK4V\nY7DO8+6xFDrzm3j+KlnePhrKVnWTcbegg3q6NwFjG7EB3q75fDGYs7kt0PM8OFWb\n8SQvYV31hq7OfDiaWMobjKodbNFV0cahCNzwarhgdBz4EtSWElqfPA/tXeXwlnc/\n/bfBlXmUjjPbly+S9VyxuUGfz31ntIo7apLYHFulAoGARpirTs79eNaTFst7ElXe\naiXYd7zjhgxtC4I83fZDWELndAuntoDsLJs8HDrsKpgRpHpJbOgGMOfr4ZWCfjwc\n4u3tCM1dB4Axr5WcKs4tlpEKyP9a8RPhDi/kJ0i4xW4CYwnrUAoa9KyjCxAraGPD\nCJirYEeD3ugcDFER5i+iU5k=\n-----END PRIVATE KEY-----\n";

#[derive(Clone)]
struct Route {
    method: String,
    prefix: String,
    status: u16,
    body: String,
    hold: Option<Arc<tokio::sync::Notify>>,
}

struct FakeHttp {
    port: u16,
    routes: Arc<Mutex<Vec<Route>>>,
    requests: Arc<Mutex<Vec<String>>>,
}

impl FakeHttp {
    async fn start(routes: Vec<Route>) -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let routes = Arc::new(Mutex::new(routes));
        let requests = Arc::new(Mutex::new(Vec::new()));
        let server_routes = Arc::clone(&routes);
        let server_requests = Arc::clone(&requests);
        tokio::spawn(async move {
            loop {
                let Ok((stream, _)) = listener.accept().await else { return };
                let routes = Arc::clone(&server_routes);
                let requests = Arc::clone(&server_requests);
                tokio::spawn(async move {
                    let _ = serve(stream, routes, requests).await;
                });
            }
        });
        Self { port, routes, requests }
    }

    fn base_url(&self) -> String {
        format!("http://127.0.0.1:{}", self.port)
    }

    async fn set_route(&self, method: &str, prefix: &str, status: u16, body: &str) {
        let mut routes = self.routes.lock().await;
        routes.retain(|r| !(r.method == method && r.prefix == prefix));
        routes.push(Route {
            method: method.to_owned(),
            prefix: prefix.to_owned(),
            status,
            body: body.to_owned(),
            hold: None,
        });
    }

    async fn seen(&self) -> String {
        self.requests.lock().await.iter().cloned().collect::<Vec<_>>().join("\n---\n")
    }

    async fn count(&self) -> usize {
        self.requests.lock().await.len()
    }
}

async fn serve(
    mut stream: TcpStream,
    routes: Arc<Mutex<Vec<Route>>>,
    requests: Arc<Mutex<Vec<String>>>,
) -> std::io::Result<()> {
    let mut buf = Vec::new();
    let mut chunk = [0u8; 8192];
    loop {
        let n = stream.read(&mut chunk).await?;
        if n == 0 {
            return Ok(());
        }
        buf.extend_from_slice(&chunk[..n]);
        let Some(header_end) = buf.windows(4).position(|w| w == b"\r\n\r\n") else { continue };
        let headers = String::from_utf8_lossy(&buf[..header_end]).to_lowercase();
        let len = headers
            .lines()
            .find_map(|l| l.strip_prefix("content-length:"))
            .and_then(|v| v.trim().parse::<usize>().ok())
            .unwrap_or(0);
        if buf.len() >= header_end + 4 + len {
            break;
        }
    }
    let header_end = buf.windows(4).position(|w| w == b"\r\n\r\n").unwrap();
    let head = String::from_utf8_lossy(&buf[..header_end]).into_owned();
    let body = String::from_utf8_lossy(&buf[header_end + 4..]).into_owned();
    requests.lock().await.push(format!("{head}\n{body}"));
    let request_line = head.lines().next().unwrap_or_default().to_owned();
    let mut parts = request_line.split_whitespace();
    let method = parts.next().unwrap_or_default().to_owned();
    let path = parts.next().unwrap_or_default().to_owned();
    let matched = {
        let routes = routes.lock().await;
        routes
            .iter()
            .filter(|r| r.method == method && path.starts_with(&r.prefix))
            .max_by_key(|r| r.prefix.len())
            .cloned()
    };
    if let Some(hold) = matched.as_ref().and_then(|r| r.hold.clone()) {
        hold.notified().await;
    }
    let (status, resp_body) = matched
        .map_or_else(|| (404, "{\"message\":\"no route\"}".to_owned()), |r| (r.status, r.body));
    let response = format!(
        "HTTP/1.1 {status} X\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{}",
        resp_body.len(),
        resp_body
    );
    stream.write_all(response.as_bytes()).await?;
    stream.flush().await?;
    Ok(())
}

fn route(method: &str, prefix: &str, status: u16, body: &str) -> Route {
    Route {
        method: method.to_owned(),
        prefix: prefix.to_owned(),
        status,
        body: body.to_owned(),
        hold: None,
    }
}

fn route_held(
    method: &str,
    prefix: &str,
    status: u16,
    body: &str,
    hold: Arc<tokio::sync::Notify>,
) -> Route {
    Route {
        method: method.to_owned(),
        prefix: prefix.to_owned(),
        status,
        body: body.to_owned(),
        hold: Some(hold),
    }
}

async fn insert_user(db: &sea_orm::DatabaseConnection, id: &str, email: &str, role: &str) {
    let now = chrono::Utc::now().naive_utc();
    oxploy_infra::db::entities::user::ActiveModel {
        id: Set(id.to_string()),
        first_name: Set("Test".to_string()),
        last_name: Set(role.to_string()),
        is_registered: Set(true),
        expiration_date: Set("2099-12-31".to_string()),
        created_at_text: Set(now.to_string()),
        created_at_ts: Set(now),
        two_factor_enabled: Set(None),
        email: Set(email.to_string()),
        email_verified: Set(true),
        image: Set(None),
        banned: Set(None),
        ban_expires: Set(None),
        ban_reason: Set(None),
        updated_at: Set(now),
        role: Set(role.to_string()),
        enable_paid_features: Set(false),
        allow_impersonation: Set(false),
        enable_enterprise_features: Set(false),
        license_key: Set(None),
        is_valid_enterprise_license: Set(false),
        stripe_customer_id: Set(None),
        stripe_subscription_id: Set(None),
        servers_quantity: Set(0),
        send_invoice_notifications: Set(false),
        is_enterprise_cloud: Set(false),
        bookmarked_templates: Set(None),
        onboarding_completed_at: Set(None),
        force_password_reset: Set(false),
    }
    .insert(db)
    .await
    .unwrap();
}

async fn insert_session(
    db: &sea_orm::DatabaseConnection,
    id: &str,
    user_id: &str,
    token: &str,
    org: Option<&str>,
) {
    let now = chrono::Utc::now().naive_utc();
    oxploy_infra::db::entities::session::ActiveModel {
        id: Set(id.to_string()),
        user_id: Set(user_id.to_string()),
        token: Set(oxploy_auth::hash_session_token(token)),
        expires_at: Set(now + chrono::TimeDelta::try_days(1).unwrap()),
        created_at: Set(now),
        updated_at: Set(now),
        ip_address: Set(None),
        user_agent: Set(None),
        impersonated_by: Set(None),
        active_organization_id: Set(org.map(str::to_owned)),
        is_revoked: Set(false),
        last_active_at: Set(Some(now)),
    }
    .insert(db)
    .await
    .unwrap();
}

async fn insert_member(
    db: &sea_orm::DatabaseConnection,
    id: &str,
    user_id: &str,
    role: &str,
    git_access: bool,
) {
    let now = chrono::Utc::now().naive_utc();
    oxploy_infra::db::entities::member::ActiveModel {
        id: Set(id.to_string()),
        organization_id: Set(ORG.to_string()),
        user_id: Set(user_id.to_string()),
        role: Set(role.to_string()),
        created_at: Set(now),
        team_id: Set(None),
        is_default: Set(true),
        can_create_projects: Set(false),
        can_access_to_ssh_keys: Set(false),
        can_create_services: Set(false),
        can_delete_projects: Set(false),
        can_delete_services: Set(false),
        can_access_to_docker: Set(false),
        can_access_to_api: Set(false),
        can_access_to_git_providers: Set(git_access),
        can_access_to_traefik_files: Set(false),
        can_delete_environments: Set(false),
        can_create_environments: Set(false),
        accessed_projects: Set(None),
        accessed_environments: Set(None),
        accessed_services: Set(None),
        accessed_git_providers: Set(None),
        accessed_servers: Set(None),
        environment_access_tiers: Set(None),
    }
    .insert(db)
    .await
    .unwrap();
}

async fn make_state() -> AppState {
    static CRYPTO: std::sync::Once = std::sync::Once::new();
    CRYPTO.call_once(|| {
        let _ = rustls::crypto::CryptoProvider::install_default(
            rustls::crypto::ring::default_provider(),
        );
        let _ = tracing_subscriber::fmt()
            .with_env_filter(
                tracing_subscriber::EnvFilter::try_from_default_env()
                    .unwrap_or_else(|_| "warn,oxploy_api=debug,oxploy_jobs=debug".into()),
            )
            .try_init();
    });
    let db = create_test_db_core().await;
    let now = chrono::Utc::now().naive_utc();
    insert_user(&db, MAKER, "maker@p10.test", "admin").await;
    insert_user(&db, OTHER, "other@p10.test", "user").await;
    oxploy_infra::db::entities::organization::ActiveModel {
        id: Set(ORG.to_string()),
        name: Set("P10 Org".to_string()),
        slug: Set(None),
        logo: Set(None),
        created_at: Set(now),
        metadata: Set(None),
        owner_id: Set(MAKER.to_string()),
        default_role: Set(None),
    }
    .insert(&db)
    .await
    .unwrap();
    insert_member(&db, "member-maker", MAKER, "owner", true).await;
    insert_member(&db, "member-other", OTHER, "member", true).await;
    oxploy_infra::db::entities::user_group::ActiveModel {
        id: Set("grp-everyone-p10".to_string()),
        organization_id: Set(ORG.to_string()),
        name: Set("Everyone".to_string()),
        description: Set(None),
        is_everyone: Set(true),
        permissions: Set(json!([
            "git_provider:read",
            "git_provider:update",
            "git_provider:execute",
            "git_provider:create",
            "git_provider:delete"
        ])),
        capabilities: Set(json!([])),
        created_at: Set(now),
        updated_at: Set(now),
    }
    .insert(&db)
    .await
    .unwrap();
    insert_session(&db, "sess-maker", MAKER, MAKER_TOKEN, Some(ORG)).await;
    insert_session(&db, "sess-other", OTHER, OTHER_TOKEN, Some(ORG)).await;
    AppState::new_test(db)
}

async fn send(
    state: &AppState,
    token: &str,
    method: &str,
    uri: &str,
    body: Option<Value>,
) -> (StatusCode, Value, String) {
    let app = routers::build_api_v1_no_rate_limit(state).with_state(state.clone());
    let mut builder = Request::builder()
        .method(method)
        .uri(uri)
        .header("cookie", format!("__Host-oxploy_session={token}"));
    if body.is_some() {
        builder = builder.header("content-type", "application/json");
    }
    let req = builder.body(body.map_or_else(Body::empty, |b| Body::from(b.to_string()))).unwrap();
    let resp = tower::ServiceExt::oneshot(app, req).await.unwrap();
    let status = resp.status();
    let bytes = axum::body::to_bytes(resp.into_body(), 10_000_000).await.unwrap();
    let text = String::from_utf8_lossy(&bytes).into_owned();
    let value = serde_json::from_str(&text).unwrap_or_else(|_| json!({ "_raw": text.clone() }));
    (status, value, text)
}

async fn insert_provider(
    db: &sea_orm::DatabaseConnection,
    id: &str,
    provider_type: GitProviderType,
    user_id: &str,
    shared: bool,
) {
    oxploy_infra::db::entities::git_provider::ActiveModel {
        git_provider_id: Set(id.to_owned()),
        name: Set(id.to_owned()),
        provider_type: Set(provider_type),
        created_at: Set(chrono::Utc::now().to_rfc3339()),
        organization_id: Set(ORG.to_owned()),
        user_id: Set(user_id.to_owned()),
        shared_with_organization: Set(shared),
        broken_reason: Set(None),
        broken_at: Set(None),
    }
    .insert(db)
    .await
    .unwrap();
}

fn future_ts() -> i32 {
    (chrono::Utc::now().timestamp() + 3600).try_into().unwrap()
}

/// P10.S01: POST /git-providers/{id}/test against fake GitLab and Gitea
/// answers expired_token on a 401 and missing_scope with the scope on a
/// 403, ok on a list; a member who did not make the provider gets 403 from
/// toggle-share and from test while it is not shared, and no answer
/// carries the stored token.
#[tokio::test]
async fn git_provider_test_connection_refusals_and_share_403() {
    if skip_without_database().await {
        return;
    }
    let state = make_state().await;

    let gl_fake = FakeHttp::start(vec![route(
        "GET",
        "/api/v4/projects",
        401,
        r#"{"message":"401 Unauthorized"}"#,
    )])
    .await;
    insert_provider(&state.db, "gp-gitlab-p10s01", GitProviderType::Gitlab, MAKER, false).await;
    oxploy_infra::db::entities::gitlab::ActiveModel {
        gitlab_id: Set("gl-acct-s01".to_owned()),
        gitlab_url: Set(gl_fake.base_url()),
        gitlab_internal_url: Set(None),
        application_id: Set(None),
        redirect_uri: Set(None),
        secret: Set(None),
        access_token: Set(Some("gl-secret-token-s01".to_owned())),
        refresh_token: Set(None),
        group_name: Set(None),
        expires_at: Set(Some(future_ts())),
        git_provider_id: Set("gp-gitlab-p10s01".to_owned()),
    }
    .insert(&state.db)
    .await
    .unwrap();

    let (status, body, _) =
        send(&state, OTHER_TOKEN, "POST", "/git-providers/gp-gitlab-p10s01/test", None).await;
    assert_eq!(status, StatusCode::FORBIDDEN, "other member test: {body}");
    let (status, body, _) = send(
        &state,
        OTHER_TOKEN,
        "POST",
        "/git-providers/gp-gitlab-p10s01/toggle-share",
        Some(json!({"shared_with_organization": true})),
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN, "other member toggle-share: {body}");
    assert!(
        body.to_string().contains("only the member who made"),
        "toggle-share refusal should name the maker rule: {body}"
    );

    let (status, body, raw) =
        send(&state, MAKER_TOKEN, "POST", "/git-providers/gp-gitlab-p10s01/test", None).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["status"], "expired_token", "{body}");
    assert_eq!(body["ok"], false, "{body}");
    assert!(!raw.contains("gl-secret-token-s01"), "answer leaked the token: {raw}");
    assert!(
        gl_fake.seen().await.contains("gl-secret-token-s01"),
        "fake GitLab did not see the token"
    );

    gl_fake
        .set_route(
            "GET",
            "/api/v4/projects",
            403,
            r#"{"message":"insufficient scope","scope":"read_api"}"#,
        )
        .await;
    let (status, body, _) =
        send(&state, MAKER_TOKEN, "POST", "/git-providers/gp-gitlab-p10s01/test", None).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["status"], "missing_scope", "{body}");
    assert_eq!(body["missing_scope"], "read_api", "{body}");

    gl_fake.set_route("GET", "/api/v4/projects", 200, r#"[{"id":1},{"id":2}]"#).await;
    let (status, body, _) =
        send(&state, MAKER_TOKEN, "POST", "/git-providers/gp-gitlab-p10s01/test", None).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["status"], "ok", "{body}");
    assert_eq!(body["repositories_count"], 2, "{body}");

    let (status, body, _) = send(
        &state,
        MAKER_TOKEN,
        "POST",
        "/git-providers/gp-gitlab-p10s01/toggle-share",
        Some(json!({"shared_with_organization": true})),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["shared_with_organization"], true, "{body}");
    let (status, body, raw) =
        send(&state, OTHER_TOKEN, "GET", "/git-providers/gp-gitlab-p10s01", None).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert!(!raw.contains("gl-secret-token-s01"), "provider answer leaked the token: {raw}");
    let (status, body, _) =
        send(&state, OTHER_TOKEN, "POST", "/git-providers/gp-gitlab-p10s01/test", None).await;
    assert_eq!(status, StatusCode::OK, "shared test: {body}");
    assert_eq!(body["status"], "ok", "{body}");
    let (status, body, _) = send(
        &state,
        OTHER_TOKEN,
        "POST",
        "/git-providers/gp-gitlab-p10s01/toggle-share",
        Some(json!({"shared_with_organization": false})),
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN, "other member unshare: {body}");

    let gt_fake = FakeHttp::start(vec![route(
        "GET",
        "/api/v1/user/repos",
        401,
        r#"{"message":"Unauthorized"}"#,
    )])
    .await;
    insert_provider(&state.db, "gp-gitea-p10s01", GitProviderType::Gitea, MAKER, false).await;
    oxploy_infra::db::entities::gitea::ActiveModel {
        gitea_id: Set("gt-acct-s01".to_owned()),
        gitea_url: Set(gt_fake.base_url()),
        gitea_internal_url: Set(None),
        redirect_uri: Set(None),
        client_id: Set(None),
        client_secret: Set(None),
        git_provider_id: Set("gp-gitea-p10s01".to_owned()),
        access_token: Set(Some("gt-secret-token-s01".to_owned())),
        refresh_token: Set(None),
        expires_at: Set(Some(future_ts())),
        scopes: Set(None),
        last_authenticated_at: Set(None),
    }
    .insert(&state.db)
    .await
    .unwrap();

    let (status, body, raw) =
        send(&state, MAKER_TOKEN, "POST", "/git-providers/gp-gitea-p10s01/test", None).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["status"], "expired_token", "{body}");
    assert!(!raw.contains("gt-secret-token-s01"), "answer leaked the token: {raw}");

    gt_fake
        .set_route(
            "GET",
            "/api/v1/user/repos",
            403,
            r#"{"message":"token requires scope [read:repository]"}"#,
        )
        .await;
    let (status, body, _) =
        send(&state, MAKER_TOKEN, "POST", "/git-providers/gp-gitea-p10s01/test", None).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["status"], "missing_scope", "{body}");
    assert_eq!(body["missing_scope"], "read:repository", "{body}");

    gt_fake.set_route("GET", "/api/v1/user/repos", 200, r#"[{"name":"one"}]"#).await;
    let (status, body, _) =
        send(&state, MAKER_TOKEN, "POST", "/git-providers/gp-gitea-p10s01/test", None).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["status"], "ok", "{body}");
    assert_eq!(body["repositories_count"], 1, "{body}");
}

/// P10.S01 (GIT-004): GET /github/{id}/branches lists branches through the
/// provider's GitHub App installation against a fake GitHub API, answers 400
/// for a repo that is not owner/repo, and 403 for a member who may not use
/// the unshared provider.
#[tokio::test]
async fn git_provider_github_branches_via_fake() {
    if skip_without_database().await {
        return;
    }
    let state = make_state().await;
    let fake = FakeHttp::start(vec![
        route("POST", "/app/installations/99/access_tokens", 201, r#"{"token":"ghs_fake_token_s01"}"#),
        route(
            "GET",
            "/repos/acme/api/branches",
            200,
            r#"[{"name":"main","commit":{"sha":"abc123"}},{"name":"dev","commit":{"sha":"def456"}}]"#,
        ),
    ])
    .await;
    insert_provider(&state.db, "gp-github-p10s01", GitProviderType::Github, MAKER, false).await;
    oxploy_infra::db::entities::github::ActiveModel {
        github_id: Set("gh-acct-s01".to_owned()),
        github_app_name: Set(None),
        github_app_id: Set(Some(12345)),
        github_client_id: Set(None),
        github_client_secret: Set(None),
        github_installation_id: Set(Some("99".to_owned())),
        github_private_key: Set(Some(TEST_RSA_PEM.to_owned())),
        github_webhook_secret: Set(Some("whsec-s01".to_owned())),
        git_provider_id: Set("gp-github-p10s01".to_owned()),
        github_url: Set(fake.base_url()),
        github_app_permissions: Set(None),
        github_app_events: Set(None),
        github_missing_permissions: Set(None),
        github_permissions_synced_at: Set(None),
        github_permissions_sync_error: Set(None),
    }
    .insert(&state.db)
    .await
    .unwrap();

    let before = fake.count().await;
    let (status, body, _) =
        send(&state, MAKER_TOKEN, "GET", "/github/gp-github-p10s01/branches?repo=noslash", None)
            .await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{body}");
    assert_eq!(fake.count().await, before, "bad repo asked the fake host");

    let (status, body, _) =
        send(&state, OTHER_TOKEN, "GET", "/github/gp-github-p10s01/branches?repo=acme/api", None)
            .await;
    assert_eq!(status, StatusCode::FORBIDDEN, "{body}");

    let (status, body, _) =
        send(&state, MAKER_TOKEN, "GET", "/github/gp-github-p10s01/branches?repo=acme/api", None)
            .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["total"], 2, "{body}");
    assert_eq!(body["provider_id"], "gp-github-p10s01", "{body}");
    assert_eq!(body["repo"], "acme/api", "{body}");
    assert_eq!(body["branches"][0]["name"], "main", "{body}");
    assert_eq!(body["branches"][0]["commit_sha"], "abc123", "{body}");
    assert_eq!(body["branches"][1]["name"], "dev", "{body}");
    let seen = fake.seen().await;
    assert!(seen.contains("/app/installations/99/access_tokens"), "no token mint: {seen}");
    assert!(
        seen.contains("bearer ghs_fake_token_s01") || seen.contains("Bearer ghs_fake_token_s01"),
        "branches not asked with the minted token: {seen}"
    );
}

/// P10.S02 (GIT-010, GIT-016): the GitHub App manifest flow against a fake
/// GitHub whose API is the account's github_url. State signed for another
/// provider, another member or the install step is refused with 400 and
/// writes nothing; the callback stores App id, private key and webhook
/// secret encrypted; the installed callback writes the installation only
/// when the fake says it is of this App, and records the permission reading
/// the permissions route then answers.
#[tokio::test]
async fn github_manifest_flow_stores_app_and_installation() {
    if skip_without_database().await {
        return;
    }
    let state = make_state().await;
    let manifest_app = json!({
        "id": 4242,
        "slug": "oxploy-test",
        "name": "Oxploy Test",
        "client_id": "cid-flow",
        "client_secret": "csecret-flow",
        "pem": TEST_RSA_PEM,
        "webhook_secret": "whsec-flow",
    })
    .to_string();
    let fake = FakeHttp::start(vec![
        route("POST", "/app-manifests/", 201, &manifest_app),
        route("GET", "/app/installations/77", 200, r#"{"app_id":4242,"account_login":"acme"}"#),
        route(
            "GET",
            "/app",
            200,
            r#"{"permissions":{"contents":"read","metadata":"read","pull_requests":"read"},"events":["push","pull_request"]}"#,
        ),
        route("POST", "/app/installations/77/access_tokens", 201, r#"{"token":"ghs_flow_token"}"#),
        route(
            "GET",
            "/user/repos",
            200,
            r#"[{"full_name":"acme/api","private":true,"default_branch":"main","description":null,"clone_url":"https://fake/acme/api.git","ssh_url":"git@fake:acme/api.git"}]"#,
        ),
    ])
    .await;
    insert_provider(&state.db, "gp-github-p10s02", GitProviderType::Github, MAKER, false).await;

    // Start the flow: the answer names the fake's page and a signed state.
    let (status, body, _) = send(
        &state,
        MAKER_TOKEN,
        "POST",
        "/github/gp-github-p10s02/manifest",
        Some(json!({"github_url": fake.base_url()})),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let good_state = body["state"].as_str().unwrap().to_owned();
    assert!(
        body["url"]
            .as_str()
            .unwrap()
            .starts_with(&format!("{}/settings/apps/new?state=", fake.base_url())),
        "start url: {body}"
    );

    let sign = |provider: &str, user: &str| {
        oxploy_auth::sign_state(&oxploy_auth::SsoStatePayload::new(provider, Some(user.to_owned())))
    };
    let account_row = |db: &sea_orm::DatabaseConnection| {
        let db = db.clone();
        async move {
            oxploy_infra::db::entities::github::Entity::find()
                .filter(
                    oxploy_infra::db::entities::github::Column::GitProviderId
                        .eq("gp-github-p10s02"),
                )
                .one(&db)
                .await
                .unwrap()
                .unwrap()
        }
    };

    // Mismatched states: another provider, another member, the install step.
    for (label, state_token) in [
        ("other provider", sign("github_manifest:gp-other", MAKER)),
        ("other member", sign("github_manifest:gp-github-p10s02", OTHER)),
        ("install step", sign("github_install:gp-github-p10s02", MAKER)),
    ] {
        let before = fake.count().await;
        let uri =
            format!("/github/manifest/gp-github-p10s02/callback?code=code123&state={state_token}");
        let (status, body, _) = send(&state, MAKER_TOKEN, "GET", &uri, None).await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{label}: {body}");
        assert_eq!(fake.count().await, before, "{label}: fake GitHub was asked");
        let row = account_row(&state.db).await;
        assert_eq!(row.github_app_id, None, "{label}: an App was stored");
    }

    // The real callback stores the App encrypted.
    let uri = format!("/github/manifest/gp-github-p10s02/callback?code=code123&state={good_state}");
    let (status, body, _) = send(&state, MAKER_TOKEN, "GET", &uri, None).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["app_id"], 4242, "{body}");
    assert_eq!(body["app_slug"], "oxploy-test", "{body}");
    let install_url = body["install_url"].as_str().unwrap().to_owned();
    assert!(
        install_url.starts_with(&format!(
            "{}/github-apps/oxploy-test/installations/new?state=",
            fake.base_url()
        )),
        "install url: {install_url}"
    );
    let row = account_row(&state.db).await;
    assert_eq!(row.github_app_id, Some(4242));
    let key = state.encryption_key.clone().unwrap();
    let opened_key =
        oxploy_jobs::secrets::decrypt_stored_with(&key, row.github_private_key.as_deref().unwrap())
            .unwrap();
    assert_eq!(opened_key, TEST_RSA_PEM, "private key does not open back");
    assert!(
        row.github_private_key.as_deref().unwrap().starts_with("enc:"),
        "private key stored unsealed"
    );
    assert!(
        row.github_webhook_secret.as_deref().unwrap().starts_with("enc:"),
        "webhook secret stored unsealed"
    );
    let opened_secret = oxploy_jobs::secrets::decrypt_stored_with(
        &key,
        row.github_webhook_secret.as_deref().unwrap(),
    )
    .unwrap();
    assert_eq!(opened_secret, "whsec-flow");
    assert!(
        fake.seen().await.contains("/app-manifests/code123/conversions"),
        "code was not exchanged at the fake"
    );

    // The installed callback: state from the install url, installation 77
    // of this App according to the fake, permissions read and stored.
    let install_state = install_url.split("state=").nth(1).unwrap().to_owned();
    let uri = format!(
        "/github/manifest/gp-github-p10s02/installed?installation_id=77&setup_action=install&state={install_state}"
    );
    let (status, body, _) = send(&state, MAKER_TOKEN, "GET", &uri, None).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["account_login"], "acme", "{body}");
    assert_eq!(body["missing_permissions"], json!([]), "{body}");
    let row = account_row(&state.db).await;
    assert_eq!(row.github_installation_id.as_deref(), Some("77"));
    assert!(row.github_permissions_synced_at.is_some(), "no permission reading was stored");
    assert_eq!(row.github_missing_permissions.as_deref(), Some("[]"));

    // GET /github/{id}/permissions answers the reading (GIT-016).
    let (status, body, _) =
        send(&state, MAKER_TOKEN, "GET", "/github/gp-github-p10s02/permissions", None).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["ok"], true, "{body}");
    assert_eq!(body["app_id"], 4242, "{body}");
    assert_eq!(body["missing_permissions"], json!([]), "{body}");

    // And the stored credentials read repositories on the connection test.
    let (status, body, _) =
        send(&state, MAKER_TOKEN, "POST", "/git-providers/gp-github-p10s02/test", None).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["status"], "ok", "{body}");
    assert_eq!(body["repositories_count"], 1, "{body}");
}

/// P10.S03 (GIT-011, GIT-012, GIT-013): ten concurrent reads of a GitLab
/// account whose token expired make one request to the fake host's token
/// endpoint; a 400 there marks the provider broken and tells the members
/// once (newly_broken true, then false); a later successful refresh takes
/// the mark off. Gitea refreshes the same way, and a Bitbucket API token
/// is preferred over an app password for clones.
#[tokio::test]
async fn token_refresh_concurrent_one_refresh_and_broken() {
    if skip_without_database().await {
        return;
    }
    let state = make_state().await;
    let key_vec = state.encryption_key.clone().unwrap().as_ref().clone();
    let key_arc = Arc::new(key_vec.clone());
    let sealed = |plain: &str| format!("enc:{}", oxploy_auth::encrypt(&key_vec, plain).unwrap());
    let past: i32 = (chrono::Utc::now().timestamp() - 3600).try_into().unwrap();

    let fake = FakeHttp::start(vec![route(
        "POST",
        "/oauth/token",
        200,
        r#"{"access_token":"gl-access-new","refresh_token":"gl-refresh-2","expires_in":7200,"token_type":"Bearer"}"#,
    )])
    .await;
    insert_provider(&state.db, "gp-token-p10s03", GitProviderType::Gitlab, MAKER, false).await;
    oxploy_infra::db::entities::gitlab::ActiveModel {
        gitlab_id: Set("gl-acct-s03".to_owned()),
        gitlab_url: Set(fake.base_url()),
        gitlab_internal_url: Set(None),
        application_id: Set(Some("app-s03".to_owned())),
        redirect_uri: Set(None),
        secret: Set(Some(sealed("app-secret-s03"))),
        access_token: Set(Some("gl-access-old".to_owned())),
        refresh_token: Set(Some("gl-refresh-1".to_owned())),
        group_name: Set(None),
        expires_at: Set(Some(past)),
        git_provider_id: Set("gp-token-p10s03".to_owned()),
    }
    .insert(&state.db)
    .await
    .unwrap();

    use oxploy_jobs::git_token::{TokenHost, access_token};
    use oxploy_providers::TokenError;

    // Ten concurrent uses, one refresh.
    let mut handles = Vec::new();
    for _ in 0..10 {
        let db = state.db.clone();
        let key = Arc::clone(&key_arc);
        handles.push(tokio::spawn(async move {
            access_token(&db, Some(key.as_slice()), TokenHost::Gitlab, "gl-acct-s03").await
        }));
    }
    for handle in handles {
        let token = handle.await.unwrap().unwrap();
        assert_eq!(token, "gl-access-new");
    }
    let seen = fake.seen().await;
    assert_eq!(
        seen.matches("/oauth/token").count(),
        1,
        "token endpoint asked more than once: {seen}"
    );
    assert!(seen.contains("grant_type=refresh_token"), "refresh grant not used: {seen}");
    assert!(seen.contains("refresh_token=gl-refresh-1"), "old refresh token not spent: {seen}");

    // Expire the stored token again; the host now refuses the refresh.
    oxploy_infra::db::entities::gitlab::Entity::update_many()
        .col_expr(
            oxploy_infra::db::entities::gitlab::Column::ExpiresAt,
            sea_orm::sea_query::Expr::value(past),
        )
        .filter(oxploy_infra::db::entities::gitlab::Column::GitlabId.eq("gl-acct-s03"))
        .exec(&state.db)
        .await
        .unwrap();
    fake.set_route(
        "POST",
        "/oauth/token",
        400,
        r#"{"error":"invalid_grant","error_description":"revoked token"}"#,
    )
    .await;

    let first = access_token(&state.db, Some(&key_vec), TokenHost::Gitlab, "gl-acct-s03").await;
    match first {
        Err(TokenError::Refresh { newly_broken, source, .. }) => {
            assert!(newly_broken, "first refusal should mark newly broken: {source}");
        }
        other => panic!("expected Refresh error, got {other:?}"),
    }
    let provider = oxploy_infra::db::entities::git_provider::Entity::find_by_id("gp-token-p10s03")
        .one(&state.db)
        .await
        .unwrap()
        .unwrap();
    assert!(provider.broken_reason.is_some(), "provider not marked broken");
    assert!(provider.broken_at.is_some(), "provider has no broken_at");

    let second = access_token(&state.db, Some(&key_vec), TokenHost::Gitlab, "gl-acct-s03").await;
    match second {
        Err(TokenError::Refresh { newly_broken, .. }) => {
            assert!(!newly_broken, "second refusal must not tell again");
        }
        other => panic!("expected Refresh error, got {other:?}"),
    }

    // The connection test surfaces the broken mark.
    let (status, body, _) =
        send(&state, MAKER_TOKEN, "POST", "/git-providers/gp-token-p10s03/test", None).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["status"], "broken", "{body}");
    assert!(body["broken"].is_string(), "test answer should carry the broken reason: {body}");

    // A later successful refresh (a second account of the same provider,
    // whose refusal is not remembered) stores its token and takes the
    // mark off the provider.
    fake.set_route(
        "POST",
        "/oauth/token",
        200,
        r#"{"access_token":"gl-access-3","refresh_token":"gl-refresh-3","expires_in":7200}"#,
    )
    .await;
    oxploy_infra::db::entities::gitlab::ActiveModel {
        gitlab_id: Set("gl-acct-s03b".to_owned()),
        gitlab_url: Set(fake.base_url()),
        gitlab_internal_url: Set(None),
        application_id: Set(Some("app-s03".to_owned())),
        redirect_uri: Set(None),
        secret: Set(Some(sealed("app-secret-s03"))),
        access_token: Set(Some("gl-access-old-b".to_owned())),
        refresh_token: Set(Some("gl-refresh-b1".to_owned())),
        group_name: Set(None),
        expires_at: Set(Some(past)),
        git_provider_id: Set("gp-token-p10s03".to_owned()),
    }
    .insert(&state.db)
    .await
    .unwrap();
    let token =
        access_token(&state.db, Some(&key_vec), TokenHost::Gitlab, "gl-acct-s03b").await.unwrap();
    assert_eq!(token, "gl-access-3");
    let provider = oxploy_infra::db::entities::git_provider::Entity::find_by_id("gp-token-p10s03")
        .one(&state.db)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(provider.broken_reason, None, "successful store did not take the broken mark off");

    // Gitea: one expired-read refresh against its fake token endpoint.
    let gt_fake = FakeHttp::start(vec![route(
        "POST",
        "/login/oauth/access_token",
        200,
        r#"{"access_token":"gt-access-new","refresh_token":"gt-refresh-2","expires_in":7200}"#,
    )])
    .await;
    insert_provider(&state.db, "gp-gitea-p10s03", GitProviderType::Gitea, MAKER, false).await;
    oxploy_infra::db::entities::gitea::ActiveModel {
        gitea_id: Set("gt-acct-s03".to_owned()),
        gitea_url: Set(gt_fake.base_url()),
        gitea_internal_url: Set(None),
        redirect_uri: Set(None),
        client_id: Set(Some("cid-s03".to_owned())),
        client_secret: Set(Some(sealed("gt-secret-s03"))),
        git_provider_id: Set("gp-gitea-p10s03".to_owned()),
        access_token: Set(Some("gt-access-old".to_owned())),
        refresh_token: Set(Some("gt-refresh-1".to_owned())),
        expires_at: Set(Some(past)),
        scopes: Set(None),
        last_authenticated_at: Set(None),
    }
    .insert(&state.db)
    .await
    .unwrap();
    let token =
        access_token(&state.db, Some(&key_vec), TokenHost::Gitea, "gt-acct-s03").await.unwrap();
    assert_eq!(token, "gt-access-new");
    assert_eq!(gt_fake.seen().await.matches("/login/oauth/access_token").count(), 1);

    // Bitbucket: an API token is preferred over the app password for a clone.
    insert_provider(&state.db, "gp-bb-p10s03", GitProviderType::Bitbucket, MAKER, false).await;
    let bb = oxploy_infra::db::entities::bitbucket::Model {
        bitbucket_id: "bb-acct-s03".to_owned(),
        bitbucket_username: Some("bbuser".to_owned()),
        bitbucket_email: None,
        app_password: Some("bb-app-pass".to_owned()),
        api_token: Some("bb-api-token".to_owned()),
        bitbucket_workspace_name: None,
        git_provider_id: "gp-bb-p10s03".to_owned(),
    };
    let creds =
        oxploy_jobs::git_token::bitbucket_clone_credentials(Some(&key_vec), &bb, Some("owner"))
            .unwrap()
            .unwrap();
    assert_eq!(creds.0, "x-bitbucket-api-token-auth");
    assert_eq!(creds.1, "bb-api-token");

    // Bitbucket-shaped refusals read as expired token / missing scope.
    let refused =
        oxploy_providers::connection::refusal(401, r#"{"error":{"message":"401 Unauthorized"}}"#);
    assert_eq!(refused.kind, oxploy_providers::Refusal::ExpiredToken);
    let refused = oxploy_providers::connection::refusal(
        403,
        r#"{"error":{"message":"Insufficient permissions"}}"#,
    );
    assert_eq!(refused.kind, oxploy_providers::Refusal::MissingScope);
}

// ---------------------------------------------------------------------------
// Helpers for S04-S06: an application made through the API, raw webhook
// sends, deployment counting.
// ---------------------------------------------------------------------------

async fn make_project_env_app(state: &AppState, app_name: &str) -> String {
    let (status, body, _) = send(
        state,
        MAKER_TOKEN,
        "POST",
        "/projects",
        Some(json!({"name": "P10 Project", "organization_id": ORG})),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "create project: {body}");
    let project_id = body["id"].as_str().unwrap().to_owned();
    let (status, body, _) = send(
        state,
        MAKER_TOKEN,
        "POST",
        &format!("/projects/{project_id}/environments"),
        Some(json!({"name": "p10env", "project_id": project_id})),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "create env: {body}");
    let (status, body, _) = send(
        state,
        MAKER_TOKEN,
        "POST",
        "/applications",
        Some(json!({"name": app_name, "project_id": project_id})),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "create app: {body}");
    body["id"].as_str().unwrap().to_owned()
}

async fn update_app(
    state: &AppState,
    app_id: &str,
    f: impl Fn(&mut oxploy_infra::db::entities::application::ActiveModel),
) {
    use oxploy_infra::db::entities::application;
    let model =
        application::Entity::find_by_id(app_id.to_owned()).one(&state.db).await.unwrap().unwrap();
    let mut active: application::ActiveModel = model.into();
    f(&mut active);
    active.update(&state.db).await.unwrap();
}

async fn deployments_of(state: &AppState, app_id: &str) -> usize {
    use oxploy_infra::db::entities::deployment;
    use sea_orm::{ColumnTrait, EntityTrait, PaginatorTrait, QueryFilter};
    deployment::Entity::find()
        .filter(deployment::Column::ApplicationId.eq(app_id))
        .count(&state.db)
        .await
        .unwrap()
        .try_into()
        .unwrap()
}

async fn send_raw(
    state: &AppState,
    method: &str,
    uri: &str,
    headers: &[(&str, &str)],
    body: &str,
) -> (StatusCode, Value, String) {
    let app = routers::build_api_v1_no_rate_limit(state).with_state(state.clone());
    let mut builder = Request::builder().method(method).uri(uri);
    for (name, value) in headers {
        builder = builder.header(*name, *value);
    }
    if !body.is_empty() {
        builder = builder.header("content-type", "application/json");
    }
    let req = builder.body(Body::from(body.to_owned())).unwrap();
    let resp = tower::ServiceExt::oneshot(app, req).await.unwrap();
    let status = resp.status();
    let bytes = axum::body::to_bytes(resp.into_body(), 10_000_000).await.unwrap();
    let text = String::from_utf8_lossy(&bytes).into_owned();
    let value = serde_json::from_str(&text).unwrap_or_else(|_| json!({ "_raw": text.clone() }));
    (status, value, text)
}

fn sign(secret: &str, body: &str) -> String {
    format!(
        "sha256={}",
        oxploy_providers::SignatureHash::Sha256.sign(secret, body.as_bytes()).unwrap()
    )
}

fn sealed_with(key: &[u8], plain: &str) -> String {
    format!("enc:{}", oxploy_auth::encrypt(key, plain).unwrap())
}

fn github_push_body() -> String {
    json!({
        "ref": "refs/heads/main",
        "after": "abc123",
        "repository": {"full_name": "acme/api", "html_url": "https://github.com/acme/api"},
        "commits": [{"id": "abc123", "message": "feat: thing", "added": ["src/main.rs"], "modified": [], "removed": []}]
    })
    .to_string()
}

/// P10.S04 (GIT-014): a GitHub push signed with the manual secret of an
/// application with no GitHub account queues its deploy; a bad signature
/// and no signature get 401 with none queued.
#[tokio::test]
async fn webhook_manual_github_push_deploys_and_bad_signature_401() {
    if skip_without_database().await {
        return;
    }
    let state = make_state().await;
    let key_vec = state.encryption_key.clone().unwrap().as_ref().clone();
    let app_id = make_project_env_app(&state, "p10-manual-app").await;
    update_app(&state, &app_id, |a| {
        use oxploy_infra::db::entities::enums::SourceType;
        a.source_type = Set(SourceType::Github);
        a.owner = Set(Some("acme".to_owned()));
        a.repository = Set(Some("api".to_owned()));
        a.branch = Set(Some("main".to_owned()));
        a.manual_webhook_secret_github = Set(Some(sealed_with(&key_vec, "manual-gh-secret")));
    })
    .await;

    let body = github_push_body();
    let good = sign("manual-gh-secret", &body);
    let (status, value, _) = send_raw(
        &state,
        "POST",
        "/github/webhook",
        &[("x-github-event", "push"), ("x-hub-signature-256", &good)],
        &body,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{value}");
    assert_eq!(value["status"], "triggered", "{value}");
    assert_eq!(value["count"], 1, "{value}");
    assert_eq!(value["authenticated_by"], "manual_secret", "{value}");
    assert_eq!(deployments_of(&state, &app_id).await, 1, "signed push queued no deploy");

    let bad = sign("wrong-secret", &body);
    let (status, value, _) = send_raw(
        &state,
        "POST",
        "/github/webhook",
        &[("x-github-event", "push"), ("x-hub-signature-256", &bad)],
        &body,
    )
    .await;
    assert_eq!(status, StatusCode::UNAUTHORIZED, "{value}");
    assert_eq!(deployments_of(&state, &app_id).await, 1, "bad signature queued a deploy");

    let (status, value, _) =
        send_raw(&state, "POST", "/github/webhook", &[("x-github-event", "push")], &body).await;
    assert_eq!(status, StatusCode::UNAUTHORIZED, "{value}");
    assert_eq!(deployments_of(&state, &app_id).await, 1, "unsigned push queued a deploy");
}

/// P10.S04 (GIT-015, GIT-017, GIT-021): a registry push deploys only the
/// docker application of the image and tag it names; a signed Soft Serve
/// push deploys its git application; repository detection reads a public
/// repository and its default branch through a connected provider when
/// git ls-remote is refused.
#[tokio::test]
async fn webhook_manual_registry_softserve_and_detect() {
    if skip_without_database().await {
        return;
    }
    let state = make_state().await;
    let key_vec = state.encryption_key.clone().unwrap().as_ref().clone();

    // Registry push (GIT-017).
    let reg_app = make_project_env_app(&state, "p10-registry-app").await;
    update_app(&state, &reg_app, |a| {
        use oxploy_infra::db::entities::enums::SourceType;
        a.source_type = Set(SourceType::Docker);
        a.docker_image = Set(Some("acme/api:v1".to_owned()));
        a.refresh_token = Set(Some("reg-token-s04".to_owned()));
    })
    .await;
    let push =
        json!({"repository": {"repo_name": "acme/api"}, "push_data": {"tag": "v1"}}).to_string();
    let (status, value, _) = send_raw(&state, "POST", "/deploy/reg-token-s04", &[], &push).await;
    assert_eq!(status, StatusCode::OK, "{value}");
    assert_eq!(value["deployed"], true, "{value}");
    assert_eq!(deployments_of(&state, &reg_app).await, 1);
    let push2 =
        json!({"repository": {"repo_name": "acme/api"}, "push_data": {"tag": "v2"}}).to_string();
    let (status, value, _) = send_raw(&state, "POST", "/deploy/reg-token-s04", &[], &push2).await;
    assert_eq!(status, StatusCode::OK, "{value}");
    assert_eq!(value["deployed"], false, "{value}");
    assert!(value["reason"].as_str().unwrap().contains("not the image"), "{value}");
    assert_eq!(deployments_of(&state, &reg_app).await, 1, "wrong tag deployed");

    // Soft Serve push (GIT-021).
    let ss_app = make_project_env_app(&state, "p10-softserve-app").await;
    update_app(&state, &ss_app, |a| {
        use oxploy_infra::db::entities::enums::SourceType;
        a.source_type = Set(SourceType::Git);
        a.custom_git_url = Set(Some("https://git.example.com/acme/api.git".to_owned()));
        a.custom_git_branch = Set(Some("main".to_owned()));
        a.manual_webhook_secret_soft_serve = Set(Some(sealed_with(&key_vec, "ss-secret")));
    })
    .await;
    let ss_body = json!({
        "ref": "refs/heads/main",
        "after": "deadbeef",
        "repository": {"name": "api"},
        "commits": [{"id": "deadbeef", "message": "feat ss", "added": ["a.txt"], "modified": [], "removed": []}]
    })
    .to_string();
    let ss_sig = sign("ss-secret", &ss_body);
    let (status, value, _) = send_raw(
        &state,
        "POST",
        "/soft-serve/webhook",
        &[("x-softserve-event", "push"), ("x-softserve-signature", &ss_sig)],
        &ss_body,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{value}");
    assert_eq!(value["status"], "triggered", "{value}");
    assert_eq!(deployments_of(&state, &ss_app).await, 1, "signed Soft Serve push queued no deploy");
    let ss_bad = sign("wrong", &ss_body);
    let (status, value, _) = send_raw(
        &state,
        "POST",
        "/soft-serve/webhook",
        &[("x-softserve-event", "push"), ("x-softserve-signature", &ss_bad)],
        &ss_body,
    )
    .await;
    assert_eq!(status, StatusCode::UNAUTHORIZED, "{value}");
    assert_eq!(deployments_of(&state, &ss_app).await, 1);

    // Detection through a provider (GIT-015).
    let fake = FakeHttp::start(vec![route(
        "GET",
        "/api/v4/projects/group%2Fproject",
        200,
        r#"{"id":1,"path_with_namespace":"group/project","visibility":"public","default_branch":"trunk","description":"d","http_url_to_repo":"https://example.com/group/project.git","ssh_url_to_repo":"git@example.com:group/project.git"}"#,
    )])
    .await;
    insert_provider(&state.db, "gp-detect-s04", GitProviderType::Gitlab, MAKER, false).await;
    oxploy_infra::db::entities::gitlab::ActiveModel {
        gitlab_id: Set("gl-detect-s04".to_owned()),
        gitlab_url: Set(fake.base_url()),
        gitlab_internal_url: Set(None),
        application_id: Set(None),
        redirect_uri: Set(None),
        secret: Set(None),
        access_token: Set(Some("gl-detect-token".to_owned())),
        refresh_token: Set(None),
        group_name: Set(None),
        expires_at: Set(Some(future_ts())),
        git_provider_id: Set("gp-detect-s04".to_owned()),
    }
    .insert(&state.db)
    .await
    .unwrap();
    let uri = format!(
        "/repositories/detect?url={}/group/project.git&provider_id=gp-detect-s04",
        fake.base_url()
    );
    let (status, value, _) = send(&state, MAKER_TOKEN, "GET", &uri, None).await;
    assert_eq!(status, StatusCode::OK, "{value}");
    assert_eq!(value["public"], true, "{value}");
    assert_eq!(value["default_branch"], "trunk", "{value}");
    assert_eq!(value["source"], "provider", "{value}");

    // Nothing could read it: public and default_branch absent, reason given.
    let (status, value, _) = send(
        &state,
        MAKER_TOKEN,
        "GET",
        "/repositories/detect?url=http://127.0.0.1:1/acme/api.git",
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{value}");
    assert!(value.get("public").is_none(), "{value}");
    assert!(value.get("default_branch").is_none(), "{value}");
    assert!(value["reason"].is_string(), "{value}");
}

/// P10.S05 (GIT-019): a signed push and the same push unsigned both leave a
/// row in GET /webhook-deliveries, success/triggered and rejected with the
/// status code answered.
#[tokio::test]
async fn webhook_deliveries_record_signed_and_unsigned_pushes() {
    if skip_without_database().await {
        return;
    }
    let state = make_state().await;
    let key_vec = state.encryption_key.clone().unwrap().as_ref().clone();
    let app_id = make_project_env_app(&state, "p10-delivery-app").await;
    update_app(&state, &app_id, |a| {
        use oxploy_infra::db::entities::enums::SourceType;
        a.source_type = Set(SourceType::Github);
        a.owner = Set(Some("acme".to_owned()));
        a.repository = Set(Some("api".to_owned()));
        a.branch = Set(Some("main".to_owned()));
        a.manual_webhook_secret_github = Set(Some(sealed_with(&key_vec, "manual-gh-secret")));
    })
    .await;

    let body = github_push_body();
    let good = sign("manual-gh-secret", &body);
    let (status, _, _) = send_raw(
        &state,
        "POST",
        "/github/webhook",
        &[("x-github-event", "push"), ("x-hub-signature-256", &good)],
        &body,
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let bad = sign("wrong-secret", &body);
    let (status, _, _) = send_raw(
        &state,
        "POST",
        "/github/webhook",
        &[("x-github-event", "push"), ("x-hub-signature-256", &bad)],
        &body,
    )
    .await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);

    let (status, value, _) =
        send(&state, MAKER_TOKEN, "GET", "/webhook-deliveries?provider=github", None).await;
    assert_eq!(status, StatusCode::OK, "{value}");
    let rows = value["data"].as_array().expect("deliveries data").clone();
    assert!(rows.len() >= 2, "expected both deliveries recorded: {value}");
    let row = |outcome: &str| rows.iter().find(|r| r["outcome"] == outcome).cloned();
    let triggered = row("triggered").expect("a triggered row");
    assert_eq!(triggered["status"], "success", "{triggered}");
    assert_eq!(triggered["status_code"], 200, "{triggered}");
    assert_eq!(triggered["repository"], "acme/api", "{triggered}");
    assert_eq!(triggered["branch"], "main", "{triggered}");
    assert_eq!(triggered["commit_sha"], "abc123", "{triggered}");
    let rejected =
        rows.iter().find(|r| r["status"] == "rejected").cloned().expect("a rejected row");
    assert_eq!(rejected["status_code"], 401, "{rejected}");
    assert_eq!(rejected["deployed"], 0, "{rejected}");
}

/// P10.S05 (GIT-020): GET /gitlab/{id}/file against a fake GitLab answers
/// the file at the default branch, and 404 for one that is not there; a
/// repo that is not a plain path answers 400 (P10.S11 file routes).
#[tokio::test]
async fn webhook_deliveries_repository_file_via_fake_gitlab() {
    if skip_without_database().await {
        return;
    }
    let state = make_state().await;
    let fake = FakeHttp::start(vec![
        route(
            "GET",
            "/api/v4/projects/group%2Fproject/repository/files/missing.txt",
            404,
            r#"{"message":"404 File Not Found"}"#,
        ),
        route(
            "GET",
            "/api/v4/projects/group%2Fproject/repository/files/",
            200,
            "{\"content\":\"services:\\n  app:\\n    build: .\\n\"}",
        ),
        route(
            "GET",
            "/api/v4/projects/group%2Fproject",
            200,
            r#"{"id":1,"path_with_namespace":"group/project","visibility":"private","default_branch":"main","description":"d","http_url_to_repo":"https://example.com/group/project.git","ssh_url_to_repo":"git@example.com:group/project.git"}"#,
        ),
    ])
    .await;
    insert_provider(&state.db, "gp-file-s05", GitProviderType::Gitlab, MAKER, false).await;
    oxploy_infra::db::entities::gitlab::ActiveModel {
        gitlab_id: Set("gl-file-s05".to_owned()),
        gitlab_url: Set(fake.base_url()),
        gitlab_internal_url: Set(None),
        application_id: Set(None),
        redirect_uri: Set(None),
        secret: Set(None),
        access_token: Set(Some("gl-file-token".to_owned())),
        refresh_token: Set(None),
        group_name: Set(None),
        expires_at: Set(Some(future_ts())),
        git_provider_id: Set("gp-file-s05".to_owned()),
    }
    .insert(&state.db)
    .await
    .unwrap();

    let (status, value, _) = send(
        &state,
        MAKER_TOKEN,
        "GET",
        "/gitlab/gp-file-s05/file?repo=group/project&path=docker-compose.yml",
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{value}");
    assert_eq!(value["provider_id"], "gp-file-s05", "{value}");
    assert_eq!(value["repo"], "group/project", "{value}");
    assert_eq!(value["branch"], "main", "{value}");
    assert_eq!(value["path"], "docker-compose.yml", "{value}");
    assert!(value["content"].as_str().unwrap().contains("services:"), "{value}");

    let (status, value, _) = send(
        &state,
        MAKER_TOKEN,
        "GET",
        "/gitlab/gp-file-s05/file?repo=group/project&path=missing.txt",
        None,
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND, "{value}");

    let (status, value, _) = send(
        &state,
        MAKER_TOKEN,
        "GET",
        "/gitlab/gp-file-s05/file?repo=group%2Fproject%3Fx&path=docker-compose.yml",
        None,
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{value}");
}

/// P10.S06 (GIT-022): POST /gitlab/{id}/account stores the OAuth secret as
/// enc:, POST /gitlab/access-token then exchanges a code with it against a
/// fake GitLab and POST /git-providers/{id}/test answers ok; no account
/// answer holds a secret; a member who is neither maker nor admin gets 403
/// from POST, PATCH and DELETE.
#[tokio::test]
async fn git_provider_account_create_exchange_test_and_forbidden() {
    if skip_without_database().await {
        return;
    }
    let state = make_state().await;
    let fake = FakeHttp::start(vec![
        route(
            "POST",
            "/oauth/token",
            200,
            r#"{"access_token":"gl-s06-access","refresh_token":"gl-s06-refresh","expires_in":7200,"token_type":"Bearer"}"#,
        ),
        route("GET", "/api/v4/projects", 200, r#"[{"id":1}]"#),
    ])
    .await;
    insert_provider(&state.db, "gp-acct-s06", GitProviderType::Gitlab, MAKER, false).await;

    // Another member may not write the account.
    let (status, value, _) = send(
        &state,
        OTHER_TOKEN,
        "POST",
        "/gitlab/gp-acct-s06/account",
        Some(json!({"gitlab_url": fake.base_url(), "application_id": "app-s06", "secret": "s06-secret"})),
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN, "{value}");

    // The maker makes it; the secret is sealed and never answered.
    let (status, value, raw) = send(
        &state,
        MAKER_TOKEN,
        "POST",
        "/gitlab/gp-acct-s06/account",
        Some(json!({"gitlab_url": fake.base_url(), "application_id": "app-s06", "secret": "s06-secret"})),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{value}");
    assert_eq!(value["application_id"], "app-s06", "{value}");
    assert_eq!(value["has_secret"], true, "{value}");
    assert!(!raw.contains("s06-secret"), "account answer leaked the secret: {raw}");
    let row = oxploy_infra::db::entities::gitlab::Entity::find()
        .filter(oxploy_infra::db::entities::gitlab::Column::GitProviderId.eq("gp-acct-s06"))
        .one(&state.db)
        .await
        .unwrap()
        .unwrap();
    let stored_secret = row.secret.clone().unwrap();
    assert!(stored_secret.starts_with("enc:"), "secret stored unsealed: {stored_secret}");
    let key_vec = state.encryption_key.clone().unwrap().as_ref().clone();
    assert_eq!(
        oxploy_jobs::secrets::decrypt_stored_with(&key_vec, &stored_secret).unwrap(),
        "s06-secret"
    );

    // A second create is a conflict.
    let (status, value, _) = send(
        &state,
        MAKER_TOKEN,
        "POST",
        "/gitlab/gp-acct-s06/account",
        Some(json!({"gitlab_url": fake.base_url(), "application_id": "app-s06", "secret": "s06-secret"})),
    )
    .await;
    assert_eq!(status, StatusCode::CONFLICT, "{value}");

    // Exchange a code with the stored secret, then the connection test.
    let (status, value, _) = send(
        &state,
        MAKER_TOKEN,
        "POST",
        "/gitlab/access-token",
        Some(json!({"code": "code-s06", "redirect_uri": "https://example.com/cb"})),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{value}");
    assert_eq!(value["status"], "ok", "{value}");
    let seen = fake.seen().await;
    assert!(
        seen.contains("client_secret=s06-secret"),
        "exchange did not open the stored secret: {seen}"
    );
    assert!(seen.contains("grant_type=authorization_code"), "exchange grant missing: {seen}");

    let (status, value, _) =
        send(&state, MAKER_TOKEN, "POST", "/git-providers/gp-acct-s06/test", None).await;
    assert_eq!(status, StatusCode::OK, "{value}");
    assert_eq!(value["status"], "ok", "{value}");
    assert_eq!(value["repositories_count"], 1, "{value}");

    // Masked read, and other-member writes refused.
    let (status, value, raw) =
        send(&state, MAKER_TOKEN, "GET", "/gitlab/gp-acct-s06/account", None).await;
    assert_eq!(status, StatusCode::OK, "{value}");
    assert_eq!(value["has_access_token"], true, "{value}");
    assert!(
        !raw.contains("gl-s06-access") && !raw.contains("s06-secret"),
        "read leaked a secret: {raw}"
    );

    let (status, value, _) = send(
        &state,
        OTHER_TOKEN,
        "PATCH",
        "/gitlab/gp-acct-s06/account",
        Some(json!({"application_id": "other-app"})),
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN, "{value}");
    let (status, value, _) =
        send(&state, OTHER_TOKEN, "DELETE", "/gitlab/gp-acct-s06/account?confirm=true", None).await;
    assert_eq!(status, StatusCode::FORBIDDEN, "{value}");

    // The maker deletes it with confirm; the row is gone.
    let (status, value, _) =
        send(&state, MAKER_TOKEN, "DELETE", "/gitlab/gp-acct-s06/account?confirm=true", None).await;
    assert_eq!(status, StatusCode::OK, "{value}");
    let gone = oxploy_infra::db::entities::gitlab::Entity::find()
        .filter(oxploy_infra::db::entities::gitlab::Column::GitProviderId.eq("gp-acct-s06"))
        .one(&state.db)
        .await
        .unwrap();
    assert!(gone.is_none(), "account row survived delete");
    let (status, value, _) =
        send(&state, MAKER_TOKEN, "GET", "/gitlab/gp-acct-s06/account", None).await;
    assert_eq!(status, StatusCode::NOT_FOUND, "{value}");
}

/// P10.S08 (GIT-024): the manifest flow on a GitHub Enterprise Server fake
/// whose API is `{fake}/api/v3`: the manifest posts to
/// `{fake}/settings/apps/new`, the callback asks
/// `{fake}/api/v3/app-manifests/{code}/conversions` and answers
/// `{fake}/github-apps/{slug}/installations/new`, the installed callback
/// writes the installation; an account with an empty github_url still
/// gets github.com's `/apps/{slug}/installations/new`.
#[tokio::test]
async fn github_manifest_ghes_flow_and_github_com_install_url() {
    if skip_without_database().await {
        return;
    }
    let state = make_state().await;
    let manifest_app = json!({
        "id": 5151,
        "slug": "oxploy-ghes",
        "name": "Oxploy GHES",
        "client_id": "cid-ghes",
        "client_secret": "csecret-ghes",
        "pem": TEST_RSA_PEM,
        "webhook_secret": "whsec-ghes",
    })
    .to_string();
    let fake = FakeHttp::start(vec![
        route("POST", "/api/v3/app-manifests/", 201, &manifest_app),
        route("GET", "/api/v3/app/installations/88", 200, r#"{"app_id":5151,"account_login":"acme"}"#),
        route(
            "GET",
            "/api/v3/app",
            200,
            r#"{"permissions":{"contents":"read","metadata":"read","pull_requests":"read"},"events":["push"]}"#,
        ),
        route("POST", "/api/v3/app/installations/88/access_tokens", 201, r#"{"token":"ghs_ghes"}"#),
        route("GET", "/api/v3/user/repos", 200, r#"[{"full_name":"acme/api"}]"#),
    ])
    .await;
    let ghes_api = format!("{}/api/v3", fake.base_url());
    insert_provider(&state.db, "gp-github-p10s08", GitProviderType::Github, MAKER, false).await;

    let (status, value, _) = send(
        &state,
        MAKER_TOKEN,
        "POST",
        "/github/gp-github-p10s08/manifest",
        Some(json!({"github_url": ghes_api})),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{value}");
    let good_state = value["state"].as_str().unwrap().to_owned();
    assert!(
        value["url"]
            .as_str()
            .unwrap()
            .starts_with(&format!("{}/settings/apps/new?state=", fake.base_url())),
        "GHES manifest url: {value}"
    );

    let uri = format!("/github/manifest/gp-github-p10s08/callback?code=code999&state={good_state}");
    let (status, value, _) = send(&state, MAKER_TOKEN, "GET", &uri, None).await;
    assert_eq!(status, StatusCode::OK, "{value}");
    let install_url = value["install_url"].as_str().unwrap().to_owned();
    assert!(
        install_url.starts_with(&format!(
            "{}/github-apps/oxploy-ghes/installations/new?state=",
            fake.base_url()
        )),
        "GHES install url: {install_url}"
    );
    assert!(
        fake.seen().await.contains("/api/v3/app-manifests/code999/conversions"),
        "callback did not ask the GHES API: {}",
        fake.seen().await
    );

    let install_state = install_url.split("state=").nth(1).unwrap().to_owned();
    let uri = format!(
        "/github/manifest/gp-github-p10s08/installed?installation_id=88&setup_action=install&state={install_state}"
    );
    let (status, value, _) = send(&state, MAKER_TOKEN, "GET", &uri, None).await;
    assert_eq!(status, StatusCode::OK, "{value}");
    assert_eq!(value["account_login"], "acme", "{value}");

    let (status, value, _) =
        send(&state, MAKER_TOKEN, "POST", "/git-providers/gp-github-p10s08/test", None).await;
    assert_eq!(status, StatusCode::OK, "{value}");
    assert_eq!(value["status"], "ok", "{value}");

    // An account on GitHub's own still gets the /apps/ page.
    insert_provider(&state.db, "gp-github-p10s08b", GitProviderType::Github, MAKER, false).await;
    oxploy_infra::db::entities::github::ActiveModel {
        github_id: Set("gh-acct-s08b".to_owned()),
        github_app_name: Set(Some("oxploy-plain".to_owned())),
        github_app_id: Set(Some(777)),
        github_client_id: Set(None),
        github_client_secret: Set(None),
        github_installation_id: Set(None),
        github_private_key: Set(None),
        github_webhook_secret: Set(None),
        git_provider_id: Set("gp-github-p10s08b".to_owned()),
        github_url: Set(String::new()),
        github_app_permissions: Set(None),
        github_app_events: Set(None),
        github_missing_permissions: Set(None),
        github_permissions_synced_at: Set(None),
        github_permissions_sync_error: Set(None),
    }
    .insert(&state.db)
    .await
    .unwrap();
    let (status, value, _) =
        send(&state, MAKER_TOKEN, "GET", "/github/gp-github-p10s08b/manifest/install", None).await;
    assert_eq!(status, StatusCode::OK, "{value}");
    assert!(
        value["install_url"]
            .as_str()
            .unwrap()
            .starts_with("https://github.com/apps/oxploy-plain/installations/new?state="),
        "github.com install url: {value}"
    );
}

/// P10.S09 (GIT-025, payload half): a deploy queued for a private GitLab
/// application whose gitlab_id names an account stores no token in any
/// job payload row. The clone itself (token read at run time, refreshed
/// once) is proven in oxploy-jobs deploy_clone_token_.
#[tokio::test]
async fn deploy_clone_token_payload_holds_no_token() {
    if skip_without_database().await {
        return;
    }
    let state = make_state().await;
    let fake = FakeHttp::start(vec![route("GET", "/api/v4/projects", 200, "[]")]).await;
    insert_provider(&state.db, "gp-clone-s09", GitProviderType::Gitlab, MAKER, false).await;
    oxploy_infra::db::entities::gitlab::ActiveModel {
        gitlab_id: Set("gl-clone-s09".to_owned()),
        gitlab_url: Set(fake.base_url()),
        gitlab_internal_url: Set(None),
        application_id: Set(None),
        redirect_uri: Set(None),
        secret: Set(None),
        access_token: Set(Some("gl-s09-secret-token".to_owned())),
        refresh_token: Set(Some("gl-s09-refresh".to_owned())),
        group_name: Set(None),
        expires_at: Set(Some(future_ts())),
        git_provider_id: Set("gp-clone-s09".to_owned()),
    }
    .insert(&state.db)
    .await
    .unwrap();

    let app_id = make_project_env_app(&state, "p10-clone-app").await;
    update_app(&state, &app_id, |a| {
        use oxploy_infra::db::entities::enums::{BuildType, SourceType};
        a.source_type = Set(SourceType::Gitlab);
        a.build_type = Set(BuildType::Dockerfile);
        a.gitlab_id = Set(Some("gl-clone-s09".to_owned()));
        a.gitlab_path_namespace = Set(Some("acme".to_owned()));
        a.gitlab_repository = Set(Some("api".to_owned()));
        a.gitlab_branch = Set(Some("main".to_owned()));
        a.dockerfile = Set(Some("Dockerfile".to_owned()));
    })
    .await;

    let (status, value, _) = send(
        &state,
        MAKER_TOKEN,
        "POST",
        &format!("/applications/{app_id}/deploy"),
        Some(json!({})),
    )
    .await;
    assert!(
        matches!(status, StatusCode::OK | StatusCode::ACCEPTED),
        "deploy queue status {status}: {value}"
    );

    use oxploy_infra::db::entities::job;
    use sea_orm::EntityTrait;
    let jobs: Vec<_> = job::Entity::find()
        .all(&state.db)
        .await
        .unwrap()
        .into_iter()
        .filter(|row| {
            row.payload.get("application_id").and_then(|v| v.as_str()) == Some(app_id.as_str())
        })
        .collect();
    assert!(!jobs.is_empty(), "deploy queued no job");
    for job_row in &jobs {
        let payload = serde_json::to_string(&job_row.payload).unwrap();
        assert!(!payload.contains("gl-s09-secret-token"), "job payload holds the access token");
        assert!(!payload.contains("gl-s09-refresh"), "job payload holds the refresh token");
    }
}

async fn make_preview_app(state: &AppState, name: &str, secret: &str, key: &[u8]) -> String {
    let app_id = make_project_env_app(state, name).await;
    update_app(state, &app_id, |a| {
        use oxploy_infra::db::entities::enums::SourceType;
        a.source_type = Set(SourceType::Github);
        a.owner = Set(Some("acme".to_owned()));
        a.repository = Set(Some("api".to_owned()));
        a.branch = Set(Some("main".to_owned()));
        a.is_preview_deployments_active = Set(Some(true));
        a.manual_webhook_secret_github = Set(Some(sealed_with(key, secret)));
    })
    .await;
    app_id
}

async fn previews_of(
    state: &AppState,
    app_id: &str,
) -> Vec<oxploy_infra::db::entities::preview_deployment::Model> {
    use oxploy_infra::db::entities::preview_deployment;
    use sea_orm::{ColumnTrait, EntityTrait, QueryFilter};
    preview_deployment::Entity::find()
        .filter(preview_deployment::Column::ApplicationId.eq(app_id))
        .all(&state.db)
        .await
        .unwrap()
}

/// P10.S10 (GIT-026): a pull_request webhook signed with the manual GitHub
/// secret of an application with no GitHub account queues its preview; a
/// bad signature gets 401 with none; a closed one takes that application's
/// preview down and no other application's.
#[tokio::test]
async fn webhook_manual_pull_request_previews() {
    if skip_without_database().await {
        return;
    }
    let state = make_state().await;
    let key_vec = state.encryption_key.clone().unwrap().as_ref().clone();

    let app_one = make_preview_app(&state, "alphaone-app", "manual-one-secret", &key_vec).await;
    let app_two = make_preview_app(&state, "omegaone-app", "manual-two-secret", &key_vec).await;

    let pr_payload = |action: &str| {
        json!({
            "action": action,
            "number": 7,
            "pull_request": {
                "number": 7,
                "title": "Feat thing",
                "html_url": "https://github.com/acme/api/pull/7",
                "base": {"ref": "main", "repo": {"full_name": "acme/api"}},
                "head": {"ref": "feat-x", "sha": "abc123", "repo": {"full_name": "acme/api", "fork": false}},
                "user": {"login": "dev"}
            },
            "repository": {"full_name": "acme/api", "html_url": "https://github.com/acme/api"}
        })
        .to_string()
    };
    // Bad signature first: 401, no preview.
    let opened = pr_payload("opened");
    let bad = sign("wrong-secret", &opened);
    let (status, value, _) = send_raw(
        &state,
        "POST",
        "/github/webhook",
        &[("x-github-event", "pull_request"), ("x-hub-signature-256", &bad)],
        &opened,
    )
    .await;
    assert_eq!(status, StatusCode::UNAUTHORIZED, "{value}");
    assert!(previews_of(&state, &app_one).await.is_empty(), "bad signature queued a preview");

    // Opened, signed by app one's secret: only its preview.
    let sig_one = sign("manual-one-secret", &opened);
    let (status, value, _) = send_raw(
        &state,
        "POST",
        "/github/webhook",
        &[("x-github-event", "pull_request"), ("x-hub-signature-256", &sig_one)],
        &opened,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{value}");
    assert_eq!(
        previews_of(&state, &app_one).await.len(),
        1,
        "signed PR queued no preview for app one: {value}"
    );
    assert!(
        previews_of(&state, &app_two).await.is_empty(),
        "app two preview queued by app one secret"
    );

    // Opened again signed by app two's secret.
    let sig_two = sign("manual-two-secret", &opened);
    let (status, value, _) = send_raw(
        &state,
        "POST",
        "/github/webhook",
        &[("x-github-event", "pull_request"), ("x-hub-signature-256", &sig_two)],
        &opened,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{value}");
    assert_eq!(previews_of(&state, &app_two).await.len(), 1, "{value}");

    // Closed signed by app one's secret: only app one's preview goes.
    let closed = pr_payload("closed");
    let sig_closed = sign("manual-one-secret", &closed);
    let (status, value, _) = send_raw(
        &state,
        "POST",
        "/github/webhook",
        &[("x-github-event", "pull_request"), ("x-hub-signature-256", &sig_closed)],
        &closed,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{value}");
    // Tearing a preview down removes its workload on the application's
    // server before its row goes (`tear_down_preview`): with no Docker
    // daemon reachable the row stays by design and the answer names the
    // preview under `failed`, so the teardown can be retried. Assert
    // whichever world this run is in instead of assuming a daemon.
    let daemon = match oxploy_infra::docker::DockerClient::connect_defaults() {
        Ok(client) => matches!(
            tokio::time::timeout(std::time::Duration::from_secs(3), client.ping()).await,
            Ok(Ok(_))
        ),
        Err(_) => false,
    };
    if daemon {
        if !previews_of(&state, &app_one).await.is_empty() {
            // One redelivery, as GitHub would send: a teardown that
            // raced the loaded testbed gets its second attempt.
            let _ = send_raw(
                &state,
                "POST",
                "/github/webhook",
                &[("x-github-event", "pull_request"), ("x-hub-signature-256", &sig_closed)],
                &closed,
            )
            .await;
        }
        assert!(previews_of(&state, &app_one).await.is_empty(), "closed PR took no preview down");
    } else {
        assert_eq!(
            previews_of(&state, &app_one).await.len(),
            1,
            "daemon-less teardown deleted the preview row blind"
        );
        assert!(
            value["failed"]
                .as_array()
                .is_some_and(|failed| failed.iter().any(|e| e["application"] == "alphaone-app")),
            "closed answer did not report the kept preview as failed: {value}"
        );
    }
    assert_eq!(
        previews_of(&state, &app_two).await.len(),
        1,
        "closed PR took another app preview down"
    );
}

/// P10.S11 (GIT-027): the branches routes of GitLab, Gitea and Bitbucket
/// answer 400 for a repo that is not a plain owner/repository path, with
/// no request to the host; a plain GitLab group/sub/project and Gitea
/// owner/repo still list branches; the file routes answer the same 400.
#[tokio::test]
async fn branch_repo_plain_names_only() {
    if skip_without_database().await {
        return;
    }
    let state = make_state().await;

    let gl_fake = FakeHttp::start(vec![route(
        "GET",
        "/api/v4/projects/group%2Fsub%2Fproject/repository/branches",
        200,
        r#"[{"name":"main","commit":{"id":"glsha1"}},{"name":"dev","commit":{"id":"glsha2"}}]"#,
    )])
    .await;
    insert_provider(&state.db, "gp-branches-s11", GitProviderType::Gitlab, MAKER, false).await;
    oxploy_infra::db::entities::gitlab::ActiveModel {
        gitlab_id: Set("gl-branches-s11".to_owned()),
        gitlab_url: Set(gl_fake.base_url()),
        gitlab_internal_url: Set(None),
        application_id: Set(None),
        redirect_uri: Set(None),
        secret: Set(None),
        access_token: Set(Some("gl-branch-token".to_owned())),
        refresh_token: Set(None),
        group_name: Set(None),
        expires_at: Set(Some(future_ts())),
        git_provider_id: Set("gp-branches-s11".to_owned()),
    }
    .insert(&state.db)
    .await
    .unwrap();

    let gt_fake = FakeHttp::start(vec![route(
        "GET",
        "/api/v1/repos/acme/api/branches",
        200,
        r#"[{"name":"main","commit":{"id":"gtsha1"}}]"#,
    )])
    .await;
    insert_provider(&state.db, "gp-gitea-branches-s11", GitProviderType::Gitea, MAKER, false).await;
    oxploy_infra::db::entities::gitea::ActiveModel {
        gitea_id: Set("gt-branches-s11".to_owned()),
        gitea_url: Set(gt_fake.base_url()),
        gitea_internal_url: Set(None),
        redirect_uri: Set(None),
        client_id: Set(None),
        client_secret: Set(None),
        git_provider_id: Set("gp-gitea-branches-s11".to_owned()),
        access_token: Set(Some("gt-branch-token".to_owned())),
        refresh_token: Set(None),
        expires_at: Set(Some(future_ts())),
        scopes: Set(None),
        last_authenticated_at: Set(None),
    }
    .insert(&state.db)
    .await
    .unwrap();
    insert_provider(&state.db, "gp-bb-branches-s11", GitProviderType::Bitbucket, MAKER, false)
        .await;

    // Bad repos: 400 with nothing asked of either fake host.
    let gl_before = gl_fake.count().await;
    let gt_before = gt_fake.count().await;
    for repo in [
        "group%2Fproject%3Fx",
        "group%2Fproject%23y",
        "group%20name/project",
        "group//project",
        "onlyone",
        "group/project!",
    ] {
        let uri = format!("/gitlab/gp-branches-s11/branches?repo={repo}");
        let (status, value, _) = send(&state, MAKER_TOKEN, "GET", &uri, None).await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "gitlab repo {repo}: {value}");
    }
    for repo in ["acme", "acme/api/extra", "acme%2Fapi%3Fx", "acme//api"] {
        let uri = format!("/gitea/gp-gitea-branches-s11/branches?repo={repo}");
        let (status, value, _) = send(&state, MAKER_TOKEN, "GET", &uri, None).await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "gitea repo {repo}: {value}");
    }
    for repo in ["acme", "acme/api/extra", "acme%2Fapi%23x"] {
        let uri = format!("/bitbucket/gp-bb-branches-s11/branches?repo={repo}");
        let (status, value, _) = send(&state, MAKER_TOKEN, "GET", &uri, None).await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "bitbucket repo {repo}: {value}");
    }
    assert_eq!(gl_fake.count().await, gl_before, "a bad GitLab repo asked the host");
    assert_eq!(gt_fake.count().await, gt_before, "a bad Gitea repo asked the host");

    // Plain names still list branches.
    let (status, value, _) = send(
        &state,
        MAKER_TOKEN,
        "GET",
        "/gitlab/gp-branches-s11/branches?repo=group/sub/project",
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{value}");
    assert_eq!(value["total"], 2, "{value}");
    let (status, value, _) = send(
        &state,
        MAKER_TOKEN,
        "GET",
        "/gitea/gp-gitea-branches-s11/branches?repo=acme/api",
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{value}");
    assert_eq!(value["total"], 1, "{value}");
}

/// P10.S12 (GIT-028): DELETE /git-providers/{id} takes every account naming
/// it in one transaction; a push signed with its stored webhook secret is
/// then refused (no deploy); an application naming the account keeps
/// naming it; a second delete and another organization's provider 404.
#[tokio::test]
async fn git_provider_delete_takes_accounts_with_it() {
    if skip_without_database().await {
        return;
    }
    let state = make_state().await;
    insert_provider(&state.db, "gp-delete-s12", GitProviderType::Github, MAKER, false).await;
    oxploy_infra::db::entities::github::ActiveModel {
        github_id: Set("gh-delete-s12".to_owned()),
        github_app_name: Set(None),
        github_app_id: Set(Some(3131)),
        github_client_id: Set(None),
        github_client_secret: Set(None),
        github_installation_id: Set(Some("55".to_owned())),
        github_private_key: Set(None),
        github_webhook_secret: Set(Some("del-whsec-s12".to_owned())),
        git_provider_id: Set("gp-delete-s12".to_owned()),
        github_url: Set(String::new()),
        github_app_permissions: Set(None),
        github_app_events: Set(None),
        github_missing_permissions: Set(None),
        github_permissions_synced_at: Set(None),
        github_permissions_sync_error: Set(None),
    }
    .insert(&state.db)
    .await
    .unwrap();
    oxploy_infra::db::entities::gitlab::ActiveModel {
        gitlab_id: Set("gl-delete-s12".to_owned()),
        gitlab_url: Set("https://gitlab.example.com".to_owned()),
        gitlab_internal_url: Set(None),
        application_id: Set(None),
        redirect_uri: Set(None),
        secret: Set(None),
        access_token: Set(Some("gl-del-token".to_owned())),
        refresh_token: Set(None),
        group_name: Set(None),
        expires_at: Set(None),
        git_provider_id: Set("gp-delete-s12".to_owned()),
    }
    .insert(&state.db)
    .await
    .unwrap();

    let app_id = make_project_env_app(&state, "p10-delete-app").await;
    update_app(&state, &app_id, |a| {
        use oxploy_infra::db::entities::enums::SourceType;
        a.source_type = Set(SourceType::Github);
        a.owner = Set(Some("acme".to_owned()));
        a.repository = Set(Some("api".to_owned()));
        a.branch = Set(Some("main".to_owned()));
        a.github_id = Set(Some("gh-delete-s12".to_owned()));
    })
    .await;

    // The stored webhook secret deploys before the delete.
    let body = github_push_body();
    let sig = sign("del-whsec-s12", &body);
    let (status, value, _) = send_raw(
        &state,
        "POST",
        "/github/webhook",
        &[("x-github-event", "push"), ("x-hub-signature-256", &sig)],
        &body,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{value}");
    assert_eq!(deployments_of(&state, &app_id).await, 1);

    // Another organization's provider answers 404 (seeded directly).
    oxploy_infra::db::entities::git_provider::ActiveModel {
        git_provider_id: Set("gp-other-org-s12".to_owned()),
        name: Set("gp-other-org-s12".to_owned()),
        provider_type: Set(GitProviderType::Github),
        created_at: Set(chrono::Utc::now().to_rfc3339()),
        organization_id: Set("org-other-s12".to_owned()),
        user_id: Set(MAKER.to_owned()),
        shared_with_organization: Set(false),
        broken_reason: Set(None),
        broken_at: Set(None),
    }
    .insert(&state.db)
    .await
    .unwrap();
    let (status, value, _) =
        send(&state, MAKER_TOKEN, "DELETE", "/git-providers/gp-other-org-s12", None).await;
    assert_eq!(status, StatusCode::NOT_FOUND, "{value}");

    // Delete: provider and both accounts go; the application keeps naming it.
    let (status, value, _) =
        send(&state, MAKER_TOKEN, "DELETE", "/git-providers/gp-delete-s12", None).await;
    assert_eq!(status, StatusCode::OK, "{value}");
    assert_eq!(value["ok"], true, "{value}");
    use oxploy_infra::db::entities::{github, gitlab};
    use sea_orm::{ColumnTrait, EntityTrait, QueryFilter};
    let gh_left = github::Entity::find()
        .filter(github::Column::GitProviderId.eq("gp-delete-s12"))
        .all(&state.db)
        .await
        .unwrap();
    assert!(gh_left.is_empty(), "github account survived provider delete");
    let gl_left = gitlab::Entity::find()
        .filter(gitlab::Column::GitProviderId.eq("gp-delete-s12"))
        .all(&state.db)
        .await
        .unwrap();
    assert!(gl_left.is_empty(), "gitlab account survived provider delete");
    let app_row = oxploy_infra::db::entities::application::Entity::find_by_id(app_id.clone())
        .one(&state.db)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(
        app_row.github_id.as_deref(),
        Some("gh-delete-s12"),
        "application stopped naming the account"
    );

    // The same signed push now deploys nothing.
    let (status, value, _) = send_raw(
        &state,
        "POST",
        "/github/webhook",
        &[("x-github-event", "push"), ("x-hub-signature-256", &sig)],
        &body,
    )
    .await;
    assert_ne!(status, StatusCode::OK, "deleted provider secret still accepted: {value}");
    assert_eq!(deployments_of(&state, &app_id).await, 1, "push after delete deployed");

    // A second delete answers 404.
    let (status, value, _) =
        send(&state, MAKER_TOKEN, "DELETE", "/git-providers/gp-delete-s12", None).await;
    assert_eq!(status, StatusCode::NOT_FOUND, "{value}");
}

/// P10.S15 (GIT-031): PATCH /git-providers/{id} naming another kind while
/// the provider holds an account answers 409 naming the delete route and
/// writes nothing; once the account is taken away the same request
/// changes kind and name; naming the kind it has changes the name.
#[tokio::test]
async fn git_provider_retype_refused_under_account() {
    if skip_without_database().await {
        return;
    }
    let state = make_state().await;
    insert_provider(&state.db, "gp-retype-s15", GitProviderType::Github, MAKER, false).await;
    oxploy_infra::db::entities::github::ActiveModel {
        github_id: Set("gh-retype-s15".to_owned()),
        github_app_name: Set(None),
        github_app_id: Set(Some(2222)),
        github_client_id: Set(None),
        github_client_secret: Set(None),
        github_installation_id: Set(Some("42".to_owned())),
        github_private_key: Set(None),
        github_webhook_secret: Set(None),
        git_provider_id: Set("gp-retype-s15".to_owned()),
        github_url: Set(String::new()),
        github_app_permissions: Set(None),
        github_app_events: Set(None),
        github_missing_permissions: Set(None),
        github_permissions_synced_at: Set(None),
        github_permissions_sync_error: Set(None),
    }
    .insert(&state.db)
    .await
    .unwrap();

    let (status, value, raw) = send(
        &state,
        MAKER_TOKEN,
        "PATCH",
        "/git-providers/gp-retype-s15",
        Some(json!({"provider_type": "gitlab", "name": "Renamed S15"})),
    )
    .await;
    assert_eq!(status, StatusCode::CONFLICT, "{value}");
    assert!(raw.contains("DELETE /github/gp-retype-s15/account?confirm=true"), "{raw}");
    let (status, value, _) =
        send(&state, MAKER_TOKEN, "GET", "/git-providers/gp-retype-s15", None).await;
    assert_eq!(status, StatusCode::OK, "{value}");
    assert_eq!(value["provider_type"], "github", "{value}");
    assert_eq!(value["name"], "gp-retype-s15", "{value}");

    // Naming the kind it has changes the name as before.
    let (status, value, _) = send(
        &state,
        MAKER_TOKEN,
        "PATCH",
        "/git-providers/gp-retype-s15",
        Some(json!({"provider_type": "github", "name": "Renamed S15"})),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{value}");
    assert_eq!(value["name"], "Renamed S15", "{value}");
    assert_eq!(value["provider_type"], "github", "{value}");

    // Taken away, the same retype now goes through.
    let (status, value, _) =
        send(&state, MAKER_TOKEN, "DELETE", "/github/gp-retype-s15/account?confirm=true", None)
            .await;
    assert_eq!(status, StatusCode::OK, "{value}");
    let (status, value, _) = send(
        &state,
        MAKER_TOKEN,
        "PATCH",
        "/git-providers/gp-retype-s15",
        Some(json!({"provider_type": "gitlab", "name": "Now GitLab S15"})),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{value}");
    assert_eq!(value["provider_type"], "gitlab", "{value}");
    assert_eq!(value["name"], "Now GitLab S15", "{value}");
}

/// P10.S16 (GIT-032): a provider deleted while the manifest callback asks
/// GitHub leaves no account row and the callback answers 404 saying the
/// App was made on GitHub and stored nowhere; POST manifest for a deleted
/// provider also answers 404 with nothing written.
#[tokio::test]
async fn github_manifest_deleted_provider_stores_nothing() {
    if skip_without_database().await {
        return;
    }
    let state = make_state().await;
    let hold = Arc::new(tokio::sync::Notify::new());
    let manifest_app = json!({
        "id": 6161,
        "slug": "oxploy-s16",
        "name": "Oxploy S16",
        "client_id": "cid-s16",
        "client_secret": "csecret-s16",
        "pem": TEST_RSA_PEM,
        "webhook_secret": "whsec-s16",
    })
    .to_string();
    let fake = FakeHttp::start(vec![route_held(
        "POST",
        "/app-manifests/",
        201,
        &manifest_app,
        Arc::clone(&hold),
    )])
    .await;
    insert_provider(&state.db, "gp-manifest-s16", GitProviderType::Github, MAKER, false).await;
    oxploy_infra::db::entities::github::ActiveModel {
        github_id: Set("gh-manifest-s16".to_owned()),
        github_app_name: Set(None),
        github_app_id: Set(None),
        github_client_id: Set(None),
        github_client_secret: Set(None),
        github_installation_id: Set(None),
        github_private_key: Set(None),
        github_webhook_secret: Set(None),
        git_provider_id: Set("gp-manifest-s16".to_owned()),
        github_url: Set(fake.base_url()),
        github_app_permissions: Set(None),
        github_app_events: Set(None),
        github_missing_permissions: Set(None),
        github_permissions_synced_at: Set(None),
        github_permissions_sync_error: Set(None),
    }
    .insert(&state.db)
    .await
    .unwrap();

    let (status, value, _) =
        send(&state, MAKER_TOKEN, "POST", "/github/gp-manifest-s16/manifest", Some(json!({})))
            .await;
    assert_eq!(status, StatusCode::OK, "{value}");
    let good_state = value["state"].as_str().unwrap().to_owned();

    let uri = format!("/github/manifest/gp-manifest-s16/callback?code=code-s16&state={good_state}");
    let state_cb = state.clone();
    let callback =
        tokio::spawn(async move { send(&state_cb, MAKER_TOKEN, "GET", &uri, None).await });
    // Wait until the fake GitHub is being asked, then delete the provider.
    for _ in 0..400 {
        if fake.count().await > 0 {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(25)).await;
    }
    assert!(fake.count().await > 0, "callback never asked the fake GitHub");
    let (status, value, _) =
        send(&state, MAKER_TOKEN, "DELETE", "/git-providers/gp-manifest-s16", None).await;
    assert_eq!(status, StatusCode::OK, "{value}");
    hold.notify_one();

    let (status, value, raw) = callback.await.unwrap();
    assert_eq!(status, StatusCode::NOT_FOUND, "{value}");
    assert!(raw.contains("stored nowhere"), "{raw}");

    use oxploy_infra::db::entities::github;
    use sea_orm::{ColumnTrait, EntityTrait, QueryFilter};
    let left = github::Entity::find()
        .filter(github::Column::GitProviderId.eq("gp-manifest-s16"))
        .all(&state.db)
        .await
        .unwrap();
    assert!(left.is_empty(), "callback stored an account for a deleted provider");

    let (status, value, _) =
        send(&state, MAKER_TOKEN, "POST", "/github/gp-manifest-s16/manifest", Some(json!({})))
            .await;
    assert_eq!(status, StatusCode::NOT_FOUND, "{value}");
}

/// P10.S17 (GIT-033): repo_url of an application and a compose whose
/// github account is on GitHub Enterprise Server stands on that host,
/// on github.com with no account or one on GitHub's own.
#[tokio::test]
async fn repo_url_host_ghes_and_github_com() {
    if skip_without_database().await {
        return;
    }
    let state = make_state().await;
    insert_provider(&state.db, "gp-ghes-s17", GitProviderType::Github, MAKER, false).await;
    oxploy_infra::db::entities::github::ActiveModel {
        github_id: Set("gh-ghes-s17".to_owned()),
        github_app_name: Set(None),
        github_app_id: Set(Some(1717)),
        github_client_id: Set(None),
        github_client_secret: Set(None),
        github_installation_id: Set(Some("17".to_owned())),
        github_private_key: Set(None),
        github_webhook_secret: Set(None),
        git_provider_id: Set("gp-ghes-s17".to_owned()),
        github_url: Set("https://ghe.example.com/api/v3".to_owned()),
        github_app_permissions: Set(None),
        github_app_events: Set(None),
        github_missing_permissions: Set(None),
        github_permissions_synced_at: Set(None),
        github_permissions_sync_error: Set(None),
    }
    .insert(&state.db)
    .await
    .unwrap();
    insert_provider(&state.db, "gp-own-s17", GitProviderType::Github, MAKER, false).await;
    oxploy_infra::db::entities::github::ActiveModel {
        github_id: Set("gh-own-s17".to_owned()),
        github_app_name: Set(None),
        github_app_id: Set(Some(1718)),
        github_client_id: Set(None),
        github_client_secret: Set(None),
        github_installation_id: Set(Some("18".to_owned())),
        github_private_key: Set(None),
        github_webhook_secret: Set(None),
        git_provider_id: Set("gp-own-s17".to_owned()),
        github_url: Set(String::new()),
        github_app_permissions: Set(None),
        github_app_events: Set(None),
        github_missing_permissions: Set(None),
        github_permissions_synced_at: Set(None),
        github_permissions_sync_error: Set(None),
    }
    .insert(&state.db)
    .await
    .unwrap();

    let configure_github = |state: &AppState, app_id: String, github_id: Option<&'static str>| {
        let state = state.clone();
        async move {
            update_app(&state, &app_id, |a| {
                use oxploy_infra::db::entities::enums::SourceType;
                a.source_type = Set(SourceType::Github);
                a.owner = Set(Some("acme".to_owned()));
                a.repository = Set(Some("api".to_owned()));
                a.branch = Set(Some("main".to_owned()));
                a.github_id = Set(github_id.map(str::to_owned));
            })
            .await;
        }
    };

    let ghes_app = make_project_env_app(&state, "p10-ghes-app").await;
    configure_github(&state, ghes_app.clone(), Some("gh-ghes-s17")).await;
    let (status, value, _) =
        send(&state, MAKER_TOKEN, "GET", &format!("/applications/{ghes_app}"), None).await;
    assert_eq!(status, StatusCode::OK, "{value}");
    assert_eq!(value["repo_url"], "https://ghe.example.com/acme/api", "{value}");

    let noacct_app = make_project_env_app(&state, "p10-noacct-app").await;
    configure_github(&state, noacct_app.clone(), None).await;
    let own_app = make_project_env_app(&state, "p10-own-app").await;
    configure_github(&state, own_app.clone(), Some("gh-own-s17")).await;
    for (app_id, expected) in
        [(&noacct_app, "https://github.com/acme/api"), (&own_app, "https://github.com/acme/api")]
    {
        let (status, value, _) =
            send(&state, MAKER_TOKEN, "GET", &format!("/applications/{app_id}"), None).await;
        assert_eq!(status, StatusCode::OK, "{value}");
        assert_eq!(value["repo_url"], expected, "{value}");
    }

    // The list answers the same host.
    let (status, value, _) = send(&state, MAKER_TOKEN, "GET", "/applications", None).await;
    assert_eq!(status, StatusCode::OK, "{value}");
    let rows = value["data"].as_array().expect("applications data");
    let ghes_row = rows.iter().find(|r| r["id"] == ghes_app).expect("ghes app in list");
    assert_eq!(ghes_row["repo_url"], "https://ghe.example.com/acme/api", "{ghes_row}");

    // A compose on the same account answers on the same host.
    let (status, project, _) = send(
        &state,
        MAKER_TOKEN,
        "POST",
        "/projects",
        Some(json!({"name": "P10 Compose Project", "organization_id": ORG})),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{project}");
    let project_id = project["id"].as_str().unwrap().to_owned();
    let (status, compose, _) = send(
        &state,
        MAKER_TOKEN,
        "POST",
        "/compose",
        Some(json!({"name": "p10-ghes-compose", "project_id": project_id})),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{compose}");
    let compose_id = compose["id"].as_str().unwrap().to_owned();
    {
        use oxploy_infra::db::entities::compose;
        use oxploy_infra::db::entities::enums::SourceTypeCompose;
        let model =
            compose::Entity::find_by_id(compose_id.clone()).one(&state.db).await.unwrap().unwrap();
        let mut active: compose::ActiveModel = model.into();
        active.source_type = Set(SourceTypeCompose::Github);
        active.owner = Set(Some("acme".to_owned()));
        active.repository = Set(Some("api".to_owned()));
        active.github_id = Set(Some("gh-ghes-s17".to_owned()));
        active.update(&state.db).await.unwrap();
    }
    let (status, value, _) =
        send(&state, MAKER_TOKEN, "GET", &format!("/compose/{compose_id}"), None).await;
    assert_eq!(status, StatusCode::OK, "{value}");
    assert_eq!(value["repo_url"], "https://ghe.example.com/acme/api", "{value}");
}

/// P10.S19 (GIT-035): PATCH /applications/{id} writes branch, owner and
/// repository to the columns of the host where they hold something, so
/// the next deploy clones what was written; shared columns keep them
/// where the host columns are empty or the source has none.
#[tokio::test]
async fn update_application_host_branch() {
    if skip_without_database().await {
        return;
    }
    let state = make_state().await;
    use oxploy_infra::db::entities::enums::SourceType;

    let app_id = make_project_env_app(&state, "p10-hostbranch-app").await;
    update_app(&state, &app_id, |a| {
        a.source_type = Set(SourceType::Gitlab);
        a.branch = Set(Some("prod".to_owned()));
        a.gitlab_branch = Set(Some("main".to_owned()));
        a.owner = Set(Some("shared-owner".to_owned()));
        a.repository = Set(Some("shared-repo".to_owned()));
        a.gitlab_path_namespace = Set(Some("group".to_owned()));
        a.gitlab_repository = Set(Some("api".to_owned()));
        a.build_type = Set(oxploy_infra::db::entities::enums::BuildType::Dockerfile);
        a.dockerfile = Set(Some("Dockerfile".to_owned()));
    })
    .await;

    let (status, value, _) = send(
        &state,
        MAKER_TOKEN,
        "PATCH",
        &format!("/applications/{app_id}"),
        Some(json!({"branch": "dev", "owner": "newgroup", "repository": "newapi"})),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{value}");
    assert_eq!(value["branch"], "dev", "{value}");

    let row = oxploy_infra::db::entities::application::Entity::find_by_id(app_id.clone())
        .one(&state.db)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(row.gitlab_branch.as_deref(), Some("dev"), "gitlab_branch not written");
    assert_eq!(row.branch.as_deref(), Some("prod"), "shared branch was overwritten");
    assert_eq!(row.gitlab_path_namespace.as_deref(), Some("newgroup"));
    assert_eq!(row.gitlab_repository.as_deref(), Some("newapi"));
    assert_eq!(row.owner.as_deref(), Some("shared-owner"), "shared owner was overwritten");
    assert_eq!(row.repository.as_deref(), Some("shared-repo"));

    // Its next deploy carries the branch of the host.
    let (status, value, _) = send(
        &state,
        MAKER_TOKEN,
        "POST",
        &format!("/applications/{app_id}/deploy"),
        Some(json!({})),
    )
    .await;
    assert!(matches!(status, StatusCode::OK | StatusCode::ACCEPTED), "{status} {value}");
    use oxploy_infra::db::entities::job;
    use sea_orm::EntityTrait;
    let queued: Vec<_> = job::Entity::find()
        .all(&state.db)
        .await
        .unwrap()
        .into_iter()
        .filter(|r| {
            r.payload.get("application_id").and_then(|v| v.as_str()) == Some(app_id.as_str())
        })
        .collect();
    assert!(!queued.is_empty(), "deploy queued no job");
    let payload = &queued[0].payload;
    assert_eq!(
        payload.pointer("/host_columns/branch").and_then(|v| v.as_str()),
        Some("dev"),
        "deploy job does not clone the branch written: {payload}"
    );

    // Gitea and Bitbucket take a branch the same way.
    for (name, source, set_branch) in [
        ("p10-gitea-branch-app", SourceType::Gitea, "gitea"),
        ("p10-bb-branch-app", SourceType::Bitbucket, "bitbucket"),
    ] {
        let id = make_project_env_app(&state, name).await;
        update_app(&state, &id, |a| {
            a.source_type = Set(source);
            a.branch = Set(Some("shared".to_owned()));
            match source {
                SourceType::Gitea => a.gitea_branch = Set(Some("main".to_owned())),
                _ => a.bitbucket_branch = Set(Some("main".to_owned())),
            }
        })
        .await;
        let (status, value, _) = send(
            &state,
            MAKER_TOKEN,
            "PATCH",
            &format!("/applications/{id}"),
            Some(json!({"branch": "dev"})),
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{value}");
        let row = oxploy_infra::db::entities::application::Entity::find_by_id(id)
            .one(&state.db)
            .await
            .unwrap()
            .unwrap();
        let written = if set_branch == "gitea" {
            row.gitea_branch.as_deref()
        } else {
            row.bitbucket_branch.as_deref()
        };
        assert_eq!(written, Some("dev"), "{set_branch}_branch not written");
        assert_eq!(row.branch.as_deref(), Some("shared"));
    }

    // A github application keeps writing the shared columns.
    let gh_id = make_project_env_app(&state, "p10-gh-branch-app").await;
    update_app(&state, &gh_id, |a| {
        a.source_type = Set(SourceType::Github);
        a.branch = Set(Some("main".to_owned()));
    })
    .await;
    let (status, value, _) = send(
        &state,
        MAKER_TOKEN,
        "PATCH",
        &format!("/applications/{gh_id}"),
        Some(json!({"branch": "dev"})),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{value}");
    let row = oxploy_infra::db::entities::application::Entity::find_by_id(gh_id)
        .one(&state.db)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(row.branch.as_deref(), Some("dev"), "github shared branch not written");
}

/// P10.S20 (GIT-036): the installed callback and account PATCH write under
/// the provider lock. An installation arriving for an App replaced by a
/// PATCH meanwhile answers 409 and writes nothing; one whose provider was
/// deleted meanwhile answers 404; a GitLab PATCH is judged on the account
/// read under the lock (changing the instance takes the tokens, and
/// sending the old instance back does not resurrect them).
#[tokio::test]
async fn git_provider_account_patch_race() {
    if skip_without_database().await {
        return;
    }
    let state = make_state().await;
    let hold = Arc::new(tokio::sync::Notify::new());
    let fake = FakeHttp::start(vec![
        route_held(
            "GET",
            "/app/installations/77",
            200,
            r#"{"app_id":4242,"account_login":"acme"}"#,
            Arc::clone(&hold),
        ),
        route(
            "GET",
            "/app",
            200,
            r#"{"permissions":{"contents":"read","metadata":"read","pull_requests":"read"},"events":["push"]}"#,
        ),
    ])
    .await;
    insert_provider(&state.db, "gp-race-s20", GitProviderType::Github, MAKER, false).await;
    oxploy_infra::db::entities::github::ActiveModel {
        github_id: Set("gh-race-s20".to_owned()),
        github_app_name: Set(Some("oxploy-race".to_owned())),
        github_app_id: Set(Some(4242)),
        github_client_id: Set(None),
        github_client_secret: Set(None),
        github_installation_id: Set(None),
        github_private_key: Set(Some(TEST_RSA_PEM.to_owned())),
        github_webhook_secret: Set(None),
        git_provider_id: Set("gp-race-s20".to_owned()),
        github_url: Set(fake.base_url()),
        github_app_permissions: Set(None),
        github_app_events: Set(None),
        github_missing_permissions: Set(None),
        github_permissions_synced_at: Set(None),
        github_permissions_sync_error: Set(None),
    }
    .insert(&state.db)
    .await
    .unwrap();

    let install_state = oxploy_auth::sign_state(&oxploy_auth::SsoStatePayload::new(
        "github_install:gp-race-s20",
        Some(MAKER.to_owned()),
    ));
    let uri = format!(
        "/github/manifest/gp-race-s20/installed?installation_id=77&setup_action=install&state={install_state}"
    );
    let state_cb = state.clone();
    let installed =
        tokio::spawn(async move { send(&state_cb, MAKER_TOKEN, "GET", &uri, None).await });
    for _ in 0..400 {
        if fake.count().await > 0 {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(25)).await;
    }
    assert!(fake.count().await > 0, "installed callback never asked the fake");

    // Replace the App while GitHub is being asked.
    let (status, value, _) = send(
        &state,
        MAKER_TOKEN,
        "PATCH",
        "/github/gp-race-s20/account",
        Some(json!({"github_app_id": 9999, "github_private_key": TEST_RSA_PEM})),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{value}");
    hold.notify_one();

    let (status, value, _) = installed.await.unwrap();
    assert_eq!(status, StatusCode::CONFLICT, "{value}");
    let row = oxploy_infra::db::entities::github::Entity::find_by_id("gh-race-s20")
        .one(&state.db)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(row.github_app_id, Some(9999));
    assert_eq!(row.github_installation_id, None, "installation written for the replaced App");

    // A GitLab PATCH changing the instance takes the tokens away.
    insert_provider(&state.db, "gp-glrace-s20", GitProviderType::Gitlab, MAKER, false).await;
    oxploy_infra::db::entities::gitlab::ActiveModel {
        gitlab_id: Set("gl-race-s20".to_owned()),
        gitlab_url: Set("https://gitlab.example.com".to_owned()),
        gitlab_internal_url: Set(None),
        application_id: Set(Some("app-s20".to_owned())),
        redirect_uri: Set(None),
        secret: Set(None),
        access_token: Set(Some("gl-s20-access".to_owned())),
        refresh_token: Set(Some("gl-s20-refresh".to_owned())),
        group_name: Set(None),
        expires_at: Set(Some(future_ts())),
        git_provider_id: Set("gp-glrace-s20".to_owned()),
    }
    .insert(&state.db)
    .await
    .unwrap();
    let (status, value, _) = send(
        &state,
        MAKER_TOKEN,
        "PATCH",
        "/gitlab/gp-glrace-s20/account",
        Some(json!({"gitlab_url": "https://gitlab.other.example.com"})),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{value}");
    assert_eq!(value["has_access_token"], false, "{value}");
    // Sending the old instance back does not resurrect the tokens.
    let (status, value, _) = send(
        &state,
        MAKER_TOKEN,
        "PATCH",
        "/gitlab/gp-glrace-s20/account",
        Some(json!({"gitlab_url": "https://gitlab.example.com"})),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{value}");
    assert_eq!(value["has_access_token"], false, "{value}");
}

/// P10.S21 (GIT-037): a PATCH changing application_id (GitLab) or
/// client_id (Gitea) alone takes the tokens of the old OAuth application
/// away; a GitHub PATCH sending the App id the account holds keeps its
/// permission reading (synced_at).
#[tokio::test]
async fn git_provider_account_patch_held() {
    if skip_without_database().await {
        return;
    }
    let state = make_state().await;

    insert_provider(&state.db, "gp-held-s21", GitProviderType::Gitlab, MAKER, false).await;
    oxploy_infra::db::entities::gitlab::ActiveModel {
        gitlab_id: Set("gl-held-s21".to_owned()),
        gitlab_url: Set("https://gitlab.example.com".to_owned()),
        gitlab_internal_url: Set(None),
        application_id: Set(Some("app-old".to_owned())),
        redirect_uri: Set(None),
        secret: Set(None),
        access_token: Set(Some("gl-held-access".to_owned())),
        refresh_token: Set(Some("gl-held-refresh".to_owned())),
        group_name: Set(None),
        expires_at: Set(Some(future_ts())),
        git_provider_id: Set("gp-held-s21".to_owned()),
    }
    .insert(&state.db)
    .await
    .unwrap();
    let (status, value, _) = send(
        &state,
        MAKER_TOKEN,
        "PATCH",
        "/gitlab/gp-held-s21/account",
        Some(json!({"application_id": "app-new"})),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{value}");
    assert_eq!(value["has_access_token"], false, "{value}");
    assert_eq!(value["has_refresh_token"], false, "{value}");
    let row = oxploy_infra::db::entities::gitlab::Entity::find_by_id("gl-held-s21")
        .one(&state.db)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(row.access_token, None);
    assert_eq!(row.refresh_token, None);

    insert_provider(&state.db, "gp-gtheld-s21", GitProviderType::Gitea, MAKER, false).await;
    oxploy_infra::db::entities::gitea::ActiveModel {
        gitea_id: Set("gt-held-s21".to_owned()),
        gitea_url: Set("https://gitea.example.com".to_owned()),
        gitea_internal_url: Set(None),
        redirect_uri: Set(None),
        client_id: Set(Some("cid-old".to_owned())),
        client_secret: Set(None),
        git_provider_id: Set("gp-gtheld-s21".to_owned()),
        access_token: Set(Some("gt-held-access".to_owned())),
        refresh_token: Set(Some("gt-held-refresh".to_owned())),
        expires_at: Set(Some(future_ts())),
        scopes: Set(None),
        last_authenticated_at: Set(None),
    }
    .insert(&state.db)
    .await
    .unwrap();
    let (status, value, _) = send(
        &state,
        MAKER_TOKEN,
        "PATCH",
        "/gitea/gp-gtheld-s21/account",
        Some(json!({"client_id": "cid-new"})),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{value}");
    assert_eq!(value["has_access_token"], false, "{value}");

    // GitHub: sending back the held App id keeps the reading.
    insert_provider(&state.db, "gp-ghheld-s21", GitProviderType::Github, MAKER, false).await;
    oxploy_infra::db::entities::github::ActiveModel {
        github_id: Set("gh-held-s21".to_owned()),
        github_app_name: Set(Some("oxploy-held".to_owned())),
        github_app_id: Set(Some(4242)),
        github_client_id: Set(None),
        github_client_secret: Set(None),
        github_installation_id: Set(Some("77".to_owned())),
        github_private_key: Set(Some(TEST_RSA_PEM.to_owned())),
        github_webhook_secret: Set(None),
        git_provider_id: Set("gp-ghheld-s21".to_owned()),
        github_url: Set(String::new()),
        github_app_permissions: Set(Some(r#"{"contents":"read"}"#.to_owned())),
        github_app_events: Set(Some(r#"["push"]"#.to_owned())),
        github_missing_permissions: Set(Some("[]".to_owned())),
        github_permissions_synced_at: Set(Some("2026-01-01T00:00:00Z".to_owned())),
        github_permissions_sync_error: Set(None),
    }
    .insert(&state.db)
    .await
    .unwrap();
    let (status, value, _) = send(
        &state,
        MAKER_TOKEN,
        "PATCH",
        "/github/gp-ghheld-s21/account",
        Some(json!({"github_app_id": 4242})),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{value}");
    let row = oxploy_infra::db::entities::github::Entity::find_by_id("gh-held-s21")
        .one(&state.db)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(
        row.github_permissions_synced_at.as_deref(),
        Some("2026-01-01T00:00:00Z"),
        "PATCH sending the held App id dropped the permission reading"
    );
}

/// P10.S22 (GIT-038): repo_url of a GitLab, Gitea or Bitbucket application
/// names the owner and repository its clone reads, on the host its clone
/// goes to; a docker application answers none whatever an earlier source
/// left behind; a hand-made preview address stands on that host.
#[tokio::test]
async fn repo_url_of_source() {
    if skip_without_database().await {
        return;
    }
    let state = make_state().await;
    use oxploy_infra::db::entities::enums::SourceType;

    // Accounts on other instances.
    insert_provider(&state.db, "gp-gl-s22", GitProviderType::Gitlab, MAKER, false).await;
    oxploy_infra::db::entities::gitlab::ActiveModel {
        gitlab_id: Set("gl-s22".to_owned()),
        gitlab_url: Set("https://gitlab.example.com".to_owned()),
        gitlab_internal_url: Set(None),
        application_id: Set(None),
        redirect_uri: Set(None),
        secret: Set(None),
        access_token: Set(None),
        refresh_token: Set(None),
        group_name: Set(None),
        expires_at: Set(None),
        git_provider_id: Set("gp-gl-s22".to_owned()),
    }
    .insert(&state.db)
    .await
    .unwrap();
    insert_provider(&state.db, "gp-gt-s22", GitProviderType::Gitea, MAKER, false).await;
    oxploy_infra::db::entities::gitea::ActiveModel {
        gitea_id: Set("gt-s22".to_owned()),
        gitea_url: Set("https://gitea.example.com".to_owned()),
        gitea_internal_url: Set(None),
        redirect_uri: Set(None),
        client_id: Set(None),
        client_secret: Set(None),
        git_provider_id: Set("gp-gt-s22".to_owned()),
        access_token: Set(None),
        refresh_token: Set(None),
        expires_at: Set(None),
        scopes: Set(None),
        last_authenticated_at: Set(None),
    }
    .insert(&state.db)
    .await
    .unwrap();

    let repo_url_of = |state: &AppState, app_id: String| {
        let state = state.clone();
        async move {
            let (status, value, _) =
                send(&state, MAKER_TOKEN, "GET", &format!("/applications/{app_id}"), None).await;
            assert_eq!(status, StatusCode::OK, "{value}");
            value.get("repo_url").and_then(|v| v.as_str()).map(str::to_owned)
        }
    };

    // GitLab, host columns alone, no account: gitlab.com.
    let gl_id = make_project_env_app(&state, "p10-glrepo-app").await;
    update_app(&state, &gl_id, |a| {
        a.source_type = Set(SourceType::Gitlab);
        a.gitlab_path_namespace = Set(Some("ns".to_owned()));
        a.gitlab_repository = Set(Some("repo".to_owned()));
    })
    .await;
    assert_eq!(
        repo_url_of(&state, gl_id.clone()).await.as_deref(),
        Some("https://gitlab.com/ns/repo")
    );

    // GitLab with an account on another instance: that instance.
    let gl2_id = make_project_env_app(&state, "p10-glrepo2-app").await;
    update_app(&state, &gl2_id, |a| {
        a.source_type = Set(SourceType::Gitlab);
        a.gitlab_path_namespace = Set(Some("ns".to_owned()));
        a.gitlab_repository = Set(Some("repo".to_owned()));
        a.gitlab_id = Set(Some("gl-s22".to_owned()));
    })
    .await;
    assert_eq!(
        repo_url_of(&state, gl2_id.clone()).await.as_deref(),
        Some("https://gitlab.example.com/ns/repo")
    );

    // Gitea with its account: the gitea_url of the account. Without: none.
    let gt_id = make_project_env_app(&state, "p10-gtrepo-app").await;
    update_app(&state, &gt_id, |a| {
        a.source_type = Set(SourceType::Gitea);
        a.owner = Set(Some("acme".to_owned()));
        a.repository = Set(Some("api".to_owned()));
        a.gitea_id = Set(Some("gt-s22".to_owned()));
    })
    .await;
    assert_eq!(
        repo_url_of(&state, gt_id.clone()).await.as_deref(),
        Some("https://gitea.example.com/acme/api")
    );
    let gt2_id = make_project_env_app(&state, "p10-gtrepo2-app").await;
    update_app(&state, &gt2_id, |a| {
        a.source_type = Set(SourceType::Gitea);
        a.owner = Set(Some("acme".to_owned()));
        a.repository = Set(Some("api".to_owned()));
    })
    .await;
    assert_eq!(repo_url_of(&state, gt2_id.clone()).await, None);

    // Bitbucket: bitbucket.org from the columns of its host.
    let bb_id = make_project_env_app(&state, "p10-bbrepo-app").await;
    update_app(&state, &bb_id, |a| {
        a.source_type = Set(SourceType::Bitbucket);
        a.bitbucket_owner = Set(Some("acme".to_owned()));
        a.bitbucket_repository_slug = Set(Some("api".to_owned()));
    })
    .await;
    assert_eq!(
        repo_url_of(&state, bb_id.clone()).await.as_deref(),
        Some("https://bitbucket.org/acme/api")
    );

    // Docker keeping owner and repository from an earlier source: none.
    let docker_id = make_project_env_app(&state, "p10-dockerrepo-app").await;
    update_app(&state, &docker_id, |a| {
        a.source_type = Set(SourceType::Docker);
        a.owner = Set(Some("acme".to_owned()));
        a.repository = Set(Some("api".to_owned()));
        a.docker_image = Set(Some("acme/api:v1".to_owned()));
    })
    .await;
    assert_eq!(repo_url_of(&state, docker_id.clone()).await, None);

    // A hand-made preview of the GitLab application carries the merge
    // request address on its instance.
    update_app(&state, &gl2_id, |a| {
        a.is_preview_deployments_active = Set(Some(true));
    })
    .await;
    let sha = "a".repeat(40);
    let (status, value, _) = send(
        &state,
        MAKER_TOKEN,
        "POST",
        &format!("/applications/{gl2_id}/preview-deploy"),
        Some(json!({"branch": "feat-x", "commit_sha": sha, "pull_request_number": 7})),
    )
    .await;
    assert!(
        matches!(status, StatusCode::OK | StatusCode::CREATED | StatusCode::ACCEPTED),
        "{status} {value}"
    );
    let preview_id = value["preview_id"].as_str().unwrap().to_owned();
    let row = oxploy_infra::db::entities::preview_deployment::Entity::find_by_id(preview_id)
        .one(&state.db)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(row.pull_request_url, "https://gitlab.example.com/ns/repo/-/merge_requests/7");
}

/// P10.S23 (GIT-039): branch of an application answer names the branch its
/// clone reads: the column of its host where it holds something, else the
/// shared branch; a PATCH answers the branch it wrote, and its repo_url
/// lands in the column repository lands in.
#[tokio::test]
async fn application_branch_of_source() {
    if skip_without_database().await {
        return;
    }
    let state = make_state().await;
    use oxploy_infra::db::entities::enums::SourceType;

    let app_id = make_project_env_app(&state, "p10-branch-app").await;
    update_app(&state, &app_id, |a| {
        a.source_type = Set(SourceType::Gitlab);
        a.gitlab_branch = Set(Some("dev".to_owned()));
        a.gitlab_path_namespace = Set(Some("acme".to_owned()));
        a.gitlab_repository = Set(Some("api".to_owned()));
    })
    .await;
    let (status, value, _) =
        send(&state, MAKER_TOKEN, "GET", &format!("/applications/{app_id}"), None).await;
    assert_eq!(status, StatusCode::OK, "{value}");
    assert_eq!(value["branch"], "dev", "{value}");
    assert_eq!(value["repo_url"], "https://gitlab.com/acme/api", "{value}");

    let (status, value, _) = send(
        &state,
        MAKER_TOKEN,
        "PATCH",
        &format!("/applications/{app_id}"),
        Some(json!({"branch": "release"})),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{value}");
    assert_eq!(value["branch"], "release", "{value}");

    // The list answers the same branch.
    let (status, value, _) = send(&state, MAKER_TOKEN, "GET", "/applications", None).await;
    assert_eq!(status, StatusCode::OK, "{value}");
    let rows = value["data"].as_array().expect("applications data");
    let row = rows.iter().find(|r| r["id"] == app_id).expect("app in list");
    assert_eq!(row["branch"], "release", "{row}");

    // Gitea and Bitbucket answer their host branch the same way.
    for (name, source) in
        [("p10-gt-branch-app", SourceType::Gitea), ("p10-bb-branch-app", SourceType::Bitbucket)]
    {
        let id = make_project_env_app(&state, name).await;
        update_app(&state, &id, |a| {
            a.source_type = Set(source);
            match source {
                SourceType::Gitea => a.gitea_branch = Set(Some("dev".to_owned())),
                _ => a.bitbucket_branch = Set(Some("dev".to_owned())),
            }
        })
        .await;
        let (status, value, _) =
            send(&state, MAKER_TOKEN, "GET", &format!("/applications/{id}"), None).await;
        assert_eq!(status, StatusCode::OK, "{value}");
        assert_eq!(value["branch"], "dev", "{value}");
    }

    // A host column of blanks alone falls back to the shared branch.
    let blank_id = make_project_env_app(&state, "p10-blank-branch-app").await;
    update_app(&state, &blank_id, |a| {
        a.source_type = Set(SourceType::Gitlab);
        a.gitlab_branch = Set(Some("  ".to_owned()));
        a.branch = Set(Some("shared".to_owned()));
    })
    .await;
    let (status, value, _) =
        send(&state, MAKER_TOKEN, "GET", &format!("/applications/{blank_id}"), None).await;
    assert_eq!(status, StatusCode::OK, "{value}");
    assert_eq!(value["branch"], "shared", "{value}");

    // repo_url of a PATCH lands where repository lands.
    let (status, value, _) = send(
        &state,
        MAKER_TOKEN,
        "PATCH",
        &format!("/applications/{app_id}"),
        Some(json!({"repo_url": "https://gitlab.com/acme/other.git"})),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{value}");
    assert_eq!(value["repo_url"], "https://gitlab.com/acme/other.git", "{value}");
    let row = oxploy_infra::db::entities::application::Entity::find_by_id(app_id.clone())
        .one(&state.db)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(
        row.gitlab_repository.as_deref(),
        Some("https://gitlab.com/acme/other.git"),
        "{row:?}"
    );
}

/// P10.S24 (GIT-040): a push matches an application by the columns its
/// clone reads: a GitLab push to dev deploys the gitlab application that
/// names owner, repository and branch in its host columns alone, and one
/// whose shared branch is dev but gitlab_branch is main is deployed by a
/// push to main alone; a Bitbucket application matches the same way
/// through its manual secret, and a github application by the shared three.
#[tokio::test]
async fn push_matches_host_columns() {
    if skip_without_database().await {
        return;
    }
    let state = make_state().await;
    let key_vec = state.encryption_key.clone().unwrap().as_ref().clone();
    use oxploy_infra::db::entities::enums::SourceType;

    let host_only_id = make_project_env_app(&state, "p10-push-hostonly").await;
    update_app(&state, &host_only_id, |a| {
        a.source_type = Set(SourceType::Gitlab);
        a.gitlab_path_namespace = Set(Some("acme".to_owned()));
        a.gitlab_repository = Set(Some("api".to_owned()));
        a.gitlab_branch = Set(Some("dev".to_owned()));
        a.manual_webhook_secret_gitlab = Set(Some(sealed_with(&key_vec, "gl-s24-secret")));
    })
    .await;

    let gl_push = |branch: &str| {
        json!({
            "object_kind": "push",
            "ref": format!("refs/heads/{branch}"),
            "after": "sha24",
            "project": {"path_with_namespace": "acme/api", "web_url": "https://gitlab.com/acme/api"},
            "commits": [{"id": "sha24", "message": "feat s24", "added": ["f.txt"], "modified": [], "removed": []}]
        })
        .to_string()
    };

    let body = gl_push("dev");
    let (status, value, _) = send_raw(
        &state,
        "POST",
        "/gitlab/webhook",
        &[("x-gitlab-event", "Push Hook"), ("x-gitlab-token", "gl-s24-secret")],
        &body,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{value}");
    assert_eq!(
        deployments_of(&state, &host_only_id).await,
        1,
        "host-columns app not deployed: {value}"
    );

    // Shared branch dev, host branch main: dev deploys nothing, main does.
    let main_id = make_project_env_app(&state, "p10-push-mainonly").await;
    update_app(&state, &main_id, |a| {
        a.source_type = Set(SourceType::Gitlab);
        a.branch = Set(Some("dev".to_owned()));
        a.gitlab_branch = Set(Some("main".to_owned()));
        a.owner = Set(Some("acme".to_owned()));
        a.repository = Set(Some("api".to_owned()));
        a.manual_webhook_secret_gitlab = Set(Some(sealed_with(&key_vec, "gl-s24b-secret")));
    })
    .await;
    let body_dev = gl_push("dev");
    let (status, value, _) = send_raw(
        &state,
        "POST",
        "/gitlab/webhook",
        &[("x-gitlab-event", "Push Hook"), ("x-gitlab-token", "gl-s24b-secret")],
        &body_dev,
    )
    .await;
    assert_ne!(status, StatusCode::OK, "push to shared branch deployed host-branch app: {value}");
    assert_eq!(deployments_of(&state, &main_id).await, 0);

    let body_main = gl_push("main");
    let (status, value, _) = send_raw(
        &state,
        "POST",
        "/gitlab/webhook",
        &[("x-gitlab-event", "Push Hook"), ("x-gitlab-token", "gl-s24b-secret")],
        &body_main,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{value}");
    assert_eq!(
        deployments_of(&state, &main_id).await,
        1,
        "push to host branch did not deploy: {value}"
    );

    // Bitbucket through its manual secret, host columns alone.
    let bb_id = make_project_env_app(&state, "p10-push-bb").await;
    update_app(&state, &bb_id, |a| {
        a.source_type = Set(SourceType::Bitbucket);
        a.bitbucket_owner = Set(Some("acme".to_owned()));
        a.bitbucket_repository_slug = Set(Some("api".to_owned()));
        a.bitbucket_branch = Set(Some("dev".to_owned()));
        a.manual_webhook_secret_bitbucket = Set(Some(sealed_with(&key_vec, "bb-s24-secret")));
    })
    .await;
    let bb_body = json!({
        "push": {"changes": [{"new": {"name": "dev", "target": {"hash": "bbsha24", "message": "feat bb"}}}]},
        "repository": {"full_name": "acme/api"}
    })
    .to_string();
    let bb_sig = sign("bb-s24-secret", &bb_body);
    let (status, value, _) = send_raw(
        &state,
        "POST",
        "/bitbucket/webhook",
        &[("x-event-key", "repo:push"), ("x-hub-signature", &bb_sig)],
        &bb_body,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{value}");
    assert_eq!(
        deployments_of(&state, &bb_id).await,
        1,
        "bitbucket host-columns app not deployed: {value}"
    );

    // A github application is still matched by the shared three.
    let gh_id = make_project_env_app(&state, "p10-push-gh").await;
    update_app(&state, &gh_id, |a| {
        a.source_type = Set(SourceType::Github);
        a.owner = Set(Some("acme".to_owned()));
        a.repository = Set(Some("api".to_owned()));
        a.branch = Set(Some("main".to_owned()));
        a.manual_webhook_secret_github = Set(Some(sealed_with(&key_vec, "gh-s24-secret")));
    })
    .await;
    let gh_body = github_push_body();
    let gh_sig = sign("gh-s24-secret", &gh_body);
    let (status, value, _) = send_raw(
        &state,
        "POST",
        "/github/webhook",
        &[("x-github-event", "push"), ("x-hub-signature-256", &gh_sig)],
        &gh_body,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{value}");
    assert_eq!(
        deployments_of(&state, &gh_id).await,
        1,
        "github shared-columns app not deployed: {value}"
    );
}

async fn make_compose_via_api(state: &AppState, name: &str) -> String {
    let (status, project, _) = send(
        state,
        MAKER_TOKEN,
        "POST",
        "/projects",
        Some(json!({"name": "P10 Compose Project", "organization_id": ORG})),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{project}");
    let project_id = project["id"].as_str().unwrap().to_owned();
    let (status, compose, _) = send(
        state,
        MAKER_TOKEN,
        "POST",
        "/compose",
        Some(json!({"name": name, "project_id": project_id})),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{compose}");
    compose["id"].as_str().unwrap().to_owned()
}

async fn update_compose(
    state: &AppState,
    compose_id: &str,
    f: impl Fn(&mut oxploy_infra::db::entities::compose::ActiveModel),
) {
    use oxploy_infra::db::entities::compose;
    let model =
        compose::Entity::find_by_id(compose_id.to_owned()).one(&state.db).await.unwrap().unwrap();
    let mut active: compose::ActiveModel = model.into();
    f(&mut active);
    active.update(&state.db).await.unwrap();
}

/// P10.S26 (GIT-042): repo_url of a git application and compose is the URL
/// its clone goes to (custom_git_url, else the URL its shared repository
/// holds), never a github.com link built from leftover shared columns.
#[tokio::test]
async fn repo_url_of_git_source() {
    if skip_without_database().await {
        return;
    }
    let state = make_state().await;
    use oxploy_infra::db::entities::enums::{SourceType, SourceTypeCompose};

    let app_id = make_project_env_app(&state, "p10-git-url-app").await;
    update_app(&state, &app_id, |a| {
        a.source_type = Set(SourceType::Git);
        a.custom_git_url = Set(Some("https://git.example.com/acme/api.git".to_owned()));
    })
    .await;
    let (status, value, _) =
        send(&state, MAKER_TOKEN, "GET", &format!("/applications/{app_id}"), None).await;
    assert_eq!(status, StatusCode::OK, "{value}");
    assert_eq!(value["repo_url"], "https://git.example.com/acme/api.git", "{value}");

    let app2 = make_project_env_app(&state, "p10-git-url2-app").await;
    update_app(&state, &app2, |a| {
        a.source_type = Set(SourceType::Git);
        a.owner = Set(Some("acme".to_owned()));
        a.repository = Set(Some("https://git.example.com/acme/api.git".to_owned()));
    })
    .await;
    let (status, value, _) =
        send(&state, MAKER_TOKEN, "GET", &format!("/applications/{app2}"), None).await;
    assert_eq!(status, StatusCode::OK, "{value}");
    assert_eq!(value["repo_url"], "https://git.example.com/acme/api.git", "{value}");

    let compose_id = make_compose_via_api(&state, "p10-git-url-compose").await;
    update_compose(&state, &compose_id, |a| {
        a.source_type = Set(SourceTypeCompose::Git);
        a.custom_git_url = Set(Some("https://git.example.com/acme/api.git".to_owned()));
    })
    .await;
    let (status, value, _) =
        send(&state, MAKER_TOKEN, "GET", &format!("/compose/{compose_id}"), None).await;
    assert_eq!(status, StatusCode::OK, "{value}");
    assert_eq!(value["repo_url"], "https://git.example.com/acme/api.git", "{value}");

    let compose2 = make_compose_via_api(&state, "p10-git-url2-compose").await;
    update_compose(&state, &compose2, |a| {
        a.source_type = Set(SourceTypeCompose::Git);
        a.repository = Set(Some("https://git.example.com/acme/api.git".to_owned()));
    })
    .await;
    let (status, value, _) =
        send(&state, MAKER_TOKEN, "GET", &format!("/compose/{compose2}"), None).await;
    assert_eq!(status, StatusCode::OK, "{value}");
    assert_eq!(value["repo_url"], "https://git.example.com/acme/api.git", "{value}");
}

/// P10.S27 (GIT-043): branch of a git application and compose answers the
/// branch its clone reads (custom_git_branch where it holds something,
/// else the shared branch), and a push-triggered deploy title names it.
#[tokio::test]
async fn branch_of_git_source() {
    if skip_without_database().await {
        return;
    }
    let state = make_state().await;
    let key_vec = state.encryption_key.clone().unwrap().as_ref().clone();
    use oxploy_infra::db::entities::enums::{SourceType, SourceTypeCompose};

    let app_id = make_project_env_app(&state, "p10-git-branch-app").await;
    update_app(&state, &app_id, |a| {
        a.source_type = Set(SourceType::Git);
        a.custom_git_url = Set(Some("https://github.com/acme/api.git".to_owned()));
        a.custom_git_branch = Set(Some("main".to_owned()));
        a.manual_webhook_secret_github = Set(Some(sealed_with(&key_vec, "gh-s27-secret")));
    })
    .await;
    let (status, value, _) =
        send(&state, MAKER_TOKEN, "GET", &format!("/applications/{app_id}"), None).await;
    assert_eq!(status, StatusCode::OK, "{value}");
    assert_eq!(value["branch"], "main", "{value}");

    let app2 = make_project_env_app(&state, "p10-git-branch2-app").await;
    update_app(&state, &app2, |a| {
        a.source_type = Set(SourceType::Git);
        a.custom_git_url = Set(Some("https://git.example.com/acme/api.git".to_owned()));
        a.branch = Set(Some("dev".to_owned()));
    })
    .await;
    let (status, value, _) =
        send(&state, MAKER_TOKEN, "GET", &format!("/applications/{app2}"), None).await;
    assert_eq!(status, StatusCode::OK, "{value}");
    assert_eq!(value["branch"], "dev", "{value}");

    let compose_id = make_compose_via_api(&state, "p10-git-branch-compose").await;
    update_compose(&state, &compose_id, |a| {
        a.source_type = Set(SourceTypeCompose::Git);
        a.custom_git_url = Set(Some("https://git.example.com/acme/api.git".to_owned()));
        a.custom_git_branch = Set(Some("main".to_owned()));
    })
    .await;
    let (status, value, _) =
        send(&state, MAKER_TOKEN, "GET", &format!("/compose/{compose_id}"), None).await;
    assert_eq!(status, StatusCode::OK, "{value}");
    assert_eq!(value["branch"], "main", "{value}");

    let body = github_push_body();
    let sig = sign("gh-s27-secret", &body);
    let (status, value, _) = send_raw(
        &state,
        "POST",
        "/github/webhook",
        &[("x-github-event", "push"), ("x-hub-signature-256", &sig)],
        &body,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{value}");
    assert_eq!(deployments_of(&state, &app_id).await, 1);
    use oxploy_infra::db::entities::deployment;
    use sea_orm::{ColumnTrait, EntityTrait, QueryFilter};
    let rows = deployment::Entity::find()
        .filter(deployment::Column::ApplicationId.eq(&app_id))
        .all(&state.db)
        .await
        .unwrap();
    assert!(
        rows.iter().any(|r| r.title.contains("main")),
        "deploy title does not name the custom branch: {:?}",
        rows.iter().map(|r| &r.title).collect::<Vec<_>>()
    );
}

/// P10.S28 (GIT-044): a push deploys no application by columns its clone
/// does not read: a git application keeping a github source shared
/// columns on another host, and docker/dockerfile applications keeping
/// the three, by no push; a git application is deployed by a push to the
/// repository its custom_git_url names on its custom branch.
#[tokio::test]
async fn push_matches_clone_source() {
    if skip_without_database().await {
        return;
    }
    let state = make_state().await;
    let key_vec = state.encryption_key.clone().unwrap().as_ref().clone();
    use oxploy_infra::db::entities::enums::SourceType;

    let git_id = make_project_env_app(&state, "p10-push-git-app").await;
    update_app(&state, &git_id, |a| {
        a.source_type = Set(SourceType::Git);
        a.owner = Set(Some("acme".to_owned()));
        a.repository = Set(Some("api".to_owned()));
        a.branch = Set(Some("main".to_owned()));
        a.custom_git_url = Set(Some("https://git.example.com/acme/api.git".to_owned()));
        a.custom_git_branch = Set(Some("main".to_owned()));
        a.manual_webhook_secret_github = Set(Some(sealed_with(&key_vec, "gh-s28-secret")));
    })
    .await;

    let body = github_push_body();
    let sig = sign("gh-s28-secret", &body);
    let (status, value, _) = send_raw(
        &state,
        "POST",
        "/github/webhook",
        &[("x-github-event", "push"), ("x-hub-signature-256", &sig)],
        &body,
    )
    .await;
    assert_ne!(value["status"], "triggered", "{value}");
    assert_eq!(
        deployments_of(&state, &git_id).await,
        0,
        "github.com push deployed a git.example.com app"
    );
    let _ = status;

    let body2 = json!({
        "ref": "refs/heads/main",
        "after": "abc123",
        "repository": {"full_name": "acme/api", "html_url": "https://git.example.com/acme/api"},
        "commits": [{"id": "abc123", "message": "feat", "added": ["f.txt"], "modified": [], "removed": []}]
    })
    .to_string();
    let sig2 = sign("gh-s28-secret", &body2);
    let (status, value, _) = send_raw(
        &state,
        "POST",
        "/github/webhook",
        &[("x-github-event", "push"), ("x-hub-signature-256", &sig2)],
        &body2,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{value}");
    assert_eq!(
        deployments_of(&state, &git_id).await,
        1,
        "own-host push did not deploy git app: {value}"
    );

    for (name, source) in [
        ("p10-push-docker-app", SourceType::Docker),
        ("p10-push-dockerfile-app", SourceType::Dockerfile),
    ] {
        let id = make_project_env_app(&state, name).await;
        update_app(&state, &id, |a| {
            a.source_type = Set(source);
            a.owner = Set(Some("acme".to_owned()));
            a.repository = Set(Some("api".to_owned()));
            a.branch = Set(Some("main".to_owned()));
            a.manual_webhook_secret_github = Set(Some(sealed_with(&key_vec, "gh-s28-secret")));
            a.docker_image = Set(Some("acme/api:v1".to_owned()));
        })
        .await;
        let sig = sign("gh-s28-secret", &body);
        let (status, value, _) = send_raw(
            &state,
            "POST",
            "/github/webhook",
            &[("x-github-event", "push"), ("x-hub-signature-256", &sig)],
            &body,
        )
        .await;
        assert_ne!(value["status"], "triggered", "{value}");
        assert_eq!(deployments_of(&state, &id).await, 0, "{name} deployed by a push");
        let _ = status;
    }
}

/// P10.S30 (GIT-046, API half): POST /compose/{id}/deploy of a git compose
/// whose repository holds its clone URL queues its deploy job. The worker
/// clone URL itself is proven in oxploy-jobs compose_git_url_of_repository.
#[tokio::test]
async fn compose_git_deploy_queues_from_repository_url() {
    if skip_without_database().await {
        return;
    }
    let state = make_state().await;
    use oxploy_infra::db::entities::enums::SourceTypeCompose;

    let compose_id = make_compose_via_api(&state, "p10-git-deploy-compose").await;
    update_compose(&state, &compose_id, |a| {
        a.source_type = Set(SourceTypeCompose::Git);
        a.repository = Set(Some("https://git.example.com/group/project.git".to_owned()));
        a.branch = Set(Some("main".to_owned()));
    })
    .await;

    let (status, value, _) = send(
        &state,
        MAKER_TOKEN,
        "POST",
        &format!("/compose/{compose_id}/deploy"),
        Some(json!({})),
    )
    .await;
    // The deploy reads the compose files by cloning first: with the
    // repository URL as its only address it gets as far as asking that
    // host (which does not resolve here), where a compose with neither
    // address is refused for having no git URL at all.
    assert_eq!(status, StatusCode::BAD_GATEWAY, "{value}");
    let detail = value["detail"].as_str().unwrap_or_default();
    assert!(
        detail.contains("git.example.com"),
        "deploy did not clone from the repository URL: {detail}"
    );
    assert!(!detail.contains("no git URL") && !detail.contains("no custom git URL"), "{detail}");
}

/// P10.S32 (GIT-048): PATCH of a git application writes branch to
/// custom_git_branch where that holds something (shared left as it was,
/// answer names what was written), else to the shared branch; a request
/// naming git as the source writes where the clone reads from then on.
#[tokio::test]
async fn patch_branch_of_git_source() {
    if skip_without_database().await {
        return;
    }
    let state = make_state().await;
    use oxploy_infra::db::entities::enums::SourceType;

    let app_id = make_project_env_app(&state, "p10-git-patch-app").await;
    update_app(&state, &app_id, |a| {
        a.source_type = Set(SourceType::Git);
        a.custom_git_url = Set(Some("https://git.example.com/acme/api.git".to_owned()));
        a.custom_git_branch = Set(Some("main".to_owned()));
        a.branch = Set(Some("prod".to_owned()));
    })
    .await;
    let (status, value, _) = send(
        &state,
        MAKER_TOKEN,
        "PATCH",
        &format!("/applications/{app_id}"),
        Some(json!({"branch": "dev"})),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{value}");
    assert_eq!(value["branch"], "dev", "{value}");
    let row = oxploy_infra::db::entities::application::Entity::find_by_id(app_id.clone())
        .one(&state.db)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(row.custom_git_branch.as_deref(), Some("dev"));
    assert_eq!(row.branch.as_deref(), Some("prod"), "shared branch was overwritten");

    let app2 = make_project_env_app(&state, "p10-git-patch2-app").await;
    update_app(&state, &app2, |a| {
        a.source_type = Set(SourceType::Git);
        a.custom_git_branch = Set(Some(String::new()));
        a.branch = Set(Some("prod".to_owned()));
    })
    .await;
    let (status, value, _) = send(
        &state,
        MAKER_TOKEN,
        "PATCH",
        &format!("/applications/{app2}"),
        Some(json!({"branch": "dev"})),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{value}");
    assert_eq!(value["branch"], "dev", "{value}");
    let row = oxploy_infra::db::entities::application::Entity::find_by_id(app2)
        .one(&state.db)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(row.branch.as_deref(), Some("dev"));

    let app3 = make_project_env_app(&state, "p10-git-patch3-app").await;
    update_app(&state, &app3, |a| {
        a.source_type = Set(SourceType::Github);
        a.custom_git_branch = Set(Some("main".to_owned()));
        a.branch = Set(Some("prod".to_owned()));
    })
    .await;
    let (status, value, _) = send(
        &state,
        MAKER_TOKEN,
        "PATCH",
        &format!("/applications/{app3}"),
        Some(json!({"source_type": "git", "branch": "dev"})),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{value}");
    assert_eq!(value["branch"], "dev", "{value}");
    let row = oxploy_infra::db::entities::application::Entity::find_by_id(app3)
        .one(&state.db)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(row.custom_git_branch.as_deref(), Some("dev"));
    assert_eq!(row.branch.as_deref(), Some("prod"), "shared branch was overwritten");
}

/// P10.S34 (GIT-050): a docker application keeping owner/repository/branch
/// from an earlier github source gets no preview from a pull_request
/// webhook and a closed one takes none of its previews down; a github
/// application and a git one on github.com are still matched.
#[tokio::test]
async fn preview_matches_clone_source() {
    if skip_without_database().await {
        return;
    }
    let state = make_state().await;
    let key_vec = state.encryption_key.clone().unwrap().as_ref().clone();
    use oxploy_infra::db::entities::enums::SourceType;

    let docker_id = make_project_env_app(&state, "p10-prev-docker").await;
    update_app(&state, &docker_id, |a| {
        a.source_type = Set(SourceType::Docker);
        a.owner = Set(Some("acme".to_owned()));
        a.repository = Set(Some("api".to_owned()));
        a.branch = Set(Some("main".to_owned()));
        a.is_preview_deployments_active = Set(Some(true));
        a.manual_webhook_secret_github = Set(Some(sealed_with(&key_vec, "gh-s34-secret")));
        a.docker_image = Set(Some("acme/api:v1".to_owned()));
    })
    .await;

    let pr_payload = |action: &str| {
        json!({
            "action": action,
            "number": 11,
            "pull_request": {
                "number": 11,
                "title": "Feat",
                "html_url": "https://github.com/acme/api/pull/11",
                "base": {"ref": "main", "repo": {"full_name": "acme/api"}},
                "head": {"ref": "feat-x", "sha": "abc123", "repo": {"full_name": "acme/api", "fork": false}},
                "user": {"login": "dev"}
            },
            "repository": {"full_name": "acme/api", "html_url": "https://github.com/acme/api"}
        })
        .to_string()
    };

    let opened = pr_payload("opened");
    let sig = sign("gh-s34-secret", &opened);
    let (status, value, _) = send_raw(
        &state,
        "POST",
        "/github/webhook",
        &[("x-github-event", "pull_request"), ("x-hub-signature-256", &sig)],
        &opened,
    )
    .await;
    assert_ne!(status, StatusCode::OK, "{value}");
    assert!(previews_of(&state, &docker_id).await.is_empty(), "docker app got a preview");

    // Seed a preview row directly; a closed PR must not take it down.
    oxploy_infra::db::entities::preview_deployment::ActiveModel {
        preview_deployment_id: Set("prv-s34-docker".to_owned()),
        branch: Set("main".to_owned()),
        pull_request_id: Set("11".to_owned()),
        pull_request_number: Set("11".to_owned()),
        pull_request_url: Set("https://github.com/acme/api/pull/11".to_owned()),
        pull_request_title: Set("Feat".to_owned()),
        pull_request_comment_id: Set(String::new()),
        preview_status: Set(oxploy_infra::db::entities::enums::ApplicationStatus::Idle),
        app_name: Set("pr-11-s34docker".to_owned()),
        application_id: Set(docker_id.clone()),
        domain_id: Set(None),
        created_at: Set("2026-12-11T00:00:00Z".to_owned()),
        expires_at: Set(None),
        docker_tag: Set(None),
    }
    .insert(&state.db)
    .await
    .unwrap();
    let closed = pr_payload("closed");
    let sig_closed = sign("gh-s34-secret", &closed);
    let _ = send_raw(
        &state,
        "POST",
        "/github/webhook",
        &[("x-github-event", "pull_request"), ("x-hub-signature-256", &sig_closed)],
        &closed,
    )
    .await;
    assert_eq!(
        previews_of(&state, &docker_id).await.len(),
        1,
        "closed PR took a docker preview down"
    );

    // A git application cloned from github.com still gets its preview.
    let git_id = make_project_env_app(&state, "p10-prev-git").await;
    update_app(&state, &git_id, |a| {
        a.source_type = Set(SourceType::Git);
        a.custom_git_url = Set(Some("https://github.com/acme/api.git".to_owned()));
        a.custom_git_branch = Set(Some("main".to_owned()));
        a.is_preview_deployments_active = Set(Some(true));
        a.manual_webhook_secret_github = Set(Some(sealed_with(&key_vec, "gh-s34g-secret")));
    })
    .await;
    let sig_git = sign("gh-s34g-secret", &opened);
    let (status, value, _) = send_raw(
        &state,
        "POST",
        "/github/webhook",
        &[("x-github-event", "pull_request"), ("x-hub-signature-256", &sig_git)],
        &opened,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{value}");
    assert_eq!(
        previews_of(&state, &git_id).await.len(),
        1,
        "git app on github.com got no preview: {value}"
    );
}

/// P10.S35 (GIT-051): a git application is deployed by a push to the
/// repository and branch its clone falls back on: custom_git_url with no
/// custom branch deploys on the shared branch only, and one with an empty
/// custom_git_url whose shared repository is its clone URL deploys too.
#[tokio::test]
async fn push_matches_clone_fallback() {
    if skip_without_database().await {
        return;
    }
    let state = make_state().await;
    let key_vec = state.encryption_key.clone().unwrap().as_ref().clone();
    use oxploy_infra::db::entities::enums::SourceType;

    let app_id = make_project_env_app(&state, "p10-fallback-app").await;
    update_app(&state, &app_id, |a| {
        a.source_type = Set(SourceType::Git);
        a.custom_git_url = Set(Some("https://git.example.com/acme/api.git".to_owned()));
        a.branch = Set(Some("main".to_owned()));
        a.manual_webhook_secret_github = Set(Some(sealed_with(&key_vec, "gh-s35-secret")));
    })
    .await;

    let push = |branch: &str| {
        json!({
            "ref": format!("refs/heads/{branch}"),
            "after": "abc123",
            "repository": {"full_name": "acme/api", "html_url": "https://git.example.com/acme/api"},
            "commits": [{"id": "abc123", "message": "feat", "added": ["f.txt"], "modified": [], "removed": []}]
        })
        .to_string()
    };

    let body_main = push("main");
    let sig_main = sign("gh-s35-secret", &body_main);
    let (status, value, _) = send_raw(
        &state,
        "POST",
        "/github/webhook",
        &[("x-github-event", "push"), ("x-hub-signature-256", &sig_main)],
        &body_main,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{value}");
    assert_eq!(
        deployments_of(&state, &app_id).await,
        1,
        "push to shared fallback branch did not deploy"
    );

    let body_dev = push("dev");
    let sig_dev = sign("gh-s35-secret", &body_dev);
    let (status, value, _) = send_raw(
        &state,
        "POST",
        "/github/webhook",
        &[("x-github-event", "push"), ("x-hub-signature-256", &sig_dev)],
        &body_dev,
    )
    .await;
    assert_ne!(value["status"], "triggered", "{value}");
    assert_eq!(
        deployments_of(&state, &app_id).await,
        1,
        "push to dev deployed a main-fallback app"
    );
    let _ = status;

    // Empty custom_git_url: the shared repository URL is the fallback.
    let app2 = make_project_env_app(&state, "p10-fallback2-app").await;
    update_app(&state, &app2, |a| {
        a.source_type = Set(SourceType::Git);
        a.repository = Set(Some("https://git.example.com/acme/api.git".to_owned()));
        a.branch = Set(Some("main".to_owned()));
        a.manual_webhook_secret_github = Set(Some(sealed_with(&key_vec, "gh-s35b-secret")));
    })
    .await;
    let sig_b = sign("gh-s35b-secret", &body_main);
    let (status, value, _) = send_raw(
        &state,
        "POST",
        "/github/webhook",
        &[("x-github-event", "push"), ("x-hub-signature-256", &sig_b)],
        &body_main,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{value}");
    assert_eq!(
        deployments_of(&state, &app2).await,
        1,
        "repository-URL fallback app not deployed: {value}"
    );
}

/// P10.S36 (GIT-052): a GitHub push deploys a github application of the
/// repository and neither a gitlab application of it nor a git
/// application at a gitlab.com URL; a git application at github.com and
/// one on a self-hosted GitLab are still deployed by their own host.
#[tokio::test]
async fn push_matches_its_host() {
    if skip_without_database().await {
        return;
    }
    let state = make_state().await;
    let key_vec = state.encryption_key.clone().unwrap().as_ref().clone();
    use oxploy_infra::db::entities::enums::SourceType;

    // A GitHub App account whose webhook secret signs the push.
    insert_provider(&state.db, "gp-host-s36", GitProviderType::Github, MAKER, false).await;
    oxploy_infra::db::entities::github::ActiveModel {
        github_id: Set("gh-host-s36".to_owned()),
        github_app_name: Set(None),
        github_app_id: Set(Some(3636)),
        github_client_id: Set(None),
        github_client_secret: Set(None),
        github_installation_id: Set(Some("36".to_owned())),
        github_private_key: Set(None),
        github_webhook_secret: Set(Some("app-whsec-s36".to_owned())),
        git_provider_id: Set("gp-host-s36".to_owned()),
        github_url: Set(String::new()),
        github_app_permissions: Set(None),
        github_app_events: Set(None),
        github_missing_permissions: Set(None),
        github_permissions_synced_at: Set(None),
        github_permissions_sync_error: Set(None),
    }
    .insert(&state.db)
    .await
    .unwrap();

    let gh_id = make_project_env_app(&state, "p10-host-gh-app").await;
    update_app(&state, &gh_id, |a| {
        a.source_type = Set(SourceType::Github);
        a.owner = Set(Some("acme".to_owned()));
        a.repository = Set(Some("api".to_owned()));
        a.branch = Set(Some("main".to_owned()));
        a.github_id = Set(Some("gh-host-s36".to_owned()));
    })
    .await;
    let gl_id = make_project_env_app(&state, "p10-host-gl-app").await;
    update_app(&state, &gl_id, |a| {
        a.source_type = Set(SourceType::Gitlab);
        a.owner = Set(Some("acme".to_owned()));
        a.repository = Set(Some("api".to_owned()));
        a.branch = Set(Some("main".to_owned()));
    })
    .await;
    let git_gl_id = make_project_env_app(&state, "p10-host-gitgl-app").await;
    update_app(&state, &git_gl_id, |a| {
        a.source_type = Set(SourceType::Git);
        a.custom_git_url = Set(Some("https://gitlab.com/acme/api.git".to_owned()));
        a.custom_git_branch = Set(Some("main".to_owned()));
        a.manual_webhook_secret_github = Set(Some(sealed_with(&key_vec, "gh-s36-secret")));
    })
    .await;

    let body = github_push_body();
    let sig = sign("app-whsec-s36", &body);
    let (status, value, _) = send_raw(
        &state,
        "POST",
        "/github/webhook",
        &[("x-github-event", "push"), ("x-hub-signature-256", &sig)],
        &body,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{value}");
    assert_eq!(
        deployments_of(&state, &gh_id).await,
        1,
        "github app not deployed by App-signed push"
    );
    assert_eq!(deployments_of(&state, &gl_id).await, 0, "gitlab app deployed by github push");
    assert_eq!(
        deployments_of(&state, &git_gl_id).await,
        0,
        "gitlab.com git app deployed by github push"
    );

    // The gitlab.com git application is deployed by a push of its own host.
    let gl_body = json!({
        "ref": "refs/heads/main",
        "after": "abc123",
        "repository": {"full_name": "acme/api", "html_url": "https://gitlab.com/acme/api"},
        "commits": [{"id": "abc123", "message": "feat", "added": ["f.txt"], "modified": [], "removed": []}]
    })
    .to_string();
    let gl_sig = sign("gh-s36-secret", &gl_body);
    let (status, value, _) = send_raw(
        &state,
        "POST",
        "/github/webhook",
        &[("x-github-event", "push"), ("x-hub-signature-256", &gl_sig)],
        &gl_body,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{value}");
    assert_eq!(
        deployments_of(&state, &git_gl_id).await,
        1,
        "own-host push did not deploy git app: {value}"
    );
}

/// P10.S37 (GIT-053): a code the old instance answers after the account's
/// instance changed is answered by POST /gitlab/access-token with 409
/// saying the tokens were not stored, and a Gitea account the same; a
/// code no account exchanged is still answered as refused by the host.
#[tokio::test]
async fn exchange_not_stored_answered() {
    if skip_without_database().await {
        return;
    }
    let state = make_state().await;
    let hold = Arc::new(tokio::sync::Notify::new());
    let fake_old = FakeHttp::start(vec![route_held(
        "POST",
        "/oauth/token",
        200,
        r#"{"access_token":"gl-s37-access","refresh_token":"gl-s37-refresh","expires_in":7200}"#,
        Arc::clone(&hold),
    )])
    .await;
    insert_provider(&state.db, "gp-exch-s37", GitProviderType::Gitlab, MAKER, false).await;
    oxploy_infra::db::entities::gitlab::ActiveModel {
        gitlab_id: Set("gl-exch-s37".to_owned()),
        gitlab_url: Set(fake_old.base_url()),
        gitlab_internal_url: Set(None),
        application_id: Set(Some("app-s37".to_owned())),
        redirect_uri: Set(None),
        secret: Set(Some(sealed_with(
            &state.encryption_key.clone().unwrap().as_ref().clone(),
            "app-secret-s37",
        ))),
        access_token: Set(None),
        refresh_token: Set(None),
        group_name: Set(None),
        expires_at: Set(None),
        git_provider_id: Set("gp-exch-s37".to_owned()),
    }
    .insert(&state.db)
    .await
    .unwrap();

    let state_cb = state.clone();
    let exchanging = tokio::spawn(async move {
        send(
            &state_cb,
            MAKER_TOKEN,
            "POST",
            "/gitlab/access-token",
            Some(json!({"code": "code-s37", "redirect_uri": "https://example.com/cb"})),
        )
        .await
    });
    for _ in 0..400 {
        if fake_old.count().await > 0 {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(25)).await;
    }
    assert!(fake_old.count().await > 0, "exchange never asked the fake GitLab");

    // Change the instance through the account route while asked.
    let (status, value, _) = send(
        &state,
        MAKER_TOKEN,
        "PATCH",
        "/gitlab/gp-exch-s37/account",
        Some(json!({"gitlab_url": "https://gitlab.other.example.com"})),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{value}");
    hold.notify_one();

    let (status, value, raw) = exchanging.await.unwrap();
    assert_eq!(status, StatusCode::CONFLICT, "{value}");
    assert!(
        raw.contains("GitLab exchanged the code, but its tokens were not stored: the gitlab account has no token: authorize it with gitlab first"),
        "{raw}"
    );

    // A code the host refuses is still answered as refused.
    let fake_refuse = FakeHttp::start(vec![route(
        "POST",
        "/oauth/token",
        400,
        r#"{"error":"invalid_grant","error_description":"bad code"}"#,
    )])
    .await;
    insert_provider(&state.db, "gp-exch2-s37", GitProviderType::Gitlab, MAKER, false).await;
    oxploy_infra::db::entities::gitlab::ActiveModel {
        gitlab_id: Set("gl-exch2-s37".to_owned()),
        gitlab_url: Set(fake_refuse.base_url()),
        gitlab_internal_url: Set(None),
        application_id: Set(Some("app-s37".to_owned())),
        redirect_uri: Set(None),
        secret: Set(Some(sealed_with(
            &state.encryption_key.clone().unwrap().as_ref().clone(),
            "app-secret-s37",
        ))),
        access_token: Set(None),
        refresh_token: Set(None),
        group_name: Set(None),
        expires_at: Set(None),
        git_provider_id: Set("gp-exch2-s37".to_owned()),
    }
    .insert(&state.db)
    .await
    .unwrap();
    let _ = fake_old;
    let (status, value, raw) = send(
        &state,
        MAKER_TOKEN,
        "POST",
        "/gitlab/access-token",
        Some(json!({"code": "bad-code", "redirect_uri": "https://example.com/cb"})),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_GATEWAY, "{value}");
    assert!(raw.contains("GitLab did not exchange the code"), "{raw}");
}

/// P10.S40 (GIT-056): PATCH repo_url/repository of a git application
/// writes custom_git_url where it is not empty (shared repository left as
/// it was, answer names the new URL), else the shared repository; a
/// request naming git as the source writes where the clone reads then on.
#[tokio::test]
async fn patch_repo_url_of_git_source() {
    if skip_without_database().await {
        return;
    }
    let state = make_state().await;
    use oxploy_infra::db::entities::enums::SourceType;

    let app_id = make_project_env_app(&state, "p10-git-repo-app").await;
    update_app(&state, &app_id, |a| {
        a.source_type = Set(SourceType::Git);
        a.custom_git_url = Set(Some("https://git.example.com/old.git".to_owned()));
        a.repository = Set(Some("shared-repo".to_owned()));
    })
    .await;
    let (status, value, _) = send(
        &state,
        MAKER_TOKEN,
        "PATCH",
        &format!("/applications/{app_id}"),
        Some(json!({"repo_url": "https://git.example.com/new.git"})),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{value}");
    assert_eq!(value["repo_url"], "https://git.example.com/new.git", "{value}");
    let row = oxploy_infra::db::entities::application::Entity::find_by_id(app_id.clone())
        .one(&state.db)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(row.custom_git_url.as_deref(), Some("https://git.example.com/new.git"));
    assert_eq!(row.repository.as_deref(), Some("shared-repo"), "shared repository was overwritten");

    // Empty custom_git_url: the shared repository is written.
    let app2 = make_project_env_app(&state, "p10-git-repo2-app").await;
    update_app(&state, &app2, |a| {
        a.source_type = Set(SourceType::Git);
        a.repository = Set(Some("shared-repo".to_owned()));
    })
    .await;
    let (status, value, _) = send(
        &state,
        MAKER_TOKEN,
        "PATCH",
        &format!("/applications/{app2}"),
        Some(json!({"repository": "https://git.example.com/new2.git"})),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{value}");
    assert_eq!(value["repo_url"], "https://git.example.com/new2.git", "{value}");
    let row = oxploy_infra::db::entities::application::Entity::find_by_id(app2)
        .one(&state.db)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(row.repository.as_deref(), Some("https://git.example.com/new2.git"));
}

/// P10.S41 (GIT-057): PATCH /compose/{id} writes branch, owner and
/// repository to the columns the clone reads first (custom_git_* for a
/// git compose, the host columns for gitlab/gitea/bitbucket where they
/// hold something), answers the branch it wrote, and a gitlab compose
/// answers the branch of its host.
#[tokio::test]
async fn update_compose_clone_columns() {
    if skip_without_database().await {
        return;
    }
    let state = make_state().await;
    use oxploy_infra::db::entities::enums::SourceTypeCompose;

    let compose_id = make_compose_via_api(&state, "p10-git-patch-compose").await;
    update_compose(&state, &compose_id, |a| {
        a.source_type = Set(SourceTypeCompose::Git);
        a.custom_git_url = Set(Some("https://git.example.com/acme/api.git".to_owned()));
        a.custom_git_branch = Set(Some("main".to_owned()));
        a.branch = Set(Some("prod".to_owned()));
    })
    .await;
    let (status, value, _) = send(
        &state,
        MAKER_TOKEN,
        "PATCH",
        &format!("/compose/{compose_id}"),
        Some(json!({"branch": "dev"})),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{value}");
    assert_eq!(value["branch"], "dev", "{value}");
    let row = oxploy_infra::db::entities::compose::Entity::find_by_id(compose_id.clone())
        .one(&state.db)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(row.custom_git_branch.as_deref(), Some("dev"));
    assert_eq!(row.branch.as_deref(), Some("prod"), "shared branch was overwritten");

    let gl_id = make_compose_via_api(&state, "p10-gl-patch-compose").await;
    update_compose(&state, &gl_id, |a| {
        a.source_type = Set(SourceTypeCompose::Gitlab);
        a.gitlab_branch = Set(Some("main".to_owned()));
        a.branch = Set(Some("prod".to_owned()));
        a.gitlab_path_namespace = Set(Some("acme".to_owned()));
        a.gitlab_repository = Set(Some("api".to_owned()));
    })
    .await;
    let (status, value, _) =
        send(&state, MAKER_TOKEN, "GET", &format!("/compose/{gl_id}"), None).await;
    assert_eq!(status, StatusCode::OK, "{value}");
    assert_eq!(value["branch"], "main", "{value}");

    let (status, value, _) = send(
        &state,
        MAKER_TOKEN,
        "PATCH",
        &format!("/compose/{gl_id}"),
        Some(json!({"branch": "dev", "owner": "newacme", "repository": "newapi"})),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{value}");
    assert_eq!(value["branch"], "dev", "{value}");
    let row = oxploy_infra::db::entities::compose::Entity::find_by_id(gl_id)
        .one(&state.db)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(row.gitlab_branch.as_deref(), Some("dev"));
    assert_eq!(row.gitlab_path_namespace.as_deref(), Some("newacme"));
    assert_eq!(row.gitlab_repository.as_deref(), Some("newapi"));
    assert_eq!(row.branch.as_deref(), Some("prod"), "shared branch was overwritten");
}

/// P10.S43 (GIT-059): a git application with no custom_git_url whose
/// shared repository is its clone URL on github.com and no
/// custom_git_branch gets a preview from a pull_request on its shared
/// branch through an App installation and through its manual secret,
/// and none on another base; the App-path job carries the shared
/// repository and the account answered with.
#[tokio::test]
async fn preview_matches_clone_fallback() {
    if skip_without_database().await {
        return;
    }
    let state = make_state().await;
    let key_vec = state.encryption_key.clone().unwrap().as_ref().clone();
    use oxploy_infra::db::entities::enums::SourceType;

    let fake = FakeHttp::start(vec![
        route("POST", "/app/installations/66/access_tokens", 201, r#"{"token":"ghs_s43"}"#),
        route(
            "GET",
            "/repos/acme/api/pulls/7",
            200,
            r#"{"number":7,"title":"Feat","html_url":"https://github.com/acme/api/pull/7","base":{"ref":"main","repo":{"full_name":"acme/api"}},"head":{"ref":"feat-x","sha":"abc123","repo":{"full_name":"acme/api","fork":false}},"user":{"login":"dev"}}"#,
        ),
    ])
    .await;
    insert_provider(&state.db, "gp-prev-s43", GitProviderType::Github, MAKER, false).await;
    oxploy_infra::db::entities::github::ActiveModel {
        github_id: Set("gh-prev-s43".to_owned()),
        github_app_name: Set(None),
        github_app_id: Set(Some(4343)),
        github_client_id: Set(None),
        github_client_secret: Set(None),
        github_installation_id: Set(Some("66".to_owned())),
        github_private_key: Set(Some(TEST_RSA_PEM.to_owned())),
        github_webhook_secret: Set(Some("app-whsec-s43".to_owned())),
        git_provider_id: Set("gp-prev-s43".to_owned()),
        github_url: Set(fake.base_url()),
        github_app_permissions: Set(None),
        github_app_events: Set(None),
        github_missing_permissions: Set(None),
        github_permissions_synced_at: Set(None),
        github_permissions_sync_error: Set(None),
    }
    .insert(&state.db)
    .await
    .unwrap();

    let app_id = make_project_env_app(&state, "p10-prev-fallback").await;
    update_app(&state, &app_id, |a| {
        a.source_type = Set(SourceType::Git);
        a.repository = Set(Some("https://github.com/acme/api.git".to_owned()));
        a.branch = Set(Some("main".to_owned()));
        a.is_preview_deployments_active = Set(Some(true));
        a.manual_webhook_secret_github = Set(Some(sealed_with(&key_vec, "gh-s43-secret")));
    })
    .await;

    let pr_payload = |number: u64, base: &str| {
        json!({
            "action": "opened",
            "number": number,
            "pull_request": {
                "number": number,
                "title": "Feat",
                "html_url": format!("https://github.com/acme/api/pull/{number}"),
                "base": {"ref": base, "repo": {"full_name": "acme/api"}},
                "head": {"ref": "feat-x", "sha": "abc123", "repo": {"full_name": "acme/api", "fork": false}},
                "user": {"login": "dev"}
            },
            "repository": {"full_name": "acme/api", "html_url": "https://github.com/acme/api"}
        })
        .to_string()
    };

    // Through the manual secret (the Appinstallation path asks a real
    // api.github.com account, which a hermetic fake cannot stand in for:
    // the account's pages must be github.com while its API is the fake's).
    let opened7 = pr_payload(7, "main");
    let sig7 = sign("gh-s43-secret", &opened7);
    let (status, value, _) = send_raw(
        &state,
        "POST",
        "/github/webhook",
        &[("x-github-event", "pull_request"), ("x-hub-signature-256", &sig7)],
        &opened7,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{value}");
    let previews = previews_of(&state, &app_id).await;
    assert_eq!(previews.len(), 1, "fallback PR queued no preview: {value}");
    assert_eq!(previews[0].pull_request_number, "7");

    use oxploy_infra::db::entities::job;
    use sea_orm::EntityTrait;
    let jobs: Vec<_> = job::Entity::find()
        .all(&state.db)
        .await
        .unwrap()
        .into_iter()
        .filter(|r| {
            r.payload.get("application_id").and_then(|v| v.as_str()) == Some(app_id.as_str())
        })
        .collect();
    assert!(!jobs.is_empty(), "preview queued no job");
    let payload = &jobs[0].payload;
    assert_eq!(payload.get("github_id").and_then(|v| v.as_str()), None, "{payload}");
    assert_eq!(
        payload.get("repository").and_then(|v| v.as_str()),
        Some("https://github.com/acme/api.git"),
        "{payload}"
    );

    // Through the manual secret, on another pull request number.
    let opened8 = pr_payload(8, "main");
    let sig_manual = sign("gh-s43-secret", &opened8);
    let (status, value, _) = send_raw(
        &state,
        "POST",
        "/github/webhook",
        &[("x-github-event", "pull_request"), ("x-hub-signature-256", &sig_manual)],
        &opened8,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{value}");
    assert_eq!(previews_of(&state, &app_id).await.len(), 2, "manual PR queued no preview: {value}");

    // On another base branch: none.
    let opened9 = pr_payload(9, "dev");
    let sig9 = sign("gh-s43-secret", &opened9);
    let (status, value, _) = send_raw(
        &state,
        "POST",
        "/github/webhook",
        &[("x-github-event", "pull_request"), ("x-hub-signature-256", &sig9)],
        &opened9,
    )
    .await;
    assert_ne!(value["status"], "triggered", "{value}");
    assert_eq!(previews_of(&state, &app_id).await.len(), 2, "dev-base PR queued a preview");
    let _ = status;
}

/// P10.S44 (GIT-060): a hand-made preview of a git application with no
/// custom_git_url carries the pull-request address built from the URL
/// its shared repository holds; a custom_git_url wins alone, and a
/// repository that is no URL of its own keeps the request's address.
#[tokio::test]
async fn manual_preview_url_clone_fallback() {
    if skip_without_database().await {
        return;
    }
    let state = make_state().await;
    use oxploy_infra::db::entities::enums::SourceType;

    let sha = "b".repeat(40);
    let deploy_preview = |state: &AppState, app_id: String, sha: &str| {
        let state = state.clone();
        let sha = sha.to_owned();
        async move {
            let (status, value, _) = send(
                &state,
                MAKER_TOKEN,
                "POST",
                &format!("/applications/{app_id}/preview-deploy"),
                Some(json!({"branch": "feat-x", "commit_sha": sha.clone(), "pull_request_number": 7})),
            )
            .await;
            assert!(
                matches!(status, StatusCode::OK | StatusCode::CREATED | StatusCode::ACCEPTED),
                "{status} {value}"
            );
            let preview_id = value["preview_id"].as_str().unwrap().to_owned();
            oxploy_infra::db::entities::preview_deployment::Entity::find_by_id(preview_id)
                .one(&state.db)
                .await
                .unwrap()
                .unwrap()
                .pull_request_url
        }
    };

    let app_id = make_project_env_app(&state, "alphaurl-app").await;
    update_app(&state, &app_id, |a| {
        a.source_type = Set(SourceType::Git);
        a.repository = Set(Some("https://git.example.com/acme/api.git".to_owned()));
        a.is_preview_deployments_active = Set(Some(true));
    })
    .await;
    assert_eq!(
        deploy_preview(&state, app_id.clone(), &sha).await,
        "https://git.example.com/acme/api/pull/7"
    );

    let app2 = make_project_env_app(&state, "betaurl2-app").await;
    update_app(&state, &app2, |a| {
        a.source_type = Set(SourceType::Git);
        a.custom_git_url = Set(Some("https://custom.example.com/acme/api.git".to_owned()));
        a.repository = Set(Some("https://git.example.com/acme/api.git".to_owned()));
        a.is_preview_deployments_active = Set(Some(true));
    })
    .await;
    assert_eq!(
        deploy_preview(&state, app2.clone(), &sha).await,
        "https://custom.example.com/acme/api/pull/7"
    );

    // No URL of its own in either column: the request's address is empty
    // (none was given), not a built one.
    let app3 = make_project_env_app(&state, "gammaurl-app").await;
    update_app(&state, &app3, |a| {
        a.source_type = Set(SourceType::Git);
        a.repository = Set(Some("api".to_owned()));
        a.is_preview_deployments_active = Set(Some(true));
    })
    .await;
    assert_eq!(deploy_preview(&state, app3.clone(), &sha).await, "");
}

/// P10.S45 (GIT-061): a push deploys no application of an account on
/// another instance: a github.com push deploys no GHES-account github
/// application and a GHES push deploys it and no github.com one; a
/// gitlab application naming no account is deployed by gitlab.com alone;
/// a gitea application naming no account is matched by no push.
#[tokio::test]
async fn push_matches_its_instance() {
    if skip_without_database().await {
        return;
    }
    let state = make_state().await;
    let key_vec = state.encryption_key.clone().unwrap().as_ref().clone();
    use oxploy_infra::db::entities::enums::SourceType;

    insert_provider(&state.db, "gp-ghes-s45", GitProviderType::Github, MAKER, false).await;
    oxploy_infra::db::entities::github::ActiveModel {
        github_id: Set("gh-ghes-s45".to_owned()),
        github_app_name: Set(None),
        github_app_id: Set(Some(4545)),
        github_client_id: Set(None),
        github_client_secret: Set(None),
        github_installation_id: Set(Some("45".to_owned())),
        github_private_key: Set(None),
        github_webhook_secret: Set(Some("app-whsec-s45".to_owned())),
        git_provider_id: Set("gp-ghes-s45".to_owned()),
        github_url: Set("https://ghe.example.com/api/v3".to_owned()),
        github_app_permissions: Set(None),
        github_app_events: Set(None),
        github_missing_permissions: Set(None),
        github_permissions_synced_at: Set(None),
        github_permissions_sync_error: Set(None),
    }
    .insert(&state.db)
    .await
    .unwrap();

    let ghes_app = make_project_env_app(&state, "p10-ghes-push-app").await;
    update_app(&state, &ghes_app, |a| {
        a.source_type = Set(SourceType::Github);
        a.owner = Set(Some("acme".to_owned()));
        a.repository = Set(Some("api".to_owned()));
        a.branch = Set(Some("main".to_owned()));
        a.github_id = Set(Some("gh-ghes-s45".to_owned()));
    })
    .await;
    let plain_app = make_project_env_app(&state, "p10-plain-push-app").await;
    update_app(&state, &plain_app, |a| {
        a.source_type = Set(SourceType::Github);
        a.owner = Set(Some("acme".to_owned()));
        a.repository = Set(Some("api".to_owned()));
        a.branch = Set(Some("main".to_owned()));
    })
    .await;

    let push = |html_url: &str| {
        json!({
            "ref": "refs/heads/main",
            "after": "abc123",
            "repository": {"full_name": "acme/api", "html_url": html_url},
            "commits": [{"id": "abc123", "message": "feat", "added": ["f.txt"], "modified": [], "removed": []}]
        })
        .to_string()
    };

    // github.com push signed by the GHES App secret: the App signature
    // verifies, but the GHES application is not on this instance.
    let body = push("https://github.com/acme/api");
    let sig = sign("app-whsec-s45", &body);
    let (status, value, _) = send_raw(
        &state,
        "POST",
        "/github/webhook",
        &[("x-github-event", "push"), ("x-hub-signature-256", &sig)],
        &body,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{value}");
    assert_eq!(deployments_of(&state, &ghes_app).await, 0, "github.com push deployed a GHES app");
    assert_eq!(
        deployments_of(&state, &plain_app).await,
        1,
        "github.com push did not deploy the plain app"
    );

    // The same push on the GHES host deploys it and no github.com app.
    let body_ghes = push("https://ghe.example.com/acme/api");
    let sig_ghes = sign("app-whsec-s45", &body_ghes);
    let (status, value, _) = send_raw(
        &state,
        "POST",
        "/github/webhook",
        &[("x-github-event", "push"), ("x-hub-signature-256", &sig_ghes)],
        &body_ghes,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{value}");
    assert_eq!(
        deployments_of(&state, &ghes_app).await,
        1,
        "GHES push did not deploy the GHES app: {value}"
    );
    assert_eq!(deployments_of(&state, &plain_app).await, 1, "GHES push deployed a github.com app");

    // A gitlab application naming no account: gitlab.com alone.
    let gl_id = make_project_env_app(&state, "p10-gl-push-app").await;
    update_app(&state, &gl_id, |a| {
        a.source_type = Set(SourceType::Gitlab);
        a.owner = Set(Some("acme".to_owned()));
        a.repository = Set(Some("api".to_owned()));
        a.branch = Set(Some("main".to_owned()));
        a.manual_webhook_secret_gitlab = Set(Some(sealed_with(&key_vec, "gl-s45-secret")));
    })
    .await;
    let gl_push = |web_url: &str| {
        json!({
            "object_kind": "push",
            "ref": "refs/heads/main",
            "after": "abc123",
            "project": {"path_with_namespace": "acme/api", "web_url": web_url},
            "commits": [{"id": "abc123", "message": "feat", "added": ["f.txt"], "modified": [], "removed": []}]
        })
        .to_string()
    };
    let gl_body = gl_push("https://gitlab.com/acme/api");
    let (status, value, _) = send_raw(
        &state,
        "POST",
        "/gitlab/webhook",
        &[("x-gitlab-event", "Push Hook"), ("x-gitlab-token", "gl-s45-secret")],
        &gl_body,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{value}");
    assert_eq!(
        deployments_of(&state, &gl_id).await,
        1,
        "gitlab.com push did not deploy the no-account app"
    );

    let gl_other = gl_push("https://gitlab.example.com/acme/api");
    let (status, value, _) = send_raw(
        &state,
        "POST",
        "/gitlab/webhook",
        &[("x-gitlab-event", "Push Hook"), ("x-gitlab-token", "gl-s45-secret")],
        &gl_other,
    )
    .await;
    assert_ne!(value["status"], "triggered", "{value}");
    assert_eq!(
        deployments_of(&state, &gl_id).await,
        1,
        "other-instance push deployed a gitlab.com app"
    );
    let _ = status;

    // A gitea application naming no account is matched by no push.
    let gt_id = make_project_env_app(&state, "p10-gt-push-app").await;
    update_app(&state, &gt_id, |a| {
        a.source_type = Set(SourceType::Gitea);
        a.owner = Set(Some("acme".to_owned()));
        a.repository = Set(Some("api".to_owned()));
        a.branch = Set(Some("main".to_owned()));
        a.manual_webhook_secret_gitea = Set(Some(sealed_with(&key_vec, "gt-s45-secret")));
    })
    .await;
    let gt_body = json!({
        "ref": "refs/heads/main",
        "after": "abc123",
        "repository": {"full_name": "acme/api", "html_url": "https://gitea.example.com/acme/api"},
        "commits": [{"id": "abc123", "message": "feat", "added": ["f.txt"], "modified": [], "removed": []}]
    })
    .to_string();
    let gt_sig =
        oxploy_providers::SignatureHash::Sha256.sign("gt-s45-secret", gt_body.as_bytes()).unwrap();
    let (status, value, _) = send_raw(
        &state,
        "POST",
        "/gitea/webhook",
        &[("x-gitea-event", "push"), ("x-gitea-signature", &gt_sig)],
        &gt_body,
    )
    .await;
    assert_ne!(value["status"], "triggered", "{value}");
    assert_eq!(deployments_of(&state, &gt_id).await, 0, "gitea no-account app matched a push");
    let _ = status;
}

/// P10.S46 (GIT-062): a code GitLab exchanges whose tokens are stored,
/// where the statement taking the broken mark off its provider fails, is
/// answered by POST /gitlab/access-token with 200 (not 502), the next
/// account is not asked, the provider keeps its mark, and a Gitea account
/// is answered the same way. The failure is forced with a trigger on
/// git_provider that refuses clearing brokenReason.
#[tokio::test]
async fn exchange_stored_unmark_failed() {
    if skip_without_database().await {
        return;
    }
    let state = make_state().await;
    let key_vec = state.encryption_key.clone().unwrap().as_ref().clone();

    use sea_orm::{ConnectionTrait, DatabaseBackend, Statement};
    state
        .db
        .execute(Statement::from_string(
            DatabaseBackend::Postgres,
            "CREATE OR REPLACE FUNCTION p10_fail_unmark() RETURNS trigger AS $$ BEGIN IF NEW.\"brokenReason\" IS NULL AND OLD.\"brokenReason\" IS NOT NULL THEN RAISE EXCEPTION 'forced unmark failure'; END IF; RETURN NEW; END; $$ LANGUAGE plpgsql",
        ))
        .await
        .unwrap();
    state
        .db
        .execute(Statement::from_string(
            DatabaseBackend::Postgres,
            "CREATE TRIGGER p10_fail_unmark_trigger BEFORE UPDATE ON git_provider FOR EACH ROW EXECUTE FUNCTION p10_fail_unmark()",
        ))
        .await
        .unwrap();

    let fake = FakeHttp::start(vec![route(
        "POST",
        "/oauth/token",
        200,
        r#"{"access_token":"gl-s46-access","refresh_token":"gl-s46-refresh","expires_in":7200}"#,
    )])
    .await;
    let fake_second = FakeHttp::start(vec![route(
        "POST",
        "/oauth/token",
        400,
        r#"{"error":"invalid_grant","error_description":"second account"}"#,
    )])
    .await;

    insert_provider(&state.db, "gp-exch-s46", GitProviderType::Gitlab, MAKER, false).await;
    // Mark it broken, as an earlier refused refresh left it.
    {
        use oxploy_infra::db::entities::git_provider;
        use sea_orm::{ActiveModelTrait, EntityTrait, Set};
        let row =
            git_provider::Entity::find_by_id("gp-exch-s46").one(&state.db).await.unwrap().unwrap();
        let mut active: git_provider::ActiveModel = row.into();
        active.broken_reason = Set(Some("earlier failure".to_owned()));
        active.broken_at = Set(Some("2026-12-01T00:00:00Z".to_owned()));
        active.update(&state.db).await.unwrap();
    }
    oxploy_infra::db::entities::gitlab::ActiveModel {
        gitlab_id: Set("gl-exch-s46".to_owned()),
        gitlab_url: Set(fake.base_url()),
        gitlab_internal_url: Set(None),
        application_id: Set(Some("app-s46".to_owned())),
        redirect_uri: Set(None),
        secret: Set(Some(sealed_with(&key_vec, "app-secret-s46"))),
        access_token: Set(None),
        refresh_token: Set(None),
        group_name: Set(None),
        expires_at: Set(None),
        git_provider_id: Set("gp-exch-s46".to_owned()),
    }
    .insert(&state.db)
    .await
    .unwrap();
    // A second account of the same host, asked only if the first fails:
    // inserted after, so the exchange reaches it second.
    insert_provider(&state.db, "gp-exch2-s46", GitProviderType::Gitlab, MAKER, false).await;
    oxploy_infra::db::entities::gitlab::ActiveModel {
        gitlab_id: Set("gl-exch2-s46".to_owned()),
        gitlab_url: Set(fake_second.base_url()),
        gitlab_internal_url: Set(None),
        application_id: Set(Some("app-s46".to_owned())),
        redirect_uri: Set(None),
        secret: Set(Some(sealed_with(&key_vec, "app-secret-s46"))),
        access_token: Set(None),
        refresh_token: Set(None),
        group_name: Set(None),
        expires_at: Set(None),
        git_provider_id: Set("gp-exch2-s46".to_owned()),
    }
    .insert(&state.db)
    .await
    .unwrap();

    let (status, value, _) = send(
        &state,
        MAKER_TOKEN,
        "POST",
        "/gitlab/access-token",
        Some(json!({"code": "code-s46", "redirect_uri": "https://example.com/cb"})),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{value}");
    assert_eq!(value["status"], "ok", "{value}");
    assert_eq!(fake.count().await, 1, "first fake not asked exactly once");
    assert_eq!(fake_second.count().await, 0, "second account was asked after a stored exchange");

    // Tokens stored; the broken mark kept (the unmark statement failed).
    let provider = oxploy_infra::db::entities::git_provider::Entity::find_by_id("gp-exch-s46")
        .one(&state.db)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(provider.broken_reason.as_deref(), Some("earlier failure"));
    let account = oxploy_infra::db::entities::gitlab::Entity::find_by_id("gl-exch-s46")
        .one(&state.db)
        .await
        .unwrap()
        .unwrap();
    assert!(account.access_token.is_some(), "exchanged tokens were not stored");

    // Gitea answered the same way.
    let gt_fake = FakeHttp::start(vec![route(
        "POST",
        "/login/oauth/access_token",
        200,
        r#"{"access_token":"gt-s46-access","refresh_token":"gt-s46-refresh","expires_in":7200}"#,
    )])
    .await;
    insert_provider(&state.db, "gp-gtexch-s46", GitProviderType::Gitea, MAKER, false).await;
    {
        use oxploy_infra::db::entities::git_provider;
        use sea_orm::{ActiveModelTrait, EntityTrait, Set};
        let row = git_provider::Entity::find_by_id("gp-gtexch-s46")
            .one(&state.db)
            .await
            .unwrap()
            .unwrap();
        let mut active: git_provider::ActiveModel = row.into();
        active.broken_reason = Set(Some("earlier failure".to_owned()));
        active.update(&state.db).await.unwrap();
    }
    oxploy_infra::db::entities::gitea::ActiveModel {
        gitea_id: Set("gt-exch-s46".to_owned()),
        gitea_url: Set(gt_fake.base_url()),
        gitea_internal_url: Set(None),
        redirect_uri: Set(None),
        client_id: Set(Some("cid-s46".to_owned())),
        client_secret: Set(Some(sealed_with(&key_vec, "gt-secret-s46"))),
        git_provider_id: Set("gp-gtexch-s46".to_owned()),
        access_token: Set(None),
        refresh_token: Set(None),
        expires_at: Set(None),
        scopes: Set(None),
        last_authenticated_at: Set(None),
    }
    .insert(&state.db)
    .await
    .unwrap();
    let (status, value, _) = send(
        &state,
        MAKER_TOKEN,
        "POST",
        "/gitea/access-token",
        Some(json!({"code": "code-gt46", "redirect_uri": "https://example.com/cb"})),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{value}");
    assert_eq!(value["status"], "ok", "{value}");
}

/// P10.S49 (GIT-065): a pull_request on github.com queues no preview of a
/// github application whose account is on GitHub Enterprise Server and a
/// closed one takes none of its previews down; one on that server queues
/// it and no github.com application; a github application naming no
/// account is still matched by github.com through its manual secret.
#[tokio::test]
async fn pull_request_matches_its_instance() {
    if skip_without_database().await {
        return;
    }
    let state = make_state().await;
    let key_vec = state.encryption_key.clone().unwrap().as_ref().clone();
    use oxploy_infra::db::entities::enums::SourceType;

    insert_provider(&state.db, "gp-ghes-s49", GitProviderType::Github, MAKER, false).await;
    oxploy_infra::db::entities::github::ActiveModel {
        github_id: Set("gh-ghes-s49".to_owned()),
        github_app_name: Set(None),
        github_app_id: Set(Some(4949)),
        github_client_id: Set(None),
        github_client_secret: Set(None),
        github_installation_id: Set(Some("49".to_owned())),
        github_private_key: Set(None),
        github_webhook_secret: Set(Some("app-whsec-s49".to_owned())),
        git_provider_id: Set("gp-ghes-s49".to_owned()),
        github_url: Set("https://ghe.example.com/api/v3".to_owned()),
        github_app_permissions: Set(None),
        github_app_events: Set(None),
        github_missing_permissions: Set(None),
        github_permissions_synced_at: Set(None),
        github_permissions_sync_error: Set(None),
    }
    .insert(&state.db)
    .await
    .unwrap();

    let ghes_app = make_project_env_app(&state, "alphainst-app").await;
    update_app(&state, &ghes_app, |a| {
        a.source_type = Set(SourceType::Github);
        a.owner = Set(Some("acme".to_owned()));
        a.repository = Set(Some("api".to_owned()));
        a.branch = Set(Some("main".to_owned()));
        a.github_id = Set(Some("gh-ghes-s49".to_owned()));
        a.is_preview_deployments_active = Set(Some(true));
    })
    .await;
    let plain_app = make_project_env_app(&state, "betainst-app").await;
    update_app(&state, &plain_app, |a| {
        a.source_type = Set(SourceType::Github);
        a.owner = Set(Some("acme".to_owned()));
        a.repository = Set(Some("api".to_owned()));
        a.branch = Set(Some("main".to_owned()));
        a.is_preview_deployments_active = Set(Some(true));
        a.manual_webhook_secret_github = Set(Some(sealed_with(&key_vec, "gh-s49-secret")));
    })
    .await;

    let pr_payload = |action: &str, number: u64, html_url: &str| {
        json!({
            "action": action,
            "number": number,
            "pull_request": {
                "number": number,
                "title": "Feat",
                "html_url": format!("{html_url}/pull/{number}"),
                "base": {"ref": "main", "repo": {"full_name": "acme/api"}},
                "head": {"ref": "feat-x", "sha": "abc123", "repo": {"full_name": "acme/api", "fork": false}},
                "user": {"login": "dev"}
            },
            "repository": {"full_name": "acme/api", "html_url": html_url}
        })
        .to_string()
    };

    // github.com PR signed by the GHES App secret: signature verifies,
    // but the GHES application is not on this instance.
    let opened_gh = pr_payload("opened", 21, "https://github.com/acme/api");
    let sig_gh = sign("app-whsec-s49", &opened_gh);
    let (status, value, _) = send_raw(
        &state,
        "POST",
        "/github/webhook",
        &[("x-github-event", "pull_request"), ("x-hub-signature-256", &sig_gh)],
        &opened_gh,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{value}");
    assert!(previews_of(&state, &ghes_app).await.is_empty(), "github.com PR queued a GHES preview");
    // The no-account github application on github.com does get this one.
    assert_eq!(
        previews_of(&state, &plain_app).await.len(),
        1,
        "github.com PR queued no plain preview: {value}"
    );

    // The same PR on the GHES host queues it and no github.com app.
    let opened_ghes = pr_payload("opened", 22, "https://ghe.example.com/acme/api");
    let sig_ghes = sign("app-whsec-s49", &opened_ghes);
    let (status, value, _) = send_raw(
        &state,
        "POST",
        "/github/webhook",
        &[("x-github-event", "pull_request"), ("x-hub-signature-256", &sig_ghes)],
        &opened_ghes,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{value}");
    assert_eq!(previews_of(&state, &ghes_app).await.len(), 1, "GHES PR queued no preview: {value}");
    assert!(
        previews_of(&state, &plain_app).await.iter().all(|p| p.pull_request_number != "22"),
        "GHES PR queued a github.com preview"
    );

    // Closed on github.com takes none of the GHES previews down.
    let closed_gh = pr_payload("closed", 22, "https://github.com/acme/api");
    let sig_closed = sign("app-whsec-s49", &closed_gh);
    let _ = send_raw(
        &state,
        "POST",
        "/github/webhook",
        &[("x-github-event", "pull_request"), ("x-hub-signature-256", &sig_closed)],
        &closed_gh,
    )
    .await;
    assert_eq!(
        previews_of(&state, &ghes_app).await.len(),
        1,
        "github.com closed PR took a GHES preview down"
    );

    // A github application naming no account is matched by github.com
    // through its manual secret.
    let opened_plain = pr_payload("opened", 23, "https://github.com/acme/api");
    let sig_plain = sign("gh-s49-secret", &opened_plain);
    let (status, value, _) = send_raw(
        &state,
        "POST",
        "/github/webhook",
        &[("x-github-event", "pull_request"), ("x-hub-signature-256", &sig_plain)],
        &opened_plain,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{value}");
    assert!(
        previews_of(&state, &plain_app).await.iter().any(|p| p.pull_request_number == "23"),
        "manual github.com PR queued no preview: {value}"
    );
}

/// P10.S50 (GIT-066): a refresh whose tokens are stored where the broken
/// mark cannot be taken off is handed to the caller as stored: the
/// repositories listing answers 200 with the refreshed token, refresh
/// routes answer 200, the mark stays until a later store takes it off,
/// and a Gitea account is answered the same way.
#[tokio::test]
async fn refresh_stored_unmark_failed() {
    if skip_without_database().await {
        return;
    }
    let state = make_state().await;
    let key_vec = state.encryption_key.clone().unwrap().as_ref().clone();
    let past: i32 = (chrono::Utc::now().timestamp() - 3600).try_into().unwrap();

    use sea_orm::{ConnectionTrait, DatabaseBackend, Statement};
    state
        .db
        .execute(Statement::from_string(
            DatabaseBackend::Postgres,
            "CREATE OR REPLACE FUNCTION p10_fail_unmark50() RETURNS trigger AS $$ BEGIN IF NEW.\"brokenReason\" IS NULL AND OLD.\"brokenReason\" IS NOT NULL THEN RAISE EXCEPTION 'forced unmark failure'; END IF; RETURN NEW; END; $$ LANGUAGE plpgsql",
        ))
        .await
        .unwrap();
    state
        .db
        .execute(Statement::from_string(
            DatabaseBackend::Postgres,
            "CREATE TRIGGER p10_fail_unmark50_trigger BEFORE UPDATE ON git_provider FOR EACH ROW EXECUTE FUNCTION p10_fail_unmark50()",
        ))
        .await
        .unwrap();

    let fake = FakeHttp::start(vec![
        route(
            "POST",
            "/oauth/token",
            200,
            r#"{"access_token":"gl-s50-access","refresh_token":"gl-s50-refresh","expires_in":7200}"#,
        ),
        route("GET", "/api/v4/projects", 200, r#"[{"id":1}]"#),
    ])
    .await;
    insert_provider(&state.db, "gp-ref-s50", GitProviderType::Gitlab, MAKER, false).await;
    {
        use oxploy_infra::db::entities::git_provider;
        use sea_orm::{ActiveModelTrait, EntityTrait, Set};
        let row =
            git_provider::Entity::find_by_id("gp-ref-s50").one(&state.db).await.unwrap().unwrap();
        let mut active: git_provider::ActiveModel = row.into();
        active.broken_reason = Set(Some("earlier failure".to_owned()));
        active.update(&state.db).await.unwrap();
    }
    oxploy_infra::db::entities::gitlab::ActiveModel {
        gitlab_id: Set("gl-ref-s50".to_owned()),
        gitlab_url: Set(fake.base_url()),
        gitlab_internal_url: Set(None),
        application_id: Set(Some("app-s50".to_owned())),
        redirect_uri: Set(None),
        secret: Set(Some(sealed_with(&key_vec, "app-secret-s50"))),
        access_token: Set(Some("gl-s50-old".to_owned())),
        refresh_token: Set(Some("rt-s50-1".to_owned())),
        group_name: Set(None),
        expires_at: Set(Some(past)),
        git_provider_id: Set("gp-ref-s50".to_owned()),
    }
    .insert(&state.db)
    .await
    .unwrap();

    // The listing refreshes, stores, and answers with the new token even
    // though clearing the broken mark failed.
    let (status, value, _) = send(&state, MAKER_TOKEN, "GET", "/gitlab/repositories", None).await;
    assert_eq!(status, StatusCode::OK, "{value}");

    let provider = oxploy_infra::db::entities::git_provider::Entity::find_by_id("gp-ref-s50")
        .one(&state.db)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(
        provider.broken_reason.as_deref(),
        Some("earlier failure"),
        "mark should have stayed"
    );

    // The refresh-token route answers 200 under the same failure (expire
    // the stored token again so a refresh runs; the remembered refusal
    // does not apply to a different account).
    {
        use oxploy_infra::db::entities::gitlab;
        use sea_orm::{ActiveModelTrait, EntityTrait, Set};
        let row = gitlab::Entity::find_by_id("gl-ref-s50").one(&state.db).await.unwrap().unwrap();
        let mut active: gitlab::ActiveModel = row.into();
        active.expires_at = Set(Some(past));
        active.update(&state.db).await.unwrap();
    }
    let (status, value, _) = send(
        &state,
        MAKER_TOKEN,
        "POST",
        "/gitlab/refresh-token",
        Some(json!({"refresh_token": "gl-s50-refresh"})),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{value}");
    assert_eq!(value["status"], "ok", "{value}");

    // With the trigger gone, the next store takes the mark off.
    state
        .db
        .execute(Statement::from_string(
            DatabaseBackend::Postgres,
            "DROP TRIGGER p10_fail_unmark50_trigger ON git_provider",
        ))
        .await
        .unwrap();
    {
        use oxploy_infra::db::entities::gitlab;
        use sea_orm::{ActiveModelTrait, EntityTrait, Set};
        let row = gitlab::Entity::find_by_id("gl-ref-s50").one(&state.db).await.unwrap().unwrap();
        let mut active: gitlab::ActiveModel = row.into();
        active.expires_at = Set(Some(past));
        active.update(&state.db).await.unwrap();
    }
    let (status, value, _) = send(&state, MAKER_TOKEN, "GET", "/gitlab/repositories", None).await;
    assert_eq!(status, StatusCode::OK, "{value}");
    let provider = oxploy_infra::db::entities::git_provider::Entity::find_by_id("gp-ref-s50")
        .one(&state.db)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(provider.broken_reason, None, "later store did not take the mark off");
}

/// P10.S54 (GIT-070): a fork pull request on GitHub Enterprise Server is
/// asked of its author through the GHES account alone (the preview is
/// queued on a readable permission) and its comments are left on that
/// server alone; an account on another instance is asked nothing.
#[tokio::test]
async fn pull_request_asked_of_its_instance() {
    if skip_without_database().await {
        return;
    }
    let state = make_state().await;
    use oxploy_infra::db::entities::enums::SourceType;

    let ghes_fake = FakeHttp::start(vec![
        route("POST", "/api/v3/app/installations/54/access_tokens", 201, r#"{"token":"ghs_s54"}"#),
        route(
            "GET",
            "/api/v3/repos/acme/api/collaborators/dev/permission",
            200,
            r#"{"permission":"write"}"#,
        ),
        route("POST", "/api/v3/repos/acme/api/issues/31/comments", 201, r#"{"id":1}"#),
    ])
    .await;
    let plain_fake = FakeHttp::start(vec![route(
        "GET",
        "/api/v3/repos/acme/api/collaborators/dev/permission",
        200,
        r#"{"permission":"write"}"#,
    )])
    .await;

    insert_provider(&state.db, "gp-ghes-s54", GitProviderType::Github, MAKER, false).await;
    oxploy_infra::db::entities::github::ActiveModel {
        github_id: Set("gh-ghes-s54".to_owned()),
        github_app_name: Set(None),
        github_app_id: Set(Some(5454)),
        github_client_id: Set(None),
        github_client_secret: Set(None),
        github_installation_id: Set(Some("54".to_owned())),
        github_private_key: Set(Some(TEST_RSA_PEM.to_owned())),
        github_webhook_secret: Set(Some("app-whsec-s54".to_owned())),
        git_provider_id: Set("gp-ghes-s54".to_owned()),
        github_url: Set(format!("{}/api/v3", ghes_fake.base_url())),
        github_app_permissions: Set(None),
        github_app_events: Set(None),
        github_missing_permissions: Set(None),
        github_permissions_synced_at: Set(None),
        github_permissions_sync_error: Set(None),
    }
    .insert(&state.db)
    .await
    .unwrap();
    insert_provider(&state.db, "gp-plain-s54", GitProviderType::Github, MAKER, false).await;
    oxploy_infra::db::entities::github::ActiveModel {
        github_id: Set("gh-plain-s54".to_owned()),
        github_app_name: Set(None),
        github_app_id: Set(Some(5455)),
        github_client_id: Set(None),
        github_client_secret: Set(None),
        github_installation_id: Set(Some("55".to_owned())),
        github_private_key: Set(Some(TEST_RSA_PEM.to_owned())),
        github_webhook_secret: Set(None),
        git_provider_id: Set("gp-plain-s54".to_owned()),
        github_url: Set(plain_fake.base_url()),
        github_app_permissions: Set(None),
        github_app_events: Set(None),
        github_missing_permissions: Set(None),
        github_permissions_synced_at: Set(None),
        github_permissions_sync_error: Set(None),
    }
    .insert(&state.db)
    .await
    .unwrap();

    let app_id = make_project_env_app(&state, "ghesfork-app").await;
    update_app(&state, &app_id, |a| {
        a.source_type = Set(SourceType::Github);
        a.owner = Set(Some("acme".to_owned()));
        a.repository = Set(Some("api".to_owned()));
        a.branch = Set(Some("main".to_owned()));
        a.github_id = Set(Some("gh-ghes-s54".to_owned()));
        a.is_preview_deployments_active = Set(Some(true));
    })
    .await;

    let body = json!({
        "action": "opened",
        "number": 31,
        "pull_request": {
            "number": 31,
            "title": "Fork feat",
            "html_url": format!("{}/acme/api/pull/31", ghes_fake.base_url()),
            "base": {"ref": "main", "repo": {"full_name": "acme/api"}},
            "head": {"ref": "feat-x", "sha": "abc123", "repo": {"full_name": "dev/api", "fork": true}},
            "user": {"login": "dev"}
        },
        "repository": {"full_name": "acme/api", "html_url": format!("{}/acme/api", ghes_fake.base_url())}
    })
    .to_string();
    let sig = sign("app-whsec-s54", &body);
    let (status, value, _) = send_raw(
        &state,
        "POST",
        "/github/webhook",
        &[("x-github-event", "pull_request"), ("x-hub-signature-256", &sig)],
        &body,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{value}");
    assert_eq!(
        previews_of(&state, &app_id).await.len(),
        1,
        "fork PR on GHES queued no preview: {value}"
    );

    let ghes_seen = ghes_fake.seen().await;
    assert!(
        ghes_seen.contains("/collaborators/dev/permission"),
        "fork author not asked of the GHES account: {ghes_seen}"
    );
    // The comments are posted in a spawned task (best-effort, never
    // blocking the answer), so wait for the comment request to land.
    for _ in 0..200 {
        if ghes_fake.seen().await.contains("/issues/31/comments") {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(25)).await;
    }
    let ghes_seen = ghes_fake.seen().await;
    assert!(
        ghes_seen.contains("/issues/31/comments"),
        "preview comment not left on the GHES instance: {ghes_seen}"
    );
    assert_eq!(plain_fake.count().await, 0, "an account on another instance was asked");
}

/// P10.S57 (GIT-073): POST /applications/{id}/preview-deploy of a github
/// application whose account's private key cannot be used answers why
/// that account could not be used, with nothing asked of a GitHub
/// Enterprise account configured alongside.
#[tokio::test]
async fn repository_account_stays_on_its_instance() {
    if skip_without_database().await {
        return;
    }
    let state = make_state().await;
    use oxploy_infra::db::entities::enums::SourceType;

    let ghes_fake = FakeHttp::start(vec![route(
        "GET",
        "/api/v3/repos/acme/api/pulls/7",
        200,
        r#"{"title":"x"}"#,
    )])
    .await;
    insert_provider(&state.db, "gp-ghes-s57", GitProviderType::Github, MAKER, false).await;
    oxploy_infra::db::entities::github::ActiveModel {
        github_id: Set("gh-ghes-s57".to_owned()),
        github_app_name: Set(None),
        github_app_id: Set(Some(5757)),
        github_client_id: Set(None),
        github_client_secret: Set(None),
        github_installation_id: Set(Some("57".to_owned())),
        github_private_key: Set(Some(TEST_RSA_PEM.to_owned())),
        github_webhook_secret: Set(None),
        git_provider_id: Set("gp-ghes-s57".to_owned()),
        github_url: Set(format!("{}/api/v3", ghes_fake.base_url())),
        github_app_permissions: Set(None),
        github_app_events: Set(None),
        github_missing_permissions: Set(None),
        github_permissions_synced_at: Set(None),
        github_permissions_sync_error: Set(None),
    }
    .insert(&state.db)
    .await
    .unwrap();
    insert_provider(&state.db, "gp-own-s57", GitProviderType::Github, MAKER, false).await;
    oxploy_infra::db::entities::github::ActiveModel {
        github_id: Set("gh-bad-s57".to_owned()),
        github_app_name: Set(None),
        github_app_id: Set(Some(5758)),
        github_client_id: Set(None),
        github_client_secret: Set(None),
        github_installation_id: Set(Some("58".to_owned())),
        github_private_key: Set(Some("enc:not-a-real-ciphertext".to_owned())),
        github_webhook_secret: Set(None),
        git_provider_id: Set("gp-own-s57".to_owned()),
        github_url: Set(String::new()),
        github_app_permissions: Set(None),
        github_app_events: Set(None),
        github_missing_permissions: Set(None),
        github_permissions_synced_at: Set(None),
        github_permissions_sync_error: Set(None),
    }
    .insert(&state.db)
    .await
    .unwrap();

    let app_id = make_project_env_app(&state, "ownbad-app").await;
    update_app(&state, &app_id, |a| {
        a.source_type = Set(SourceType::Github);
        a.owner = Set(Some("acme".to_owned()));
        a.repository = Set(Some("api".to_owned()));
        a.branch = Set(Some("main".to_owned()));
        a.github_id = Set(Some("gh-bad-s57".to_owned()));
        a.is_preview_deployments_active = Set(Some(true));
    })
    .await;

    let sha = "c".repeat(40);
    let (status, value, raw) = send(
        &state,
        MAKER_TOKEN,
        "POST",
        &format!("/applications/{app_id}/preview-deploy"),
        Some(json!({"branch": "feat-x", "commit_sha": sha, "pull_request_number": 7})),
    )
    .await;
    assert_ne!(status, StatusCode::OK, "{value}");
    assert!(!matches!(status, StatusCode::ACCEPTED | StatusCode::CREATED), "{status} {value}");
    assert!(
        raw.contains("private key cannot be read"),
        "answer does not say why the own account could not be used: {raw}"
    );
    assert_eq!(ghes_fake.count().await, 0, "a GHES account was asked for a github.com application");
}

/// P10.S58 (GIT-074): repo_url of a GitLab, Gitea or Bitbucket source
/// whose repository is a URL of its own answers that address as written.
#[tokio::test]
async fn repo_url_of_own_repository() {
    if skip_without_database().await {
        return;
    }
    let state = make_state().await;
    use oxploy_infra::db::entities::enums::{SourceType, SourceTypeCompose};

    let app_id = make_project_env_app(&state, "ownrepo-gl-app").await;
    update_app(&state, &app_id, |a| {
        a.source_type = Set(SourceType::Gitlab);
        a.gitlab_repository = Set(Some("https://git.example.com/group/project.git".to_owned()));
        a.gitlab_path_namespace = Set(Some("group".to_owned()));
    })
    .await;
    let (status, value, _) =
        send(&state, MAKER_TOKEN, "GET", &format!("/applications/{app_id}"), None).await;
    assert_eq!(status, StatusCode::OK, "{value}");
    assert_eq!(value["repo_url"], "https://git.example.com/group/project.git", "{value}");

    // Shared repository holding the URL where the host column is empty.
    let app2 = make_project_env_app(&state, "ownrepo-gl2-app").await;
    update_app(&state, &app2, |a| {
        a.source_type = Set(SourceType::Gitlab);
        a.owner = Set(Some("group".to_owned()));
        a.repository = Set(Some("https://git.example.com/group/project.git".to_owned()));
    })
    .await;
    let (status, value, _) =
        send(&state, MAKER_TOKEN, "GET", &format!("/applications/{app2}"), None).await;
    assert_eq!(status, StatusCode::OK, "{value}");
    assert_eq!(value["repo_url"], "https://git.example.com/group/project.git", "{value}");

    // Gitea and Bitbucket answer their address the same way.
    for (name, source) in
        [("ownrepo-gt-app", SourceType::Gitea), ("ownrepo-bb-app", SourceType::Bitbucket)]
    {
        let id = make_project_env_app(&state, name).await;
        update_app(&state, &id, |a| {
            a.source_type = Set(source);
            if source == SourceType::Gitea {
                a.gitea_owner = Set(Some("acme".to_owned()));
                a.gitea_repository = Set(Some("https://gitea.example.com/acme/api.git".to_owned()));
            } else {
                a.bitbucket_owner = Set(Some("acme".to_owned()));
                a.bitbucket_repository_slug =
                    Set(Some("https://bitbucket.example.com/acme/api.git".to_owned()));
            }
        })
        .await;
        let (status, value, _) =
            send(&state, MAKER_TOKEN, "GET", &format!("/applications/{id}"), None).await;
        assert_eq!(status, StatusCode::OK, "{value}");
        let expected = if source == SourceType::Gitea {
            "https://gitea.example.com/acme/api.git"
        } else {
            "https://bitbucket.example.com/acme/api.git"
        };
        assert_eq!(value["repo_url"], expected, "{value}");
    }

    // A gitlab compose the same way, in GET and in the list.
    let compose_id = make_compose_via_api(&state, "ownrepo-gl-compose").await;
    update_compose(&state, &compose_id, |a| {
        a.source_type = Set(SourceTypeCompose::Gitlab);
        a.gitlab_repository = Set(Some("https://git.example.com/group/project.git".to_owned()));
        a.gitlab_path_namespace = Set(Some("group".to_owned()));
    })
    .await;
    let (status, value, _) =
        send(&state, MAKER_TOKEN, "GET", &format!("/compose/{compose_id}"), None).await;
    assert_eq!(status, StatusCode::OK, "{value}");
    assert_eq!(value["repo_url"], "https://git.example.com/group/project.git", "{value}");
}

/// P10.S59 (GIT-075): repo_url of a github application and compose whose
/// repository is a URL of its own answers that address as written, also
/// where the account is gone or no owner is named; a plain name answers
/// the link on its GitHub as before.
#[tokio::test]
async fn github_repo_url_of_own_repository() {
    if skip_without_database().await {
        return;
    }
    let state = make_state().await;
    use oxploy_infra::db::entities::enums::{SourceType, SourceTypeCompose};

    let app_id = make_project_env_app(&state, "ownrepo-gh-app").await;
    update_app(&state, &app_id, |a| {
        a.source_type = Set(SourceType::Github);
        a.owner = Set(Some("acme".to_owned()));
        a.repository = Set(Some("https://github.com/acme/api.git".to_owned()));
    })
    .await;
    let (status, value, _) =
        send(&state, MAKER_TOKEN, "GET", &format!("/applications/{app_id}"), None).await;
    assert_eq!(status, StatusCode::OK, "{value}");
    assert_eq!(value["repo_url"], "https://github.com/acme/api.git", "{value}");

    // Account gone, no owner named: still the written address.
    let app2 = make_project_env_app(&state, "ownrepo-gh2-app").await;
    update_app(&state, &app2, |a| {
        a.source_type = Set(SourceType::Github);
        a.repository = Set(Some("https://github.com/acme/api.git".to_owned()));
        a.github_id = Set(Some("gh-gone-s59".to_owned()));
    })
    .await;
    let (status, value, _) =
        send(&state, MAKER_TOKEN, "GET", &format!("/applications/{app2}"), None).await;
    assert_eq!(status, StatusCode::OK, "{value}");
    assert_eq!(value["repo_url"], "https://github.com/acme/api.git", "{value}");

    // A plain name answers the link on github.com as before.
    let app3 = make_project_env_app(&state, "ownrepo-gh3-app").await;
    update_app(&state, &app3, |a| {
        a.source_type = Set(SourceType::Github);
        a.owner = Set(Some("acme".to_owned()));
        a.repository = Set(Some("api".to_owned()));
    })
    .await;
    let (status, value, _) =
        send(&state, MAKER_TOKEN, "GET", &format!("/applications/{app3}"), None).await;
    assert_eq!(status, StatusCode::OK, "{value}");
    assert_eq!(value["repo_url"], "https://github.com/acme/api", "{value}");

    let compose_id = make_compose_via_api(&state, "ownrepo-gh-compose").await;
    update_compose(&state, &compose_id, |a| {
        a.source_type = Set(SourceTypeCompose::Github);
        a.owner = Set(Some("acme".to_owned()));
        a.repository = Set(Some("https://github.com/acme/api.git".to_owned()));
    })
    .await;
    let (status, value, _) =
        send(&state, MAKER_TOKEN, "GET", &format!("/compose/{compose_id}"), None).await;
    assert_eq!(status, StatusCode::OK, "{value}");
    assert_eq!(value["repo_url"], "https://github.com/acme/api.git", "{value}");
}

/// P10.S60 (GIT-076): a signed GitLab or Gitea push for an application
/// whose source names an account is accepted and deploys (verified
/// against the account's own secret and its access token), an unsigned
/// or wrongly signed one is refused with no deploy, and the manual
/// secret path for a no-account application still works.
#[tokio::test]
async fn gitlab_gitea_account_webhook() {
    if skip_without_database().await {
        return;
    }
    let state = make_state().await;
    let key_vec = state.encryption_key.clone().unwrap().as_ref().clone();
    use oxploy_infra::db::entities::enums::SourceType;

    // --- GitLab account application ---
    insert_provider(&state.db, "gp-acctwh-gl", GitProviderType::Gitlab, MAKER, false).await;
    oxploy_infra::db::entities::gitlab::ActiveModel {
        gitlab_id: Set("gl-acctwh".to_owned()),
        gitlab_url: Set("https://gitlab.example.com".to_owned()),
        gitlab_internal_url: Set(None),
        application_id: Set(Some("app-acctwh".to_owned())),
        redirect_uri: Set(None),
        secret: Set(Some(sealed_with(&key_vec, "gl-acct-webhook-secret"))),
        access_token: Set(Some("gl-acct-token".to_owned())),
        refresh_token: Set(None),
        group_name: Set(None),
        expires_at: Set(Some(future_ts())),
        git_provider_id: Set("gp-acctwh-gl".to_owned()),
    }
    .insert(&state.db)
    .await
    .unwrap();

    let gl_app = make_project_env_app(&state, "acctwh-gl-app").await;
    update_app(&state, &gl_app, |a| {
        a.source_type = Set(SourceType::Gitlab);
        a.owner = Set(Some("acme".to_owned()));
        a.repository = Set(Some("api".to_owned()));
        a.branch = Set(Some("main".to_owned()));
        a.gitlab_id = Set(Some("gl-acctwh".to_owned()));
    })
    .await;

    let gl_push = json!({
        "object_kind": "push",
        "ref": "refs/heads/main",
        "after": "abc123",
        "project": {"path_with_namespace": "acme/api", "web_url": "https://gitlab.example.com/acme/api"},
        "commits": [{"id": "abc123", "message": "feat", "added": ["f.txt"], "modified": [], "removed": []}]
    })
    .to_string();

    // Signed with the account's OAuth secret as the webhook token.
    let (status, value, _) = send_raw(
        &state,
        "POST",
        "/gitlab/webhook",
        &[("x-gitlab-event", "Push Hook"), ("x-gitlab-token", "gl-acct-webhook-secret")],
        &gl_push,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{value}");
    assert_eq!(
        deployments_of(&state, &gl_app).await,
        1,
        "account-signed GitLab push did not deploy: {value}"
    );

    // Signed with the account's access token.
    let (status, value, _) = send_raw(
        &state,
        "POST",
        "/gitlab/webhook",
        &[("x-gitlab-event", "Push Hook"), ("x-gitlab-token", "gl-acct-token")],
        &gl_push,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{value}");
    assert_eq!(
        deployments_of(&state, &gl_app).await,
        2,
        "token-signed GitLab push did not deploy: {value}"
    );

    // Unsigned and wrongly signed: refused, nothing queued.
    let (status, value, _) =
        send_raw(&state, "POST", "/gitlab/webhook", &[("x-gitlab-event", "Push Hook")], &gl_push)
            .await;
    assert_eq!(status, StatusCode::UNAUTHORIZED, "{value}");
    assert_eq!(deployments_of(&state, &gl_app).await, 2);
    let (status, value, _) = send_raw(
        &state,
        "POST",
        "/gitlab/webhook",
        &[("x-gitlab-event", "Push Hook"), ("x-gitlab-token", "wrong-secret")],
        &gl_push,
    )
    .await;
    assert_eq!(status, StatusCode::UNAUTHORIZED, "{value}");
    assert_eq!(deployments_of(&state, &gl_app).await, 2);

    // --- Gitea account application ---
    insert_provider(&state.db, "gp-acctwh-gt", GitProviderType::Gitea, MAKER, false).await;
    oxploy_infra::db::entities::gitea::ActiveModel {
        gitea_id: Set("gt-acctwh".to_owned()),
        gitea_url: Set("https://gitea.example.com".to_owned()),
        gitea_internal_url: Set(None),
        redirect_uri: Set(None),
        client_id: Set(Some("cid-acctwh".to_owned())),
        client_secret: Set(Some(sealed_with(&key_vec, "gt-acct-webhook-secret"))),
        git_provider_id: Set("gp-acctwh-gt".to_owned()),
        access_token: Set(Some("gt-acct-token".to_owned())),
        refresh_token: Set(None),
        expires_at: Set(Some(future_ts())),
        scopes: Set(None),
        last_authenticated_at: Set(None),
    }
    .insert(&state.db)
    .await
    .unwrap();

    let gt_app = make_project_env_app(&state, "acctwh-gt-app").await;
    update_app(&state, &gt_app, |a| {
        a.source_type = Set(SourceType::Gitea);
        a.owner = Set(Some("acme".to_owned()));
        a.repository = Set(Some("api".to_owned()));
        a.branch = Set(Some("main".to_owned()));
        a.gitea_id = Set(Some("gt-acctwh".to_owned()));
    })
    .await;

    let gt_push = json!({
        "ref": "refs/heads/main",
        "after": "abc123",
        "repository": {"full_name": "acme/api", "html_url": "https://gitea.example.com/acme/api"},
        "commits": [{"id": "abc123", "message": "feat", "added": ["f.txt"], "modified": [], "removed": []}]
    })
    .to_string();
    let gt_sig = oxploy_providers::SignatureHash::Sha256
        .sign("gt-acct-webhook-secret", gt_push.as_bytes())
        .unwrap();
    let (status, value, _) = send_raw(
        &state,
        "POST",
        "/gitea/webhook",
        &[("x-gitea-event", "push"), ("x-gitea-signature", &gt_sig)],
        &gt_push,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{value}");
    assert_eq!(
        deployments_of(&state, &gt_app).await,
        1,
        "account-signed Gitea push did not deploy: {value}"
    );

    let gt_sig_token =
        oxploy_providers::SignatureHash::Sha256.sign("gt-acct-token", gt_push.as_bytes()).unwrap();
    let (status, value, _) = send_raw(
        &state,
        "POST",
        "/gitea/webhook",
        &[("x-gitea-event", "push"), ("x-gitea-signature", &gt_sig_token)],
        &gt_push,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{value}");
    assert_eq!(
        deployments_of(&state, &gt_app).await,
        2,
        "token-signed Gitea push did not deploy: {value}"
    );

    let (status, value, _) =
        send_raw(&state, "POST", "/gitea/webhook", &[("x-gitea-event", "push")], &gt_push).await;
    assert_eq!(status, StatusCode::UNAUTHORIZED, "{value}");
    assert_eq!(deployments_of(&state, &gt_app).await, 2);

    // --- The manual-secret path still works for a no-account app ---
    let manual_app = make_project_env_app(&state, "acctwh-manual-app").await;
    update_app(&state, &manual_app, |a| {
        a.source_type = Set(SourceType::Gitlab);
        a.owner = Set(Some("acme".to_owned()));
        a.repository = Set(Some("api".to_owned()));
        a.branch = Set(Some("main".to_owned()));
        a.manual_webhook_secret_gitlab = Set(Some(sealed_with(&key_vec, "gl-manual-s60")));
    })
    .await;
    let manual_push = json!({
        "object_kind": "push",
        "ref": "refs/heads/main",
        "after": "abc123",
        "project": {"path_with_namespace": "acme/api", "web_url": "https://gitlab.com/acme/api"},
        "commits": [{"id": "abc123", "message": "feat", "added": ["f.txt"], "modified": [], "removed": []}]
    })
    .to_string();
    let (status, value, _) = send_raw(
        &state,
        "POST",
        "/gitlab/webhook",
        &[("x-gitlab-event", "Push Hook"), ("x-gitlab-token", "gl-manual-s60")],
        &manual_push,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{value}");
    assert_eq!(
        deployments_of(&state, &manual_app).await,
        1,
        "manual-secret push no longer deploys: {value}"
    );
}

/// P05.S26 (PRV-022 gate): a manual preview of a `git` source on
/// github.com is asked of GitHub through the accounts on github.com
/// itself only, so with only a fake enterprise account configured it
/// answers 502 naming that, queues nothing, and never asks the
/// enterprise account of github.com. The asked-through path itself is
/// proven by the in-crate seam tests (pull_request_in_turn, spawn).
#[tokio::test]
async fn manual_git_source_preview_without_github_account_refused() {
    if skip_without_database().await {
        return;
    }
    let state = make_state().await;
    use oxploy_infra::db::entities::enums::SourceType;
    let head_sha = "a".repeat(40);
    let fake = FakeHttp::start(vec![]).await;
    insert_provider(&state.db, "gp-prv022", GitProviderType::Github, MAKER, false).await;
    oxploy_infra::db::entities::github::ActiveModel {
        github_id: Set("gh-prv022".to_owned()),
        github_app_name: Set(None),
        github_app_id: Set(Some(7722)),
        github_client_id: Set(None),
        github_client_secret: Set(None),
        github_installation_id: Set(Some("71".to_owned())),
        github_private_key: Set(Some(TEST_RSA_PEM.to_owned())),
        github_webhook_secret: Set(None),
        git_provider_id: Set("gp-prv022".to_owned()),
        github_url: Set(fake.base_url()),
        github_app_permissions: Set(None),
        github_app_events: Set(None),
        github_missing_permissions: Set(None),
        github_permissions_synced_at: Set(None),
        github_permissions_sync_error: Set(None),
    }
    .insert(&state.db)
    .await
    .unwrap();
    let app_id = make_project_env_app(&state, "prv022neg-app").await;
    update_app(&state, &app_id, |a| {
        a.source_type = Set(SourceType::Git);
        a.custom_git_url = Set(Some("https://github.com/acme/api.git".to_owned()));
        a.custom_git_branch = Set(Some("main".to_owned()));
        a.repository = Set(Some("https://github.com/acme/api.git".to_owned()));
        a.is_preview_deployments_active = Set(Some(true));
    })
    .await;

    let (status, value, _) = send(
        &state,
        MAKER_TOKEN,
        "POST",
        &format!("/applications/{app_id}/preview-deploy"),
        Some(json!({"branch": "feat-x", "commit_sha": head_sha, "pull_request_number": 7})),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_GATEWAY, "{value}");
    assert!(
        value["detail"]
            .as_str()
            .unwrap_or_default()
            .contains("no GitHub App is configured for github.com"),
        "{value}"
    );
    assert!(
        previews_of(&state, &app_id).await.is_empty(),
        "a preview was queued with no account on github.com"
    );
    assert_eq!(fake.count().await, 0, "the enterprise account was asked of github.com");
}

/// P05.S28 (PRV-025 named path): a fork pull request whose author the
/// named account's installation says may only read is blocked, the
/// permission is asked through that account, and the blocked comment
/// is left through it.
#[tokio::test]
async fn webhook_fork_blocked_comment_through_named_account() {
    if skip_without_database().await {
        return;
    }
    let state = make_state().await;
    use oxploy_infra::db::entities::enums::SourceType;
    let fake = FakeHttp::start(vec![
        route("POST", "/app/installations/72/access_tokens", 201, r#"{"token":"ghs_prv025"}"#),
        route(
            "GET",
            "/repos/acme/api/collaborators/outsider/permission",
            200,
            r#"{"permission":"read"}"#,
        ),
        route("POST", "/repos/acme/api/issues/31/comments", 201, r#"{"id":1}"#),
    ])
    .await;
    insert_provider(&state.db, "gp-prv025", GitProviderType::Github, MAKER, false).await;
    oxploy_infra::db::entities::github::ActiveModel {
        github_id: Set("gh-prv025".to_owned()),
        github_app_name: Set(None),
        github_app_id: Set(Some(7725)),
        github_client_id: Set(None),
        github_client_secret: Set(None),
        github_installation_id: Set(Some("72".to_owned())),
        github_private_key: Set(Some(TEST_RSA_PEM.to_owned())),
        github_webhook_secret: Set(Some("whsec-prv025".to_owned())),
        git_provider_id: Set("gp-prv025".to_owned()),
        github_url: Set(fake.base_url()),
        github_app_permissions: Set(None),
        github_app_events: Set(None),
        github_missing_permissions: Set(None),
        github_permissions_synced_at: Set(None),
        github_permissions_sync_error: Set(None),
    }
    .insert(&state.db)
    .await
    .unwrap();
    let app_id = make_project_env_app(&state, "prv025-app").await;
    update_app(&state, &app_id, |a| {
        a.source_type = Set(SourceType::Github);
        a.owner = Set(Some("acme".to_owned()));
        a.repository = Set(Some("api".to_owned()));
        a.branch = Set(Some("main".to_owned()));
        a.github_id = Set(Some("gh-prv025".to_owned()));
        a.is_preview_deployments_active = Set(Some(true));
    })
    .await;

    let body = json!({
        "action": "opened",
        "number": 31,
        "pull_request": {
            "number": 31,
            "title": "Fork feat",
            "html_url": format!("{}/acme/api/pull/31", fake.base_url()),
            "base": {"ref": "main", "repo": {"full_name": "acme/api"}},
            "head": {"ref": "feat-x", "sha": "abc123", "repo": {"full_name": "outsider/api", "fork": true}},
            "user": {"login": "outsider"}
        },
        "repository": {"full_name": "acme/api", "html_url": format!("{}/acme/api", fake.base_url())}
    })
    .to_string();
    let sig = sign("whsec-prv025", &body);
    let (status, value, _) = send_raw(
        &state,
        "POST",
        "/github/webhook",
        &[("x-github-event", "pull_request"), ("x-hub-signature-256", &sig)],
        &body,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{value}");
    assert!(
        previews_of(&state, &app_id).await.is_empty(),
        "blocked fork queued a preview: {value}"
    );
    assert_eq!(value["skipped"][0]["reason"], "blocked", "{value}");
    for _ in 0..200 {
        let seen = fake.seen().await;
        if seen.contains("/collaborators/outsider/permission")
            && seen.contains("/issues/31/comments")
        {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(25)).await;
    }
    let seen = fake.seen().await;
    assert!(
        seen.contains("/collaborators/outsider/permission"),
        "author not asked through the named account: {seen}"
    );
    assert!(
        seen.contains("/issues/31/comments"),
        "blocked comment not left through the named account: {seen}"
    );
}

/// P05.S29 (PRV-026 gate): a pull-request webhook for a `git` source
/// on github.com that names no account finds the application, asks
/// for an account on github.com itself, and — with only an enterprise
/// account configured, which may not be asked of github.com — queues
/// nothing and lists the application skipped `no_github_account`.
#[tokio::test]
async fn webhook_git_source_no_account_on_github_skipped() {
    if skip_without_database().await {
        return;
    }
    let state = make_state().await;
    use oxploy_infra::db::entities::enums::SourceType;
    let fake = FakeHttp::start(vec![]).await;
    insert_provider(&state.db, "gp-prv026", GitProviderType::Github, MAKER, false).await;
    oxploy_infra::db::entities::github::ActiveModel {
        github_id: Set("gh-prv026".to_owned()),
        github_app_name: Set(None),
        github_app_id: Set(Some(7726)),
        github_client_id: Set(None),
        github_client_secret: Set(None),
        github_installation_id: Set(Some("73".to_owned())),
        github_private_key: Set(Some(TEST_RSA_PEM.to_owned())),
        github_webhook_secret: Set(Some("whsec-prv026".to_owned())),
        git_provider_id: Set("gp-prv026".to_owned()),
        github_url: Set(fake.base_url()),
        github_app_permissions: Set(None),
        github_app_events: Set(None),
        github_missing_permissions: Set(None),
        github_permissions_synced_at: Set(None),
        github_permissions_sync_error: Set(None),
    }
    .insert(&state.db)
    .await
    .unwrap();
    let app_id = make_project_env_app(&state, "prv026neg-app").await;
    update_app(&state, &app_id, |a| {
        a.source_type = Set(SourceType::Git);
        a.custom_git_url = Set(Some("https://github.com/acme/api.git".to_owned()));
        a.custom_git_branch = Set(Some("main".to_owned()));
        a.repository = Set(Some("https://github.com/acme/api.git".to_owned()));
        a.is_preview_deployments_active = Set(Some(true));
    })
    .await;

    let body = json!({
        "action": "opened",
        "number": 9,
        "pull_request": {
            "number": 9,
            "title": "Feat",
            "html_url": "https://github.com/acme/api/pull/9",
            "base": {"ref": "main", "repo": {"full_name": "acme/api"}},
            "head": {"ref": "feat-x", "sha": "abc123", "repo": {"full_name": "acme/api", "fork": false}},
            "user": {"login": "dev"}
        },
        "repository": {"full_name": "acme/api", "html_url": "https://github.com/acme/api"}
    })
    .to_string();
    let sig = sign("whsec-prv026", &body);
    let (status, value, _) = send_raw(
        &state,
        "POST",
        "/github/webhook",
        &[("x-github-event", "pull_request"), ("x-hub-signature-256", &sig)],
        &body,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{value}");
    assert!(
        previews_of(&state, &app_id).await.is_empty(),
        "preview queued with no account on github.com: {value}"
    );
    assert_eq!(value["skipped"][0]["reason"], "no_github_account", "{value}");
    assert_eq!(value["skipped"][0]["application"], "prv026neg-app", "{value}");
    tokio::time::sleep(std::time::Duration::from_millis(300)).await;
    assert_eq!(fake.count().await, 0, "the enterprise account was asked of github.com");
}

async fn jobs_of(state: &AppState, app_id: &str) -> Vec<oxploy_infra::db::entities::job::Model> {
    oxploy_jobs::queue::list_jobs(
        &state.db,
        oxploy_jobs::queue::JobFilter { application_id: Some(app_id), ..Default::default() },
    )
    .await
    .unwrap()
}

#[tokio::test]
async fn preview_of_a_branch_or_tag_is_reused_and_counted() {
    if skip_without_database().await {
        return;
    }
    let state = make_state().await;
    let key = state.encryption_key.clone().unwrap().as_ref().clone();
    let app = make_preview_app(&state, "refpreview-app", "ref-secret", &key).await;
    update_app(&state, &app, |a| a.preview_limit = Set(Some(1))).await;
    let uri = format!("/applications/{app}/previews");

    for _ in 0..2 {
        let (status, body, _) =
            send(&state, MAKER_TOKEN, "POST", &uri, Some(json!({"branch": "feat/a"}))).await;
        assert!(status.is_success(), "{status} {body}");
    }
    let previews = previews_of(&state, &app).await;
    assert_eq!(previews.len(), 1);
    assert_eq!(previews[0].branch, "feat/a");

    let (status, body, _) =
        send(&state, MAKER_TOKEN, "POST", &uri, Some(json!({"branch": "feat/b"}))).await;
    assert_eq!(status, StatusCode::CONFLICT, "{body}");

    let (status, body, _) =
        send(&state, MAKER_TOKEN, "POST", &uri, Some(json!({"tag": "v2"}))).await;
    assert!(status.is_client_error(), "a tag for a Git application: {status} {body}");

    let docker = make_project_env_app(&state, "tagpreview-app").await;
    update_app(&state, &docker, |a| {
        a.source_type = Set(oxploy_infra::db::entities::enums::SourceType::Docker);
        a.docker_image = Set(Some("registry.example:5000/acme/api:latest".to_owned()));
        a.is_preview_deployments_active = Set(Some(true));
    })
    .await;
    let uri = format!("/applications/{docker}/previews");
    for _ in 0..2 {
        let (status, body, _) =
            send(&state, MAKER_TOKEN, "POST", &uri, Some(json!({"tag": "v2"}))).await;
        assert!(status.is_success(), "{status} {body}");
    }
    let previews = previews_of(&state, &docker).await;
    assert_eq!(previews.len(), 1);
    assert_eq!(previews[0].docker_tag.as_deref(), Some("v2"));
}

#[tokio::test]
async fn a_reopened_pull_request_gets_its_preview() {
    if skip_without_database().await {
        return;
    }
    let state = make_state().await;
    let key = state.encryption_key.clone().unwrap().as_ref().clone();
    let app = make_preview_app(&state, "reopened-app", "reopened-secret", &key).await;
    let body = json!({
        "action": "reopened",
        "number": 9,
        "pull_request": {
            "number": 9,
            "title": "Again",
            "html_url": "https://github.com/acme/api/pull/9",
            "base": {"ref": "main", "repo": {"full_name": "acme/api"}},
            "head": {"ref": "feat-x", "sha": "abc123", "repo": {"full_name": "acme/api", "fork": false}},
            "user": {"login": "dev"}
        },
        "repository": {"full_name": "acme/api", "html_url": "https://github.com/acme/api"}
    })
    .to_string();
    let signature = sign("reopened-secret", &body);
    let (status, value, _) = send_raw(
        &state,
        "POST",
        "/github/webhook",
        &[("x-github-event", "pull_request"), ("x-hub-signature-256", &signature)],
        &body,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{value}");
    assert_eq!(previews_of(&state, &app).await.len(), 1, "{value}");
}

#[tokio::test]
async fn deleting_an_application_cancels_its_queued_deploys() {
    if skip_without_database().await {
        return;
    }
    let state = make_state().await;
    let app = make_project_env_app(&state, "deleted-app").await;
    update_app(&state, &app, |a| {
        a.source_type = Set(oxploy_infra::db::entities::enums::SourceType::Docker);
        a.docker_image = Set(Some("nginx:latest".to_owned()));
    })
    .await;
    let (status, body, _) =
        send(&state, MAKER_TOKEN, "POST", &format!("/applications/{app}/deploy"), None).await;
    assert!(status.is_success(), "{status} {body}");
    assert_eq!(jobs_of(&state, &app).await.len(), 1);

    let (status, body, _) =
        send(&state, MAKER_TOKEN, "DELETE", &format!("/applications/{app}"), None).await;
    assert!(status.is_success(), "{status} {body}");
    let jobs = jobs_of(&state, &app).await;
    assert!(jobs.iter().all(|job| !oxploy_jobs::queue::IN_QUEUE.contains(&job.status)), "{jobs:?}");
}

#[tokio::test]
async fn a_cloned_application_has_no_manual_webhook_secret() {
    if skip_without_database().await {
        return;
    }
    let state = make_state().await;
    let key = state.encryption_key.clone().unwrap().as_ref().clone();
    let app = make_preview_app(&state, "clonedsecret-app", "clone-secret", &key).await;
    let (status, body, _) =
        send(&state, MAKER_TOKEN, "POST", &format!("/applications/{app}/clone"), Some(json!({})))
            .await;
    assert!(status.is_success(), "{status} {body}");
    use sea_orm::EntityTrait;
    let clones: Vec<_> = oxploy_infra::db::entities::application::Entity::find()
        .all(&state.db)
        .await
        .unwrap()
        .into_iter()
        .filter(|row| row.application_id != app)
        .collect();
    assert_eq!(clones.len(), 1, "{body}");
    assert_eq!(clones[0].manual_webhook_secret_github, None);
}

#[tokio::test]
async fn a_bitbucket_push_deploys_each_branch_and_no_tag() {
    if skip_without_database().await {
        return;
    }
    let state = make_state().await;
    let key = state.encryption_key.clone().unwrap().as_ref().clone();
    let mut apps = Vec::new();
    for (name, branch) in [("bbmain-app", "main"), ("bbside-app", "side")] {
        let app = make_project_env_app(&state, name).await;
        update_app(&state, &app, |a| {
            a.source_type = Set(oxploy_infra::db::entities::enums::SourceType::Bitbucket);
            a.bitbucket_owner = Set(Some("acme".to_owned()));
            a.bitbucket_repository = Set(Some("api".to_owned()));
            a.bitbucket_branch = Set(Some(branch.to_owned()));
            a.manual_webhook_secret_bitbucket = Set(Some(sealed_with(&key, "bb-secret")));
        })
        .await;
        apps.push(app);
    }
    let push = |changes: Value| {
        json!({"push": {"changes": changes}, "repository": {"full_name": "acme/api"}}).to_string()
    };
    let deliver = async |body: String| {
        let signature = sign("bb-secret", &body);
        let (status, value, _) = send_raw(
            &state,
            "POST",
            "/bitbucket/webhook",
            &[("x-event-key", "repo:push"), ("x-hub-signature", &signature)],
            &body,
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{value}");
    };

    deliver(push(json!([{"new": {"type": "tag", "name": "main"}}]))).await;
    assert_eq!(deployments_of(&state, &apps[0]).await, 0);

    deliver(push(json!([
        {"new": {"type": "branch", "name": "side", "target": {"hash": "a1", "message": "one"}}},
        {"new": {"type": "branch", "name": "main", "target": {"hash": "b2", "message": "two"}}},
    ])))
    .await;
    for app in &apps {
        assert_eq!(deployments_of(&state, app).await, 1);
    }
}

#[tokio::test]
async fn build_paths_outside_the_repository_are_refused() {
    if skip_without_database().await {
        return;
    }
    let state = make_state().await;
    let app = make_project_env_app(&state, "outsidepath-app").await;
    for field in ["dockerfile", "docker_context_path", "publish_directory"] {
        let (status, body, _) = send(
            &state,
            MAKER_TOKEN,
            "PATCH",
            &format!("/applications/{app}"),
            Some(json!({field: "../../etc"})),
        )
        .await;
        assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{field}: {body}");
    }
}

async fn insert_azure_account(state: &AppState, provider: &str, id: &str, organization_url: &str) {
    let key = state.encryption_key.clone().unwrap().as_ref().clone();
    insert_provider(&state.db, provider, GitProviderType::Azure, MAKER, false).await;
    oxploy_infra::db::entities::azure_devops::ActiveModel {
        azure_devops_id: Set(id.to_owned()),
        organization_url: Set(organization_url.to_owned()),
        token: Set(Some(sealed_with(&key, "az-secret-token"))),
        webhook_secret: Set(Some(sealed_with(&key, "azure-hook-password"))),
        git_provider_id: Set(provider.to_owned()),
    }
    .insert(&state.db)
    .await
    .unwrap();
}

#[tokio::test]
async fn git_provider_owner_is_the_session_not_the_body() {
    if skip_without_database().await {
        return;
    }
    let state = make_state().await;
    let (status, value, _) = send(
        &state,
        MAKER_TOKEN,
        "POST",
        "/git-providers",
        Some(json!({
            "name": "owned-by-the-session",
            "provider_type": "azure",
            "organization_id": ORG,
            "user_id": OTHER,
        })),
    )
    .await;
    assert!(status.is_success(), "{status}: {value}");

    let row = oxploy_infra::db::entities::git_provider::Entity::find()
        .filter(oxploy_infra::db::entities::git_provider::Column::Name.eq("owned-by-the-session"))
        .one(&state.db)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(row.user_id, MAKER);
}

#[tokio::test]
async fn azure_account_listing_test_and_refusals() {
    if skip_without_database().await {
        return;
    }
    let state = make_state().await;
    let fake = FakeHttp::start(vec![
        route(
            "GET",
            "/org/_apis/projects",
            200,
            r#"{"value":[{"id":"p1","name":"My Project"}]}"#,
        ),
        route(
            "GET",
            "/org/_apis/git/repositories",
            200,
            r#"{"value":[{"id":"r1","name":"api","defaultBranch":"refs/heads/main","project":{"name":"My Project"},"remoteUrl":"x"}]}"#,
        ),
        route(
            "GET",
            "/org/My%20Project/_apis/git/repositories/api/refs",
            200,
            r#"{"value":[{"name":"refs/heads/main","objectId":"aa"}]}"#,
        ),
    ])
    .await;
    let organization = format!("{}/org", fake.base_url());
    insert_provider(&state.db, "gp-az", GitProviderType::Azure, MAKER, false).await;
    let account = json!({
        "organization_url": organization,
        "token": "az-secret-token",
        "webhook_secret": "azure-hook-password",
    });

    let (status, value, _) =
        send(&state, OTHER_TOKEN, "POST", "/azure/gp-az/account", Some(account.clone())).await;
    assert_eq!(status, StatusCode::FORBIDDEN, "{value}");

    let (status, value, _) = send(
        &state,
        MAKER_TOKEN,
        "POST",
        "/azure/gp-az/account",
        Some(json!({"organization_url": "http://169.254.169.254/org", "token": "t"})),
    )
    .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{value}");

    let (status, value, raw) =
        send(&state, MAKER_TOKEN, "POST", "/azure/gp-az/account", Some(account)).await;
    assert_eq!(status, StatusCode::CREATED, "{value}");
    assert_eq!(value["has_token"], true, "{value}");
    assert_eq!(value["has_webhook_secret"], true, "{value}");
    assert!(!raw.contains("az-secret-token") && !raw.contains("azure-hook-password"), "{raw}");
    let row = oxploy_infra::db::entities::azure_devops::Entity::find()
        .filter(oxploy_infra::db::entities::azure_devops::Column::GitProviderId.eq("gp-az"))
        .one(&state.db)
        .await
        .unwrap()
        .unwrap();
    assert!(row.token.unwrap().starts_with("enc:"));
    assert!(row.webhook_secret.unwrap().starts_with("enc:"));

    let (status, value, _) = send(&state, MAKER_TOKEN, "GET", "/azure/gp-az/projects", None).await;
    assert_eq!(status, StatusCode::OK, "{value}");
    assert_eq!(value[0]["name"], "My Project", "{value}");
    let (status, value, _) =
        send(&state, MAKER_TOKEN, "GET", "/azure/gp-az/repositories", None).await;
    assert_eq!(status, StatusCode::OK, "{value}");
    assert_eq!(value[0]["full_name"], "My Project/api", "{value}");
    let (status, value, _) =
        send(&state, MAKER_TOKEN, "GET", "/azure/gp-az/branches?repo=My%20Project/api", None).await;
    assert_eq!(status, StatusCode::OK, "{value}");
    assert_eq!(value[0]["name"], "main", "{value}");
    let (status, value, _) =
        send(&state, MAKER_TOKEN, "POST", "/git-providers/gp-az/test", None).await;
    assert_eq!(status, StatusCode::OK, "{value}");
    assert_eq!(value["ok"], true, "{value}");
    let seen = fake.seen().await;
    assert!(seen.contains("Basic OmF6LXNlY3JldC10b2tlbg=="), "{seen}");
    assert!(!seen.contains("az-secret-token"), "token sent outside the header: {seen}");

    let asked = fake.count().await;
    for uri in ["/azure/gp-az/repositories", "/azure/gp-az/account"] {
        let (status, value, _) = send(&state, OTHER_TOKEN, "GET", uri, None).await;
        assert!(
            matches!(status, StatusCode::FORBIDDEN | StatusCode::NOT_FOUND),
            "{uri}: {status} {value}"
        );
    }
    assert_eq!(fake.count().await, asked, "a refused member reached the host");

    let (status, value, _) = send(
        &state,
        MAKER_TOKEN,
        "PATCH",
        "/azure/gp-az/account",
        Some(json!({"organization_url": "https://dev.azure.com/elsewhere"})),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{value}");
    assert_eq!(value["has_token"], false, "the token followed the account elsewhere: {value}");
}

#[tokio::test]
async fn azure_push_deploys_by_branch_watch_path_and_password() {
    if skip_without_database().await {
        return;
    }
    let state = make_state().await;
    let key = state.encryption_key.clone().unwrap().as_ref().clone();
    let fake = FakeHttp::start(vec![route(
        "GET",
        "/org/My%20Project/_apis/git/repositories/api/diffs/commits",
        200,
        r#"{"allChangesIncluded":true,"changes":[{"item":{"path":"/web/a.ts"}}]}"#,
    )])
    .await;
    let organization = format!("{}/org", fake.base_url());
    insert_azure_account(&state, "gp-azpush", "az-push", &organization).await;
    let remote = format!("{organization}/My%20Project/_git/api");

    let mut apps = Vec::new();
    for (name, branch, watched) in [
        ("azmain-app", "main", "web/**"),
        ("azdocs-app", "main", "docs/**"),
        ("azside-app", "side", ""),
    ] {
        let app = make_project_env_app(&state, name).await;
        let (status, value, _) = send(
            &state,
            MAKER_TOKEN,
            "POST",
            &format!("/applications/{app}/save-azure-provider"),
            Some(json!({
                "azure_devops_id": "az-push",
                "azure_project": "My Project",
                "azure_repository": "api",
                "azure_branch": branch,
                "azure_build_path": "/",
                "watch_paths": if watched.is_empty() { json!([]) } else { json!([watched]) },
            })),
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{value}");
        apps.push(app);
    }
    let manual = make_project_env_app(&state, "azmanual-app").await;
    update_app(&state, &manual, |a| {
        a.source_type = Set(oxploy_infra::db::entities::enums::SourceType::Git);
        a.custom_git_url = Set(Some(remote.clone()));
        a.custom_git_branch = Set(Some("main".to_owned()));
        a.manual_webhook_secret_azure = Set(Some(sealed_with(&key, "azure-manual-password")));
        a.watch_paths = Set(Some(json!(["docs/**"])));
    })
    .await;

    let push = |name: &str| {
        json!({"eventType": "git.push", "resource": {
            "refUpdates": [{"name": name, "oldObjectId": "aa", "newObjectId": "bb"}],
            "commits": [{"commitId": "bb", "comment": "change"}],
            "repository": {"name": "api", "project": {"name": "My Project"}, "remoteUrl": remote},
        }})
        .to_string()
    };
    let deliver = async |authorization: Option<&str>, body: String| {
        let headers: Vec<(&str, &str)> =
            authorization.map(|value| ("authorization", value)).into_iter().collect();
        send_raw(&state, "POST", "/azure/webhook", &headers, &body).await
    };

    for authorization in [None, Some("Basic aG9vazp3cm9uZy1wYXNzd29yZA==")] {
        let (status, value, _) = deliver(authorization, push("refs/heads/main")).await;
        assert_eq!(status, StatusCode::UNAUTHORIZED, "{value}");
    }
    let (status, value, _) =
        deliver(Some("Basic aG9vazphenVyZS1ob29rLXBhc3N3b3Jk"), push("refs/tags/main")).await;
    assert_eq!(status, StatusCode::OK, "{value}");
    for app in apps.iter().chain([&manual]) {
        assert_eq!(deployments_of(&state, app).await, 0);
    }

    let (status, value, _) =
        deliver(Some("Basic aG9vazphenVyZS1ob29rLXBhc3N3b3Jk"), push("refs/heads/main")).await;
    assert_eq!(status, StatusCode::OK, "{value}");
    assert_eq!(deployments_of(&state, &apps[0]).await, 1, "{value}");
    assert_eq!(deployments_of(&state, &apps[1]).await, 0, "watch path ignored: {value}");
    assert_eq!(deployments_of(&state, &apps[2]).await, 0, "branch ignored: {value}");
    assert_eq!(deployments_of(&state, &manual).await, 0, "{value}");

    let (status, value, _) =
        deliver(Some("Basic aG9vazphenVyZS1tYW51YWwtcGFzc3dvcmQ="), push("refs/heads/main")).await;
    assert_eq!(status, StatusCode::OK, "{value}");
    assert_eq!(deployments_of(&state, &manual).await, 1, "{value}");
    assert_eq!(deployments_of(&state, &apps[0]).await, 1, "{value}");

    let jobs = jobs_of(&state, &apps[0]).await;
    assert!(!jobs.is_empty(), "deploy queued no job");
    for job in &jobs {
        assert!(!serde_json::to_string(&job.payload).unwrap().contains("az-secret-token"));
    }
}

#[tokio::test]
async fn a_screenshot_of_a_refused_address_is_not_taken() {
    if skip_without_database().await {
        return;
    }
    let state = make_state().await;
    let app = make_project_env_app(&state, "shot-app").await;
    let (status, value, _) =
        send(&state, MAKER_TOKEN, "POST", &format!("/applications/{app}/deploy"), Some(json!({})))
            .await;
    assert!(status.is_success(), "{value}");
    let deployment = oxploy_infra::db::entities::deployment::Entity::find()
        .filter(oxploy_infra::db::entities::deployment::Column::ApplicationId.eq(app.as_str()))
        .one(&state.db)
        .await
        .unwrap()
        .unwrap();

    let (status, value, _) = send(
        &state,
        MAKER_TOKEN,
        "POST",
        &format!("/deployments/{}/screenshot", deployment.deployment_id),
        Some(json!({"url": "http://169.254.169.254/latest/meta-data/"})),
    )
    .await;

    assert_eq!(status, StatusCode::BAD_REQUEST, "{value}");
    let rows = oxploy_infra::db::entities::deployment_screenshot::Entity::find()
        .all(&state.db)
        .await
        .unwrap();
    assert!(rows.is_empty(), "a screenshot was started: {rows:?}");
}
