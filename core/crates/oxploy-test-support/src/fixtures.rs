//! Test data fixtures.

/// Generate a test user fixture.
pub fn test_user() -> serde_json::Value {
    serde_json::json!({
        "id": "01HX0000000000000000000001",
        "email": "test@oxploy.dev",
        "password": "password123",
        "first_name": "Test",
        "last_name": "User",
        "is_admin": false
    })
}

/// Generate a test admin user fixture.
pub fn test_admin() -> serde_json::Value {
    serde_json::json!({
        "id": "01HX0000000000000000000002",
        "email": "admin@oxploy.dev",
        "password": "admin123",
        "first_name": "Admin",
        "last_name": "User",
        "is_admin": true
    })
}

/// Generate a test project fixture.
pub fn test_project() -> serde_json::Value {
    serde_json::json!({
        "id": "01HX0000000000000000000003",
        "name": "test-project",
        "description": "A test project"
    })
}

/// Generate a test application fixture.
pub fn test_application() -> serde_json::Value {
    serde_json::json!({
        "id": "01HX0000000000000000000004",
        "name": "test-app",
        "description": "A test application",
        "project_id": "01HX0000000000000000000003",
        "build_type": "dockerfile",
        "source_type": "git",
        "repo_url": "https://github.com/test/repo.git",
        "branch": "main"
    })
}

/// Generate a test server fixture.
pub fn test_server() -> serde_json::Value {
    serde_json::json!({
        "id": "01HX0000000000000000000005",
        "name": "test-server",
        "ip_address": "127.0.0.1",
        "port": 22,
        "username": "root",
        "server_type": "remote"
    })
}

/// A test RSA private key for signing GitHub App JWTs in tests. It is a
/// public test key, never a secret.
pub const TEST_RSA_PEM: &str = "-----BEGIN PRIVATE KEY-----\nMIIEvQIBADANBgkqhkiG9w0BAQEFAASCBKcwggSjAgEAAoIBAQDK2VWWCHxcDWQv\nJSwpfOvHburILOWs5wWnQ0GziZ1P3nWU1IKZnTEmByI0mILn3sYLk4dk9t0vu9HS\njwMm+98Aj/FSQh2bTpxm5EsZ2NuRBIkOSgvWysJC1AjchKQWgbyDclq76I2DsXuM\n6ZKYx3Vcn12DEwVLSLZCO+hEy5p3PV2lOHnDolA9usbfTj6BbKdupauQwAZGqAoT\njeVj3573b0G15Zw+3CwSLxsNQG28j1/P1hcH0jClz+E0583wwG0TgXgwYLTK8Ikj\nFwNy5ngtDozOtrtWGnC8lHsjgjq25j09q1AeflXDAAQSjxyMkQ1R1qarzL6k1b+e\n3yuz5M0lAgMBAAECggEAL9AVh9U9NtdjN2ecJrVOwAXpakCG7H/RydClEmQMA/Ds\nJyYGGJ5AIPYKfno6VNwiM0VVYxt7HE65kNdrx0sUD8Zd++UgpGRdojUKbK+8ZUy7\n33Xdn4XQTz86TXwoTzPKUvNn5qXUgWeatyaxCrjs9WWM/aHEnC+p4ifLwjd5k8Qj\nu3JQQd0AFCoUF2Aw0eHReO4EHMY772Iity85BRhT9IOnM0fyEjLL2bbcTzhhbirp\nGrcZI/qXq2RNNoXEMrYUBgkKuw7dcjbTHZIZgWpailiHKn4J0bkj4F/IOrZffidW\nz801cMxY9rcevqTXyvvvyigYQZHi9He0Ru7udPaN0QKBgQD64dWCsxORWqSw1MQf\n0FqRnFn/4Gm7V0M03WoESgWsHk0dkJB27ERLfwJvYs3781FyTikl4PeBCJp9rs9A\n/gm0zdKg13hsoj3tVNO+OPIaSaJLdLV1u7bukRs+CkZwo30HzHOkYAd1cjXq14UJ\nQHZTypuS5YybHyVLZWKDokEFqQKBgQDO/KjY0T9OtwjbcUINWxuoe1uSMAVGl1xh\nHhQIZ7XaeRZHukG9++GQo2/Jr2QGLF8b9N2xEufZpl+c91fA5wrUFB0/3exK02dw\njcjqiNDlAcpYFqCGsdBz7xtDkfPWZZh5MhOp40ZdaQZlu2o4bAkLvd8WCKc54XBf\nkKDzm2WBHQKBgE+6UxrtA+vubWYQx58AnLeng2Zwj8lMavwy3Q0t5O2U15bsqSxR\n20ZOv5xcPu+xnJGBy0vRWXZ1IHuOgSi7UqRVwHkC4K9NQ/bXPU83U6ENA3mNRll6\n5SCdlpW5uDb1jbdbvuhe6B/nwsC16v5MsQ3h1lzxfCST2ktClfMVLiq5AoGBAK4V\nY7DO8+6xFDrzm3j+KlnePhrKVnWTcbegg3q6NwFjG7EB3q75fDGYs7kt0PM8OFWb\n8SQvYV31hq7OfDiaWMobjKodbNFV0cahCNzwarhgdBz4EtSWElqfPA/tXeXwlnc/\n/bfBlXmUjjPbly+S9VyxuUGfz31ntIo7apLYHFulAoGARpirTs79eNaTFst7ElXe\naiXYd7zjhgxtC4I83fZDWELndAuntoDsLJs8HDrsKpgRpHpJbOgGMOfr4ZWCfjwc\n4u3tCM1dB4Axr5WcKs4tlpEKyP9a8RPhDi/kJ0i4xW4CYwnrUAoa9KyjCxAraGPD\nCJirYEeD3ugcDFER5i+iU5k=\n-----END PRIVATE KEY-----\n";

