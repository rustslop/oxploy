#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

mod common;

use common::skip_without_database;
use common::tenants::{Estate, Tenants, tenants};
use common::{StatusCode, add_member_scoped, add_session_with_org, add_user, call, expect};
use serde_json::{Value, json};

type Probe = (&'static str, String, Option<Value>);

fn get(uri: String) -> Probe {
    ("GET", uri, None)
}

fn post(uri: String, body: Value) -> Probe {
    ("POST", uri, Some(body))
}

fn patch(uri: String, body: Value) -> Probe {
    ("PATCH", uri, Some(body))
}

fn delete(uri: String) -> Probe {
    ("DELETE", uri, None)
}

async fn refused(t: &Tenants, token: &str, probes: Vec<Probe>) {
    let mut wrong = Vec::new();
    for (method, uri, body) in probes {
        let body = body.map(|body| body.to_string());
        let (status, value) = call(&t.state, method, &uri, Some(token), body.as_deref()).await;
        if status != StatusCode::NOT_FOUND {
            wrong.push(format!("{method} {uri}: {status} {value}"));
        }
    }
    assert!(wrong.is_empty(), "answered for another tenant:\n{}", wrong.join("\n"));
}

fn database_probes(b: &Estate) -> Vec<Probe> {
    let mut probes = Vec::new();
    for (slug, id) in b.databases() {
        let one = format!("/{slug}/{id}");
        probes.push(get(one.clone()));
        probes.push(delete(one.clone()));
        for action in ["deploy", "deploy-with-logs", "stop", "start", "rebuild", "reload"] {
            probes.push(post(format!("{one}/{action}"), json!({})));
        }
        probes.extend([
            post(format!("{one}/change-status"), json!({"application_status": "idle"})),
            post(format!("{one}/change-password"), json!({"new_password": "another-password-1"})),
            post(format!("{one}/save-environment"), json!({"env": "A=1"})),
            post(format!("{one}/save-connection"), json!({})),
            post(format!("{one}/update"), json!({})),
            post(format!("{one}/clone"), json!({})),
            post(format!("{one}/move-server"), json!({})),
            get(format!("{one}/stats")),
            get(format!("{one}/logs")),
            get(format!("{one}/connection")),
        ]);
    }
    let pg = format!("/postgres/{}", b.postgres);
    probes.extend([
        get(format!("{pg}/databases")),
        post(format!("{pg}/databases"), json!({"name": "made"})),
        post(format!("{pg}/databases/app/drop"), json!({"confirm_drop": true})),
        get(format!("{pg}/users")),
        post(format!("{pg}/users"), json!({"username": "made", "password": "a-password-1"})),
        post(
            format!("{pg}/users/made/privileges"),
            json!({"database": "app", "privileges": ["read"]}),
        ),
        post(format!("{pg}/users/made/drop"), json!({"confirm_drop": true})),
        get(format!("{pg}/query-stats")),
        get(format!("{pg}/browser/schemas")),
        get(format!("{pg}/browser/table?schema=public&table=t")),
        get(format!("{pg}/browser/rows?schema=public&table=t")),
        post(format!("{pg}/browser/query"), json!({"sql": "select 1"})),
        get(format!("{pg}/browser/query-log")),
        get(format!("/mongo/{}/mongo/collections", b.mongo)),
        get(format!("/mongo/{}/mongo/documents?database=app&collection=c", b.mongo)),
        post(format!("/mongo/{}/mongo/run", b.mongo), json!({"script": "db.stats()"})),
        get(format!("/redis/{}/redis/keys", b.redis)),
        get(format!("/redis/{}/redis/keys/k", b.redis)),
        post(format!("/redis/{}/redis/run", b.redis), json!({"command": "PING"})),
    ]);
    probes
}

fn backup_probes(b: &Estate) -> Vec<Probe> {
    let one = format!("/backups/{}", b.backup);
    let mut probes = vec![
        get(one.clone()),
        patch(one.clone(), json!({"enabled": false})),
        delete(one.clone()),
        post(format!("{one}/restore"), json!({})),
        post(format!("{one}/restore/compose"), json!({"volume_name": "v"})),
        post(format!("{one}/restore/webserver"), json!({})),
        post(format!("{one}/restore-with-logs"), json!({})),
        post(format!("{one}/restore/clickhouse"), json!({})),
        post(format!("{one}/restore/sqlite"), json!({})),
        get(format!("{one}/files")),
        get(format!("{one}/download-url")),
        get(format!("{one}/restore-plan")),
        get(format!("{one}/executions")),
    ];
    for kind in [
        "postgres",
        "mysql",
        "mariadb",
        "mongo",
        "libsql",
        "clickhouse",
        "postgis",
        "timescaledb",
        "sqlite",
        "compose",
        "service-database",
        "webserver",
    ] {
        probes.push(post(format!("{one}/manual/{kind}"), json!({})));
    }
    let volume = format!("/volume-backups/{}", b.volume_backup);
    probes.extend([
        get(volume.clone()),
        patch(volume.clone(), json!({"enabled": false})),
        delete(volume.clone()),
        post(format!("{volume}/run"), json!({})),
        post(format!("{volume}/restore-with-logs"), json!({})),
        get(format!("{volume}/executions")),
        get(format!("/volume-backups?application_id={}", b.application)),
        get(format!("/volume-backups?compose_id={}", b.compose)),
    ]);
    let destination = format!("/destinations/{}", b.destination);
    probes.extend([
        get(destination.clone()),
        patch(destination.clone(), json!({"name": "taken"})),
        delete(destination.clone()),
        post(format!("{destination}/test"), json!({})),
        post(
            "/destinations".to_owned(),
            json!({
                "name": "planted", "access_key": "k", "secret_access_key": "s", "bucket": "b",
                "region": "us-east-1", "endpoint": "http://127.0.0.1:1", "organization_id": b.org,
            }),
        ),
    ]);
    probes
}

fn project_probes(b: &Estate) -> Vec<Probe> {
    let project = format!("/projects/{}", b.project);
    let environment = format!("/environments/{}", b.environment);
    vec![
        get(project.clone()),
        patch(project.clone(), json!({"name": "taken"})),
        delete(project.clone()),
        post(format!("{project}/duplicate"), json!({"name": "copied"})),
        get(format!("{project}/home-stats")),
        post("/projects".to_owned(), json!({"name": "planted", "organization_id": b.org})),
        get(format!("{project}/environments")),
        post(format!("{project}/environments"), json!({"name": "planted"})),
        post(format!("{environment}/duplicate"), json!({"name": "copied"})),
        patch(environment.clone(), json!({"name": "taken"})),
        delete(environment),
        get(format!("/tags/{}", b.tag_id)),
        patch(format!("/tags/{}", b.tag_id), json!({"name": "taken"})),
        delete(format!("/tags/{}", b.tag_id)),
        post(format!("/tags/{}/assign", b.tag_id), json!({"project_id": b.project})),
        post(format!("/tags/{}/unassign", b.tag_id), json!({"project_id": b.project})),
        post(format!("/tags/{}/bulk-assign", b.tag_id), json!({"project_ids": [b.project]})),
        post("/tags".to_owned(), json!({"name": "planted", "organization_id": b.org})),
    ]
}

fn run_probes(b: &Estate) -> Vec<Probe> {
    let deployment = format!("/deployments/{}", b.deployment);
    let rollback = format!("/rollbacks/{}", b.rollback);
    let schedule = format!("/schedules/{}", b.schedule);
    let transfer = format!("/transfers/{}", b.transfer);
    vec![
        get(deployment.clone()),
        get(format!("{deployment}/logs")),
        post(format!("{deployment}/kill"), json!({})),
        delete(deployment),
        get(format!("/deployments/application/{}", b.application)),
        get(format!("/deployments/compose/{}", b.compose)),
        get(format!("/deployments/server/{}", b.server)),
        get(rollback.clone()),
        post(format!("{rollback}/restore"), json!({})),
        delete(rollback),
        post("/rollbacks".to_owned(), json!({"deployment_id": b.deployment})),
        get(schedule.clone()),
        patch(schedule.clone(), json!({"name": "taken"})),
        get(format!("{schedule}/executions")),
        post(format!("{schedule}/run"), json!({})),
        delete(schedule),
        get(transfer.clone()),
        get(format!("{transfer}/logs")),
        post(format!("{transfer}/resume"), json!({})),
        post(format!("{transfer}/cancel"), json!({})),
        post(format!("/applications/{}/clone", b.application), json!({})),
        post(format!("/compose/{}/clone", b.compose), json!({})),
        post(format!("/applications/{}/move-server", b.application), json!({})),
        post(format!("/compose/{}/move-server", b.compose), json!({})),
        post(format!("/compose/{}/move-stateless", b.compose), json!({})),
        post(
            "/transfers/clone".to_owned(),
            json!({"resource_type": "application", "resource_id": b.application}),
        ),
        post(
            "/transfers/move".to_owned(),
            json!({"resource_type": "application", "resource_id": b.application}),
        ),
    ]
}

fn edge_probes(b: &Estate) -> Vec<Probe> {
    let app = &b.application;
    let mount = format!("/mounts/{}", b.mount);
    let port = format!("/ports/{}", b.port);
    let redirect = format!("/redirects/{}", b.redirect);
    let security = format!("/security/{}", b.security);
    let domain = format!("/domains/{}", b.domain);
    let preview = format!("/preview-deployments/{}", b.preview);
    vec![
        get(mount.clone()),
        patch(mount.clone(), json!({"mount_path": "/taken"})),
        delete(mount),
        get(format!("/mounts/application/{app}/named")),
        get(format!("/mounts/service/application/{app}")),
        post("/mounts/bulk-delete".to_owned(), json!({"ids": [b.mount]})),
        get(port.clone()),
        patch(port.clone(), json!({"target_port": 81})),
        delete(port),
        post(
            "/ports".to_owned(),
            json!({"published_port": 8200, "target_port": 80, "application_id": app}),
        ),
        get(redirect.clone()),
        patch(redirect.clone(), json!({"replacement": "/taken"})),
        delete(redirect.clone()),
        post(format!("{redirect}/generate-config"), json!({})),
        post(
            "/redirects".to_owned(),
            json!({"regex": "^/x", "replacement": "/", "application_id": app}),
        ),
        get(security.clone()),
        patch(security.clone(), json!({"username": "taken"})),
        delete(security.clone()),
        post(format!("{security}/generate-config"), json!({})),
        post(
            "/security".to_owned(),
            json!({"username": "planted", "password": "a-password-1", "application_id": app}),
        ),
        get(domain.clone()),
        patch(domain.clone(), json!({"host": "taken.example.com"})),
        post(format!("{domain}/toggle"), json!({"enabled": false})),
        post(format!("{domain}/primary"), json!({})),
        delete(format!("{domain}/primary")),
        delete(domain),
        post("/domains".to_owned(), json!({"host": "planted.example.com", "application_id": app})),
        get(preview.clone()),
        delete(preview),
        post(
            "/preview-deployments".to_owned(),
            json!({
                "branch": "b", "pull_request_id": "9", "pull_request_number": "9",
                "pull_request_url": "https://example.com/9", "pull_request_title": "t",
                "pull_request_comment_id": "9", "app_name": "planted", "application_id": app,
            }),
        ),
        post(
            format!("/applications/{app}/preview-deploy"),
            json!({"branch": "b", "commit_sha": "0123456789012345678901234567890123456789",
                "pull_request_number": 9}),
        ),
        post(format!("/applications/{app}/preview-deploy/{}/redeploy", b.preview), json!({})),
        delete(format!("/applications/{app}/preview-deploy/{}", b.preview)),
    ]
}

fn patch_probes(b: &Estate) -> Vec<Probe> {
    let one = format!("/patches/{}", b.patch);
    let file = json!({"file_path": "a.txt", "content": "x"});
    let mut probes = vec![
        get(one.clone()),
        patch(one.clone(), json!({"content": "x"})),
        post(format!("{one}/apply"), json!({})),
        post(format!("{one}/toggle"), json!({"enabled": false})),
        delete(one),
        post(
            "/patches".to_owned(),
            json!({"patch_type": "create", "file_path": "a.txt", "content": "x",
                "application_id": b.application}),
        ),
    ];
    for root in [
        format!("/applications/{}", b.application),
        format!("/compose/{}", b.compose),
        format!("/patches/{}", b.patch),
    ] {
        let base = if root.starts_with("/patches") { root } else { format!("{root}/patches") };
        probes.extend([
            post(format!("{base}/ensure-repo"), json!({})),
            get(format!("{base}/repo-directories")),
            get(format!("{base}/repo-file?path=a.txt")),
            post(format!("{base}/save-file"), file.clone()),
            post(format!("{base}/mark-deletion"), json!({"file_path": "a.txt"})),
        ]);
    }
    probes.push(get(format!("/applications/{}/patches", b.application)));
    probes.push(get(format!("/compose/{}/patches", b.compose)));
    probes
}

fn variable_probes(b: &Estate) -> Vec<Probe> {
    let mut probes = Vec::new();
    for root in [
        format!("/applications/{}", b.application),
        format!("/compose/{}", b.compose),
        format!("/servers/{}", b.server),
        format!("/organizations/{}", b.org),
    ] {
        let base = format!("{root}/env-vars");
        probes.extend([
            get(base.clone()),
            post(base.clone(), json!({"key": "PLANTED", "value": "1"})),
            patch(format!("{base}/{}", b.variable), json!({"value": "1"})),
            delete(format!("{base}/{}?confirm=true", b.variable)),
            post(format!("{base}/bulk"), json!({"variables": [{"key": "PLANTED", "value": "1"}]})),
            post(format!("{base}/import"), json!({"env": "PLANTED=1"})),
            get(format!("{base}/export")),
        ]);
    }
    probes
}

fn borrowing_probes(a: &Estate, b: &Estate) -> Vec<Probe> {
    let own_backup = |service_id: &str, destination: &str| {
        post(
            "/backups".to_owned(),
            json!({"service_type": "postgres", "service_id": service_id,
                "destination_id": destination, "schedule": "0 3 * * *", "database": "app"}),
        )
    };
    let volume_backup = |service: &str, destination: &str| {
        post(
            "/volume-backups".to_owned(),
            json!({"name": "planted", "volume_name": "v", "prefix": "p",
                "service_type": "application", "app_name": format!("{}-app", a.tag),
                "cron_expression": "0 3 * * *", "destination_id": destination,
                "application_id": service}),
        )
    };
    vec![
        own_backup(&b.postgres, &a.destination),
        own_backup(&a.postgres, &b.destination),
        patch(format!("/backups/{}", a.backup), json!({"destination_id": b.destination})),
        patch(format!("/backups/{}", a.backup), json!({"replica_destination_id": b.destination})),
        volume_backup(&b.application, &a.destination),
        volume_backup(&a.application, &b.destination),
        patch(
            format!("/volume-backups/{}", a.volume_backup),
            json!({"destination_id": b.destination}),
        ),
        post(
            format!("/postgres/{}/import", a.postgres),
            json!({"destination_id": b.destination, "s3_key": "x"}),
        ),
        post(
            format!("/compose/{}/databases/db/backup", a.compose),
            json!({"destination_id": b.destination}),
        ),
        post(
            "/postgres".to_owned(),
            json!({"name": "planted", "app_name": "planted", "database_password": "a-password-1",
                "environment_id": b.environment, "database_name": "app",
                "database_user": "app"}),
        ),
        post(
            format!("/postgres/{}/move", a.postgres),
            json!({"target_environment_id": b.environment}),
        ),
        post(
            format!("/applications/{}/clone", a.application),
            json!({"target_environment_id": b.environment}),
        ),
        post(
            format!("/applications/{}/clone", a.application),
            json!({"target_server_id": b.server}),
        ),
        post(
            format!("/applications/{}/move-server", a.application),
            json!({"target_server_id": b.server}),
        ),
        post(
            "/database-clusters".to_owned(),
            json!({"name": "planted", "postgres_id": b.postgres,
                "primary_database_id": b.postgres, "replica_database_ids": []}),
        ),
        post(
            "/schedules".to_owned(),
            json!({"name": "planted", "cron_expression": "0 3 * * *", "command": "true",
                "schedule_type": "application", "service_id": b.application}),
        ),
        post(
            "/mounts".to_owned(),
            json!({"mount_type": "volume", "service_type": "application", "mount_path": "/x",
                "volume_name": "v", "application_id": b.application}),
        ),
        post(format!("/tags/{}/assign", a.tag_id), json!({"project_id": b.project})),
    ]
}

#[tokio::test]
async fn another_tenants_ids_are_not_found_on_any_route() {
    if skip_without_database().await {
        return;
    }
    let t = tenants().await;
    let b = &t.b;
    let cluster = format!("/database-clusters/{}", b.cluster);
    let mut probes = vec![
        get(cluster.clone()),
        post(
            format!("{cluster}/replication/setup"),
            json!({"replica_database_id": b.postgres, "confirm": true}),
        ),
        post(format!("{cluster}/failover"), json!({"confirm": true})),
        post(format!("{cluster}/failover/auto-check"), json!({})),
        delete(format!("{cluster}?confirm=true")),
        get(format!("/compose/{}/databases", b.compose)),
    ];
    probes.extend(database_probes(b));
    probes.extend(backup_probes(b));
    probes.extend(project_probes(b));
    probes.extend(run_probes(b));
    probes.extend(edge_probes(b));
    probes.extend(patch_probes(b));
    probes.extend(variable_probes(b));
    probes.extend(borrowing_probes(&t.a, b));
    refused(&t, &t.a.token, probes).await;
}

async fn lists_without(t: &Tenants, token: &str, hidden: &Estate) {
    let mut uris: Vec<String> = [
        "/backups",
        "/volume-backups",
        "/destinations",
        "/environments/search?q=tenant",
        "/projects",
        "/projects/search?q=tenant",
        "/projects/all-for-permissions",
        "/deployments",
        "/deployments/centralized",
        "/deployments/queue",
        "/deployments/type/application",
        "/rollbacks",
        "/schedules",
        "/mounts",
        "/ports",
        "/redirects",
        "/security",
        "/domains",
        "/preview-deployments",
        "/patches",
        "/transfers",
        "/tags",
        "/resources",
        "/search?q=tenant",
    ]
    .map(str::to_owned)
    .to_vec();
    for (slug, _) in hidden.databases() {
        uris.push(format!("/{slug}"));
        uris.push(format!("/{slug}/search"));
    }
    let mut wrong = Vec::new();
    for uri in uris {
        let (status, value) = call(&t.state, "GET", &uri, Some(token), None).await;
        let text = value.to_string();
        let seen: Vec<&str> =
            hidden.markers().into_iter().filter(|marker| text.contains(marker)).collect();
        if status != StatusCode::OK || !seen.is_empty() {
            wrong.push(format!("GET {uri}: {status} shows {seen:?}"));
        }
    }
    assert!(wrong.is_empty(), "lists:\n{}", wrong.join("\n"));
}

#[tokio::test]
async fn another_tenants_rows_are_in_no_list() {
    if skip_without_database().await {
        return;
    }
    let t = tenants().await;
    lists_without(&t, &t.a.token, &t.b).await;
    for uri in ["/backups", "/destinations", "/projects", "/schedules", "/ports", "/tags"] {
        let own = expect(&t.state, "GET", uri, &t.a.token, None, StatusCode::OK).await;
        assert!(
            own.to_string().contains(&t.a.tag) || own.to_string().contains(&t.a.application),
            "{uri}: {own}"
        );
    }
}

#[tokio::test]
async fn a_member_scoped_to_no_project_sees_and_reaches_nothing() {
    if skip_without_database().await {
        return;
    }
    let t = tenants().await;
    let user = ulid::Ulid::new().to_string();
    add_user(&t.state.db, &user, "scoped@tenants.test", "user").await;
    add_member_scoped(
        &t.state.db,
        &t.a.org,
        &user,
        "member",
        Some(Vec::new()),
        Some(Vec::new()),
        None,
    )
    .await;
    add_session_with_org(&t.state.db, &user, "scoped-token", Some(&t.a.org)).await;
    let a = &t.a;
    refused(
        &t,
        "scoped-token",
        vec![
            get(format!("/postgres/{}", a.postgres)),
            get(format!("/projects/{}", a.project)),
            get(format!("/backups/{}", a.backup)),
            get(format!("/deployments/{}", a.deployment)),
            get(format!("/schedules/{}", a.schedule)),
            get(format!("/mounts/{}", a.mount)),
            get(format!("/domains/{}", a.domain)),
            get(format!("/patches/{}", a.patch)),
            get(format!("/transfers/{}", a.transfer)),
        ],
    )
    .await;
    for uri in
        ["/postgres", "/backups", "/deployments", "/schedules", "/ports", "/domains", "/patches"]
    {
        let listed = expect(&t.state, "GET", uri, "scoped-token", None, StatusCode::OK).await;
        assert!(!listed.to_string().contains(&a.application), "{uri}: {listed}");
        assert!(!listed.to_string().contains(&a.postgres), "{uri}: {listed}");
    }
}

#[tokio::test]
async fn a_masked_value_sent_back_keeps_the_stored_one() {
    if skip_without_database().await {
        return;
    }
    let t = tenants().await;
    let token = &t.a.token;
    let base = format!("/applications/{}/env-vars", t.a.application);
    let create = json!({"key": "SECRET", "value": "hunter2"}).to_string();
    let made = expect(&t.state, "POST", &base, token, Some(&create), StatusCode::CREATED).await;
    let exported = || async {
        let uri = format!("{base}/export");
        expect(&t.state, "GET", &uri, token, None, StatusCode::OK).await.to_string()
    };
    assert!(exported().await.contains("hunter2"), "{made}");

    let writes: [(&str, String, Value); 4] = [
        ("POST", format!("{base}/import"), json!({"env": "SECRET=********\nOTHER=1"})),
        (
            "POST",
            format!("{base}/bulk"),
            json!({"variables": [{"key": "SECRET", "value": "********"}]}),
        ),
        (
            "POST",
            format!("/applications/{}/save-environment", t.a.application),
            json!({"env_vars": "SECRET=********"}),
        ),
        ("POST", format!("{base}/import"), json!({"env": "SECRET=********"})),
    ];
    for (method, uri, body) in writes {
        let body = body.to_string();
        let (status, value) = call(&t.state, method, &uri, Some(token), Some(&body)).await;
        assert!(status.is_success(), "{uri}: {status} {value}");
        let text = exported().await;
        assert!(text.contains("hunter2") && !text.contains("********"), "after {uri}: {text}");
    }

    let listed = expect(&t.state, "GET", &base, token, None, StatusCode::OK).await;
    let id = listed["variables"]
        .as_array()
        .and_then(|list| list.iter().find(|item| item["key"] == "SECRET"))
        .and_then(|item| item["id"].as_str())
        .unwrap_or_else(|| panic!("no SECRET in {listed}"))
        .to_owned();
    let one = format!("{base}/{id}");
    let masked = json!({"value": "********"}).to_string();
    expect(&t.state, "PATCH", &one, token, Some(&masked), StatusCode::OK).await;
    assert!(exported().await.contains("hunter2"));
}

#[tokio::test]
async fn a_database_extra_variable_sent_as_the_mask_keeps_the_stored_one() {
    if skip_without_database().await {
        return;
    }
    let t = tenants().await;
    let uri = format!("/postgres/{}/save-environment", t.a.postgres);
    let save = |env: &'static str| {
        let (t, uri) = (&t, &uri);
        async move {
            let body = json!({ "env": env }).to_string();
            expect(&t.state, "POST", uri, &t.a.token, Some(&body), StatusCode::OK).await;
            oxploy_infra::db::services::infra::find_postgres_by_id(&t.state.db, &t.a.postgres)
                .await
                .unwrap()
                .unwrap()
                .env
        }
    };
    let stored = save("EXTRA=hunter2").await;
    assert_eq!(save("EXTRA=********").await, stored);
}

