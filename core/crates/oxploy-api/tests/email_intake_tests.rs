#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::significant_drop_tightening
)]
//! SES bounce intake and suppression (SVC-007), tracked links (SVC-009) and
//! foreign DKIM records (DNS-016).

mod common;

use axum::extract::{Path, Query, State};
use axum::routing::{get, patch, post};
use axum::{Json, Router};
use base64::Engine;
use common::*;
use oxploy_infra::db::entities::enums::CertificateType;
use rsa::pkcs8::{EncodePrivateKey, LineEnding};
use rsa::signature::{SignatureEncoding, Signer};
use sea_orm::{ActiveModelTrait as _, Set};
use std::collections::HashMap;
use std::fmt::Write as _;
use std::sync::{Arc, Mutex, OnceLock};

const TOPIC: &str = "arn:aws:sns:us-east-1:123456789012:oxploy";
const CERT_URL: &str = "https://sns.us-east-1.amazonaws.com/cert.pem";

struct Signing {
    key: rsa::RsaPrivateKey,
    certificate: String,
}

fn signing() -> &'static Signing {
    static SIGNING: OnceLock<Signing> = OnceLock::new();
    SIGNING.get_or_init(|| {
        let key = rsa::RsaPrivateKey::new(&mut rsa::rand_core::OsRng, 2048).unwrap();
        let pem = key.to_pkcs8_pem(LineEnding::LF).unwrap();
        let pair = rcgen::KeyPair::from_pem(&pem).unwrap();
        let certificate = rcgen::CertificateParams::new(vec!["sns.test".to_owned()])
            .unwrap()
            .self_signed(&pair)
            .unwrap()
            .pem();
        Signing { key, certificate }
    })
}

fn signed(mut message: Value) -> Value {
    let version = message["SignatureVersion"].as_str().unwrap_or("2").to_owned();
    let text: String = [
        "Message",
        "MessageId",
        "Subject",
        "SubscribeURL",
        "Timestamp",
        "Token",
        "TopicArn",
        "Type",
    ]
    .iter()
    .filter_map(|name| message[name].as_str().map(|v| format!("{name}\n{v}\n")))
    .collect();
    let bytes = if version == "1" {
        rsa::pkcs1v15::SigningKey::<sha1::Sha1>::new(signing().key.clone())
            .sign(text.as_bytes())
            .to_bytes()
    } else {
        rsa::pkcs1v15::SigningKey::<rsa::sha2::Sha256>::new(signing().key.clone())
            .sign(text.as_bytes())
            .to_bytes()
    };
    message["SignatureVersion"] = json!(version);
    message["Signature"] = json!(base64::engine::general_purpose::STANDARD.encode(bytes));
    message
}

fn envelope(kind: &str, id: &str, topic: &str, inner: &Value) -> Value {
    json!({
        "Type": kind, "MessageId": id, "TopicArn": topic, "Message": inner.to_string(),
        "Timestamp": "2026-12-25T00:00:00.000Z", "SigningCertURL": CERT_URL,
    })
}

#[derive(Clone, Default)]
struct Fake {
    fetched: Arc<Mutex<Vec<String>>>,
    sent: Arc<Mutex<Vec<Value>>>,
    records: Arc<Mutex<Vec<Value>>>,
}

async fn start_fake() -> (String, Fake) {
    let fake = Fake::default();
    let app = Router::new()
        .route(
            "/cert.pem",
            get(|State(f): State<Fake>| async move {
                f.fetched.lock().unwrap().push("cert".to_owned());
                signing().certificate.clone()
            }),
        )
        .route(
            "/confirm",
            get(|State(f): State<Fake>| async move {
                f.fetched.lock().unwrap().push("confirm".to_owned());
                "ok"
            }),
        )
        .route(
            "/v2/email/outbound-emails",
            post(|State(f): State<Fake>, Json(body): Json<Value>| async move {
                let mut sent = f.sent.lock().unwrap();
                sent.push(body);
                Json(json!({"MessageId": format!("ses-{}", sent.len())}))
            }),
        )
        .route(
            "/zones",
            get(|| async {
                Json(json!({"success": true,
                    "result": [{"id": "zone1", "name": "example.com", "account": {"id": "a", "name": "A"}}],
                    "result_info": {"page": 1, "per_page": 50, "total_pages": 1}}))
            }),
        )
        .route("/zones/{zone}/dns_records", get(list_records).post(create_record))
        .route("/zones/{zone}/dns_records/{record}", patch(patch_record))
        .with_state(fake.clone());
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    tokio::spawn(async move {
        axum::serve(listener, app).await.unwrap();
    });
    (base, fake)
}

