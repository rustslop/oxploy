#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
mod common;

use std::sync::Arc;

use common::agent::{Fake, add_provider, ended, event, github_source};
use common::*;
use oxploy_infra::db::entities::enums::{GitProviderType, SourceTypeCompose};
use sea_orm::{ActiveModelTrait, EntityTrait, Set};

const OWNER2: &str = "owner2-token";

struct World {
    c: Cast,
    compose: String,
    app_org2: String,
    git_provider: String,
    github_account: String,
    ssh_key: String,
    registry: String,
    vault: String,
    ai: String,
    procedure: String,
    notification: String,
}

async fn owned(state: &AppState, token: &str, uri: &str, body: Value) -> Value {
    expect(state, "POST", uri, token, Some(&body.to_string()), StatusCode::OK).await
}

fn id_of(value: &Value, key: &str) -> String {
    value[key].as_str().unwrap_or_else(|| panic!("no {key} in {value}")).to_owned()
}

async fn world() -> World {
    let mut c = cast().await;
    c.state.encryption_key = Some(Arc::new(vec![7_u8; 32]));
    let db = &c.state.db;
    let compose = oxploy_infra::db::services::core::create_compose(
        db,
        "stack-p1".to_owned(),
        "stack-p1".to_owned(),
        c.e1.clone(),
        "services: {}".to_owned(),
        SourceTypeCompose::Raw,
    )
    .await
    .unwrap()
    .compose_id;
    let p3_env = oxploy_infra::db::services::core::find_environments_by_project(db, &c.p3)
        .await
        .unwrap()
        .remove(0)
        .environment_id;
    let app_org2 = oxploy_infra::db::services::core::create_application(
        db,
        "app-org2".to_owned(),
        "app-org2".to_owned(),
        p3_env,
    )
    .await
    .unwrap()
    .application_id;

    let git_provider = "gp-org1".to_owned();
    let github_account = "gh-org1".to_owned();
    oxploy_infra::db::entities::git_provider::ActiveModel {
        git_provider_id: Set(git_provider.clone()),
        name: Set(git_provider.clone()),
        provider_type: Set(GitProviderType::Github),
        created_at: Set(chrono::Utc::now().to_rfc3339()),
        organization_id: Set(c.org1.clone()),
        user_id: Set(c.owner1_id.clone()),
        shared_with_organization: Set(true),
        broken_reason: Set(None),
        broken_at: Set(None),
    }
    .insert(db)
    .await
    .unwrap();
    oxploy_infra::db::entities::github::ActiveModel {
        github_id: Set(github_account.clone()),
        github_app_name: Set(None),
        github_app_id: Set(Some(1)),
        github_client_id: Set(None),
        github_client_secret: Set(None),
        github_installation_id: Set(Some("1".to_owned())),
        github_private_key: Set(None),
        github_webhook_secret: Set(None),
        git_provider_id: Set(git_provider.clone()),
        github_url: Set("http://127.0.0.1:9".to_owned()),
        github_app_permissions: Set(None),
        github_app_events: Set(None),
        github_missing_permissions: Set(None),
        github_permissions_synced_at: Set(None),
        github_permissions_sync_error: Set(None),
    }
    .insert(db)
    .await
    .unwrap();

    let state = &c.state;
    let ssh = owned(
        state,
        &c.platform_token,
        "/ssh-keys/generate",
        json!({ "name": "key-org1", "organization_id": c.org1 }),
    )
    .await;
    let ssh_key = id_of(&ssh, "id");
    let registry = owned(
        state,
        &c.platform_token,
        "/registry",
        json!({
            "registry_name": "registry-org1",
            "registry_type": "cloud",
            "registry_url": "https://registry.org1.test",
            "username": "u",
            "password": "p",
            "organization_id": c.org1,
        }),
    )
    .await;
    let registry = id_of(&registry, "id");
    let vault = owned(
        state,
        &c.platform_token,
        "/vault-providers",
        json!({
            "name": "vault-org1",
            "provider_type": "hashicorp",
            "config": { "address": "http://127.0.0.1:9", "token": "t", "mount": "secret" },
            "organization_id": c.org1,
        }),
    )
    .await;
    let vault = id_of(&vault, "id");
    let ai = owned(
        state,
        &c.platform_token,
        "/ai",
        json!({
            "name": "ai-org1",
            "api_url": "http://127.0.0.1:9/v1",
            "api_key": "k",
            "model": "m",
            "is_enabled": true,
            "organization_id": c.org1,
        }),
    )
    .await;
    let ai = id_of(&ai, "id");
    let procedure = owned(
        state,
        &c.platform_token,
        "/automation/procedures",
        json!({
            "name": "proc-org1",
            "stages": [[{ "kind": "deploy_application", "application_id": c.app_p1_e1 }]],
            "organization_id": c.org1,
        }),
    )
    .await;
    let procedure = id_of(&procedure, "id");
    let notification = oxploy_infra::db::services::infra::create_notification(
        &state.db,
        "note-org1".to_owned(),
        oxploy_infra::db::entities::enums::NotificationType::Slack,
        c.org1.clone(),
    )
    .await
    .unwrap()
    .notification_id;

    World {
        c,
        compose,
        app_org2,
        git_provider,
        github_account,
        ssh_key,
        registry,
        vault,
        ai,
        procedure,
        notification,
    }
}