/// One route of [`FakeGitHub`]: requests whose first line contains
/// `contains` (and whose method matches, when set) get this answer.
#[derive(Debug, Clone)]
pub struct FakeGitHubRoute {
    /// The HTTP method to match, or an empty string for any method.
    pub method: &'static str,
    /// Substring of the request target to match.
    pub contains: &'static str,
    /// The HTTP status to answer.
    pub status: u16,
    /// The response body.
    pub body: &'static str,
}

/// A loopback HTTP server standing in for a GitHub API: installation
/// token minting and the pull/permission/comment routes the preview
/// flows ask, recording every request line it saw.
#[derive(Debug, Clone)]
pub struct FakeGitHub {
    port: u16,
    seen: std::sync::Arc<tokio::sync::Mutex<Vec<String>>>,
}

impl FakeGitHub {
    /// Start on a free loopback port serving `routes` (first match wins,
    /// 404 JSON otherwise).
    pub async fn start(routes: Vec<FakeGitHubRoute>) -> Self {
        let listener =
            tokio::net::TcpListener::bind("127.0.0.1:0").await.expect("bind fake github");
        let port = listener.local_addr().expect("fake github addr").port();
        let seen = std::sync::Arc::new(tokio::sync::Mutex::new(Vec::new()));
        let seen_loop = std::sync::Arc::clone(&seen);
        tokio::spawn(async move {
            loop {
                let Ok((stream, _)) = listener.accept().await else { return };
                let routes = routes.clone();
                let seen = std::sync::Arc::clone(&seen_loop);
                tokio::spawn(async move {
                    serve_fake(stream, routes, seen).await;
                });
            }
        });
        Self { port, seen }
    }

    /// The base URL an account names as its GitHub's API.
    #[must_use]
    pub fn base_url(&self) -> String {
        format!("http://127.0.0.1:{}", self.port)
    }

    /// Every request line seen, joined by newlines.
    pub async fn seen(&self) -> String {
        self.seen.lock().await.join("\n")
    }
}

async fn serve_fake(
    mut stream: tokio::net::TcpStream,
    routes: Vec<FakeGitHubRoute>,
    seen: std::sync::Arc<tokio::sync::Mutex<Vec<String>>>,
) {
    use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};
    let mut buf = Vec::new();
    let mut chunk = [0_u8; 8192];
    let header_end = loop {
        match stream.read(&mut chunk).await {
            Ok(0) | Err(_) => return,
            Ok(read) => buf.extend_from_slice(&chunk[..read]),
        }
        if let Some(pos) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
            let head = String::from_utf8_lossy(&buf[..pos]).to_lowercase();
            let len = head
                .lines()
                .find_map(|line| line.strip_prefix("content-length:"))
                .and_then(|value| value.trim().parse::<usize>().ok())
                .unwrap_or(0);
            if buf.len() >= pos + 4 + len {
                break pos;
            }
        }
    };
    let head = String::from_utf8_lossy(&buf[..header_end]).into_owned();
    let request_line = head.lines().next().unwrap_or_default().to_owned();
    seen.lock().await.push(request_line.clone());
    let hit = routes.iter().find(|route| {
        (route.method.is_empty() || request_line.starts_with(route.method))
            && request_line.contains(route.contains)
    });
    let (status, body) =
        hit.map_or((404_u16, "{\"message\":\"Not Found\"}"), |route| (route.status, route.body));
    let reason = match status {
        200 => "OK",
        201 => "Created",
        404 => "Not Found",
        _ => "Status",
    };
    let response = format!(
        "HTTP/1.1 {status} {reason}\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{body}",
        body.len()
    );
    let _ = stream.write_all(response.as_bytes()).await;
}

/// Seed one admin user and the organization it owns, for tests that
/// insert rows under foreign keys to both. Ids are the caller's, so
/// parallel tests in one schema stay apart.
///
/// # Errors
///
/// When either insert fails.
pub async fn seed_user_org(
    db: &sea_orm::DatabaseConnection,
    user_id: &str,
    org_id: &str,
) -> Result<(), sea_orm::DbErr> {
    use sea_orm::{ActiveModelTrait as _, Set};
    let now = chrono::Utc::now().naive_utc();
    oxploy_infra::db::entities::user::ActiveModel {
        id: Set(user_id.to_string()),
        first_name: Set("Test".to_string()),
        last_name: Set("user".to_string()),
        is_registered: Set(true),
        expiration_date: Set("2099-12-31".to_string()),
        created_at_text: Set(now.to_string()),
        created_at_ts: Set(now),
        two_factor_enabled: Set(None),
        email: Set(format!("{user_id}@test.invalid")),
        email_verified: Set(true),
        image: Set(None),
        banned: Set(None),
        ban_expires: Set(None),
        ban_reason: Set(None),
        updated_at: Set(now),
        role: Set("admin".to_string()),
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
    .await?;
    oxploy_infra::db::entities::organization::ActiveModel {
        id: Set(org_id.to_string()),
        name: Set("Test Org".to_string()),
        slug: Set(None),
        logo: Set(None),
        created_at: Set(now),
        metadata: Set(None),
        owner_id: Set(user_id.to_string()),
        default_role: Set(None),
    }
    .insert(db)
    .await?;
    Ok(())
}