async fn list_records(
    State(f): State<Fake>,
    Query(q): Query<HashMap<String, String>>,
) -> Json<Value> {
    let found: Vec<Value> = f
        .records
        .lock()
        .unwrap()
        .iter()
        .filter(|r| r["name"].as_str() == q.get("name").map(String::as_str))
        .cloned()
        .collect();
    Json(json!({"success": true, "result": found}))
}

async fn create_record(State(f): State<Fake>, Json(mut body): Json<Value>) -> Json<Value> {
    let mut records = f.records.lock().unwrap();
    body["id"] = json!(format!("rec-{}", records.len() + 1));
    records.push(body.clone());
    Json(json!({"success": true, "result": body}))
}

async fn patch_record(
    State(f): State<Fake>,
    Path((_, id)): Path<(String, String)>,
    Json(body): Json<Value>,
) -> Json<Value> {
    let mut records = f.records.lock().unwrap();
    let record = records.iter_mut().find(|r| r["id"].as_str() == Some(&id)).unwrap();
    record["content"] = body["content"].clone();
    record["comment"] = body["comment"].clone();
    Json(json!({"success": true, "result": record}))
}

struct Fixture {
    cast: Cast,
    fake: Fake,
    services: String,
}

impl Fixture {
    async fn new() -> Self {
        let mut cast = cast().await;
        let (base, fake) = start_fake().await;
        cast.state.encryption_key = Some(Arc::new(vec![7_u8; 32]));
        cast.state.set_ses_api_base(&base);
        cast.state.set_sns_api_base(&base);
        cast.state.set_dns_api_base(&base);
        let services = format!("/projects/{}/services", cast.p1);
        let fixture = Self { cast, fake, services };
        fixture
            .settings(json!({
                "enabled": true, "email_enabled": true, "email_provider": "ses",
                "ses_access_key_id": "AKIDTEST", "ses_secret_key": "test-only",
                "from_email": "from@example.com", "email_domain": "example.com",
                "dkim_selector": "oxploy", "ses_sns_topic_arn": TOPIC,
            }))
            .await;
        fixture
    }

    async fn api(&self, method: &str, uri: &str, body: Option<Value>) -> (StatusCode, Value) {
        let body = body.map(|b| b.to_string());
        call(&self.cast.state, method, uri, Some(&self.cast.owner1_token), body.as_deref()).await
    }

    async fn settings(&self, body: Value) {
        let (status, answer) = self.api("PUT", &self.services, Some(body)).await;
        assert_eq!(status, StatusCode::OK, "{answer}");
    }

    async fn send(&self, to: &str, html: &str) -> Value {
        let uri = format!("{}/email/messages", self.services);
        let body = json!({"to": to, "subject": "hello", "html": html});
        let (status, answer) = self.api("POST", &uri, Some(body)).await;
        assert_eq!(status, StatusCode::OK, "{answer}");
        answer
    }

    async fn sns(&self, message: &Value) -> StatusCode {
        let body = message.to_string();
        call(&self.cast.state, "POST", "/app-services/v1/ses/notifications", None, Some(&body))
            .await
            .0
    }

    async fn suppressed(&self) -> Vec<(String, String)> {
        let (status, list) = self.api("GET", "/email-suppressions", None).await;
        assert_eq!(status, StatusCode::OK, "{list}");
        list["items"]
            .as_array()
            .unwrap()
            .iter()
            .map(|i| {
                (i["email"].as_str().unwrap().to_owned(), i["reason"].as_str().unwrap().to_owned())
            })
            .collect()
    }

