#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
mod common;

use common::tenants::{Tenants, tenants};
use common::*;
use sea_orm::{ActiveModelTrait, ColumnTrait, EntityTrait, QueryFilter, Set};

const LIMITED: &str = "alpha-limited-token";

async fn refused(state: &AppState, method: &str, uri: &str, token: &str, body: Option<Value>) {
    let text = body.map(|value| value.to_string());
    let (status, value) = call(state, method, uri, Some(token), text.as_deref()).await;
    assert!(
        status == StatusCode::FORBIDDEN || status == StatusCode::NOT_FOUND,
        "{method} {uri} answered {status}: {value}"
    );
}

async fn ok(state: &AppState, method: &str, uri: &str, token: &str, body: Option<Value>) -> Value {
    let text = body.map(|value| value.to_string());
    let (status, value) = call(state, method, uri, Some(token), text.as_deref()).await;
    assert!(status.is_success(), "{method} {uri} answered {status}: {value}");
    value
}

async fn limited_member(t: &Tenants) {
    let user = ulid::Ulid::new().to_string();
    add_user(&t.state.db, &user, "limited@tenants.test", "user").await;
    add_session(&t.state.db, &user, LIMITED).await;
    add_member_scoped(
        &t.state.db,
        &t.a.org,
        &user,
        "member",
        Some(vec![t.a.project.clone()]),
        None,
        None,
    )
    .await;
    let group = ulid::Ulid::new().to_string();
    let now = chrono::Utc::now().naive_utc();
    oxploy_infra::db::entities::user_group::ActiveModel {
        id: Set(group.clone()),
        organization_id: Set(t.a.org.clone()),
        name: Set("operators".to_owned()),
        description: Set(None),
        is_everyone: Set(false),
        permissions: Set(json!([
            "server:read",
            "server:execute",
            "server:update",
            "docker:read",
            "database:read",
            "database:execute",
        ])),
        capabilities: Set(json!([])),
        created_at: Set(now),
        updated_at: Set(now),
    }
    .insert(&t.state.db)
    .await
    .unwrap();
    oxploy_infra::db::entities::user_group_member::ActiveModel {
        group_id: Set(group),
        user_id: Set(user),
        created_at: Set(now),
    }
    .insert(&t.state.db)
    .await
    .unwrap();
}

fn text(value: &Value, key: &str) -> String {
    value[key].as_str().unwrap_or_else(|| panic!("no {key} in {value}")).to_owned()
}

#[tokio::test]
async fn cluster_and_swarm_stay_on_the_callers_servers() {
    if skip_without_database().await {
        return;
    }
    let t = tenants().await;
    let join = json!({"remote_address": "192.0.2.9", "join_token": "SWMTKN-1-x"});
    for server in [format!("?server_id={}", t.b.server), String::new()] {
        for (method, path, body) in [
            ("GET", "/cluster/status", None),
            ("POST", "/cluster/join", Some(join.clone())),
            ("POST", "/cluster/leave", None),
            ("POST", "/cluster/nodes", Some(json!({"node_id": "n1", "availability": "drain"}))),
            ("DELETE", "/cluster/nodes/n1", None),
            ("POST", "/cluster/add-manager", Some(join.clone())),
            ("GET", "/swarm/services", None),
            ("GET", "/swarm/nodes", None),
            ("POST", "/swarm/deploy", Some(json!({"service_name": "x", "image": "nginx"}))),
            ("GET", "/swarm/nodes/n1", None),
            ("GET", "/swarm/nodes/n1/apps", None),
            ("GET", "/swarm/apps/s1", None),
            ("GET", "/swarm/apps/s1/stats", None),
            ("GET", "/swarm/services/x", None),
            ("DELETE", "/swarm/services/x", None),
            ("GET", "/swarm/services/x/tasks", None),
            ("GET", "/swarm/tasks", None),
            ("GET", "/swarm/tasks/x", None),
            ("GET", "/swarm/stacks", None),
            ("GET", "/swarm/stacks/x", None),
            ("DELETE", "/swarm/stacks/x", None),
            ("GET", "/swarm/secrets", None),
            ("POST", "/swarm/secrets", Some(json!({"name": "s", "data": "eA=="}))),
            ("GET", "/swarm/secrets/x", None),
            ("DELETE", "/swarm/secrets/x", None),
            ("GET", "/swarm/configs", None),
            ("POST", "/swarm/configs", Some(json!({"name": "c", "data": "eA=="}))),
            ("GET", "/swarm/configs/x", None),
            ("DELETE", "/swarm/configs/x", None),
            ("PATCH", "/swarm/secrets/x", Some(json!({"labels": {}}))),
            ("POST", "/swarm/secrets/x/rotate", Some(json!({"data": "eA=="}))),
            ("PATCH", "/swarm/configs/x", Some(json!({"labels": {}}))),
            ("POST", "/swarm/configs/x/rotate", Some(json!({"data": "eA=="}))),
        ] {
            let uri = format!("{path}{server}");
            refused(&t.state, method, &uri, &t.a.token, body).await;
        }
    }
    let theirs = format!("/swarm/services?server_id={}", t.b.server);
    refused(&t.state, "GET", &theirs, &t.a.token, None).await;
    refused(
        &t.state,
        "POST",
        "/cluster/add-node",
        &t.a.token,
        Some(json!({"server_id": t.b.server, "role": "worker"})),
    )
    .await;
}

