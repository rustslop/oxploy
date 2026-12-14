//! The first-run setup token (IAM-037).
//!
//! It made the first administrator (the harness used the one
//! `oxploy setup-token` prints); a second setup is refused, and once an
//! administrator exists the CLI issues no new token.

use futures_util::future::BoxFuture;

use crate::Failure;
use crate::env::Env;

/// The scenario: a second setup is refused and the CLI issues no new token.
pub fn run(env: &mut Env) -> BoxFuture<'_, Result<(), Failure>> {
    Box::pin(async move {
        env.section("A second first admin");
        let anonymous = crate::api::ApiClient::anonymous(&env.api_base())?;
        let body = serde_json::json!({
            "email": "second-admin@example.com",
            "password": env.admin_password(),
            "name": "Second",
        });
        let response = anonymous.post("admin/setup", body).await?;
        env.eq("a second admin/setup is refused (no first run left)", &response.code(), &409);

        env.section("The CLI after the first admin");
        let output =
            env.oxploy(&["setup-token"]).await.map_err(|error| Failure::new(error.to_string()))?;
        let stdout = String::from_utf8_lossy(&output.stdout);
        let token_line = stdout.lines().map(str::trim).rfind(|line| !line.is_empty()).unwrap_or("");
        env.is(
            "setup-token prints no token once an administrator exists",
            !output.status.success() || !token_line.contains('-'),
            || format!("status {} stdout: {token_line}", output.status),
        );
        Ok(())
    })
}