#[tokio::test]
async fn another_organization_reaches_no_resource_by_id() {
    if skip_without_database().await {
        return;
    }
    let w = world().await;
    let World { c, compose, git_provider, ssh_key, registry, vault, ai, .. } = &w;
    let World { procedure, notification, .. } = &w;
    let (p, a) = (&c.p1, &c.app_p1_e1);
    let routes: Vec<(&str, String, Option<Value>)> = vec![
        ("GET", format!("/projects/{p}/sandboxes"), None),
        ("GET", format!("/projects/{p}/ai-gateway/providers"), None),
        ("GET", format!("/projects/{p}/ai-gateway/keys"), None),
        ("GET", format!("/projects/{p}/ai-agents/workflows"), None),
        ("GET", format!("/projects/{p}/ai-agents/mcp-servers"), None),
        ("GET", format!("/projects/{p}/ai-assistant/actions"), None),
        ("GET", format!("/projects/{p}/ai-assistant/skills"), None),
        ("GET", format!("/projects/{p}/compose-policy"), None),
        ("GET", format!("/projects/{p}/dependencies"), None),
        ("GET", format!("/projects/{p}/edge-rules"), None),
        ("GET", format!("/projects/{p}/services"), None),
        ("GET", format!("/applications/{a}"), None),
        ("GET", format!("/applications/{a}/dependencies"), None),
        ("GET", format!("/applications/{a}/traffic"), None),
        ("GET", format!("/applications/{a}/secret-manager"), None),
        ("POST", format!("/applications/{a}/mark-running"), None),
        ("GET", format!("/compose/{compose}"), None),
        ("GET", format!("/compose/{compose}/dependencies"), None),
        ("GET", format!("/git-providers/{git_provider}"), None),
        ("GET", format!("/ssh-keys/{ssh_key}"), None),
        ("GET", format!("/registry/{registry}"), None),
        ("GET", format!("/vault-providers/{vault}"), None),
        ("GET", format!("/ai/{ai}"), None),
        ("GET", format!("/automation/procedures/{procedure}"), None),
        ("GET", format!("/notifications/{notification}"), None),
    ];
    let mut reached = Vec::new();
    for (method, uri, body) in routes {
        let body = body.map(|b| b.to_string());
        let (status, value) = call(&c.state, method, &uri, Some(OWNER2), body.as_deref()).await;
        if status != StatusCode::NOT_FOUND && status != StatusCode::FORBIDDEN {
            reached.push(format!("{method} {uri}: {status} {value}"));
        }
    }
    assert!(reached.is_empty(), "reached from another organization: {reached:#?}");
}