#[tokio::test]
async fn a_project_limited_member_gets_no_host_wide_tools() {
    if skip_without_database().await {
        return;
    }
    let t = tenants().await;
    limited_member(&t).await;
    let server = format!("/servers/{}", t.a.server);
    for (method, path, body) in [
        ("GET", "/processes", None),
        ("GET", "/logs/units", None),
        ("GET", "/logs?unit=ssh.service", None),
        ("POST", "/containers/actions", Some(json!({"action": "stop_all", "confirm": "x"}))),
        ("GET", "/security/fail2ban", None),
        ("GET", "/security/ssh", None),
        ("POST", "/security/reboot", Some(json!({"confirm": true}))),
        ("GET", "/security/activity", None),
        ("GET", "/proxy/discovery", None),
        ("GET", "/proxy/overview", None),
        ("POST", "/cleanup", None),
    ] {
        refused(&t.state, method, &format!("{server}{path}"), LIMITED, body).await;
    }
    refused(&t.state, "GET", &format!("/swarm/services?server_id={}", t.a.server), LIMITED, None)
        .await;
}

#[tokio::test]
async fn instance_wide_surfaces_need_the_instance_admin() {
    if skip_without_database().await {
        return;
    }
    let t = tenants().await;
    let token = t.a.token.clone();
    for (method, uri, body) in [
        ("GET", "/federation/peers", None),
        ("GET", "/federation/grants", None),
        ("POST", "/federation/grants", Some(json!({"name": "g", "scopes": ["read"]}))),
        ("POST", "/federation/grants/x/revoke", Some(json!({"confirm": true}))),
        ("DELETE", "/federation/peers/x", None),
        ("POST", "/federation/peers/x/sync", None),
        ("GET", "/mesh", None),
        ("GET", "/mesh/service-dns", None),
        ("POST", "/mesh/enable", Some(json!({}))),
        ("POST", "/mesh/disable", Some(json!({"confirm": true}))),
        ("GET", "/notifications/alerts", None),
        ("GET", "/notifications/alerts/x", None),
        ("POST", "/notifications/alerts/x/close", None),
        ("GET", "/notifications/routes", None),
        ("GET", "/notifications/routing/coverage", None),
        ("GET", "/notifications/digest/preview", None),
        ("GET", "/notifications/digest/settings", None),
        ("POST", "/notifications/digest/send", None),
        ("DELETE", "/notifications/routes/x", None),
        ("GET", "/plugins", None),
        ("GET", "/plugins/x", None),
        ("DELETE", "/plugins/x", None),
        ("GET", "/webhook-deliveries", None),
        ("POST", "/applications/image-update/run", None),
        ("POST", "/api-keys/check-expiry", None),
        ("GET", "/settings", None),
        ("GET", "/settings/mcp", None),
        ("GET", "/settings/instance-variables", None),
        ("GET", "/settings/api-ip-allowlist", None),
        ("GET", "/settings/registration", None),
        ("GET", "/settings/passkeys", None),
        ("GET", "/settings/traefik-env", None),
        ("GET", "/settings/gpu/status", None),
        ("POST", "/cluster/enrollment-tokens", Some(json!({}))),
        (
            "POST",
            "/federation/peers",
            Some(json!({
                "name": "p", "base_url": "https://panel.example.com", "token": "t", "scopes": ["read"]
            })),
        ),
        ("POST", "/federation/peers/x/application/y/deploy", None),
        ("GET", "/notifications/routes/x", None),
        (
            "POST",
            "/notifications/routes",
            Some(json!({
                "name": "r", "enabled": true, "match_all_events": true, "events": [],
                "channel_ids": []
            })),
        ),
        ("PATCH", "/notifications/routes/x", Some(json!({"name": "r"}))),
        ("PUT", "/notifications/digest/settings", Some(json!({"enabled": false}))),
        ("PATCH", "/notifications/digest/settings", Some(json!({"enabled": false}))),
        ("POST", "/plugins", Some(json!({"name": "p", "version": "1", "command": "true"}))),
        ("PATCH", "/plugins/x", Some(json!({"name": "p"}))),
        ("POST", "/plugins/x/start", None),
        ("POST", "/plugins/x/stop", None),
    ] {
        let text = body.map(|value: Value| value.to_string());
        let (status, value) = call(&t.state, method, uri, Some(&token), text.as_deref()).await;
        if status == StatusCode::METHOD_NOT_ALLOWED {
            continue;
        }
        assert_eq!(status, StatusCode::FORBIDDEN, "{method} {uri}: {value}");
    }
}

