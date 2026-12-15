//! P09 managed DNS verification (S08, S24-S27) against a stand-in
//! Cloudflare: records are made, referenced, updated, followed across
//! an address change and deleted across an address-family change at
//! the fake provider, through the real HTTP surface on real Postgres.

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
use serde_json::{Value, json};

#[derive(Clone, Default)]
struct Fake {
    records: Arc<Mutex<Vec<Value>>>,
    /// When set, the next record listing waits on it (S28 staging).
    hold_list: Arc<Mutex<Option<Arc<tokio::sync::Notify>>>>,
}

fn record_json(id: &str, zone: &str, body: &Value) -> Value {
    json!({
        "id": id,
        "zone_id": zone,
        "type": body.get("type").and_then(Value::as_str).unwrap_or("A"),
        "name": body.get("name").and_then(Value::as_str).unwrap_or(""),
        "content": body.get("content").and_then(Value::as_str).unwrap_or(""),
        "ttl": body.get("ttl").cloned().unwrap_or_else(|| json!(1)),
        "proxied": body.get("proxied").cloned().unwrap_or(json!(false)),
        "comment": body.get("comment").cloned().unwrap_or(Value::Null),
    })
}

async fn zones() -> Json<Value> {
    Json(json!({
        "success": true,
        "result": [
            { "id": "zone1", "name": "example.com", "account": { "id": "acc1", "name": "Acc" } }
        ],
        "result_info": { "page": 1, "per_page": 50, "total_pages": 1 },
    }))
}

async fn list_records(
    Path(zone): Path<String>,
    Query(query): Query<std::collections::HashMap<String, String>>,
    AxumState(fake): AxumState<Fake>,
) -> Json<Value> {
    let hold = { fake.hold_list.lock().unwrap().take() };
    if let Some(hold) = hold {
        hold.notified().await;
    }
    let all = {
        let guard = fake.records.lock().unwrap();
        guard.clone()
    };
    let name = query.get("name").cloned().unwrap_or_default();
    let of_type = query.get("type").cloned();
    let filtered: Vec<Value> = all
        .into_iter()
        .filter(|r| r.get("name").and_then(Value::as_str) == Some(name.as_str()))
        .filter(|r| {
            of_type.as_deref().is_none_or(|t| r.get("type").and_then(Value::as_str) == Some(t))
        })
        .filter(|r| r.get("zone_id").and_then(Value::as_str) == Some(zone.as_str()))
        .collect();
    Json(json!({ "success": true, "result": filtered }))
}

async fn create_record(
    AxumState(fake): AxumState<Fake>,
    Path(zone): Path<String>,
    Json(body): Json<Value>,
) -> Json<Value> {
    let id = format!("rec-{}", fake.records.lock().unwrap().len() + 1);
    let stored = record_json(&id, &zone, &body);
    {
        let mut guard = fake.records.lock().unwrap();
        guard.push(stored.clone());
    }
    Json(json!({ "success": true, "result": stored }))
}

async fn get_record(
    AxumState(fake): AxumState<Fake>,
    Path((zone, id)): Path<(String, String)>,
) -> (StatusCode, Json<Value>) {
    let all = {
        let guard = fake.records.lock().unwrap();
        guard.clone()
    };
    match all.iter().find(|r| r.get("id").and_then(Value::as_str) == Some(id.as_str())) {
        Some(found) if found.get("zone_id").and_then(Value::as_str) == Some(zone.as_str()) => {
            (StatusCode::OK, Json(json!({ "success": true, "result": found })))
        }
        _ => (
            StatusCode::NOT_FOUND,
            Json(json!({ "success": false, "errors": [{ "message": "not found" }] })),
        ),
    }
}