    async fn panel_domain(&self, host: &str, https: bool) {
        oxploy_infra::db::entities::web_server_settings::ActiveModel {
            id: Set("default".to_owned()),
            host: Set(Some(host.to_owned())),
            https: Set(https),
            certificate_type: Set(CertificateType::Letsencrypt),
            ..Default::default()
        }
        .insert(&self.cast.state.db)
        .await
        .unwrap();
    }

    fn sent(&self) -> usize {
        self.fake.sent.lock().unwrap().len()
    }
}

fn bounce(message_id: &str, kind: &str, address: &str) -> Value {
    json!({"notificationType": "Bounce", "mail": {"messageId": message_id},
        "bounce": {"bounceType": kind, "bouncedRecipients": [{"emailAddress": address}]}})
}

#[tokio::test]
async fn only_signed_messages_of_a_configured_topic_are_acted_on() {
    if skip_without_database().await {
        return;
    }
    let fx = Fixture::new().await;
    let mut ask = envelope("SubscriptionConfirmation", "s1", TOPIC, &json!("confirm"));
    ask["Token"] = json!("t");
    ask["SubscribeURL"] = json!("https://sns.us-east-1.amazonaws.com/confirm?Token=t");
    assert_eq!(fx.sns(&signed(ask.clone())).await, StatusCode::OK);
    assert_eq!(*fx.fake.fetched.lock().unwrap(), ["cert", "confirm"]);

    fx.fake.fetched.lock().unwrap().clear();
    let mut other = ask.clone();
    other["TopicArn"] = json!("arn:aws:sns:us-east-1:999999999999:other");
    assert_eq!(fx.sns(&signed(other)).await, StatusCode::FORBIDDEN);
    let mut foreign_cert = ask.clone();
    foreign_cert["SigningCertURL"] = json!("https://evil.example.com/cert.pem");
    assert_eq!(fx.sns(&signed(foreign_cert)).await, StatusCode::FORBIDDEN);
    assert!(fx.fake.fetched.lock().unwrap().is_empty());

    let mut tampered = signed(ask.clone());
    tampered["SubscribeURL"] = json!("https://sns.us-east-1.amazonaws.com/confirm?Token=u");
    assert_eq!(fx.sns(&tampered).await, StatusCode::FORBIDDEN);
    assert_eq!(*fx.fake.fetched.lock().unwrap(), ["cert"]);

    ask["SignatureVersion"] = json!("1");
    assert_eq!(fx.sns(&signed(ask)).await, StatusCode::OK);
}

#[tokio::test]
async fn a_bounced_or_complaining_address_is_not_sent_to_again() {
    if skip_without_database().await {
        return;
    }
    let fx = Fixture::new().await;
    fx.send("soft@example.net", "<p>a</p>").await;
    fx.send("Hard@Example.net", "<p>b</p>").await;
    fx.send("angry@example.net", "<p>c</p>").await;

    let soft = bounce("ses-1", "Transient", "soft@example.net");
    assert_eq!(fx.sns(&signed(envelope("Notification", "n1", TOPIC, &soft))).await, StatusCode::OK);
    let forged = bounce("ses-2", "Permanent", "victim@example.net");
    assert_eq!(
        fx.sns(&signed(envelope("Notification", "n2", TOPIC, &forged))).await,
        StatusCode::OK
    );
    assert_eq!(fx.suppressed().await, []);

    let hard = bounce("ses-2", "Permanent", "hard@example.net");
    assert_eq!(fx.sns(&signed(envelope("Notification", "n3", TOPIC, &hard))).await, StatusCode::OK);
    let complaint = json!({"eventType": "Complaint", "mail": {"messageId": "ses-3"},
        "complaint": {"complainedRecipients": [{"emailAddress": "angry@example.net"}]}});
    let complaint = signed(envelope("Notification", "n4", TOPIC, &complaint));
    assert_eq!(fx.sns(&complaint).await, StatusCode::OK);
    let mut list = fx.suppressed().await;
    list.sort();
    assert_eq!(
        list,
        [
            ("angry@example.net".to_owned(), "complaint".to_owned()),
            ("hard@example.net".to_owned(), "bounce".to_owned())
        ]
    );

    let answer = fx.send("HARD@example.net", "<p>again</p>").await;
    assert_eq!(answer["status"], "suppressed", "{answer}");
    assert!(answer["error"].as_str().unwrap().contains("suppression list"), "{answer}");
    assert_eq!(fx.sent(), 3);

    let (_, list) = fx.api("GET", "/email-suppressions", None).await;
    let id = list["items"][0]["id"].as_str().unwrap().to_owned();
    let uri = format!("/email-suppressions/{id}");
    let outsider = Some(fx.cast.outsider_token.as_str());
    let (status, _) = call(&fx.cast.state, "DELETE", &uri, outsider, None).await;
    assert!(matches!(status, StatusCode::NOT_FOUND | StatusCode::FORBIDDEN), "{status}");
    assert_eq!(fx.suppressed().await.len(), 2);
    assert_eq!(fx.api("DELETE", &uri, None).await.0, StatusCode::NO_CONTENT);
    assert_eq!(fx.suppressed().await.len(), 1);
    let added =
        fx.api("POST", "/email-suppressions", Some(json!({"email": "No@example.net"}))).await;
    assert_eq!(added.0, StatusCode::OK, "{}", added.1);
    assert_eq!(fx.send("no@example.net", "<p>no</p>").await["status"], "suppressed");
}