#[tokio::test]
async fn builds_and_builders_belong_to_their_organization() {
    if skip_without_database().await {
        return;
    }
    let t = tenants().await;
    let id = ulid::Ulid::new().to_string();
    let at = sea_orm::prelude::TimeDateTimeWithTimeZone::UNIX_EPOCH;
    oxploy_infra::db::entities::build::ActiveModel {
        build_id: Set(id.clone()),
        name: Set("bravo-build".to_owned()),
        description: Set(None),
        environment_id: Set(t.b.environment.clone()),
        build_server_id: Set(None),
        builder_id: Set(None),
        registry_id: Set(None),
        image_name: Set(None),
        config: Set(json!({})),
        image_tag: Set(None),
        include_version_tags: Set(false),
        include_latest_tag: Set(true),
        include_commit_tag: Set(false),
        version_major: Set(0),
        version_minor: Set(0),
        version_patch: Set(0),
        auto_increment: Set(false),
        platforms: Set(None),
        latest_version: Set(None),
        latest_image: Set(None),
        latest_commit: Set(None),
        created_at: Set(at),
        updated_at: Set(at),
    }
    .insert(&t.state.db)
    .await
    .unwrap();
    for (method, path, body) in [
        ("GET", "", None),
        ("PATCH", "", Some(json!({"description": "mine"}))),
        ("DELETE", "", None),
        ("POST", "/deploy", None),
        ("GET", "/versions", None),
        ("GET", "/stats", None),
        ("GET", "/runs/x/logs", None),
    ] {
        refused(&t.state, method, &format!("/builds/{id}{path}"), &t.a.token, body).await;
    }
    let listed = ok(&t.state, "GET", "/builds", &t.a.token, None).await;
    assert!(!listed.to_string().contains(&id), "{listed}");
    refused(
        &t.state,
        "POST",
        "/builds",
        &t.a.token,
        Some(json!({"name": "intruder", "environmentId": t.b.environment})),
    )
    .await;
    refused(
        &t.state,
        "POST",
        "/builds",
        &t.a.token,
        Some(json!({
            "name": "intruder", "environmentId": t.a.environment, "buildServerId": t.b.server
        })),
    )
    .await;
    refused(
        &t.state,
        "PATCH",
        &format!("/applications/{}", t.a.application),
        &t.a.token,
        Some(json!({"build_id": id})),
    )
    .await;

    let builder = ok(
        &t.state,
        "POST",
        "/builders",
        &t.b.token,
        Some(json!({"name": "bravo-builder", "builderType": "server", "serverId": t.b.server})),
    )
    .await;
    let builder = text(&builder, "id");
    for (method, body) in
        [("GET", None), ("PATCH", Some(json!({"description": "mine"}))), ("DELETE", None)]
    {
        refused(&t.state, method, &format!("/builders/{builder}"), &t.a.token, body).await;
    }
    let listed = ok(&t.state, "GET", "/builders", &t.a.token, None).await;
    assert!(!listed.to_string().contains(&builder), "{listed}");
    refused(
        &t.state,
        "POST",
        "/builders",
        &t.a.token,
        Some(json!({"name": "intruder", "builderType": "server", "serverId": t.b.server})),
    )
    .await;
}

#[tokio::test]
async fn custom_roles_dns_providers_and_scim_are_per_organization() {
    if skip_without_database().await {
        return;
    }
    let mut t = tenants().await;
    t.state.encryption_key = Some(std::sync::Arc::new(vec![7_u8; 32]));
    let role = ok(
        &t.state,
        "POST",
        "/custom-roles",
        &t.b.token,
        Some(json!({"name": "bravo-role", "permissions": ["project:read"]})),
    )
    .await;
    let role = text(&role, "id");
    for (method, path, body) in [
        ("PATCH", "", Some(json!({"name": "mine"}))),
        ("DELETE", "", None),
        ("GET", "/members", None),
        ("GET", "/permissions", None),
        ("PUT", "/permissions", Some(json!({"permissions": ["project:read"]}))),
    ] {
        refused(&t.state, method, &format!("/custom-roles/{role}{path}"), &t.a.token, body).await;
    }
    let listed = ok(&t.state, "GET", "/custom-roles", &t.a.token, None).await;
    assert!(!listed.to_string().contains(&role), "{listed}");

    let dns = |org: &str| {
        json!({
            "name": "zone", "provider_type": "cloudflare",
            "config": {"api_token": "test"}, "organization_id": org
        })
    };
    let theirs = ok(&t.state, "POST", "/dns-providers", &t.b.token, Some(dns(&t.b.org))).await;
    let provider = theirs
        .get("dns_provider_id")
        .or_else(|| theirs.get("id"))
        .and_then(Value::as_str)
        .unwrap()
        .to_owned();
    refused(&t.state, "POST", "/dns-providers", &t.a.token, Some(dns(&t.b.org))).await;
    let uri = format!("/dns-providers?organization_id={}", t.b.org);
    refused(&t.state, "GET", &uri, &t.a.token, None).await;
    let listed = ok(&t.state, "GET", "/dns-providers", &t.a.token, None).await;
    assert!(!listed.to_string().contains(&provider), "{listed}");
    refused(
        &t.state,
        "POST",
        &format!("/servers/{}/cloudflare-tunnel/enable", t.a.server),
        &t.a.token,
        Some(json!({"dns_provider_id": provider, "ssh_hostname": "ssh.example.test"})),
    )
    .await;

    let scim = ok(
        &t.state,
        "POST",
        "/scim/providers",
        &t.b.token,
        Some(json!({"provider_id": "bravo-idp", "organization_id": t.b.org})),
    )
    .await;
    let scim = text(&scim, "id");
    let listed = ok(&t.state, "GET", "/scim/providers", &t.a.token, None).await;
    assert!(!listed.to_string().contains(&scim), "{listed}");
    refused(&t.state, "DELETE", &format!("/scim/providers/{scim}"), &t.a.token, None).await;
    refused(
        &t.state,
        "POST",
        "/scim/providers",
        &t.a.token,
        Some(json!({"provider_id": "intruder", "organization_id": t.b.org})),
    )
    .await;

    refused(
        &t.state,
        "POST",
        "/organizations",
        &t.a.token,
        Some(json!({"name": "planted", "owner_id": t.b.user_id})),
    )
    .await;
}

