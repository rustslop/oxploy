//! P09.S30: a tunnel made at Cloudflare from a hostname and a provider
//! token. Against a stand-in Cloudflare, enabling sends the tunnel
//! list/create, its configuration with the ssh ingress, and the
//! proxied CNAME; disabling deletes the record and the tunnel. The
//! connector start itself needs a reachable server, so the enable
//! assertion stops where the connector would start (the calls made
//! before it stand), while disable runs to completion with no token
//! stored (no connector was ever started).

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic, dead_code)]
#[allow(dead_code)]
#[path = "common/mod.rs"]
mod common;

use std::sync::{Arc, Mutex};

use axum::{
    Json, Router,
    extract::{Path, Query, State as AxumState},
    http::StatusCode,
    routing::get,
};
use common::{call, cast};
use sea_orm::{ActiveModelTrait, ColumnTrait, EntityTrait, QueryFilter, Set};
use serde_json::{Value, json};

#[derive(Clone, Default)]
struct Fake {
    /// Every call, as "METHOD path body".
    calls: Arc<Mutex<Vec<String>>>,
    records: Arc<Mutex<Vec<Value>>>,
    refuse_tunnels: Arc<Mutex<bool>>,
}

async fn zones() -> Json<Value> {
    Json(json!({
        "success": true,
        "result": [{ "id": "zone1", "name": "example.com", "account": { "id": "acc1", "name": "Acc" } }],
        "result_info": { "page": 1, "per_page": 50, "total_pages": 1 },
    }))
}

async fn list_tunnels(
    AxumState(fake): AxumState<Fake>,
    Path(account): Path<String>,
    Query(query): Query<std::collections::HashMap<String, String>>,
) -> Json<Value> {
    fake.calls.lock().unwrap().push(format!(
        "GET /accounts/{account}/cfd_tunnel name={}",
        query.get("name").cloned().unwrap_or_default()
    ));
    Json(json!({ "success": true, "result": [] }))
}

async fn create_tunnel(
    AxumState(fake): AxumState<Fake>,
    Path(account): Path<String>,
    Json(body): Json<Value>,
) -> (StatusCode, Json<Value>) {
    fake.calls.lock().unwrap().push(format!("POST /accounts/{account}/cfd_tunnel {body}"));
    if *fake.refuse_tunnels.lock().unwrap() {
        return (
            StatusCode::FORBIDDEN,
            Json(json!({ "success": false, "errors": [{ "message": "Forbidden" }] })),
        );
    }
    (
        StatusCode::OK,
        Json(
            json!({ "success": true, "result": { "id": "tun1", "name": body.get("name").cloned().unwrap_or(Value::Null), "token": "cf-token-123" } }),
        ),
    )
}

async fn tunnel_action(
    AxumState(fake): AxumState<Fake>,
    Path((account, id)): Path<(String, String)>,
    axum::extract::RawQuery(raw): axum::extract::RawQuery,
) -> Json<Value> {
    let _ = raw;
    fake.calls.lock().unwrap().push(format!("GET /accounts/{account}/cfd_tunnel/{id}/token"));
    Json(json!({ "success": true, "result": "cf-token-123" }))
}

async fn put_config(
    AxumState(fake): AxumState<Fake>,
    Path((account, id)): Path<(String, String)>,
    Json(body): Json<Value>,
) -> Json<Value> {
    fake.calls
        .lock()
        .unwrap()
        .push(format!("PUT /accounts/{account}/cfd_tunnel/{id}/configurations {body}"));
    Json(json!({ "success": true, "result": {} }))
}

async fn list_records(
    Path(zone): Path<String>,
    Query(query): Query<std::collections::HashMap<String, String>>,
    AxumState(fake): AxumState<Fake>,
) -> Json<Value> {
    let name = query.get("name").cloned().unwrap_or_default();
    let all = fake.records.lock().unwrap().clone();
    let filtered: Vec<Value> = all
        .into_iter()
        .filter(|r| r.get("name").and_then(Value::as_str) == Some(name.as_str()))
        .filter(|r| r.get("zone_id").and_then(Value::as_str) == Some(zone.as_str()))
        .collect();
    Json(json!({ "success": true, "result": filtered }))
}

async fn create_record(
    AxumState(fake): AxumState<Fake>,
    Path(zone): Path<String>,
    Json(body): Json<Value>,
) -> Json<Value> {
    fake.calls.lock().unwrap().push(format!("POST /zones/{zone}/dns_records {body}"));
    let stored = json!({
        "id": "rec-tun", "zone_id": zone, "type": body.get("type").cloned().unwrap_or_else(|| json!("CNAME")),
        "name": body.get("name").cloned().unwrap_or(Value::Null),
        "content": body.get("content").cloned().unwrap_or(Value::Null),
        "ttl": 1, "proxied": body.get("proxied").cloned().unwrap_or(json!(true)),
        "comment": body.get("comment").cloned().unwrap_or(Value::Null),
    });
    fake.records.lock().unwrap().push(stored.clone());
    Json(json!({ "success": true, "result": stored }))
}

