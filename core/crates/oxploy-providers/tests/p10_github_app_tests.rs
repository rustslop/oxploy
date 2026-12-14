#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! P10.S07 (GIT-023): GitHub App calls go to the API the account's
//! `github_url` names, and to GitHub's own when it names none or GitHub's
//! pages.

use oxploy_providers::GitHubClient;
use oxploy_providers::github_app::api_base_of;
use wiremock::matchers::{header, method, path};
use wiremock::{Mock, MockServer, ResponseTemplate};

const TEST_RSA_PEM: &str = "-----BEGIN PRIVATE KEY-----\nMIIEvQIBADANBgkqhkiG9w0BAQEFAASCBKcwggSjAgEAAoIBAQDK2VWWCHxcDWQv\nJSwpfOvHburILOWs5wWnQ0GziZ1P3nWU1IKZnTEmByI0mILn3sYLk4dk9t0vu9HS\njwMm+98Aj/FSQh2bTpxm5EsZ2NuRBIkOSgvWysJC1AjchKQWgbyDclq76I2DsXuM\n6ZKYx3Vcn12DEwVLSLZCO+hEy5p3PV2lOHnDolA9usbfTj6BbKdupauQwAZGqAoT\njeVj3573b0G15Zw+3CwSLxsNQG28j1/P1hcH0jClz+E0583wwG0TgXgwYLTK8Ikj\nFwNy5ngtDozOtrtWGnC8lHsjgjq25j09q1AeflXDAAQSjxyMkQ1R1qarzL6k1b+e\n3yuz5M0lAgMBAAECggEAL9AVh9U9NtdjN2ecJrVOwAXpakCG7H/RydClEmQMA/Ds\nJyYGGJ5AIPYKfno6VNwiM0VVYxt7HE65kNdrx0sUD8Zd++UgpGRdojUKbK+8ZUy7\n33Xdn4XQTz86TXwoTzPKUvNn5qXUgWeatyaxCrjs9WWM/aHEnC+p4ifLwjd5k8Qj\nu3JQQd0AFCoUF2Aw0eHReO4EHMY772Iity85BRhT9IOnM0fyEjLL2bbcTzhhbirp\nGrcZI/qXq2RNNoXEMrYUBgkKuw7dcjbTHZIZgWpailiHKn4J0bkj4F/IOrZffidW\nz801cMxY9rcevqTXyvvvyigYQZHi9He0Ru7udPaN0QKBgQD64dWCsxORWqSw1MQf\n0FqRnFn/4Gm7V0M03WoESgWsHk0dkJB27ERLfwJvYs3781FyTikl4PeBCJp9rs9A\n/gm0zdKg13hsoj3tVNO+OPIaSaJLdLV1u7bukRs+CkZwo30HzHOkYAd1cjXq14UJ\nQHZTypuS5YybHyVLZWKDokEFqQKBgQDO/KjY0T9OtwjbcUINWxuoe1uSMAVGl1xh\nHhQIZ7XaeRZHukG9++GQo2/Jr2QGLF8b9N2xEufZpl+c91fA5wrUFB0/3exK02dw\njcjqiNDlAcpYFqCGsdBz7xtDkfPWZZh5MhOp40ZdaQZlu2o4bAkLvd8WCKc54XBf\nkKDzm2WBHQKBgE+6UxrtA+vubWYQx58AnLeng2Zwj8lMavwy3Q0t5O2U15bsqSxR\n20ZOv5xcPu+xnJGBy0vRWXZ1IHuOgSi7UqRVwHkC4K9NQ/bXPU83U6ENA3mNRll6\n5SCdlpW5uDb1jbdbvuhe6B/nwsC16v5MsQ3h1lzxfCST2ktClfMVLiq5AoGBAK4V\nY7DO8+6xFDrzm3j+KlnePhrKVnWTcbegg3q6NwFjG7EB3q75fDGYs7kt0PM8OFWb\n8SQvYV31hq7OfDiaWMobjKodbNFV0cahCNzwarhgdBz4EtSWElqfPA/tXeXwlnc/\n/bfBlXmUjjPbly+S9VyxuUGfz31ntIo7apLYHFulAoGARpirTs79eNaTFst7ElXe\naiXYd7zjhgxtC4I83fZDWELndAuntoDsLJs8HDrsKpgRpHpJbOgGMOfr4ZWCfjwc\n4u3tCM1dB4Axr5WcKs4tlpEKyP9a8RPhDi/kJ0i4xW4CYwnrUAoa9KyjCxAraGPD\nCJirYEeD3ugcDFER5i+iU5k=\n-----END PRIVATE KEY-----\n";

fn install_crypto() {
    static CRYPTO: std::sync::Once = std::sync::Once::new();
    CRYPTO.call_once(|| {
        let _ = rustls::crypto::CryptoProvider::install_default(
            rustls::crypto::ring::default_provider(),
        );
    });
}

/// An empty `github_url`, and one naming the pages of GitHub with or
/// without a trailing slash, still ask GitHub's own API; another API is
/// asked as it is named.
#[test]
fn github_app_api_base_of_github_itself() {
    assert_eq!(api_base_of(""), "https://api.github.com");
    assert_eq!(api_base_of("https://github.com"), "https://api.github.com");
    assert_eq!(api_base_of("https://github.com/"), "https://api.github.com");
    assert_eq!(api_base_of("https://ghe.example.com/api/v3"), "https://ghe.example.com/api/v3");
    assert_eq!(api_base_of("https://ghe.example.com/api/v3/"), "https://ghe.example.com/api/v3");
}

/// Against a wiremock fake standing for `github_url`, the installation
/// client mints its token at `{fake}/app/installations/{id}/access_tokens`
/// signed as the App, then asks for branches with that token as a Bearer
/// header; nothing is sent to api.github.com (the fake is the only host
/// the client is built with, and it answers both calls).
#[tokio::test]
async fn github_app_installation_client_on_fake_api() {
    install_crypto();
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/app/installations/99/access_tokens"))
        .respond_with(ResponseTemplate::new(201).set_body_json(serde_json::json!({
            "token": "ghs_wire_token",
            "expires_at": "2099-01-01T00:00:00Z"
        })))
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path("/repos/acme/api/branches"))
        .and(header("authorization", "Bearer ghs_wire_token"))
        .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!([
            {"name": "main", "commit": {"sha": "abc123"}},
            {"name": "dev", "commit": {"sha": "def456"}}
        ])))
        .mount(&server)
        .await;

    let app = GitHubClient::new_app_on(4242, TEST_RSA_PEM, &server.uri()).unwrap();
    let client = app.installation(99).unwrap();
    let branches = client.list_branches("acme", "api").await.unwrap();
    assert_eq!(branches.len(), 2);
    assert_eq!(branches[0].name, "main");
    assert_eq!(branches[0].commit_sha, "abc123");
    assert_eq!(branches[1].name, "dev");

    let received = server.received_requests().await.unwrap();
    assert_eq!(received.len(), 2, "expected token mint then one branch page: {received:?}");
    assert_eq!(received[0].url.path(), "/app/installations/99/access_tokens");
    let mint_auth = received[0]
        .headers
        .get("authorization")
        .and_then(|v| v.to_str().ok())
        .unwrap_or_default()
        .to_owned();
    assert!(mint_auth.starts_with("Bearer eyJ"), "mint was not signed as the App: {mint_auth}");
    assert_eq!(received[1].url.path(), "/repos/acme/api/branches");
}