#[tokio::test]
async fn export_templates_and_server_import_refuse_other_organizations() {
    if skip_without_database().await {
        return;
    }
    let mut t = tenants().await;
    let data = tempfile::tempdir().unwrap();
    let mut config = (*t.state.config).clone();
    config.data_dir = data.path().display().to_string();
    t.state.config = std::sync::Arc::new(config);
    let password = json!({"password": "a long export password 42"});
    for (kind, id) in [
        ("application", &t.b.application),
        ("compose", &t.b.compose),
        ("project", &t.b.project),
        ("server", &t.b.server),
    ] {
        let uri = format!("/export/{kind}/{id}");
        refused(&t.state, "POST", &uri, &t.a.token, Some(password.clone())).await;
    }
    for body in [
        json!({"project_id": t.b.project}),
        json!({"project_id": t.a.project, "environment_id": t.b.environment}),
    ] {
        let directory = std::path::Path::new(&t.state.config.data_dir).join("templates");
        std::fs::create_dir_all(&directory).unwrap();
        std::fs::write(
            directory.join("isolation.json"),
            r#"{"config":{"compose":"services: {}"}}"#,
        )
        .unwrap();
        refused(&t.state, "POST", "/templates/isolation/deploy", &t.a.token, Some(body)).await;
    }

    let export = ulid::Ulid::new().to_string();
    oxploy_infra::db::entities::server_import::ActiveModel {
        export_id: Set(export.clone()),
        server_id: Set(ulid::Ulid::new().to_string()),
        organization_id: Set(t.b.org.clone()),
        source_url: Set(None),
        public_key: Set("public".to_owned()),
        private_key: Set("private".to_owned()),
        import_key: Set("key".to_owned()),
        status: Set("pending".to_owned()),
        error: Set(None),
        created_at: Set(0),
        expires_at: Set(i64::MAX),
    }
    .insert(&t.state.db)
    .await
    .unwrap();
    refused(&t.state, "GET", &format!("/servers/import/{export}"), &t.a.token, None).await;
}

#[tokio::test]
async fn tasks_and_task_templates_show_only_the_callers_work() {
    if skip_without_database().await {
        return;
    }
    let t = tenants().await;
    let queue = |application: &str, name: &str| {
        oxploy_jobs::queue::NewJob::new(
            oxploy_infra::db::entities::enums::JobKind::Deploy,
            json!({"application_id": application, "app_name": name}),
            None,
            oxploy_jobs::queue::Actor::User("someone".to_owned()),
        )
        .unwrap()
    };
    let mine =
        oxploy_jobs::queue::enqueue(&t.state.db, queue(&t.a.application, "alpha")).await.unwrap();
    let theirs =
        oxploy_jobs::queue::enqueue(&t.state.db, queue(&t.b.application, "bravo")).await.unwrap();
    let listed = ok(&t.state, "GET", "/tasks", &t.a.token, None).await.to_string();
    assert!(listed.contains(&mine.id), "{listed}");
    assert!(!listed.contains(&theirs.id), "{listed}");
    ok(&t.state, "GET", &format!("/tasks/{}", mine.id), &t.a.token, None).await;
    refused(&t.state, "GET", &format!("/tasks/{}", theirs.id), &t.a.token, None).await;
    refused(&t.state, "POST", &format!("/tasks/{}/cancel", theirs.id), &t.a.token, None).await;

    let body = |target: &str| json!({"name": "d", "kind": "deploy", "target_id": target});
    refused(&t.state, "POST", "/task-templates", &t.a.token, Some(body(&t.b.application))).await;
    let saved =
        ok(&t.state, "POST", "/task-templates", &t.b.token, Some(body(&t.b.application))).await;
    let id = text(&saved, "id");
    let listed = ok(&t.state, "GET", "/task-templates", &t.a.token, None).await;
    assert!(!listed.to_string().contains(&id), "{listed}");
    refused(&t.state, "GET", &format!("/task-templates/{id}"), &t.a.token, None).await;
    refused(&t.state, "DELETE", &format!("/task-templates/{id}"), &t.a.token, None).await;
    refused(&t.state, "POST", &format!("/task-templates/{id}/run"), &t.a.token, None).await;
}

#[tokio::test]
async fn placement_policies_and_route_import_check_named_servers() {
    if skip_without_database().await {
        return;
    }
    let t = tenants().await;
    refused(
        &t.state,
        "PUT",
        &format!("/applications/{}/placement", t.a.application),
        &t.a.token,
        Some(json!({"desired_replicas": 1, "servers": [{"server_id": t.b.server}]})),
    )
    .await;
    for body in [
        json!({"service": "db", "action": "deny", "protocol": "tcp", "server_id": t.b.server}),
        json!({
            "service": "db", "action": "deny", "protocol": "tcp", "application_id": t.b.application
        }),
    ] {
        refused(&t.state, "POST", "/network-policies", &t.a.token, Some(body)).await;
    }
    let policy = ulid::Ulid::new().to_string();
    oxploy_infra::db::entities::network_policy::ActiveModel {
        id: Set(policy.clone()),
        service: Set("shared".to_owned()),
        application_id: Set(None),
        server_id: Set(Some(t.b.server.clone())),
        action: Set("deny".to_owned()),
        protocol: Set("tcp".to_owned()),
        port: Set(Some(5432)),
        source: Set(None),
        destination: Set(None),
        enabled: Set(true),
        created_at: Set(0),
        updated_at: Set(0),
    }
    .insert(&t.state.db)
    .await
    .unwrap();
    let listed = ok(&t.state, "GET", "/network-policies", &t.a.token, None).await;
    assert!(!listed.to_string().contains(&policy), "{listed}");
    let decision = ok(
        &t.state,
        "POST",
        "/network-policies/test",
        &t.a.token,
        Some(json!({"flow": {"service": "shared", "protocol": "tcp", "port": 5432,
            "source": "web", "destination": "db"}})),
    )
    .await;
    assert_eq!(decision["rules_considered"], 0, "{decision}");
    let uri = format!("/network-policies/{policy}?confirm=true");
    refused(&t.state, "DELETE", &uri, &t.a.token, None).await;
    refused(
        &t.state,
        "POST",
        &format!("/servers/{}/proxy/discovery/import", t.a.server),
        &t.a.token,
        Some(
            json!({"confirm": true, "application_id": t.b.application, "routers": [{"name": "r"}]}),
        ),
    )
    .await;
}