async fn patch_record(
    AxumState(fake): AxumState<Fake>,
    Path((zone, id)): Path<(String, String)>,
    Json(body): Json<Value>,
) -> (StatusCode, Json<Value>) {
    let found = {
        let mut all = fake.records.lock().unwrap();
        all.iter_mut().find(|r| r.get("id").and_then(Value::as_str) == Some(id.as_str())).map(
            |slot| {
                if let Some(v) = body.get("content") {
                    slot["content"] = v.clone();
                }
                if let Some(v) = body.get("comment") {
                    slot["comment"] = v.clone();
                }
                if let Some(v) = body.get("name") {
                    slot["name"] = v.clone();
                }
                if let Some(v) = body.get("ttl") {
                    slot["ttl"] = v.clone();
                }
                if let Some(v) = body.get("proxied") {
                    slot["proxied"] = v.clone();
                }
                slot.clone()
            },
        )
    };
    let _ = &zone;
    found.map_or_else(
        || {
            (
                StatusCode::NOT_FOUND,
                Json(json!({ "success": false, "errors": [{ "message": "not found" }] })),
            )
        },
        |found| (StatusCode::OK, Json(json!({ "success": true, "result": found }))),
    )
}

async fn delete_record(
    AxumState(fake): AxumState<Fake>,
    Path((_zone, id)): Path<(String, String)>,
) -> (StatusCode, Json<Value>) {
    let removed = {
        let mut all = fake.records.lock().unwrap();
        let before = all.len();
        all.retain(|r| r.get("id").and_then(Value::as_str) != Some(id.as_str()));
        all.len() != before
    };
    if !removed {
        return (
            StatusCode::NOT_FOUND,
            Json(json!({ "success": false, "errors": [{ "message": "not found" }] })),
        );
    }
    (StatusCode::OK, Json(json!({ "success": true, "result": { "id": id } })))
}

struct Fixture {
    state: common::AppState,
    token: String,
    org: String,
    app: String,
    fake: Fake,
}

async fn start_fake() -> (String, Fake) {
    let fake = Fake::default();
    let app = Router::new()
        .route("/zones", get(zones))
        .route("/zones/{id}/dns_records", get(list_records).post(create_record))
        .route(
            "/zones/{id}/dns_records/{rid}",
            get(get_record).patch(patch_record).delete(delete_record),
        )
        .with_state(fake.clone());
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move {
        axum::serve(listener, app).await.unwrap();
    });
    (format!("http://{addr}"), fake)
}

