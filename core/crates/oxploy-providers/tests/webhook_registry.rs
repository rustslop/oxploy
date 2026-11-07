//! Integration tests for Docker registry client with wiremock.

#![allow(clippy::expect_used, clippy::unwrap_used, clippy::panic)]

use oxploy_providers::ProviderError;
use oxploy_providers::registry::RegistryClient;
use wiremock::matchers::{method, path};
use wiremock::{Mock, MockServer, ResponseTemplate};

// ===========================================================================
// Client construction
// ===========================================================================

#[test]
fn test_registry_client_new() {
    let client = RegistryClient::new("https://registry.example.com");
    assert_eq!(client.url, "https://registry.example.com");
    assert!(client.credentials.is_none());
}

#[test]
fn test_registry_client_trailing_slash_trimmed() {
    let client = RegistryClient::new("https://registry.example.com/");
    assert_eq!(client.url, "https://registry.example.com");
}

#[test]
fn test_registry_client_with_credentials() {
    let client =
        RegistryClient::new_with_credentials("https://registry.example.com", "user", "pass");
    assert_eq!(client.url, "https://registry.example.com");
    assert!(client.credentials.is_some());
    let creds = client.credentials.as_ref().expect("credentials");
    assert_eq!(creds.username, "user");
    assert_eq!(creds.password, "pass");
}

#[test]
fn test_registry_credentials_stored_correctly() {
    let client = RegistryClient::new_with_credentials("https://r.io", "alice", "s3cret");
    let creds = client.credentials.as_ref().expect("credentials");
    assert_eq!(creds.username, "alice");
    assert_eq!(creds.password, "s3cret");
}

// ===========================================================================
// Ping (wiremock)
// ===========================================================================

#[tokio::test]
async fn test_registry_ping_200() {
    let server = MockServer::start().await;

    Mock::given(method("GET"))
        .and(path("/v2/"))
        .respond_with(ResponseTemplate::new(200))
        .mount(&server)
        .await;

    let client = RegistryClient::new(&server.uri());
    let result = client.ping().await.expect("ping");
    assert!(result);
}

#[tokio::test]
async fn test_registry_ping_401_is_ok() {
    let server = MockServer::start().await;

    Mock::given(method("GET"))
        .and(path("/v2/"))
        .respond_with(ResponseTemplate::new(401))
        .mount(&server)
        .await;

    let client = RegistryClient::new(&server.uri());
    let result = client.ping().await.expect("ping");
    assert!(result);
}

#[tokio::test]
async fn test_registry_ping_500_is_not_ok() {
    let server = MockServer::start().await;

    Mock::given(method("GET"))
        .and(path("/v2/"))
        .respond_with(ResponseTemplate::new(500))
        .mount(&server)
        .await;

    let client = RegistryClient::new(&server.uri());
    let result = client.ping().await.expect("ping");
    assert!(!result);
}

// ===========================================================================
// List tags (wiremock)
// ===========================================================================

#[tokio::test]
async fn test_registry_list_tags_success() {
    let server = MockServer::start().await;

    Mock::given(method("GET"))
        .and(path("/v2/library/nginx/tags/list"))
        .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
            "name": "library/nginx",
            "tags": ["latest", "1.25", "1.24", "alpine"]
        })))
        .mount(&server)
        .await;

    let client = RegistryClient::new(&server.uri());
    let tags = client.list_tags("library/nginx").await.expect("list_tags");

    assert_eq!(tags.len(), 4);
    assert_eq!(tags[0], "latest");
    assert!(tags.contains(&"alpine".to_owned()));
}

#[tokio::test]
async fn test_registry_list_tags_empty() {
    let server = MockServer::start().await;

    Mock::given(method("GET"))
        .and(path("/v2/library/empty/tags/list"))
        .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
            "name": "library/empty",
            "tags": []
        })))
        .mount(&server)
        .await;

    let client = RegistryClient::new(&server.uri());
    let tags = client.list_tags("library/empty").await.expect("list_tags");
    assert_eq!(tags, [] as [String; 0]);
}

#[tokio::test]
async fn test_registry_list_tags_404() {
    let server = MockServer::start().await;

    Mock::given(method("GET"))
        .and(path("/v2/library/missing/tags/list"))
        .respond_with(ResponseTemplate::new(404))
        .mount(&server)
        .await;

    let client = RegistryClient::new(&server.uri());
    let result = client.list_tags("library/missing").await;

    assert!(result.is_err());
    match result.unwrap_err() {
        ProviderError::NotFound { provider, .. } => assert_eq!(provider, "registry"),
        other => panic!("expected NotFound, got: {other:?}"),
    }
}

#[tokio::test]
async fn test_registry_list_tags_with_auth() {
    let server = MockServer::start().await;

    Mock::given(method("GET"))
        .and(path("/v2/private/app/tags/list"))
        .and(wiremock::matchers::header("authorization", "Basic dXNlcjpwYXNz"))
        .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
            "name": "private/app",
            "tags": ["v1.0"]
        })))
        .mount(&server)
        .await;

    let client = RegistryClient::new_with_credentials(&server.uri(), "user", "pass");
    let tags = client.list_tags("private/app").await.expect("list_tags");

    assert_eq!(tags, vec!["v1.0"]);
}