#[tokio::test]
async fn lists_show_only_the_callers_organization() {
    if skip_without_database().await {
        return;
    }
    let w = world().await;
    let c = &w.c;
    let org1 = &c.org1;
    let lists: Vec<(String, &str)> = vec![
        ("/applications/search?q=app".to_owned(), c.app_p1_e1.as_str()),
        ("/applications/search".to_owned(), c.app_p1_e1.as_str()),
        ("/compose/search".to_owned(), w.compose.as_str()),
        ("/git-providers".to_owned(), w.git_provider.as_str()),
        ("/github/installations".to_owned(), w.git_provider.as_str()),
        ("/ssh-keys".to_owned(), w.ssh_key.as_str()),
        (format!("/ssh-keys?organization_id={org1}"), w.ssh_key.as_str()),
        ("/registry".to_owned(), w.registry.as_str()),
        ("/vault-providers".to_owned(), w.vault.as_str()),
        (format!("/vault-providers?organization_id={org1}"), w.vault.as_str()),
        ("/ai".to_owned(), w.ai.as_str()),
        ("/ai/enabled".to_owned(), w.ai.as_str()),
        ("/automation/procedures".to_owned(), w.procedure.as_str()),
        ("/notifications".to_owned(), w.notification.as_str()),
        (format!("/overview/services?organization_id={org1}"), c.app_p1_e1.as_str()),
    ];
    let mut leaked = Vec::new();
    for (uri, hidden) in &lists {
        let (status, value) = call(&c.state, "GET", uri, Some(OWNER2), None).await;
        if status == StatusCode::OK && value.to_string().contains(hidden) {
            leaked.push(uri.clone());
        }
        assert!(!status.is_server_error(), "{uri}: {status} {value}");
    }
    assert!(leaked.is_empty(), "another organization's rows listed by: {leaked:#?}");

    for (uri, shown) in &lists {
        if uri.starts_with("/github") {
            continue;
        }
        let (status, value) = call(&c.state, "GET", uri, Some(&c.owner1_token), None).await;
        assert_eq!(status, StatusCode::OK, "{uri}: {value}");
        assert!(value.to_string().contains(shown), "{uri} hides the owner's row: {value}");
    }
}

#[tokio::test]
async fn a_scoped_member_lists_only_their_environment() {
    if skip_without_database().await {
        return;
    }
    let w = world().await;
    let c = &w.c;
    let found = expect(
        &c.state,
        "GET",
        "/applications/search?q=app",
        &c.member_token,
        None,
        StatusCode::OK,
    )
    .await
    .to_string();
    assert!(found.contains(&c.app_p1_e1), "{found}");
    assert!(!found.contains(&c.app_p1_e2), "{found}");
    assert!(!found.contains(&c.app_p2), "{found}");
    for uri in [
        format!("/applications/{}/dependencies", c.app_p1_e2),
        format!("/projects/{}/sandboxes", c.p2),
    ] {
        let (status, value) = call(&c.state, "GET", &uri, Some(&c.member_token), None).await;
        assert!(
            status == StatusCode::NOT_FOUND || status == StatusCode::FORBIDDEN,
            "{uri}: {status} {value}"
        );
    }
}

#[tokio::test]
async fn nothing_is_created_in_or_moved_to_another_organization() {
    if skip_without_database().await {
        return;
    }
    let w = world().await;
    let c = &w.c;
    let attempts: Vec<(String, Value)> = vec![
        ("/applications".to_owned(), json!({ "name": "intruder", "project_id": c.p1 })),
        (
            "/compose".to_owned(),
            json!({ "name": "intruder", "project_id": c.p1, "environment_id": c.e1 }),
        ),
        (format!("/applications/{}/move", w.app_org2), json!({ "target_environment_id": c.e1 })),
        ("/ssh-keys/generate".to_owned(), json!({ "name": "intruder", "organization_id": c.org1 })),
    ];
    for (uri, body) in attempts {
        let (status, value) =
            call(&c.state, "POST", &uri, Some(OWNER2), Some(&body.to_string())).await;
        assert!(
            status == StatusCode::NOT_FOUND || status == StatusCode::FORBIDDEN,
            "{uri}: {status} {value}"
        );
    }
}

#[tokio::test]
async fn a_git_account_is_attached_only_by_who_may_use_it() {
    if skip_without_database().await {
        return;
    }
    let w = world().await;
    let c = &w.c;
    let body =
        json!({ "github_id": w.github_account, "repository": "api", "branch": "main" }).to_string();
    let theirs = format!("/applications/{}/save-github-provider", w.app_org2);
    let (status, value) = call(&c.state, "POST", &theirs, Some(OWNER2), Some(&body)).await;
    assert!(status == StatusCode::NOT_FOUND || status == StatusCode::FORBIDDEN, "{status} {value}");
    let own = format!("/applications/{}/save-github-provider", c.app_p1_e1);
    expect(&c.state, "POST", &own, &c.owner1_token, Some(&body), StatusCode::OK).await;
}