#[tokio::test]
async fn a_restore_reads_no_key_outside_the_backup() {
    if skip_without_database().await {
        return;
    }
    let t = tenants().await;
    let one = format!("/backups/{}", t.a.backup);
    let foreign = format!("{}-prefix/{}-postgres/dump.sql.gz", t.b.tag, t.b.tag);
    for action in ["restore", "restore-with-logs"] {
        let body = json!({ "s3_key": foreign }).to_string();
        let uri = format!("{one}/{action}");
        expect(&t.state, "POST", &uri, &t.a.token, Some(&body), StatusCode::BAD_REQUEST).await;
    }
    let plan = format!("{one}/restore-plan?s3_key={foreign}");
    expect(&t.state, "GET", &plan, &t.a.token, None, StatusCode::BAD_REQUEST).await;
    let volume = format!("/volume-backups/{}/restore-with-logs", t.a.volume_backup);
    let body = json!({ "backup_file": foreign }).to_string();
    expect(&t.state, "POST", &volume, &t.a.token, Some(&body), StatusCode::BAD_REQUEST).await;
}

#[tokio::test]
async fn an_environment_name_is_clean_and_unique_in_its_project() {
    if skip_without_database().await {
        return;
    }
    let t = tenants().await;
    let base = format!("/projects/{}/environments", t.a.project);
    let token = &t.a.token;
    let body = |name: &str| json!({ "name": name }).to_string();
    let made =
        expect(&t.state, "POST", &base, token, Some(&body("  Staging  ")), StatusCode::OK).await;
    assert_eq!(made["name"], "Staging");
    expect(&t.state, "POST", &base, token, Some(&body("staging")), StatusCode::CONFLICT).await;
    for name in ["   ", "a\nb", "a\u{202e}b"] {
        let (status, value) = call(&t.state, "POST", &base, Some(token), Some(&body(name))).await;
        assert!(status.is_client_error(), "{name:?}: {status} {value}");
    }
    let first = format!("/environments/{}", t.a.environment);
    expect(&t.state, "PATCH", &first, token, Some(&body("STAGING")), StatusCode::CONFLICT).await;
}