fn sent_html(raw: &Value) -> String {
    let data = raw["Content"]["Raw"]["Data"].as_str().unwrap();
    let bytes = base64::engine::general_purpose::STANDARD.decode(data).unwrap();
    let text = String::from_utf8(bytes).unwrap().replace("=\r\n", "");
    let mut pieces = text.split('=');
    let mut out = pieces.next().unwrap_or_default().to_owned();
    for piece in pieces {
        if let Some(byte) = piece.get(..2).and_then(|hex| u8::from_str_radix(hex, 16).ok()) {
            out.push(byte as char);
            out.push_str(&piece[2..]);
        } else {
            out.push('=');
            out.push_str(piece);
        }
    }
    out
}

fn address_after<'a>(html: &'a str, marker: &str) -> &'a str {
    let from = html.find(marker).unwrap() + marker.len();
    &html[from..from + html[from..].find('"').unwrap()]
}

#[tokio::test]
async fn tracked_messages_open_and_click_through_the_tracking_routes() {
    if skip_without_database().await {
        return;
    }
    let fx = Fixture::new().await;
    fx.panel_domain("panel.example.com", true).await;
    let link = r#"<p><a href="https://example.com/a?x=1&amp;y=2">go</a></p>"#;
    fx.send("a@example.net", link).await;
    let plain = sent_html(&fx.fake.sent.lock().unwrap()[0]);
    assert!(
        plain.contains("https://example.com/a?x=1&amp;y=2") && !plain.contains("/track/"),
        "{plain}"
    );

    fx.settings(json!({"tracking_enabled": true})).await;
    let message = fx.send("b@example.net", link).await;
    let html = sent_html(&fx.fake.sent.lock().unwrap()[1]);
    let base = "https://panel.example.com/api/v1";
    let click = address_after(&html, &format!("<a href=\"{base}")).replace("&amp;", "&");
    let open = address_after(&html, &format!("<img src=\"{base}"));
    assert!(click.starts_with("/app-services/v1/track/click/"), "{html}");

    let (status, headers) = follow(&fx, &click).await;
    assert_eq!(status, StatusCode::FOUND);
    assert_eq!(headers["location"], "https://example.com/a?x=1&y=2");
    assert_eq!(follow(&fx, open).await.0, StatusCode::OK);
    let uri = format!("{}/email/messages/{}/events", fx.services, message["id"].as_str().unwrap());
    let (_, events) = fx.api("GET", &uri, None).await;
    let events = events.to_string();
    assert!(events.contains("clicked") && events.contains("opened"), "{events}");
}

async fn follow(fx: &Fixture, uri: &str) -> (StatusCode, axum::http::HeaderMap) {
    let request = Request::builder().uri(uri).body(Body::empty()).unwrap();
    let response = tower::ServiceExt::oneshot(router(&fx.cast.state), request).await.unwrap();
    (response.status(), response.headers().clone())
}