#[tokio::test]
async fn a_stack_clones_with_no_azure_account_of_another_organization() {
    use oxploy_infra::db::entities::{azure_devops, git_provider};
    if skip_without_database().await {
        return;
    }
    let t = common::tenants::tenants().await;
    git_provider::ActiveModel {
        git_provider_id: Set("alpha-provider".to_owned()),
        name: Set("alpha".to_owned()),
        provider_type: Set(GitProviderType::Azure),
        created_at: Set(String::new()),
        organization_id: Set(t.a.org.clone()),
        user_id: Set(t.a.user_id.clone()),
        shared_with_organization: Set(true),
        broken_reason: Set(None),
        broken_at: Set(None),
    }
    .insert(&t.state.db)
    .await
    .unwrap();
    azure_devops::ActiveModel {
        azure_devops_id: Set("alpha-azure".to_owned()),
        organization_url: Set("https://dev.azure.com/alpha".to_owned()),
        token: Set(None),
        webhook_secret: Set(None),
        git_provider_id: Set("alpha-provider".to_owned()),
    }
    .insert(&t.state.db)
    .await
    .unwrap();
    let body = json!({ "azure_devops_id": "alpha-azure" }).to_string();
    let theirs = format!("/compose/{}", t.b.compose);
    let (status, value) = call(&t.state, "PATCH", &theirs, Some(&t.b.token), Some(&body)).await;
    assert_eq!(status, StatusCode::NOT_FOUND, "{value}");
    let own = format!("/compose/{}", t.a.compose);
    expect(&t.state, "PATCH", &own, &t.a.token, Some(&body), StatusCode::OK).await;
}

#[tokio::test]
async fn host_wide_docker_and_automation_need_the_instance_operator() {
    if skip_without_database().await {
        return;
    }
    let w = world().await;
    let c = &w.c;
    for uri in [
        "/docker/images",
        "/docker/volumes",
        "/docker/events",
        "/docker/volumes/data/files?path=/",
        "/monitoring/host",
    ] {
        expect(&c.state, "GET", uri, OWNER2, None, StatusCode::FORBIDDEN).await;
    }
    let body = json!({
        "name": "p",
        "stages": [[{ "kind": "deploy_application", "application_id": c.app_p1_e1 }]],
    })
    .to_string();
    expect(&c.state, "POST", "/automation/procedures", OWNER2, Some(&body), StatusCode::FORBIDDEN)
        .await;
}

#[tokio::test]
async fn audit_entries_carry_and_show_only_their_organization() {
    if skip_without_database().await {
        return;
    }
    let w = world().await;
    let c = &w.c;
    let app = axum::Router::new().nest("/api/v1", router(&c.state)).layer(
        axum::middleware::from_fn_with_state(
            c.state.clone(),
            oxploy_api::middleware::audit_middleware_with_state,
        ),
    );
    for (token, name) in [(c.owner1_token.as_str(), "mine"), (OWNER2, "theirs")] {
        let request = Request::builder()
            .method("POST")
            .uri("/api/v1/projects")
            .header(header::COOKIE, format!("__Host-oxploy_session={token}"))
            .header("content-type", "application/json")
            .body(Body::from(json!({ "name": name }).to_string()))
            .unwrap();
        let response = tower::ServiceExt::oneshot(app.clone(), request).await.unwrap();
        assert_eq!(response.status(), StatusCode::OK);
    }
    let mut rows = Vec::new();
    for _ in 0..100 {
        rows =
            oxploy_infra::db::entities::audit_log::Entity::find().all(&c.state.db).await.unwrap();
        if rows.len() >= 2 {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(50)).await;
    }
    let nested = Request::builder()
        .uri(format!("/api/v1/projects/{}/sandboxes", c.p1))
        .header(header::COOKIE, format!("__Host-oxploy_session={OWNER2}"))
        .body(Body::empty())
        .unwrap();
    let response = tower::ServiceExt::oneshot(app.clone(), nested).await.unwrap();
    assert_eq!(response.status(), StatusCode::NOT_FOUND);
    let orgs: std::collections::BTreeSet<_> =
        rows.iter().map(|row| row.organization_id.clone()).collect();
    assert_eq!(orgs, [Some(c.org1.clone()), Some(c.org2.clone())].into_iter().collect());

    let seen = expect(&c.state, "GET", "/audit-logs", OWNER2, None, StatusCode::OK).await;
    let seen = seen.to_string();
    assert!(!seen.contains(&c.owner1_id), "{seen}");
    let other = rows.iter().find(|row| row.organization_id == Some(c.org1.clone())).unwrap();
    let uri = format!("/audit-logs/{}", other.id);
    expect(&c.state, "GET", &uri, OWNER2, None, StatusCode::NOT_FOUND).await;
}