#[tokio::test]
async fn status_pages_and_error_rules_take_only_their_projects_rows() {
    if skip_without_database().await {
        return;
    }
    let t = tenants().await;
    let base = |project: &str| format!("/projects/{project}/observability");
    let monitor = ok(
        &t.state,
        "POST",
        &format!("{}/monitors", base(&t.b.project)),
        &t.b.token,
        Some(json!({"name": "bravo-monitor", "url": "https://example.com/health"})),
    )
    .await;
    let monitor = text(&monitor, "id");
    let pages = format!("{}/status-pages", base(&t.a.project));
    refused(
        &t.state,
        "POST",
        &pages,
        &t.a.token,
        Some(json!({"slug": "alpha-page", "title": "a", "published": true, "monitor_ids": [monitor]})),
    )
    .await;
    let page = ok(
        &t.state,
        "POST",
        &pages,
        &t.a.token,
        Some(json!({"slug": "alpha-page", "title": "a", "published": true, "monitor_ids": []})),
    )
    .await;
    let page = text(&page, "id");
    let uri = format!("{pages}/{page}");
    refused(&t.state, "PATCH", &uri, &t.a.token, Some(json!({"monitor_ids": [monitor]}))).await;
    let mut row: oxploy_infra::db::entities::status_page::ActiveModel =
        oxploy_infra::db::entities::status_page::Entity::find_by_id(page)
            .one(&t.state.db)
            .await
            .unwrap()
            .unwrap()
            .into();
    row.monitor_ids = Set(json!([monitor]));
    row.update(&t.state.db).await.unwrap();
    let shown = ok(&t.state, "GET", &uri, &t.a.token, None).await;
    assert!(!shown.to_string().contains("bravo-monitor"), "{shown}");
    refused(
        &t.state,
        "POST",
        &format!("{}/error-alerts", base(&t.a.project)),
        &t.a.token,
        Some(json!({
            "name": "r", "group_id": "theirs", "threshold_count": 1, "window_secs": 60,
            "throttle_secs": 0, "enabled": true
        })),
    )
    .await;
}

#[tokio::test]
async fn a_limited_member_imports_only_dumps_of_backups_they_see() {
    if skip_without_database().await {
        return;
    }
    let t = tenants().await;
    limited_member(&t).await;
    let other = oxploy_infra::db::services::core::create_project(
        &t.state.db,
        "alpha-other".to_owned(),
        t.a.org.clone(),
    )
    .await
    .unwrap()
    .project_id;
    let environment =
        oxploy_infra::db::services::core::find_environments_by_project(&t.state.db, &other)
            .await
            .unwrap()
            .remove(0)
            .environment_id;
    let hidden = oxploy_infra::db::services::infra::create_postgres(
        &t.state.db,
        "hidden".to_owned(),
        "hidden".to_owned(),
        "app".to_owned(),
        "app".to_owned(),
        "not-a-real-password".to_owned(),
        "postgres:16".to_owned(),
        environment,
    )
    .await
    .unwrap()
    .postgres_id;
    let import = json!({"destination_id": t.a.destination, "s3_key": "hidden/secret/dump.sql"});
    let uri = format!("/postgres/{}/import", t.a.postgres);
    let (status, value) =
        call(&t.state, "POST", &uri, Some(LIMITED), Some(&import.to_string())).await;
    assert_eq!(status, StatusCode::NOT_FOUND, "{hidden}: {value}");
    assert!(value.to_string().contains("backup you can see"), "{value}");
    let own = json!({
        "destination_id": t.a.destination,
        "s3_key": format!(
            "{}dump.sql",
            oxploy_jobs::backup::app_folder(
                &format!("{}-postgres", t.a.tag),
                &format!("{}-prefix", t.a.tag)
            )
        )
    });
    let (_, value) = call(&t.state, "POST", &uri, Some(LIMITED), Some(&own.to_string())).await;
    assert!(!value.to_string().contains("backup you can see"), "{value}");
}

#[tokio::test]
async fn rotating_agent_tokens_stays_within_the_organization() {
    if skip_without_database().await {
        return;
    }
    let t = tenants().await;
    oxploy_infra::server::agent::issue_token(&t.state.db, &t.b.server).await.unwrap();
    let hash = |id: String| {
        let db = t.state.db.clone();
        async move {
            oxploy_infra::db::entities::server::Entity::find_by_id(id)
                .one(&db)
                .await
                .unwrap()
                .unwrap()
                .agent_token_hash
        }
    };
    let before = hash(t.b.server.clone()).await;
    let answer = ok(
        &t.state,
        "POST",
        "/servers/agent/tokens/rotate-all",
        &t.a.token,
        Some(json!({"confirm": true})),
    )
    .await;
    assert_eq!(answer["rotated"], 0, "{answer}");
    assert_eq!(before, hash(t.b.server.clone()).await);
}

#[tokio::test]
async fn sampled_routes_already_refuse_the_other_organization() {
    if skip_without_database().await {
        return;
    }
    let t = tenants().await;
    for uri in [
        format!("/applications/{}/health-monitor", t.b.application),
        format!("/applications/{}/ci-tokens", t.b.application),
        format!("/applications/{}/placement", t.b.application),
        format!("/servers/{}/agent", t.b.server),
        format!("/servers/{}/ca", t.b.server),
        format!("/servers/{}/log-drain", t.b.server),
        format!("/servers/{}/health", t.b.server),
        format!("/projects/{}/observability", t.b.project),
        format!("/organizations/{}/groups", t.b.org),
        format!("/organizations/{}/service-users", t.b.org),
        format!("/organizations/{}/members", t.b.org),
    ] {
        refused(&t.state, "GET", &uri, &t.a.token, None).await;
    }
}