#[tokio::test]
async fn dkim_setup_leaves_a_foreign_record_until_confirmed() {
    if skip_without_database().await {
        return;
    }
    let fx = Fixture::new().await;
    let (status, provider) = fx
        .api(
            "POST",
            "/dns-providers",
            Some(json!({"name": "cf", "provider_type": "cloudflare",
                "config": {"dnsApiToken": "t"}, "organization_id": fx.cast.org1})),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{provider}");
    let provider = provider["id"].as_str().unwrap().to_owned();
    fx.settings(json!({"email_dns_provider_id": provider})).await;
    let foreign = json!({"id": "theirs", "type": "TXT", "name": "oxploy._domainkey.example.com",
        "content": "v=DKIM1; p=theirs", "comment": null});
    fx.fake.records.lock().unwrap().push(foreign.clone());

    let generate = format!("{}/email/dkim/generate", fx.services);
    let (status, answer) = fx.api("POST", &generate, None).await;
    assert_eq!(status, StatusCode::CONFLICT, "{answer}");
    assert!(answer.to_string().contains("oxploy._domainkey.example.com"), "{answer}");
    assert_eq!(fx.fake.records.lock().unwrap()[0], foreign);
    let (_, settings) = fx.api("GET", &fx.services, None).await;
    assert_eq!(settings["dkim_private_key_configured"], false, "{settings}");

    let (status, answer) = fx.api("POST", &format!("{generate}?overwrite=true"), None).await;
    assert_eq!(status, StatusCode::OK, "{answer}");
    assert_eq!(answer["dns_record"]["action"], "updated");
    let (status, answer) = fx.api("POST", &generate, None).await;
    assert_eq!(status, StatusCode::OK, "an Oxploy record needs no confirmation: {answer}");
}

#[tokio::test]
async fn a_send_the_provider_does_not_take_is_recorded_as_failed_not_bounced() {
    if skip_without_database().await {
        return;
    }
    let mut fx = Fixture::new().await;
    fx.cast.state.set_ses_api_base("http://127.0.0.1:9");
    let message = fx.send("a@example.net", "<p>a</p>").await;
    assert_eq!(message["status"], "failed", "{message}");

    let uri = format!("{}/email/messages/{}/events", fx.services, message["id"].as_str().unwrap());
    let (status, events) = fx.api("GET", &uri, None).await;
    assert_eq!(status, StatusCode::OK, "{events}");
    let events = events.to_string();
    assert!(events.contains("\"failed\"") && !events.contains("bounced"), "{events}");
}

fn relaxed(line: &str) -> String {
    line.split_ascii_whitespace().collect::<Vec<_>>().join(" ")
}

fn dkim_failure(raw: &[u8], public_key_b64: &str) -> Option<String> {
    use rsa::pkcs8::DecodePublicKey;
    use rsa::signature::Verifier;
    use sha2::Digest;
    let engine = base64::engine::general_purpose::STANDARD;
    let message = String::from_utf8(raw.to_vec()).unwrap();
    let (head, body) = message.split_once("\r\n\r\n").unwrap();
    let head = head.replace("\r\n ", " ").replace("\r\n\t", " ");
    let headers: Vec<(String, String)> = head
        .split("\r\n")
        .map(|line| line.split_once(':').unwrap())
        .map(|(name, value)| (name.trim().to_ascii_lowercase(), relaxed(value)))
        .collect();
    let value_of = |name: &str| headers.iter().find(|(n, _)| n == name).map(|(_, v)| v.clone());
    let signature = value_of("dkim-signature")?;
    let tags: HashMap<&str, String> = signature
        .split(';')
        .filter_map(|tag| tag.trim().split_once('='))
        .map(|(name, value)| (name, value.replace(' ', "")))
        .collect();
    let mut lines: Vec<String> = body
        .split("\r\n")
        .map(|line| {
            let collapsed = relaxed(line);
            if line.starts_with([' ', '\t']) && !collapsed.is_empty() {
                format!(" {collapsed}")
            } else {
                collapsed
            }
        })
        .collect();
    while lines.last().is_some_and(String::is_empty) {
        lines.pop();
    }
    let canonical = format!("{}\r\n", lines.join("\r\n"));
    if engine.encode(sha2::Sha256::digest(canonical.as_bytes())) != tags["bh"] {
        return Some("the body hash does not match the body".to_owned());
    }
    let mut signed = String::new();
    for name in tags["h"].split(':') {
        let _ = write!(signed, "{name}:{}\r\n", value_of(name)?);
    }
    let unsigned = signature.rsplit_once("b=").unwrap().0;
    let _ = write!(signed, "dkim-signature:{unsigned}b=");
    let der = engine.decode(public_key_b64).unwrap();
    let key = rsa::RsaPublicKey::from_public_key_der(&der).unwrap();
    let bytes = engine.decode(&tags["b"]).unwrap();
    rsa::pkcs1v15::VerifyingKey::<rsa::sha2::Sha256>::new(key)
        .verify(signed.as_bytes(), &rsa::pkcs1v15::Signature::try_from(bytes.as_slice()).unwrap())
        .err()
        .map(|_| "the signature does not match the headers".to_owned())
}

#[tokio::test]
async fn the_dkim_signature_matches_the_message_that_is_sent() {
    if skip_without_database().await {
        return;
    }
    let fx = Fixture::new().await;
    let (status, key) = fx.api("POST", &format!("{}/email/dkim/generate", fx.services), None).await;
    assert_eq!(status, StatusCode::OK, "{key}");
    let public_key = key["dkim_public_key_b64"].as_str().unwrap();
    let long = "a long subject that has to be folded over more than one line of the header, \u{e9}";
    for (from_name, html, text) in [
        ("Shop", "<p>one  two</p>\n\n", "one\n\n two \n"),
        ("Shop, Inc.", "", "plain only, caf\u{e9}"),
    ] {
        let body = json!({"to": "ann@example.net", "subject": long, "html": html,
            "text": text, "from_name": from_name});
        let uri = format!("{}/email/messages", fx.services);
        let (status, answer) = fx.api("POST", &uri, Some(body)).await;
        assert_eq!(status, StatusCode::OK, "{answer}");
        assert_eq!(answer["status"], "sent", "{answer}");
        let raw = {
            let sent = fx.fake.sent.lock().unwrap();
            let data = sent.last().unwrap()["Content"]["Raw"]["Data"].as_str().unwrap().to_owned();
            base64::engine::general_purpose::STANDARD.decode(data).unwrap()
        };
        assert!(String::from_utf8_lossy(&raw).contains("Content-Type: text/plain; charset=utf-8"));
        assert_eq!(dkim_failure(&raw, public_key), None, "{}", String::from_utf8_lossy(&raw));
    }
}

#[tokio::test]
async fn links_are_left_alone_while_the_panel_has_no_public_address() {
    if skip_without_database().await {
        return;
    }
    let fx = Fixture::new().await;
    fx.settings(json!({"tracking_enabled": true})).await;
    fx.send("a@example.net", r#"<a href="https://example.com/a">go</a>"#).await;
    let html = sent_html(&fx.fake.sent.lock().unwrap()[0]);
    assert!(html.contains(r#"<a href="https://example.com/a">"#), "{html}");
    assert!(html.contains("/track/open/") && !html.contains("/track/click/"), "{html}");
}

#[tokio::test]
async fn a_link_that_is_not_ascii_redirects_percent_encoded() {
    if skip_without_database().await {
        return;
    }
    let fx = Fixture::new().await;
    fx.panel_domain("panel.example.com", false).await;
    fx.settings(json!({"tracking_enabled": true})).await;
    fx.send("a@example.net", "<a href=\"https://de.wikipedia.org/wiki/K\u{f6}ln\">go</a>").await;
    let html = sent_html(&fx.fake.sent.lock().unwrap()[0]);
    let click = address_after(&html, "<a href=\"http://panel.example.com/api/v1").to_owned();
    let pixel = r#"<img src="http://panel.example.com/api/v1/app-services/v1/track/open/"#;
    assert!(html.contains(pixel), "{html}");

    let (status, headers) = follow(&fx, &click).await;
    assert_eq!(status, StatusCode::FOUND, "{click}");
    assert_eq!(headers["location"], "https://de.wikipedia.org/wiki/K%C3%B6ln");
    let injected = format!("{click}%0D%0ASet-Cookie:%20a=b");
    assert_eq!(follow(&fx, &injected).await.0, StatusCode::NOT_FOUND);
}