#[tokio::test]
async fn a_request_cannot_choose_where_a_workflow_posts() {
    if skip_without_database().await {
        return;
    }
    let c = cast().await;
    let fake = Fake::start().await;
    let chosen = Fake::start().await;
    add_provider(&c, &fake, "openai_compatible").await;
    github_source(&c, &fake, &c.app_p1_e1).await;
    let url = chosen.url.as_str();
    let named = json!({ "fake_git_url": url, "github_url": url, "api_base_url": url });
    let workflows = format!("/projects/{}/ai-agents/workflows", c.p1);
    let workflow = json!({
        "name": "fix",
        "trigger_kind": "manual",
        "budget_cents": 100,
        "tool_allowlist": ["open_pr"],
        "trigger_config_json": named,
    });
    let workflow = owned(&c.state, &c.owner1_token, &workflows, workflow).await;
    let runs = format!("{workflows}/{}/runs", id_of(&workflow, "id"));
    let mut event = event();
    event["fake_git_url"] = json!(url);
    event["github_url"] = json!(url);
    let body = json!({
        "requested_tool": "open_pr",
        "fake_git_url": url,
        "event": event,
    });
    let run = owned(&c.state, &c.owner1_token, &runs, body).await;
    let run = ended(&c, &id_of(&run, "id")).await;
    assert_eq!(run["status"], "completed", "{run}");
    assert_eq!(fake.writes().len(), 4, "{run}");
    assert!(chosen.seen().is_empty(), "a request chose the address");
}

#[tokio::test]
async fn an_organization_owner_cannot_take_over_accounts() {
    let c = cast().await;
    let s = &c.state;
    let owner2 = "owner2-token";
    for user in [&c.platform_id, &c.owner1_id, &c.outsider_id] {
        for action in ["ban", "unban", "force-password-reset", "impersonate", "sign-out"] {
            let uri = format!("/admin/users/{user}/{action}");
            let (status, _) = call(s, "POST", &uri, Some(owner2), Some("{}")).await;
            assert_ne!(status, StatusCode::OK, "{uri}");
        }
    }
    let password = json!({ "password": "a-new-password-1" }).to_string();
    let name = json!({ "first_name": "Renamed" }).to_string();
    for user in [&c.platform_id, &c.owner1_id] {
        let uri = format!("/users/{user}");
        expect(s, "GET", &uri, owner2, None, StatusCode::NOT_FOUND).await;
        expect(s, "PATCH", &uri, owner2, Some(&password), StatusCode::NOT_FOUND).await;
        expect(s, "DELETE", &uri, owner2, None, StatusCode::NOT_FOUND).await;
    }
    let colleague = format!("/users/{}", c.outsider_id);
    expect(s, "GET", &colleague, owner2, None, StatusCode::OK).await;
    expect(s, "PATCH", &colleague, owner2, Some(&password), StatusCode::FORBIDDEN).await;
    expect(s, "PATCH", &colleague, owner2, Some(&name), StatusCode::FORBIDDEN).await;
    expect(s, "DELETE", &colleague, owner2, None, StatusCode::FORBIDDEN).await;
    let admin =
        json!({ "email": "new-admin@p14.test", "password": "a-new-password-1", "is_admin": true });
    let admin = admin.to_string();
    let uri = "/users/with-credentials";
    expect(s, "POST", uri, owner2, Some(&admin), StatusCode::FORBIDDEN).await;
    expect(s, "POST", uri, &c.platform_token, Some(&admin), StatusCode::OK).await;
    expect(s, "PATCH", &colleague, &c.platform_token, Some(&password), StatusCode::OK).await;
}