async fn fixture() -> Fixture {
    let cast = cast().await;
    let (base, fake) = start_fake().await;
    let mut state = cast.state.clone();
    state.set_dns_api_base(&base);
    // A settings row with a public server address exists after a GET.
    let _ = call(&state, "GET", "/settings", Some(&cast.owner1_token), None).await;
    let (_, patched) = call(
        &state,
        "PATCH",
        "/settings",
        Some(&cast.owner1_token),
        Some(&json!({ "server_ip": "1.2.3.4" }).to_string()),
    )
    .await;
    assert_eq!(patched.get("server_ip").and_then(Value::as_str), Some("1.2.3.4"), "{patched}");
    let (status, provider) = call(
        &state,
        "POST",
        "/dns-providers",
        Some(&cast.owner1_token),
        Some(
            &json!({
                "name": "fake-cf",
                "provider_type": "cloudflare",
                "config": { "dnsApiToken": "test-token" },
                "organization_id": cast.org1,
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
    Fixture { state, token: cast.owner1_token, org: cast.org1, app: cast.app_p1_e1, fake }
}

fn records_at(fake: &Fake, name: &str) -> Vec<Value> {
    let guard = fake.records.lock().unwrap();
    guard.iter().filter(|r| r.get("name").and_then(Value::as_str) == Some(name)).cloned().collect()
}

async fn create_domain(fx: &Fixture, host: &str) -> (StatusCode, Value) {
    call(
        &fx.state,
        "POST",
        "/domains",
        Some(&fx.token),
        Some(
            &json!({
                "host": host,
                "https": false,
                "port": 80,
                "certificate_type": "none",
                "application_id": fx.app,
            })
            .to_string(),
        ),
    )
    .await
}

#[tokio::test]
async fn managed_dns_makes_references_and_releases_records() {
    if common::skip_without_database().await {
        return;
    }
    let fx = fixture().await;
    // A handmade record at the same address is referenced, not replaced.
    fx.fake.records.lock().unwrap().push(json!({
        "id": "rec-hand", "zone_id": "zone1", "type": "A", "name": "hand.example.com",
        "content": "1.2.3.4", "ttl": 1, "proxied": false, "comment": "",
    }));
    let (status, answer) = create_domain(&fx, "hand.example.com").await;
    assert_eq!(status, StatusCode::OK, "{answer}");
    let status_text = answer.pointer("/managed_dns/status").and_then(Value::as_str).unwrap_or("");
    assert!(matches!(status_text, "referenced" | "used" | "adopted"), "{answer}");
    let hand_id = answer.get("id").and_then(Value::as_str).unwrap().to_owned();

    // A new domain under the zone gets its record made with our comment.
    let (status, answer) = create_domain(&fx, "app.example.com").await;
    assert_eq!(status, StatusCode::OK, "{answer}");
    assert_eq!(
        answer.pointer("/managed_dns/status").and_then(Value::as_str),
        Some("created"),
        "{answer}"
    );
    let made = records_at(&fx.fake, "app.example.com");
    assert_eq!(made.len(), 1, "{made:?}");
    assert_eq!(made[0].get("content").and_then(Value::as_str), Some("1.2.3.4"));
    let comment = made[0].get("comment").and_then(Value::as_str).unwrap_or("");
    assert!(comment.starts_with("managed-by: oxploy"), "{comment}");
    let app_domain_id = answer.get("id").and_then(Value::as_str).unwrap().to_owned();

    // Deleting the last domain on the host removes the record Oxploy
    // made, and leaves the handmade one alone.
    let (status, _) =
        call(&fx.state, "DELETE", &format!("/domains/{app_domain_id}"), Some(&fx.token), None)
            .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(records_at(&fx.fake, "app.example.com").len(), 0);
    let (status, _) =
        call(&fx.state, "DELETE", &format!("/domains/{hand_id}"), Some(&fx.token), None).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(records_at(&fx.fake, "hand.example.com").len(), 1);
}

#[tokio::test]
async fn managed_dns_panel_record_follows_the_server_address() {
    if common::skip_without_database().await {
        return;
    }
    let fx = fixture().await;
    // S24: a panel domain given by PATCH /settings gets its record.
    let (status, answer) = call(
        &fx.state,
        "PATCH",
        "/settings",
        Some(&fx.token),
        Some(&json!({ "host": "panel.example.com" }).to_string()),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{answer}");
    assert_eq!(
        answer.pointer("/managed_dns/status").and_then(Value::as_str),
        Some("created"),
        "{answer}"
    );
    assert_eq!(records_at(&fx.fake, "panel.example.com").len(), 1);

    // S25: the record Oxploy made follows a change of the server address.
    let (status, answer) = call(
        &fx.state,
        "PATCH",
        "/settings",
        Some(&fx.token),
        Some(&json!({ "server_ip": "1.2.3.5" }).to_string()),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{answer}");
    assert_eq!(
        answer.pointer("/managed_dns/status").and_then(Value::as_str),
        Some("updated"),
        "{answer}"
    );
    let panel = records_at(&fx.fake, "panel.example.com");
    assert_eq!(panel.len(), 1);
    assert_eq!(panel[0].get("content").and_then(Value::as_str), Some("1.2.3.5"));

    // S27: an address-family change deletes the A and makes an AAAA.
    let (status, answer) = call(
        &fx.state,
        "PATCH",
        "/settings",
        Some(&fx.token),
        Some(&json!({ "server_ip": "2606:4700:4700::1111" }).to_string()),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{answer}");
    assert_eq!(
        answer.pointer("/managed_dns/status").and_then(Value::as_str),
        Some("created"),
        "{answer}"
    );
    let panel = records_at(&fx.fake, "panel.example.com");
    assert_eq!(panel.len(), 1, "{panel:?}");
    assert_eq!(panel[0].get("type").and_then(Value::as_str), Some("AAAA"));
    assert_eq!(panel[0].get("content").and_then(Value::as_str), Some("2606:4700:4700::1111"));
}

#[tokio::test]
async fn managed_dns_saved_domains_follow_the_server_address() {
    if common::skip_without_database().await {
        return;
    }
    let fx = fixture().await;
    for host in ["one.example.com", "two.example.com"] {
        let (status, answer) = create_domain(&fx, host).await;
        assert_eq!(status, StatusCode::OK, "{answer}");
    }
    // S26: both records follow a change of the server address with no
    // request naming either domain.
    let (status, answer) = call(
        &fx.state,
        "POST",
        "/settings/server-ip",
        Some(&fx.token),
        Some(&json!({ "server_ip": "1.2.3.9" }).to_string()),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{answer}");
    for host in ["one.example.com", "two.example.com"] {
        let got = records_at(&fx.fake, host);
        assert_eq!(got.len(), 1, "{host}: {got:?}");
        assert_eq!(got[0].get("content").and_then(Value::as_str), Some("1.2.3.9"), "{host}");
    }
}

#[tokio::test]
async fn managed_dns_records_follow_an_applications_move() {
    if common::skip_without_database().await {
        return;
    }
    let fx = fixture().await;
    let (status, answer) = create_domain(&fx, "moved.example.com").await;
    assert_eq!(status, StatusCode::OK, "{answer}");
    assert_eq!(records_at(&fx.fake, "moved.example.com").len(), 1);

    // Another server, at a different public address.
    let db = &fx.state.db;
    let other = oxploy_infra::db::services::core::create_server(
        db,
        "other-server".into(),
        "1.2.3.20".into(),
        22,
        "root".into(),
        "other-server".into(),
        fx.org.clone(),
    )
    .await
    .unwrap();
    let (status, answer) = call(
        &fx.state,
        "PATCH",
        &format!("/applications/{}", fx.app),
        Some(&fx.token),
        Some(&json!({ "server_id": other.server_id }).to_string()),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{answer}");
    let got = records_at(&fx.fake, "moved.example.com");
    assert_eq!(got.len(), 1, "{got:?}");
    assert_eq!(got[0].get("content").and_then(Value::as_str), Some("1.2.3.20"), "{got:?}");
}

#[tokio::test]
async fn dns_check_warning_on_domain_create() {
    if common::skip_without_database().await {
        return;
    }
    let fx = fixture().await;
    // A host that does not resolve to this server (1.2.3.4, set by the
    // fixture) warns in the create answer and never blocks the row.
    let (status, answer) = call(
        &fx.state,
        "POST",
        "/domains",
        Some(&fx.token),
        Some(
            &json!({
                "host": "missing.example.invalid",
                "https": true,
                "port": 443,
                "certificate_type": "letsencrypt",
                "application_id": fx.app,
            })
            .to_string(),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{answer}");
    let warning = answer.pointer("/dns_check/warning").and_then(Value::as_str).unwrap_or("");
    assert!(!warning.is_empty(), "{answer}");
    assert!(warning.contains("missing.example.invalid"), "{warning}");
}

#[tokio::test]
async fn managed_dns_a_pass_begun_for_a_stale_address_never_puts_the_record_back() {
    if common::skip_without_database().await {
        return;
    }
    let fx = fixture().await;
    // The panel record Oxploy made at the fixture address.
    let (status, answer) = call(
        &fx.state,
        "PATCH",
        "/settings",
        Some(&fx.token),
        Some(&json!({ "host": "panel.example.com" }).to_string()),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{answer}");
    assert_eq!(records_at(&fx.fake, "panel.example.com").len(), 1);

    // The next listing holds: a pass begun for 1.2.3.20 waits inside
    // it, holding the host lock, while the address moves on to .30.
    let hold = Arc::new(tokio::sync::Notify::new());
    *fx.fake.hold_list.lock().unwrap() = Some(hold.clone());
    let state1 = fx.state.clone();
    let token1 = fx.token.clone();
    let first = tokio::spawn(async move {
        call(
            &state1,
            "PATCH",
            "/settings",
            Some(&token1),
            Some(&json!({ "server_ip": "1.2.3.20" }).to_string()),
        )
        .await
    });
    tokio::time::sleep(std::time::Duration::from_secs(2)).await;
    let state2 = fx.state.clone();
    let token2 = fx.token.clone();
    let second = tokio::spawn(async move {
        call(
            &state2,
            "PATCH",
            "/settings",
            Some(&token2),
            Some(&json!({ "server_ip": "1.2.3.30" }).to_string()),
        )
        .await
    });
    tokio::time::sleep(std::time::Duration::from_secs(2)).await;
    hold.notify_one();
    let (first, second) = tokio::join!(first, second);
    let (_, first_answer) = first.expect("first pass task");
    let (_, second_answer) = second.expect("second pass task");
    assert_eq!(
        first_answer.pointer("/managed_dns/status").and_then(Value::as_str),
        Some("updated"),
        "{first_answer}"
    );
    assert_eq!(
        second_answer.pointer("/managed_dns/status").and_then(Value::as_str),
        Some("updated"),
        "{second_answer}"
    );
    // The record ends at the address the server has now, never back
    // at the one the first pass began with.
    let got = records_at(&fx.fake, "panel.example.com");
    assert_eq!(got.len(), 1, "{got:?}");
    assert_eq!(got[0].get("content").and_then(Value::as_str), Some("1.2.3.30"), "{got:?}");
}

#[tokio::test]
async fn domain_connect_url_is_signed_for_the_zone() {
    use base64::Engine as _;

    if common::skip_without_database().await {
        return;
    }
    let mut fx = fixture().await;
    let (status, created) = create_domain(&fx, "app.example.com").await;
    assert_eq!(status, StatusCode::OK, "{created}");
    let domain_id = created.get("id").and_then(Value::as_str).unwrap().to_owned();

    // A throwaway RSA key, generated here and set on this state, the way
    // `OXPLOY_DOMAIN_CONNECT_*` sets it for a whole process at startup.
    let dir = tempfile::tempdir().unwrap();
    let key_path = dir.path().join("dc.pem");
    let generated = std::process::Command::new("openssl")
        .args(["genrsa", "-out"])
        .arg(&key_path)
        .arg("2048")
        .output()
        .unwrap();
    assert!(generated.status.success(), "openssl genrsa failed");
    let pem = std::fs::read_to_string(&key_path).unwrap();
    fx.state.set_domain_connect("dc-provider.example.com", &pem);
    let (status, answer) = call(
        &fx.state,
        "GET",
        &format!("/domains/{domain_id}/domain-connect"),
        Some(&fx.token),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{answer}");
    assert_eq!(answer.get("available").and_then(Value::as_bool), Some(true), "{answer}");
    let url = answer.get("url").and_then(Value::as_str).unwrap_or_default();
    assert!(
        url.contains("/services/hosting/apply?domain=example.com&host=app&ip=1.2.3.4&"),
        "{url}"
    );
    assert!(url.contains("&key=_dcpubkeyv1&"), "{url}");
    let decoded = url::form_urlencoded::parse(url.split('?').nth(1).unwrap_or_default().as_bytes())
        .find(|(k, _)| k == "sig")
        .map(|(_, v)| v.into_owned())
        .unwrap();
    let sig = base64::engine::general_purpose::STANDARD.decode(&decoded).unwrap();
    let sig_path = dir.path().join("sig.bin");
    std::fs::write(&sig_path, &sig).unwrap();
    let pub_path = dir.path().join("pub.pem");
    let pub_out = std::process::Command::new("openssl")
        .args(["rsa", "-in"])
        .arg(&key_path)
        .args(["-pubout", "-out"])
        .arg(&pub_path)
        .output()
        .unwrap();
    assert!(pub_out.status.success(), "openssl rsa -pubout failed");
    let data_path = dir.path().join("data.txt");
    std::fs::write(&data_path, "domain=example.com&host=app&ip=1.2.3.4").unwrap();
    let verified = std::process::Command::new("openssl")
        .args(["dgst", "-sha256", "-verify"])
        .arg(&pub_path)
        .arg("-signature")
        .arg(&sig_path)
        .arg(&data_path)
        .output()
        .unwrap();
    assert!(
        verified.status.success(),
        "signature did not verify: {}",
        String::from_utf8_lossy(&verified.stdout)
    );
}