async fn outer(state: &AppState, uri: &str, token: &str) -> StatusCode {
    use tower::ServiceExt;
    let request = axum::http::Request::builder()
        .uri(uri)
        .header("cookie", format!("__Host-oxploy_session={token}"))
        .body(axum::body::Body::empty())
        .unwrap();
    oxploy_api::app(state.clone()).oneshot(request).await.unwrap().status()
}

#[tokio::test]
async fn metrics_and_plugin_proxy_are_for_the_instance() {
    if skip_without_database().await {
        return;
    }
    let t = tenants().await;
    assert_eq!(outer(&t.state, "/metrics", &t.a.token).await, StatusCode::FORBIDDEN);
    assert_eq!(outer(&t.state, "/x/anything/path", &t.a.token).await, StatusCode::FORBIDDEN);
}

#[tokio::test]
async fn server_scoped_routes_refuse_the_other_organizations_server() {
    if skip_without_database().await {
        return;
    }
    let t = tenants().await;
    let theirs = format!("/servers/{}", t.b.server);
    for (method, path, body) in [
        ("POST", "/mesh/service-dns", Some(json!({"confirm": true}))),
        ("POST", "/federation/promote-bundle", Some(json!({}))),
        ("GET", "/proxy/discovery", None),
        ("GET", "/proxy/overview", None),
        ("POST", "/cleanup", None),
        (
            "POST",
            "/transfer",
            Some(json!({
                "target_url": "https://panel.example.com", "target_token": "t", "confirm": true
            })),
        ),
        ("GET", "/security/fail2ban", None),
        ("GET", "/security/exposed-ports", None),
        ("GET", "/security/ssh", None),
        ("GET", "/security/updates", None),
        ("GET", "/security/activity", None),
        ("GET", "/processes", None),
        ("GET", "/logs/units", None),
        ("GET", "/logs?unit=ssh.service", None),
        ("POST", "/containers/actions", Some(json!({"action": "start_all"}))),
        ("PUT", "/security/fail2ban", Some(json!({"bantime": 60, "findtime": 60}))),
        ("POST", "/security/fail2ban/enabled", Some(json!({"enabled": true}))),
        ("POST", "/security/fail2ban/ban", Some(json!({"jail": "sshd", "ip": "192.0.2.9"}))),
        ("POST", "/security/fail2ban/unban", Some(json!({"jail": "sshd", "ip": "192.0.2.9"}))),
        (
            "PUT",
            "/security/ssh/settings",
            Some(json!({"password_authentication": false, "permit_root_login": "no"})),
        ),
        ("DELETE", "/security/ssh/authorized-keys/x", None),
        ("POST", "/security/updates/package", Some(json!({"package": "curl"}))),
        ("POST", "/security/updates/all", None),
        ("GET", "/security/updates/automatic", None),
        ("PUT", "/security/updates/automatic", Some(json!({"enabled": true}))),
        ("POST", "/security/reboot", Some(json!({"confirm": true}))),
        ("GET", "/security/jobs/x/logs", None),
        ("GET", "/security/terminal", None),
        ("PUT", "/security/terminal", Some(json!({"enabled": false}))),
        ("POST", "/security/sessions/x/disconnect", Some(json!({}))),
    ] {
        let text = body.map(|value: Value| value.to_string());
        let uri = format!("{theirs}{path}");
        let (status, value) = call(&t.state, method, &uri, Some(&t.a.token), text.as_deref()).await;
        assert!(!status.is_success(), "{method} {uri} answered {status}: {value}");
    }
    refused(
        &t.state,
        "POST",
        "/mesh/preflight",
        &t.a.token,
        Some(json!({"server_id": t.b.server})),
    )
    .await;
}

#[tokio::test]
async fn workers_and_telemetry_servers_follow_the_callers_server_scope() {
    if skip_without_database().await {
        return;
    }
    let t = tenants().await;
    let mut server: oxploy_infra::db::entities::server::ActiveModel =
        oxploy_infra::db::entities::server::Entity::find_by_id(t.b.server.clone())
            .one(&t.state.db)
            .await
            .unwrap()
            .unwrap()
            .into();
    server.is_worker = Set(true);
    server.update(&t.state.db).await.unwrap();
    let workers = ok(&t.state, "GET", "/cluster/workers", &t.a.token, None).await;
    assert!(!workers.to_string().contains(&t.b.server), "{workers}");

    limited_member(&t).await;
    let row = oxploy_infra::db::entities::member::Entity::find()
        .filter(oxploy_infra::db::entities::member::Column::Role.eq("member"))
        .filter(oxploy_infra::db::entities::member::Column::OrganizationId.eq(t.a.org.clone()))
        .one(&t.state.db)
        .await
        .unwrap()
        .unwrap();
    let mut member: oxploy_infra::db::entities::member::ActiveModel = row.into();
    member.accessed_servers = Set(Some(json!([])));
    member.update(&t.state.db).await.unwrap();
    let statuses = ok(&t.state, "GET", "/telemetry/providers/servers", LIMITED, None).await;
    assert_eq!(statuses, json!([]));
}

