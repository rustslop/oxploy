//! The seven secret-manager clients against fake servers (P15.S04, SEC-007/008).
//!
//! Each client is asked the three questions of P15.S04 against a wiremock
//! server playing its manager: test_connection, list_secret_names and
//! fetch. An auth refusal must come back as an auth error, never an empty
//! list or a success. The AWS fake also recomputes the Signature Version 4
//! signature of the request it received and compares it with the one the
//! client signed.

#![allow(clippy::expect_used, clippy::unwrap_used, clippy::panic)]

use oxploy_providers::vault::{SecretManager, SecretManagerClient, VaultError};
use serde_json::{Value, json};
use wiremock::matchers::{header, method, path};
use wiremock::{Mock, MockServer, ResponseTemplate};

async fn mount(server: &MockServer, mock: Mock) {
    mock.mount(server).await;
}

fn is_auth(error: &VaultError) -> bool {
    matches!(error, VaultError::Auth { .. })
}

#[allow(clippy::needless_pass_by_value)]
fn client(manager: SecretManager, config: Value) -> SecretManagerClient {
    SecretManagerClient::new(manager, &config).expect("a client for the fake server")
}

async fn hashicorp_server() -> MockServer {
    let server = MockServer::start().await;
    mount(
        &server,
        Mock::given(method("GET"))
            .and(path("/v1/auth/token/lookup-self"))
            .and(header("x-vault-token", "good-token"))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({"data": {"id": "me"}}))),
    )
    .await;
    mount(
        &server,
        Mock::given(method("GET")).and(path("/v1/secret/metadata")).respond_with(
            ResponseTemplate::new(200).set_body_json(json!({"data": {"keys": ["myapp/"]}})),
        ),
    )
    .await;
    mount(
        &server,
        Mock::given(method("GET")).and(path("/v1/secret/metadata/myapp")).respond_with(
            ResponseTemplate::new(200).set_body_json(json!({"data": {"keys": ["prod"]}})),
        ),
    )
    .await;
    mount(
        &server,
        Mock::given(method("GET")).and(path("/v1/secret/data/myapp/prod")).respond_with(
            ResponseTemplate::new(200).set_body_json(json!({
                "data": {"data": {"DB_PASSWORD": "s3cr3t-pw", "DB_USER": "app-user"}}
            })),
        ),
    )
    .await;
    server
}

#[tokio::test]
async fn vault_hashicorp_success_lists_and_fetches() {
    let server = hashicorp_server().await;
    let client = client(
        SecretManager::Hashicorp,
        json!({"url": server.uri(), "token": "good-token", "mount": "secret"}),
    );
    client.test_connection().await.expect("the good token is accepted");
    let names = client.list_secret_names().await.expect("the listing answers");
    assert_eq!(names, ["myapp/prod:DB_PASSWORD", "myapp/prod:DB_USER"]);
    let fetched =
        client.fetch(&["myapp/prod:DB_PASSWORD".to_owned()]).await.expect("the secret reads");
    assert_eq!(fetched["myapp/prod:DB_PASSWORD"], "s3cr3t-pw");
    let missing = client.fetch(&["myapp/prod:NOPE".to_owned()]).await;
    assert!(matches!(missing, Err(VaultError::NotFound { .. })), "{missing:?}");
}

#[tokio::test]
async fn vault_hashicorp_auth_failure_is_an_auth_error() {
    let server = MockServer::start().await;
    mount(
        &server,
        Mock::given(method("GET")).and(path("/v1/auth/token/lookup-self")).respond_with(
            ResponseTemplate::new(403).set_body_json(json!({"errors": ["permission denied"]})),
        ),
    )
    .await;
    let client = client(
        SecretManager::Hashicorp,
        json!({"url": server.uri(), "token": "bad-token", "mount": "secret"}),
    );
    let error = client.test_connection().await.expect_err("a bad token is refused");
    assert!(is_auth(&error), "{error:?}");
}

async fn infisical_server() -> MockServer {
    let server = MockServer::start().await;
    mount(
        &server,
        Mock::given(method("POST")).and(path("/api/v1/auth/universal-auth/login")).respond_with(
            ResponseTemplate::new(200).set_body_json(json!({"accessToken": "tok-1"})),
        ),
    )
    .await;
    mount(
        &server,
        Mock::given(method("GET"))
            .and(path("/api/v4/secrets"))
            .and(header("authorization", "Bearer tok-1"))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({
                "secrets": [
                    {"secretKey": "API_KEY", "secretValue": "key-1"},
                    {"secretKey": "DB_URL", "secretValue": "postgres://db/app"}
                ],
                "imports": []
            }))),
    )
    .await;
    server
}