async fn delete_record(
    AxumState(fake): AxumState<Fake>,
    Path((zone, id)): Path<(String, String)>,
) -> Json<Value> {
    fake.calls.lock().unwrap().push(format!("DELETE /zones/{zone}/dns_records/{id}"));
    fake.records
        .lock()
        .unwrap()
        .retain(|r| r.get("id").and_then(Value::as_str) != Some(id.as_str()));
    Json(json!({ "success": true, "result": { "id": id } }))
}

async fn tunnel_delete(
    AxumState(fake): AxumState<Fake>,
    uri: axum::http::Uri,
    Path((account, rest)): Path<(String, String)>,
) -> Json<Value> {
    let _ = (&account, &rest);
    fake.calls.lock().unwrap().push(format!("DELETE {}", uri.path()));
    Json(json!({ "success": true, "result": { "id": rest } }))
}

async fn get_record(
    AxumState(fake): AxumState<Fake>,
    Path((_zone, id)): Path<(String, String)>,
) -> (StatusCode, Json<Value>) {
    let all = fake.records.lock().unwrap().clone();
    all.iter().find(|r| r.get("id").and_then(Value::as_str) == Some(id.as_str())).map_or_else(
        || {
            (
                StatusCode::NOT_FOUND,
                Json(json!({ "success": false, "errors": [{ "message": "not found" }] })),
            )
        },
        |found| (StatusCode::OK, Json(json!({ "success": true, "result": found }))),
    )
}

async fn start_fake() -> (String, Fake) {
    let fake = Fake::default();
    let app = Router::new()
        .route("/zones", get(zones))
        .route("/zones/{id}/dns_records", get(list_records).post(create_record))
        .route(
            "/zones/{id}/dns_records/{rid}",
            axum::routing::get(get_record).delete(delete_record),
        )
        .route("/accounts/{id}/cfd_tunnel", get(list_tunnels).post(create_tunnel))
        .route("/accounts/{id}/cfd_tunnel/{tid}/token", get(tunnel_action))
        .route("/accounts/{id}/cfd_tunnel/{tid}/configurations", axum::routing::put(put_config))
        .route("/accounts/{id}/cfd_tunnel/{tid}", axum::routing::delete(tunnel_delete))
        .route("/accounts/{id}/cfd_tunnel/{tid}/connections", axum::routing::delete(tunnel_delete))
        .with_state(fake.clone());
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move {
        axum::serve(listener, app).await.unwrap();
    });
    (format!("http://{addr}"), fake)
}

struct Fixture {
    state: common::AppState,
    token: String,
    org: String,
    provider: String,
    fake: Fake,
}