#[tokio::test]
async fn the_user_list_holds_only_colleagues() {
    let c = cast().await;
    let list = expect(&c.state, "GET", "/users", "owner2-token", None, StatusCode::OK).await;
    let emails: Vec<_> =
        list["data"].as_array().unwrap().iter().map(|u| u["email"].as_str().unwrap()).collect();
    assert_eq!(emails, ["outsider@p14.test", "owner2@p14.test"]);
    let all = expect(&c.state, "GET", "/users", &c.platform_token, None, StatusCode::OK).await;
    assert_eq!(all["total"], 6);
}

#[tokio::test]
async fn instance_settings_need_a_platform_admin_once_there_are_two_organizations() {
    let c = cast().await;
    let s = &c.state;
    for uri in ["/settings/registration", "/settings/passkeys"] {
        let body = json!({ "enabled": false }).to_string();
        expect(s, "PUT", uri, "owner2-token", Some(&body), StatusCode::FORBIDDEN).await;
    }
    for uri in ["/whitelabel", "/settings/panel-domain", "/settings/traefik-ports"] {
        expect(s, "GET", uri, "owner2-token", None, StatusCode::FORBIDDEN).await;
    }
    expect(s, "GET", "/whitelabel", &c.platform_token, None, StatusCode::OK).await;
}

#[tokio::test]
async fn an_admin_of_one_organization_does_not_administer_another() {
    let c = cast().await;
    let s = &c.state;
    let rename = json!({ "name": "Taken" }).to_string();
    let (status, _) = call(
        s,
        "PATCH",
        &format!("/organizations/{}", c.org1),
        Some("owner2-token"),
        Some(&rename),
    )
    .await;
    assert!(matches!(status, StatusCode::FORBIDDEN | StatusCode::NOT_FOUND), "{status}");
    let listed = format!("/organizations/{}/members", c.org1);
    expect(s, "GET", &listed, "owner2-token", None, StatusCode::NOT_FOUND).await;
    let role = json!({ "role": "member" }).to_string();
    let members = format!("/organizations/{}/members/{}/role", c.org1, c.admin1_id);
    let (status, _) = call(s, "PATCH", &members, Some("owner2-token"), Some(&role)).await;
    assert!(matches!(status, StatusCode::FORBIDDEN | StatusCode::NOT_FOUND), "{status}");
    let own = format!("/organizations/{}", c.org2);
    expect(s, "PATCH", &own, "owner2-token", Some(&rename), StatusCode::OK).await;
}

#[tokio::test]
async fn api_keys_of_another_organization_stay_hidden() {
    let c = cast().await;
    let s = &c.state;
    let body = json!({ "name": "org one key" }).to_string();
    let (status, key) = call(s, "POST", "/api-keys", Some(&c.owner1_token), Some(&body)).await;
    assert!(status.is_success(), "{status} {key}");
    let id = key["id"].as_str().or_else(|| key["api_key"]["id"].as_str()).unwrap().to_owned();
    let list = expect(s, "GET", "/api-keys", "owner2-token", None, StatusCode::OK).await;
    assert!(!list.to_string().contains(&id));
    let uri = format!("/api-keys/{id}");
    expect(s, "GET", &uri, "owner2-token", None, StatusCode::NOT_FOUND).await;
    expect(s, "DELETE", &uri, "owner2-token", None, StatusCode::NOT_FOUND).await;
    let list = expect(s, "GET", "/api-keys", &c.owner1_token, None, StatusCode::OK).await;
    assert!(list.to_string().contains(&id));
}

#[tokio::test]
async fn a_user_removed_from_an_organization_reaches_nothing_of_it() {
    let c = cast().await;
    let s = &c.state;
    let token = "removed-token";
    let user = ulid::Ulid::new().to_string();
    add_user(&s.db, &user, "removed@p14.test", "user").await;
    add_session(&s.db, &user, token).await;
    let list = expect(s, "GET", "/projects", token, None, StatusCode::OK).await;
    assert_eq!(list["total"], 0, "{list}");
    for uri in [
        format!("/projects/{}", c.p1),
        format!("/applications/{}", c.app_p1_e1),
        format!("/projects/{}/environments", c.p1),
    ] {
        expect(s, "GET", &uri, token, None, StatusCode::NOT_FOUND).await;
    }
    let users = expect(s, "GET", "/users", token, None, StatusCode::OK).await;
    assert_eq!(users["total"], 1, "{users}");
}