#[tokio::test]
async fn an_image_registration_takes_only_its_organizations_registry() {
    if skip_without_database().await {
        return;
    }
    let t = tenants().await;
    let registry = ulid::Ulid::new().to_string();
    oxploy_infra::db::entities::registry::ActiveModel {
        registry_id: Set(registry.clone()),
        registry_name: Set("bravo-registry".to_owned()),
        image_prefix: Set(None),
        username: Set("bravo".to_owned()),
        password: Set("not-a-real-password".to_owned()),
        registry_url: Set("registry.example.com".to_owned()),
        created_at: Set("2026-01-01T00:00:00Z".to_owned()),
        registry_type: Set(oxploy_infra::db::entities::enums::RegistryType::SelfHosted),
        organization_id: Set(t.b.org.clone()),
    }
    .insert(&t.state.db)
    .await
    .unwrap();
    let created = ok(
        &t.state,
        "POST",
        &format!("/applications/{}/ci-tokens", t.a.application),
        &t.a.token,
        Some(json!({"name": "pipeline"})),
    )
    .await;
    let body = json!({"image": "registry.example.com/app:1", "registryId": registry});
    let (status, value) = call(
        &t.state,
        "POST",
        "/ci/images",
        Some(&text(&created, "token")),
        Some(&body.to_string()),
    )
    .await;
    assert!(!status.is_success(), "{status}: {value}");

    refused(
        &t.state,
        "POST",
        "/builds",
        &t.a.token,
        Some(json!({
            "name": "intruder", "environmentId": t.a.environment, "registryId": registry
        })),
    )
    .await;
}

#[tokio::test]
async fn forward_auth_takes_only_its_organizations_certificate_and_provider() {
    if skip_without_database().await {
        return;
    }
    let t = tenants().await;
    let certificate = ulid::Ulid::new().to_string();
    oxploy_infra::db::entities::certificate::ActiveModel {
        certificate_id: Set(certificate.clone()),
        name: Set("bravo-certificate".to_owned()),
        certificate_data: Set("data".to_owned()),
        private_key: Set("key".to_owned()),
        certificate_path: Set(certificate.clone()),
        auto_renew: Set(None),
        organization_id: Set(t.b.org.clone()),
        server_id: Set(None),
    }
    .insert(&t.state.db)
    .await
    .unwrap();
    ok(
        &t.state,
        "POST",
        "/scim/providers",
        &t.b.token,
        Some(json!({"provider_id": "bravo-sso", "organization_id": t.b.org})),
    )
    .await;
    let uri = format!("/servers/{}/forward-auth/deploy", t.a.server);
    let base = json!({
        "auth_domain": "auth.example.com", "base_domain": "example.com",
        "provider_id": "bravo-sso"
    });
    let mut with_certificate = base.clone();
    with_certificate["certificate_type"] = json!("custom");
    with_certificate["certificate_id"] = json!(certificate);
    for (body, label) in [(with_certificate, "certificate"), (base, "SSO provider")] {
        let (status, value) =
            call(&t.state, "POST", &uri, Some(&t.a.token), Some(&body.to_string())).await;
        assert_eq!(status, StatusCode::NOT_FOUND, "{value}");
        assert!(value.to_string().contains(label), "{value}");
    }
}

#[tokio::test]
async fn applying_a_stored_placement_checks_each_server() {
    if skip_without_database().await {
        return;
    }
    let t = tenants().await;
    let mut application: oxploy_infra::db::entities::application::ActiveModel =
        oxploy_infra::db::entities::application::Entity::find_by_id(t.a.application.clone())
            .one(&t.state.db)
            .await
            .unwrap()
            .unwrap()
            .into();
    application.docker_image = Set(Some("nginx:1".to_owned()));
    application.update(&t.state.db).await.unwrap();
    oxploy_infra::db::entities::service_placement::ActiveModel {
        id: Set(ulid::Ulid::new().to_string()),
        application_id: Set(t.a.application.clone()),
        service_name: Set("web".to_owned()),
        servers: Set(json!([{"server_id": t.b.server, "replicas": 1, "weight": 1}])),
        desired_replicas: Set(1),
        strategy: Set("spread".to_owned()),
        created_at: Set(0),
        updated_at: Set(0),
    }
    .insert(&t.state.db)
    .await
    .unwrap();
    let uri = format!("/applications/{}/placement/apply", t.a.application);
    refused(&t.state, "POST", &uri, &t.a.token, Some(json!({}))).await;
}

async fn conflict(t: &Tenants, method: &str, uri: &str, body: Value) {
    let text = body.to_string();
    let (status, value) = call(&t.state, method, uri, Some(&t.a.token), Some(&text)).await;
    assert_eq!(status, StatusCode::CONFLICT, "{method} {uri}: {value}");
}

#[tokio::test]
async fn a_host_name_belongs_to_the_organization_that_uses_it() {
    if skip_without_database().await {
        return;
    }
    let t = tenants().await;
    oxploy_infra::db::entities::web_server_settings::ActiveModel {
        id: Set("default".to_owned()),
        host: Set(Some("panel.example.com".to_owned())),
        ..Default::default()
    }
    .insert(&t.state.db)
    .await
    .unwrap();
    let app = |estate: &common::tenants::Estate, host: &str| json!({"host": host, "application_id": estate.application, "port": 80});
    ok(&t.state, "POST", "/domains", &t.b.token, Some(app(&t.b, "shop.example.com"))).await;
    conflict(&t, "POST", "/domains", app(&t.a, "shop.example.com")).await;
    conflict(&t, "POST", "/domains", app(&t.a, "SHOP.example.com")).await;
    conflict(&t, "POST", "/domains", app(&t.a, "panel.example.com")).await;

    let own =
        ok(&t.state, "POST", "/domains", &t.a.token, Some(app(&t.a, "own.example.com"))).await;
    let uri = format!("/domains/{}", text(&own, "id"));
    conflict(&t, "PATCH", &uri, json!({"host": "shop.example.com"})).await;
    let mut second = app(&t.a, "own.example.com");
    second["path"] = json!("/api");
    ok(&t.state, "POST", "/domains", &t.a.token, Some(second)).await;

    let pages = format!("/projects/{}/observability/status-pages", t.a.project);
    let page =
        |host: &str| json!({"slug": "alpha", "title": "a", "published": true, "domain": host});
    conflict(&t, "POST", &pages, page("shop.example.com")).await;
    conflict(&t, "POST", &pages, page("panel.example.com")).await;
    let page = ok(&t.state, "POST", &pages, &t.a.token, Some(page("status.example.com"))).await;
    let uri = format!("{pages}/{}", text(&page, "id"));
    conflict(&t, "PATCH", &uri, json!({"domain": "shop.example.com"})).await;
    let theirs =
        json!({"host": "status.example.com", "application_id": t.b.application, "port": 80});
    let (status, value) =
        call(&t.state, "POST", "/domains", Some(&t.b.token), Some(&theirs.to_string())).await;
    assert_eq!(status, StatusCode::CONFLICT, "{value}");
}

