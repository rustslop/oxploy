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