fn infisical_client(server: &MockServer) -> SecretManagerClient {
    client(
        SecretManager::Infisical,
        json!({
            "site_url": server.uri(), "client_id": "id-1", "client_secret": "good-secret",
            "project_id": "proj-1", "environment_slug": "prod"
        }),
    )
}

#[tokio::test]
async fn vault_infisical_success_lists_and_fetches() {
    let server = infisical_server().await;
    let client = infisical_client(&server);
    client.test_connection().await.expect("the login and the read answer");
    assert_eq!(client.list_secret_names().await.unwrap(), ["API_KEY", "DB_URL"]);
    let fetched = client.fetch(&["API_KEY".to_owned()]).await.expect("the secret reads");
    assert_eq!(fetched["API_KEY"], "key-1");
}

#[tokio::test]
async fn vault_infisical_auth_failure_is_an_auth_error() {
    let server = MockServer::start().await;
    mount(
        &server,
        Mock::given(method("POST")).and(path("/api/v1/auth/universal-auth/login")).respond_with(
            ResponseTemplate::new(401).set_body_json(json!({"message": "invalid credentials"})),
        ),
    )
    .await;
    let error =
        infisical_client(&server).test_connection().await.expect_err("a bad secret is refused");
    assert!(is_auth(&error), "{error:?}");
}

#[tokio::test]
async fn vault_doppler_success_lists_and_fetches() {
    let server = MockServer::start().await;
    mount(
        &server,
        Mock::given(method("GET"))
            .and(path("/v3/configs/config/secrets/download"))
            .and(header("authorization", "Bearer good-token"))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({
                "API_KEY": "key-1", "DB_URL": "postgres://db/app"
            }))),
    )
    .await;
    let client = client(
        SecretManager::Doppler,
        json!({"api_url": server.uri(), "service_token": "good-token", "project": "p", "config": "prd"}),
    );
    client.test_connection().await.expect("the token is accepted");
    assert_eq!(client.list_secret_names().await.unwrap(), ["API_KEY", "DB_URL"]);
    let fetched = client.fetch(&["DB_URL".to_owned()]).await.expect("the secret reads");
    assert_eq!(fetched["DB_URL"], "postgres://db/app");
}

#[tokio::test]
async fn vault_doppler_auth_failure_is_an_auth_error() {
    let server = MockServer::start().await;
    mount(
        &server,
        Mock::given(method("GET")).and(path("/v3/configs/config/secrets/download")).respond_with(
            ResponseTemplate::new(401).set_body_json(json!({"messages": ["unauthorized"]})),
        ),
    )
    .await;
    let client = client(
        SecretManager::Doppler,
        json!({"api_url": server.uri(), "service_token": "bad-token"}),
    );
    let error = client.test_connection().await.expect_err("a bad token is refused");
    assert!(is_auth(&error), "{error:?}");
}

fn aws_client(server: &MockServer) -> SecretManagerClient {
    client(
        SecretManager::Aws,
        json!({
            "endpoint": server.uri(), "region": "eu-west-1",
            "access_key_id": "AKIATEST00000001", "secret_access_key": "test-secret-key"
        }),
    )
}