// ===========================================================================
// Get manifest (wiremock)
// ===========================================================================

#[tokio::test]
async fn test_registry_get_manifest_success() {
    let server = MockServer::start().await;

    let manifest_body = serde_json::json!({
        "schemaVersion": 2,
        "mediaType": "application/vnd.docker.distribution.manifest.v2+json",
        "config": {
            "mediaType": "application/vnd.docker.container.image.v1+json",
            "digest": "sha256:abcd",
            "size": 1024
        },
        "layers": [
            {
                "mediaType": "application/vnd.docker.image.rootfs.diff.tar.gzip",
                "digest": "sha256:layer1",
                "size": 2048
            },
            {
                "mediaType": "application/vnd.docker.image.rootfs.diff.tar.gzip",
                "digest": "sha256:layer2",
                "size": 4096
            }
        ]
    })
    .to_string();

    Mock::given(method("GET"))
        .and(path("/v2/library/nginx/manifests/latest"))
        .respond_with(ResponseTemplate::new(200).set_body_raw::<String>(
            manifest_body,
            "application/vnd.docker.distribution.manifest.v2+json",
        ))
        .mount(&server)
        .await;

    let client = RegistryClient::new(&server.uri());
    let manifest = client.get_manifest("library/nginx", "latest").await.expect("get_manifest");

    assert_eq!(manifest.schema_version, 2);
    assert_eq!(
        manifest.media_type.as_deref(),
        Some("application/vnd.docker.distribution.manifest.v2+json")
    );
    assert!(manifest.config.is_some());
    let config = manifest.config.as_ref().expect("config");
    assert_eq!(config.digest, "sha256:abcd");
    assert_eq!(config.size, 1024);
    assert_eq!(manifest.layers.len(), 2);
    assert_eq!(manifest.layers[0].digest, "sha256:layer1");
    assert!(manifest.tags.is_none());
}

#[tokio::test]
async fn test_registry_get_manifest_list() {
    let server = MockServer::start().await;

    let manifest_list_body = serde_json::json!({
        "schemaVersion": 2,
        "mediaType": "application/vnd.docker.distribution.manifest.list.v2+json",
        "tags": ["linux-amd64", "linux-arm64"]
    })
    .to_string();

    Mock::given(method("GET"))
        .and(path("/v2/library/nginx/manifests/latest"))
        .respond_with(ResponseTemplate::new(200).set_body_raw::<String>(
            manifest_list_body,
            "application/vnd.docker.distribution.manifest.list.v2+json",
        ))
        .mount(&server)
        .await;

    let client = RegistryClient::new(&server.uri());
    let manifest = client.get_manifest("library/nginx", "latest").await.expect("get_manifest list");

    assert_eq!(manifest.schema_version, 2);
    assert!(manifest.config.is_none());
    assert!(manifest.layers.is_empty());
    let tags = manifest.tags.as_ref().expect("tags");
    assert_eq!(tags, &["linux-amd64", "linux-arm64"]);
}

#[tokio::test]
async fn test_registry_get_manifest_not_found() {
    let server = MockServer::start().await;

    Mock::given(method("GET"))
        .and(path("/v2/library/missing/manifests/latest"))
        .respond_with(ResponseTemplate::new(404))
        .mount(&server)
        .await;

    let client = RegistryClient::new(&server.uri());
    let result = client.get_manifest("library/missing", "latest").await;

    assert!(result.is_err());
    match result.unwrap_err() {
        ProviderError::NotFound { provider, .. } => assert_eq!(provider, "registry"),
        other => panic!("expected NotFound, got: {other:?}"),
    }
}

// ===========================================================================
// Serialization round-trips
// ===========================================================================

#[test]
fn test_manifest_serialization_round_trip() {
    let manifest = oxploy_providers::registry::Manifest {
        schema_version: 2,
        media_type: Some("application/vnd.docker.distribution.manifest.v2+json".to_owned()),
        config: Some(oxploy_providers::registry::ManifestConfig {
            media_type: "application/vnd.docker.container.image.v1+json".to_owned(),
            digest: "sha256:abc".to_owned(),
            size: 512,
        }),
        layers: vec![oxploy_providers::registry::ManifestLayer {
            media_type: "application/vnd.docker.image.rootfs.diff.tar.gzip".to_owned(),
            digest: "sha256:layer".to_owned(),
            size: 1024,
        }],
        tags: Some(vec!["latest".to_owned()]),
    };

    let json = serde_json::to_string(&manifest).expect("serialize");
    let deserialized: oxploy_providers::registry::Manifest =
        serde_json::from_str(&json).expect("deserialize");

    assert_eq!(deserialized.schema_version, 2);
    assert_eq!(deserialized.layers.len(), 1);
    let tags = deserialized.tags.as_ref().expect("tags");
    assert_eq!(tags, &["latest"]);
}