#[tokio::test]
async fn a_backup_of_the_instance_is_not_imported_into_a_database() {
    if skip_without_database().await {
        return;
    }
    let t = tenants().await;
    let mut row: oxploy_infra::db::entities::backup::ActiveModel =
        oxploy_infra::db::entities::backup::Entity::find_by_id(t.a.backup.clone())
            .one(&t.state.db)
            .await
            .unwrap()
            .unwrap()
            .into();
    row.database_type = Set(oxploy_infra::db::entities::enums::DatabaseType::WebServer);
    let row = row.update(&t.state.db).await.unwrap();
    let folder = oxploy_jobs::backup::app_folder(&row.app_name, &row.prefix);
    let import = json!({"destination_id": t.a.destination, "s3_key": format!("{folder}dump.sql")});
    let uri = format!("/postgres/{}/import", t.a.postgres);
    let (status, value) =
        call(&t.state, "POST", &uri, Some(&t.a.token), Some(&import.to_string())).await;
    assert_eq!(status, StatusCode::NOT_FOUND, "{value}");
    assert!(value.to_string().contains("not a database dump"), "{value}");
}

#[tokio::test]
async fn cloud_accounts_and_scripts_stay_in_their_organization() {
    use oxploy_infra::db::entities::{cloud_init_script, cloud_provider_token};
    if skip_without_database().await {
        return;
    }
    let t = tenants().await;
    cloud_provider_token::ActiveModel {
        cloud_provider_token_id: Set("alpha-cloud".to_owned()),
        name: Set("alpha".to_owned()),
        provider: Set("hetzner".to_owned()),
        token: Set("sealed".to_owned()),
        organization_id: Set(t.a.org.clone()),
        created_at: Set(String::new()),
        validated_at: Set(None),
    }
    .insert(&t.state.db)
    .await
    .unwrap();
    cloud_init_script::ActiveModel {
        cloud_init_script_id: Set("alpha-script".to_owned()),
        organization_id: Set(t.a.org.clone()),
        name: Set("alpha".to_owned()),
        script: Set("sealed".to_owned()),
        created_at: Set(String::new()),
    }
    .insert(&t.state.db)
    .await
    .unwrap();

    let token = "/cloud-providers/tokens/alpha-cloud";
    let script = "/cloud-init-scripts/alpha-script";
    for uri in [token, script] {
        for (method, body) in
            [("GET", None), ("PATCH", Some(json!({"name": "taken"}))), ("DELETE", None)]
        {
            let body = body.map(|value| value.to_string());
            let (status, value) =
                call(&t.state, method, uri, Some(&t.b.token), body.as_deref()).await;
            assert_eq!(status, StatusCode::NOT_FOUND, "{method} {uri}: {value}");
        }
    }
    for part in ["validate", "regions", "sizes", "images", "ssh-keys"] {
        let method = if part == "validate" { "POST" } else { "GET" };
        refused(&t.state, method, &format!("{token}/{part}"), &t.b.token, None).await;
    }
    for uri in ["/cloud-providers/tokens", "/cloud-init-scripts"] {
        let theirs = ok(&t.state, "GET", uri, &t.b.token, None).await.to_string();
        assert!(!theirs.contains("alpha"), "{uri}: {theirs}");
        let own = ok(&t.state, "GET", uri, &t.a.token, None).await.to_string();
        assert!(own.contains("alpha"), "{uri}: {own}");
    }
    let order = json!({
        "token_id": "alpha-cloud", "name": "web", "region": "r", "size": "s", "image": "i",
        "ssh_key_id": "k", "organization_id": "default",
    });
    refused(&t.state, "POST", "/cloud-providers/servers", &t.b.token, Some(order)).await;
}

#[tokio::test]
async fn the_placeholder_organization_of_the_admin_pages_is_the_callers_own() {
    if skip_without_database().await {
        return;
    }
    let t = tenants().await;
    let tag = json!({"name": "live", "organization_id": "default"});
    let tag = ok(&t.state, "POST", "/tags", &t.b.token, Some(tag)).await;
    assert_eq!(text(&tag, "organization_id"), t.b.org);
    let store = json!({
        "name": "s3", "access_key": "k", "secret_access_key": "s", "bucket": "b", "region": "r",
        "endpoint": "https://s3.example.com", "organization_id": "default",
    });
    let store = ok(&t.state, "POST", "/destinations", &t.b.token, Some(store)).await;
    assert_eq!(text(&store, "organization_id"), t.b.org);
    let elsewhere = json!({"name": "live", "organization_id": t.a.org});
    refused(&t.state, "POST", "/tags", &t.b.token, Some(elsewhere)).await;
}