#[tokio::test]
async fn vault_aws_success_lists_fetches_and_signs() {
    use hmac::{Hmac, Mac};
    use sha2::{Digest, Sha256};
    use wiremock::Request;
    type HmacSha256 = Hmac<Sha256>;

    fn header_value(request: &Request, name: &str) -> Option<String> {
        request.headers.get(name).and_then(|v| v.to_str().ok()).map(str::to_owned)
    }
    fn hmac(key: &[u8], text: &[u8]) -> Vec<u8> {
        let mut mac = HmacSha256::new_from_slice(key).expect("an hmac key");
        mac.update(text);
        mac.finalize().into_bytes().to_vec()
    }
    fn expected_signature(request: &Request) -> String {
        let date = header_value(request, "x-amz-date").expect("the signed date");
        let target = header_value(request, "x-amz-target").expect("the signed target");
        let host = header_value(request, "host").expect("the signed host");
        let content_type = header_value(request, "content-type").expect("the signed content type");
        let payload_hash = hex::encode(Sha256::digest(&request.body));
        let canonical = format!(
            "POST\n/\n\ncontent-type:{content_type}\nhost:{host}\nx-amz-date:{date}\nx-amz-target:{target}\n\ncontent-type;host;x-amz-date;x-amz-target\n{payload_hash}"
        );
        let day = &date[..8];
        let scope = format!("{day}/eu-west-1/secretsmanager/aws4_request");
        let to_sign = format!(
            "AWS4-HMAC-SHA256\n{date}\n{scope}\n{}",
            hex::encode(Sha256::digest(canonical.as_bytes()))
        );
        let signing_key = [
            b"AWS4test-secret-key".to_vec(),
            day.as_bytes().to_vec(),
            b"eu-west-1".to_vec(),
            b"secretsmanager".to_vec(),
            b"aws4_request".to_vec(),
        ]
        .into_iter()
        .fold(Vec::new(), |key, text| hmac(&key, &text));
        hex::encode(hmac(&signing_key, to_sign.as_bytes()))
    }

    let server = MockServer::start().await;
    mount(
        &server,
        Mock::given(method("POST"))
            .and(header("x-amz-target", "SecretsManager.ListSecrets"))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({
                "SecretList": [{"Name": "db/password"}, {"Name": "api/key"}]
            }))),
    )
    .await;
    mount(
        &server,
        Mock::given(method("POST"))
            .and(header("x-amz-target", "SecretsManager.GetSecretValue"))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({
                "SecretString": "{\"password\":\"pw-1\"}"
            }))),
    )
    .await;
    let client = aws_client(&server);
    client.test_connection().await.expect("the signed listing answers");
    assert_eq!(client.list_secret_names().await.unwrap(), ["api/key", "db/password"]);
    let fetched =
        client.fetch(&["db/password:password".to_owned()]).await.expect("the JSON field reads");
    assert_eq!(fetched["db/password:password"], "pw-1");

    let requests = server.received_requests().await.expect("requests were recorded");
    let list_request = requests
        .iter()
        .find(|r| header_value(r, "x-amz-target").as_deref() == Some("SecretsManager.ListSecrets"))
        .expect("a ListSecrets request");
    let authorization = header_value(list_request, "authorization").expect("the signed request");
    let signed = authorization.rsplit("Signature=").next().unwrap_or_default().trim();
    assert_eq!(
        signed,
        expected_signature(list_request),
        "the endpoint received a valid SigV4 signature: {authorization}"
    );
}

#[tokio::test]
async fn vault_aws_auth_failure_is_an_auth_error() {
    let server = MockServer::start().await;
    mount(
        &server,
        Mock::given(method("POST")).respond_with(ResponseTemplate::new(403).set_body_json(json!({
            "__type": "AccessDeniedException", "message": "not authorized"
        }))),
    )
    .await;
    let error = aws_client(&server).test_connection().await.expect_err("a refused signature fails");
    assert!(is_auth(&error), "{error:?}");
}
async fn azure_server() -> MockServer {
    let server = MockServer::start().await;
    mount(
        &server,
        Mock::given(method("POST")).and(path("/tenant-1/oauth2/v2.0/token")).respond_with(
            ResponseTemplate::new(200).set_body_json(json!({"access_token": "az-tok"})),
        ),
    )
    .await;
    mount(
        &server,
        Mock::given(method("GET")).and(path("/secrets")).respond_with(
            ResponseTemplate::new(200).set_body_json(json!({
                "value": [
                    {"id": format!("{}/secrets/db-password", server.uri())},
                    {"id": format!("{}/secrets/api-key", server.uri())}
                ]
            })),
        ),
    )
    .await;
    mount(
        &server,
        Mock::given(method("GET"))
            .and(path("/secrets/db-password"))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({"value": "pw-1"}))),
    )
    .await;
    server
}

fn azure_client(server: &MockServer, tenant: &str) -> SecretManagerClient {
    client(
        SecretManager::Azure,
        json!({
            "vault_uri": server.uri(), "login_url": server.uri(), "tenant_id": tenant,
            "client_id": "client-1", "client_secret": "good-secret"
        }),
    )
}

#[tokio::test]
async fn vault_azure_success_lists_and_fetches() {
    let server = azure_server().await;
    let client = azure_client(&server, "tenant-1");
    client.test_connection().await.expect("the token and the listing answer");
    assert_eq!(client.list_secret_names().await.unwrap(), ["api-key", "db-password"]);
    let fetched = client.fetch(&["db-password".to_owned()]).await.expect("the secret reads");
    assert_eq!(fetched["db-password"], "pw-1");
}

