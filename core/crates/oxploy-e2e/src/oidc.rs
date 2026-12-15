//! A stand-in for an OpenID Connect provider the panel and its forward auth
//! talk to.
//!
//! The panel stores the issuer and the endpoint URLs of an SSO provider, and
//! the auth service it deploys (oauth2-proxy) reads the discovery document of
//! the issuer when it starts. The stand-in answers that document, its JWKS,
//! and the authorize, token and userinfo endpoints, so the forward-auth form
//! deploys a running auth service without a real identity provider. It runs
//! on the runner host, and the auth service inside the throwaway Docker host
//! reaches it through the bridge network's gateway, which is the issuer URL
//! the ready line carries.

use std::net::SocketAddr;
use std::sync::{Arc, Mutex, PoisonError};

use axum::Router;
use axum::extract::State;
use axum::response::IntoResponse;
use axum::response::Response;
use axum::routing::{get, post};
use serde_json::Value;
use tokio::net::TcpListener;
use tokio::task::JoinHandle;

use crate::E2eError;

/// An OpenID Connect stand-in on a free port.
#[derive(Debug)]
pub struct Oidc {
    addr: SocketAddr,
    issuer: Issuer,
    server: Option<JoinHandle<std::io::Result<()>>>,
}

/// The issuer URL the discovery document names, shared so the caller can
/// name the address its clients actually reach (the bridge gateway) once
/// the bound port is known: a document naming the `0.0.0.0` it bound is
/// refused by a client that configured the gateway address.
type Issuer = Arc<Mutex<String>>;

impl Oidc {
    /// Start the stand-in on a free port, bound so that the throwaway Docker
    /// host reaches it through the bridge network's gateway.
    ///
    /// # Errors
    ///
    /// When no port can be bound.
    pub async fn start() -> Result<Self, E2eError> {
        let listener = TcpListener::bind(("0.0.0.0", 0)).await?;
        let addr = listener.local_addr()?;
        let issuer: Issuer = Arc::new(Mutex::new(format!("http://{addr}")));
        let router = Router::new()
            .route("/.well-known/openid-configuration", get(discovery))
            .route("/authorize", get(authorize))
            .route("/token", post(token))
            .route("/userinfo", get(userinfo))
            .route("/jwks", get(jwks))
            .with_state(issuer.clone());
        let server = tokio::spawn(async move { axum::serve(listener, router).await });
        Ok(Self { addr, issuer, server: Some(server) })
    }

    /// Name `issuer` in the discovery document from now on: the address the
    /// clients inside the throwaway host reach the stand-in at.
    pub fn set_issuer(&self, issuer: String) {
        *self.issuer.lock().unwrap_or_else(PoisonError::into_inner) = issuer;
    }

    /// Where the stand-in answers on this machine.
    #[must_use]
    pub fn url(&self) -> String {
        format!("http://{}", self.addr)
    }

    /// Stop serving.
    pub async fn stop(mut self) {
        if let Some(server) = self.server.take() {
            server.abort();
            let _ = server.await;
        }
    }
}

/// The issuer URL as the discovery document names it right now.
fn issuer_now(issuer: &Issuer) -> String {
    issuer.lock().unwrap_or_else(PoisonError::into_inner).clone()
}

/// The discovery document oauth2-proxy reads when the auth service starts.
async fn discovery(axum::extract::State(issuer): axum::extract::State<Issuer>) -> Response {
    let issuer = issuer_now(&issuer);
    axum::Json(serde_json::json!({
        "issuer": issuer,
        "authorization_endpoint": format!("{issuer}/authorize"),
        "token_endpoint": format!("{issuer}/token"),
        "userinfo_endpoint": format!("{issuer}/userinfo"),
        "jwks_uri": format!("{issuer}/jwks"),
        "scopes_supported": ["openid", "email", "profile"],
        "response_types_supported": ["code"],
        "subject_types_supported": ["public"],
        "id_token_signing_alg_values_supported": ["RS256"],
        "code_challenge_methods_supported": ["S256"],
    }))
    .into_response()
}

/// The authorization endpoint: the code a sign-in flow would carry back.
async fn authorize(axum::extract::State(issuer): axum::extract::State<Issuer>) -> Response {
    let issuer = issuer_now(&issuer);
    let query = "code=e2e-oidc-code&scope=openid%20email%20profile";
    Response::builder()
        .status(302)
        .header("location", format!("{issuer}/callback?{query}"))
        .body(axum::body::Body::empty())
        .unwrap_or_else(|_| axum::http::StatusCode::INTERNAL_SERVER_ERROR.into_response())
}

/// The token endpoint: an id token and the access token of a signed-in user.
async fn token() -> Response {
    axum::Json(serde_json::json!({
        "access_token": "e2e-oidc-access-token",
        "token_type": "Bearer",
        "expires_in": 3600,
        "id_token": "e2e.oidc.id.token",
    }))
    .into_response()
}

/// The claims of the signed-in user.
async fn userinfo() -> Response {
    axum::Json(serde_json::json!({
        "sub": "e2e-user",
        "email": "e2e@example.com",
        "email_verified": true,
        "preferred_username": "e2e",
    }))
    .into_response()
}

/// The keys the id token would be checked against.
async fn jwks() -> Response {
    axum::Json(Value::Object(
        serde_json::json!({ "keys": [] }).as_object().cloned().unwrap_or_default(),
    ))
    .into_response()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn the_discovery_document_names_the_issuer_and_the_endpoints() {
        let stand_in = Oidc::start().await.unwrap();
        let http = reqwest::Client::new();
        let document: Value = http
            .get(format!("{}/.well-known/openid-configuration", stand_in.url()))
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        assert_eq!(document["issuer"], stand_in.url());
        assert_eq!(document["jwks_uri"], format!("{}/jwks", stand_in.url()));
        // Renamed to the address a client inside the throwaway host reaches:
        // the document a client that configured that issuer is handed.
        stand_in.set_issuer("http://172.17.0.1:9999".to_owned());
        let renamed: Value = http
            .get(format!("{}/.well-known/openid-configuration", stand_in.url()))
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        assert_eq!(renamed["issuer"], "http://172.17.0.1:9999");
        assert_eq!(renamed["jwks_uri"], "http://172.17.0.1:9999/jwks");
        let token: Value = http
            .post(format!("{}/token", stand_in.url()))
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        assert_eq!(token["token_type"], "Bearer");
        stand_in.stop().await;
    }
}