async fn fixture() -> Fixture {
    let cast = cast().await;
    let (base, fake) = start_fake().await;
    let mut state = cast.state.clone();
    state.set_dns_api_base(&base);
    let _ = call(&state, "GET", "/settings", Some(&cast.owner1_token), None).await;
    let (status, provider) = call(
        &state,
        "POST",
        "/dns-providers",
        Some(&cast.owner1_token),
        Some(
            &json!({
                "name": "fake-cf", "provider_type": "cloudflare",
                "config": { "dnsApiToken": "test-token" }, "organization_id": cast.org1,
            })
            .to_string(),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{provider}");
    let provider_id = provider.get("id").and_then(Value::as_str).unwrap().to_owned();
    let (status, synced) = call(
        &state,
        "POST",
        &format!("/dns-providers/{provider_id}/sync-zones"),
        Some(&cast.owner1_token),
        Some("{}"),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{synced}");
    Fixture { state, token: cast.owner1_token, org: cast.org1, provider: provider_id, fake }
}

async fn make_server(state: &common::AppState, org: &str, name: &str) -> String {
    let db = &state.db;
    let server = oxploy_infra::db::services::core::create_server(
        db,
        name.into(),
        "203.0.113.7".into(),
        22,
        "root".into(),
        name.into(),
        org.to_owned(),
    )
    .await
    .unwrap();
    server.server_id
}

#[tokio::test]
async fn tunnel_made_at_cloudflare_sends_its_configuration_and_record() {
    if common::skip_without_database().await {
        return;
    }
    let fx = fixture().await;
    let server_id = make_server(&fx.state, &fx.org, "tun-server").await;
    // The connector start needs a reachable server and fails after the
    // Cloudflare calls; what was sent stands.
    let (status, answer) = call(
        &fx.state,
        "POST",
        &format!("/servers/{server_id}/cloudflare-tunnel/enable"),
        Some(&fx.token),
        Some(
            &json!({ "dns_provider_id": fx.provider, "ssh_hostname": "ssh.example.com" })
                .to_string(),
        ),
    )
    .await;
    assert!(status.as_u16() >= 400, "{answer}");
    let calls = fx.fake.calls.lock().unwrap().join("\n");
    assert!(
        calls.contains(&format!("GET /accounts/acc1/cfd_tunnel name=oxploy-{server_id}")),
        "{calls}"
    );
    assert!(calls.contains("POST /accounts/acc1/cfd_tunnel"), "{calls}");
    assert!(calls.contains("PUT /accounts/acc1/cfd_tunnel/tun1/configurations"), "{calls}");
    assert!(calls.contains("ssh://localhost:22"), "{calls}");
    assert!(calls.contains("POST /zones/zone1/dns_records"), "{calls}");
    assert!(
        calls.contains("ssh.example.com") && calls.contains("tun1.cfargotunnel.com"),
        "{calls}"
    );
    assert!(calls.contains("\"proxied\":true"), "{calls}");
}

#[tokio::test]
async fn tunnel_made_refusal_names_the_tunnel_permission() {
    if common::skip_without_database().await {
        return;
    }
    let fx = fixture().await;
    *fx.fake.refuse_tunnels.lock().unwrap() = true;
    let server_id = make_server(&fx.state, &fx.org, "tun-refused").await;
    let (status, answer) = call(
        &fx.state,
        "POST",
        &format!("/servers/{server_id}/cloudflare-tunnel/enable"),
        Some(&fx.token),
        Some(
            &json!({ "dns_provider_id": fx.provider, "ssh_hostname": "ssh.example.com" })
                .to_string(),
        ),
    )
    .await;
    assert!(status.as_u16() >= 400, "{answer}");
    let text = answer.to_string().to_lowercase();
    assert!(
        text.contains("tunnel")
            && (text.contains("permission") || text.contains("403") || text.contains("forbidden")),
        "{answer}"
    );
}

#[tokio::test]
async fn tunnel_made_disable_deletes_record_and_tunnel_and_empties_the_row() {
    if common::skip_without_database().await {
        return;
    }
    let fx = fixture().await;
    let server_id = make_server(&fx.state, &fx.org, "tun-disable").await;
    // Seed the made-tunnel state: row named, record tracked, no token
    // (no connector was ever started against this stand-in).
    {
        let db = &fx.state.db;
        let mut active: oxploy_infra::db::entities::server::ActiveModel =
            oxploy_infra::db::entities::server::Entity::find_by_id(&server_id)
                .one(db)
                .await
                .unwrap()
                .unwrap()
                .into();
        active.cloudflare_tunnel_id = Set(Some("tun1".to_owned()));
        active.cloudflare_tunnel_account_id = Set(Some("acc1".to_owned()));
        active.cloudflare_tunnel_dns_provider_id = Set(Some(fx.provider.clone()));
        active.cloudflare_tunnel_ssh_hostname = Set(Some("ssh.example.com".to_owned()));
        active.update(db).await.unwrap();
        let zone = oxploy_infra::db::entities::dns_provider_zone::Entity::find()
            .filter(
                oxploy_infra::db::entities::dns_provider_zone::Column::ProviderId.eq(&fx.provider),
            )
            .one(db)
            .await
            .unwrap()
            .unwrap();
        oxploy_infra::db::entities::managed_dns_record::ActiveModel {
            record_id: Set("01TESTRECORD0000000000000".to_owned()),
            provider_record_id: Set("rec-tun".to_owned()),
            provider_id: Set(fx.provider.clone()),
            zone_id: Set(zone.zone_id.clone()),
            server_id: Set(Some(server_id.clone())),
            record_type: Set("CNAME".to_owned()),
            name: Set("ssh.example.com".to_owned()),
            content: Set("tun1.cfargotunnel.com".to_owned()),
            owned: Set(true),
            created_at: Set("2026-12-14T00:00:00Z".to_owned()),
        }
        .insert(db)
        .await
        .unwrap();
        fx.fake.records.lock().unwrap().push(json!({
            "id": "rec-tun", "zone_id": "zone1", "type": "CNAME", "name": "ssh.example.com",
            "content": "tun1.cfargotunnel.com", "ttl": 1, "proxied": true, "comment": "managed-by: oxploy 01TESTRECORD0000000000000",
        }));
    }
    let (status, answer) = call(
        &fx.state,
        "POST",
        &format!("/servers/{server_id}/cloudflare-tunnel/disable"),
        Some(&fx.token),
        Some("{}"),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{answer}");
    let calls = fx.fake.calls.lock().unwrap().join("\n");
    assert!(calls.contains("DELETE /zones/zone1/dns_records/rec-tun"), "{calls}");
    assert!(calls.contains("DELETE /accounts/acc1/cfd_tunnel/tun1/connections"), "{calls}");
    assert!(calls.contains("DELETE /accounts/acc1/cfd_tunnel/tun1"), "{calls}");
    let (_, status_body) = call(
        &fx.state,
        "GET",
        &format!("/servers/{server_id}/cloudflare-tunnel"),
        Some(&fx.token),
        None,
    )
    .await;
    assert!(status_body.get("tunnel").is_none_or(Value::is_null), "{status_body}");
    assert_eq!(status_body.get("enabled").and_then(Value::as_bool), Some(false), "{status_body}");
}