#[tokio::test]
async fn vault_azure_auth_failure_is_an_auth_error() {
    let server = MockServer::start().await;
    mount(
        &server,
        Mock::given(method("POST")).and(path("/tenant-9/oauth2/v2.0/token")).respond_with(
            ResponseTemplate::new(401)
                .set_body_json(json!({"error_description": "bad client secret"})),
        ),
    )
    .await;
    let error = azure_client(&server, "tenant-9")
        .test_connection()
        .await
        .expect_err("a bad secret is refused");
    assert!(is_auth(&error), "{error:?}");
}

const SCALEWAY_BASE: &str = "/secret-manager/v1beta1/regions/fr-par";

#[tokio::test]
async fn vault_scaleway_success_lists_and_fetches() {
    use base64::Engine as _;
    let server = MockServer::start().await;
    mount(
        &server,
        Mock::given(method("GET")).and(path(format!("{SCALEWAY_BASE}/secrets"))).respond_with(
            ResponseTemplate::new(200).set_body_json(json!({
                "secrets": [
                    {"name": "db-password", "path": "/app"},
                    {"name": "api-key", "path": "/"}
                ]
            })),
        ),
    )
    .await;
    let data = base64::engine::general_purpose::STANDARD.encode("pw-1");
    mount(
        &server,
        Mock::given(method("GET"))
            .and(path(format!("{SCALEWAY_BASE}/secrets-by-path/versions/latest_enabled/access")))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({"data": data}))),
    )
    .await;
    let client = client(
        SecretManager::Scaleway,
        json!({"api_url": server.uri(), "secret_key": "good-key", "project_id": "proj-1", "region": "fr-par"}),
    );
    client.test_connection().await.expect("the key is accepted");
    assert_eq!(client.list_secret_names().await.unwrap(), ["api-key", "app/db-password"]);
    let fetched = client.fetch(&["app/db-password".to_owned()]).await.expect("the secret reads");
    assert_eq!(fetched["app/db-password"], "pw-1");
}

#[tokio::test]
async fn vault_scaleway_auth_failure_is_an_auth_error() {
    let server = MockServer::start().await;
    mount(
        &server,
        Mock::given(method("GET")).and(path(format!("{SCALEWAY_BASE}/secrets"))).respond_with(
            ResponseTemplate::new(401).set_body_json(json!({"message": "unauthorized"})),
        ),
    )
    .await;
    let client = client(
        SecretManager::Scaleway,
        json!({"api_url": server.uri(), "secret_key": "bad-key", "project_id": "proj-1", "region": "fr-par"}),
    );
    let error = client.test_connection().await.expect_err("a bad key is refused");
    assert!(is_auth(&error), "{error:?}");
}

#[tokio::test]
async fn vault_phase_success_lists_and_fetches() {
    let server = MockServer::start().await;
    mount(
        &server,
        Mock::given(method("GET"))
            .and(path("/v1/apps/app-1/"))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({"sseEnabled": true}))),
    )
    .await;
    mount(
        &server,
        Mock::given(method("GET")).and(path("/v1/secrets/")).respond_with(
            ResponseTemplate::new(200).set_body_json(json!([
                {"key": "API_KEY", "value": "key-1"},
                {"key": "DB_URL", "value": "postgres://db/app"}
            ])),
        ),
    )
    .await;
    let client = client(
        SecretManager::Phase,
        json!({"api_url": server.uri(), "token": "good-token", "app_id": "app-1", "env": "prod"}),
    );
    client.test_connection().await.expect("the token is accepted");
    assert_eq!(client.list_secret_names().await.unwrap(), ["API_KEY", "DB_URL"]);
    let fetched = client.fetch(&["API_KEY".to_owned()]).await.expect("the secret reads");
    assert_eq!(fetched["API_KEY"], "key-1");
}

#[tokio::test]
async fn vault_phase_auth_failure_is_an_auth_error() {
    let server = MockServer::start().await;
    mount(
        &server,
        Mock::given(method("GET"))
            .and(path("/v1/apps/app-1/"))
            .respond_with(ResponseTemplate::new(403).set_body_json(json!({"detail": "forbidden"}))),
    )
    .await;
    let client = client(
        SecretManager::Phase,
        json!({"api_url": server.uri(), "token": "bad-token", "app_id": "app-1", "env": "prod"}),
    );
    let error = client.test_connection().await.expect_err("a bad token is refused");
    assert!(is_auth(&error), "{error:?}");
}
