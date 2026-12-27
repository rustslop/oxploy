//! The panel as the client of the CLI sees it (PLT-024, PLT-025; P16.S07).
//!
//! [`generated`] is what `oxploy openapi --rust` prints from the OpenAPI document: the types of
//! the API, and one type per operation. [`Client`] calls an operation with the key `oxploy login`
//! saved, and opens the streams of the panel the same way. A command of the CLI talks to a panel
//! through nothing else, so an operation the document no longer has does not compile.

pub mod generated;

use std::fmt;
use std::result;
use std::time::Duration;

use anyhow::{Context, Result};
use clap::Args;
use futures_util::SinkExt;
use generated::sealed::Operation;
use serde::Serialize;
use serde_json::Value;
use tokio_tungstenite::tungstenite;

/// The file the key of `oxploy login` is saved to: `config.json` under `~/.config/oxploy`.
fn config_path() -> std::path::PathBuf {
    std::env::home_dir()
        .unwrap_or_else(|| std::path::PathBuf::from("."))
        .join(".config")
        .join("oxploy")
        .join("config.json")
}

/// What `oxploy login` saved.
#[derive(serde::Deserialize)]
struct Saved {
    server: String,
    api_key: String,
}

/// Save `key` for `server` where the commands of the CLI read it, readable by its owner only.
pub fn save_login(server: &str, key: &str, key_id: &str) -> Result<std::path::PathBuf> {
    let path = config_path();
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)
            .with_context(|| format!("could not make {}", parent.display()))?;
    }
    let saved = serde_json::json!({ "server": server, "api_key": key, "key_id": key_id });
    let mut options = std::fs::OpenOptions::new();
    options.write(true).create(true).truncate(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    let mut file =
        options.open(&path).with_context(|| format!("could not open {}", path.display()))?;
    let text = serde_json::to_string_pretty(&saved).context("could not write the login as JSON")?;
    std::io::Write::write_all(&mut file, text.as_bytes())
        .with_context(|| format!("could not write {}", path.display()))?;
    Ok(path)
}

/// The panel a command talks to, and the key it signs with.
#[derive(Args, Debug)]
pub struct PanelArgs {
    /// The panel, such as https://panel.example.com (https:// when it names no scheme).
    ///
    /// Defaults to the one `oxploy login` signed in to.
    #[arg(long, env = "OXPLOY_SERVER")]
    pub server: Option<String>,
    /// The API key that signs the requests.
    ///
    /// Defaults to the one `oxploy login` saved for that panel.
    #[arg(long, env = "OXPLOY_API_KEY", hide_env_values = true)]
    pub api_key: Option<String>,
}

/// Why a call did not answer.
#[derive(Debug)]
pub enum ClientError {
    /// No panel was named, and none is saved.
    NoPanel,
    /// What was passed does not make the request.
    Request(String),
    /// The panel could not be reached, or did not answer in time.
    Transport(String),
    /// The stream could not be opened.
    Socket(String),
    /// The panel refused, with the problem it states.
    Problem { status: u16, detail: String },
    /// The panel answered with a status that is not a success, and no problem.
    Status { status: u16, body: String },
    /// The answer is not what the OpenAPI document says it holds.
    Decode { status: u16, error: String },
}

impl fmt::Display for ClientError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NoPanel => write!(
                f,
                "no panel to talk to: pass --server, set OXPLOY_SERVER, or run `oxploy login`"
            ),
            Self::Request(message) => write!(f, "{message}"),
            Self::Transport(message) => write!(f, "the panel could not be reached: {message}"),
            Self::Socket(message) => write!(f, "the stream could not be opened: {message}"),
            Self::Problem { status, detail } => write!(f, "the panel answered {status}: {detail}"),
            Self::Status { status, body } => write!(f, "the panel answered {status}: {body}"),
            Self::Decode { status, error } => write!(
                f,
                "the panel answered {status} with what the OpenAPI document does not say it \
                 holds: {error}"
            ),
        }
    }
}

impl std::error::Error for ClientError {}

/// The panel's address with a scheme and without a trailing slash.
#[must_use]
pub fn normalized(raw: &str) -> String {
    let raw = raw.trim().trim_end_matches('/');
    if raw.contains("://") { raw.to_owned() } else { format!("https://{raw}") }
}

/// A stream of the panel: a WebSocket connection.
pub type Socket =
    tokio_tungstenite::WebSocketStream<tokio_tungstenite::MaybeTlsStream<tokio::net::TcpStream>>;

/// A connection to one panel.
#[derive(Debug, Clone)]
pub struct Client {
    http: reqwest::Client,
    /// The panel, with a scheme and no trailing slash.
    server: String,
    /// The key that signs every request, where one is known.
    key: Option<String>,
    /// How long one request may take.
    timeout: Duration,
}

impl Client {
    /// A client of `server` that signs nothing: for `oxploy login`, which has no key yet.
    pub fn anonymous(server: &str) -> Result<Self> {
        let http = reqwest::Client::builder()
            .connect_timeout(Duration::from_secs(20))
            .build()
            .context("could not make an HTTP client")?;
        Ok(Self { http, server: normalized(server), key: None, timeout: Duration::from_secs(30) })
    }

    /// The client of a command: the panel and the key it was given, else those of the saved
    /// login. A saved key is used for its own panel alone.
    pub fn signed_in(panel: &PanelArgs) -> Result<Self> {
        let saved = std::fs::read_to_string(config_path())
            .ok()
            .and_then(|text| serde_json::from_str::<Saved>(&text).ok())
            .filter(|saved| !saved.api_key.is_empty());
        let server = match panel.server.as_deref().map(normalized) {
            Some(server) => server,
            None => match &saved {
                Some(saved) => normalized(&saved.server),
                None => return Err(ClientError::NoPanel.into()),
            },
        };
        let key = panel.api_key.clone().or_else(|| {
            saved.filter(|saved| normalized(&saved.server) == server).map(|saved| saved.api_key)
        });
        let mut client = Self::anonymous(&server)?;
        client.key = key;
        Ok(client)
    }

    /// A client whose requests may take `timeout`, for a command that waits on the panel.
    #[must_use]
    pub fn waiting(mut self, timeout: Duration) -> Self {
        self.timeout = timeout;
        self
    }

    /// Call `operation` with its path parameters, its query and its body, and read what the
    /// panel answers as what the document says it holds.
    // The call reads as the operation with what it takes; the arguments are small, and `call`
    // only borrows them.
    #[allow(clippy::needless_pass_by_value)]
    pub async fn call<O>(
        &self,
        _operation: O,
        params: O::Params,
        query: O::Query,
        body: O::Body,
    ) -> result::Result<O::Ok, ClientError>
    where
        O: Operation,
    {
        let path = render_path(O::PATH, &params)?;
        let mut url = format!("{}{}{}", self.server, O::BASE, path);
        let query = encode_query(&query)?;
        if !query.is_empty() {
            url.push('?');
            url.push_str(&query);
        }
        let mut request = self.http.request(method_of(O::METHOD), &url);
        let body = serde_json::to_value(&body)
            .map_err(|e| ClientError::Request(format!("the body does not serialize: {e}")))?;
        if !body.is_null() {
            request = request.json(&body);
        }
        if let Some(key) = &self.key {
            request = request.bearer_auth(key);
        }
        let response = tokio::time::timeout(self.timeout, request.send())
            .await
            .map_err(|_| {
                ClientError::Transport(format!("no answer in {} seconds", self.timeout.as_secs()))
            })?
            .map_err(|e| ClientError::Transport(e.to_string()))?;
        let status = response.status().as_u16();
        let bytes = response.bytes().await.map_err(|e| ClientError::Transport(e.to_string()))?;
        if !(200..300).contains(&status) {
            return Err(refusal(status, &bytes));
        }
        O::decode(&bytes).map_err(|e| ClientError::Decode { status, error: e.to_string() })
    }

    pub(crate) async fn post(
        &self,
        path: &str,
        body: &Value,
    ) -> result::Result<Value, ClientError> {
        let mut request = self.http.post(format!("{}{path}", self.server)).json(body);
        if let Some(key) = &self.key {
            request = request.bearer_auth(key);
        }
        let response = tokio::time::timeout(self.timeout, request.send())
            .await
            .map_err(|_| {
                ClientError::Transport(format!("no answer in {} seconds", self.timeout.as_secs()))
            })?
            .map_err(|e| ClientError::Transport(e.to_string()))?;
        let status = response.status().as_u16();
        let bytes = response.bytes().await.map_err(|e| ClientError::Transport(e.to_string()))?;
        if !(200..300).contains(&status) {
            return Err(refusal(status, &bytes));
        }
        serde_json::from_slice(&bytes)
            .map_err(|e| ClientError::Decode { status, error: e.to_string() })
    }

    /// The address of the stream of `operation`: its path, with its parameters and its query.
    #[allow(clippy::needless_pass_by_value)]
    pub fn stream_address<O>(
        &self,
        _operation: O,
        params: O::Params,
        query: O::Query,
    ) -> result::Result<String, ClientError>
    where
        O: Operation,
    {
        let path = render_path(O::PATH, &params)?;
        let query = encode_query(&query)?;
        let (scheme, rest) =
            self.server.split_once("://").unwrap_or(("https", self.server.as_str()));
        let scheme = if scheme == "http" { "ws" } else { "wss" };
        let mut url = format!("{scheme}://{rest}{}{path}", O::BASE);
        if !query.is_empty() {
            url.push('?');
            url.push_str(&query);
        }
        Ok(url)
    }

    /// Open the stream of `operation`: one of the operations of `ws`, which upgrade to a
    /// WebSocket. A refusal before the upgrade is the problem the panel states.
    #[allow(clippy::needless_pass_by_value)]
    pub async fn open<O>(
        &self,
        operation: O,
        params: O::Params,
        query: O::Query,
    ) -> result::Result<Socket, ClientError>
    where
        O: Operation,
    {
        use tungstenite::client::IntoClientRequest as _;

        let address = self.stream_address(operation, params, query)?;
        // A hand-built request passes through tungstenite unchanged, without
        // the handshake headers (Host, Upgrade, Sec-WebSocket-Key, version)
        // the URI conversion adds: the panel then cannot upgrade and the
        // handshake dies with a protocol error instead of its refusal
        // (found by cli_everyday ssh). Start from the URI conversion, then
        // add the key.
        let mut request = address.as_str().into_client_request().map_err(|e| {
            ClientError::Request(format!("the address of the stream is not valid: {e}"))
        })?;
        if let Some(key) = &self.key {
            let value = tungstenite::http::HeaderValue::from_str(&format!("Bearer {key}"))
                .map_err(|e| {
                    ClientError::Request(format!("the api key is not a header value: {e}"))
                })?;
            request.headers_mut().insert(tungstenite::http::header::AUTHORIZATION, value);
        }
        let opened = tokio::time::timeout(
            Duration::from_secs(20),
            tokio_tungstenite::connect_async(request),
        )
        .await
        .map_err(|_| ClientError::Socket("no answer in 20 seconds".to_owned()))?;
        match opened {
            Ok((socket, _)) => Ok(socket),
            Err(tungstenite::Error::Http(answer)) => {
                let status = answer.status().as_u16();
                let body = answer.into_body().unwrap_or_default();
                Err(refusal(status, &body))
            }
            Err(error) => Err(ClientError::Socket(error.to_string())),
        }
    }
}

/// `method` as reqwest makes a request with it.
fn method_of(method: generated::Method) -> reqwest::Method {
    match method {
        generated::Method::Get => reqwest::Method::GET,
        generated::Method::Post => reqwest::Method::POST,
        generated::Method::Put => reqwest::Method::PUT,
        generated::Method::Patch => reqwest::Method::PATCH,
        generated::Method::Delete => reqwest::Method::DELETE,
        generated::Method::Options => reqwest::Method::OPTIONS,
        generated::Method::Head => reqwest::Method::HEAD,
        generated::Method::Trace => reqwest::Method::TRACE,
    }
}

/// `template` with each `{name}` replaced by the parameter of that name, encoded for a path.
///
/// A parameter the document gives the path that the path does not have refuses the call: the
/// document is wrong about where it goes (PLT-030), and sending it nowhere would drop it.
fn render_path(template: &str, params: &impl Serialize) -> result::Result<String, ClientError> {
    let params = serde_json::to_value(params)
        .map_err(|e| ClientError::Request(format!("the path parameters do not serialize: {e}")))?;
    let missing = |name: &str| {
        ClientError::Request(format!("the path parameter `{name}` of `{template}` is missing"))
    };
    let text = |value: &Value, name: &str| -> result::Result<String, ClientError> {
        match value {
            Value::String(text) => Ok(text.clone()),
            Value::Number(number) => Ok(number.to_string()),
            Value::Bool(flag) => Ok(flag.to_string()),
            _ => Err(missing(name)),
        }
    };
    let mut out = String::new();
    let mut rest = template;
    while let Some(start) = rest.find('{') {
        let end = rest[start..]
            .find('}')
            .map(|end| start + end)
            .ok_or_else(|| ClientError::Request(format!("`{template}` is not a path template")))?;
        let name = &rest[start + 1..end];
        let value =
            params.get(name).filter(|value| !value.is_null()).ok_or_else(|| missing(name))?;
        out.push_str(&rest[..start]);
        out.push_str(&percent_encode(&text(value, name)?));
        rest = &rest[end + 1..];
    }
    out.push_str(rest);
    if let Value::Object(members) = &params
        && let Some(name) = members.keys().find(|name| !template.contains(&format!("{{{name}}}")))
    {
        return Err(ClientError::Request(format!(
            "the OpenAPI document gives `{template}` the path parameter `{name}`, which its path \
             does not have (PLT-030): the call is not made, as the parameter would be dropped"
        )));
    }
    Ok(out)
}

/// The digits a byte is written in, after `%`, in a path.
const HEX: &[u8; 16] = b"0123456789ABCDEF";

/// `text` as one segment of a path: what a URL does not keep, as bytes in `%XX`.
fn percent_encode(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for byte in text.bytes() {
        if byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'.' | b'_' | b'~') {
            out.push(char::from(byte));
        } else {
            out.push('%');
            out.push(char::from(HEX[usize::from(byte >> 4)]));
            out.push(char::from(HEX[usize::from(byte & 0x0F)]));
        }
    }
    out
}

/// `query` as a query string, without the `?`.
fn encode_query(query: &impl Serialize) -> result::Result<String, ClientError> {
    serde_urlencoded::to_string(query)
        .map_err(|e| ClientError::Request(format!("the query does not serialize: {e}")))
}

/// The error of an answer whose `status` is not a success: the problem it states, where it
/// states one.
fn refusal(status: u16, body: &[u8]) -> ClientError {
    let problem = serde_json::from_slice::<Value>(body).ok();
    let detail = problem
        .as_ref()
        .and_then(|problem| problem.get("detail")?.as_str().map(ToOwned::to_owned))
        .map(|detail| match problem.as_ref().and_then(|problem| problem.get("errors")) {
            Some(errors) if !errors.is_null() => format!("{detail} ({errors})"),
            _ => detail,
        });
    detail.map_or_else(
        || ClientError::Status {
            status,
            body: String::from_utf8_lossy(body).chars().take(2000).collect(),
        },
        |detail| ClientError::Problem { status, detail },
    )
}

/// Send `message` on `socket`, and say when that could not be done.
pub async fn send(
    socket: &mut Socket,
    message: tungstenite::Message,
) -> result::Result<(), ClientError> {
    socket.send(message).await.map_err(|error| ClientError::Socket(error.to_string()))
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
mod tests {
    use super::*;
    use generated::operations::{GetApplications, GetApplicationsQuery};
    use tokio::io::{AsyncReadExt, AsyncWriteExt};

    #[test]
    fn get_applications_query_encodes_filters_in_the_query_string() {
        let query = GetApplicationsQuery {
            project_id: Some("proj_1".to_string()),
            environment_id: None,
            page: None,
            per_page: None,
        };
        let encoded = encode_query(&query).expect("query encodes");
        assert_eq!(encoded, "project_id=proj_1", "{encoded}");
        assert_eq!(render_path("/applications", &()).expect("path renders"), "/applications");
    }

    #[tokio::test]
    async fn get_applications_sends_project_id_in_the_query_string() {
        use std::sync::{Arc, Mutex};
        let seen: Arc<Mutex<String>> = Arc::new(Mutex::new(String::new()));
        let recorded = seen.clone();
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let server = tokio::spawn(async move {
            let (mut stream, _) = listener.accept().await.expect("accept");
            let mut buf = vec![0u8; 8192];
            let n = stream.read(&mut buf).await.expect("read");
            *recorded.lock().unwrap() = String::from_utf8_lossy(&buf[..n]).into_owned();
            let body = r#"{"data":[],"page":1,"per_page":25,"total":0,"total_pages":0}"#;
            let reply = format!(
                "HTTP/1.1 200 OK\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{body}",
                body.len()
            );
            stream.write_all(reply.as_bytes()).await.expect("write");
        });
        let client = Client::anonymous(&format!("http://127.0.0.1:{port}")).expect("client");
        let query =
            GetApplicationsQuery { project_id: Some("proj_42".to_string()), ..Default::default() };
        let answer: generated::schemas::PaginatedResponse_ApplicationResponse =
            client.call(GetApplications, (), query, ()).await.expect("call succeeds");
        assert_eq!(answer.total, 0);
        server.await.expect("server task");
        let request = seen.lock().unwrap().clone();
        assert!(
            request.starts_with("GET /api/v1/applications?project_id=proj_42"),
            "request line: {request}"
        );
    }

    #[test]
    fn a_path_parameter_the_path_does_not_name_refuses_the_call() {
        #[derive(Serialize)]
        struct WrongParams {
            project_id: String,
        }
        let err = render_path("/applications", &WrongParams { project_id: "p1".to_string() })
            .expect_err("must refuse");
        assert!(err.to_string().contains("project_id"), "{err}");
    }

    /// The full application (the one oxploy serve runs) must let this client's
    /// WebSocket upgrade reach its handler: a refusal before the upgrade comes
    /// back as the panel's problem, never as a transport protocol error
    /// (cli_everyday ssh, found live: the upgrade died in the handshake).
    #[tokio::test]
    async fn ws_open_reaches_the_handler_through_the_full_app() {
        use sea_orm::{ActiveModelTrait, Set};
        if oxploy_test_support::skip_without_database().await {
            return;
        }
        let db = oxploy_test_support::db::create_test_db_core().await;
        let now = chrono::Utc::now().naive_utc();
        let user_id = "01ARZ3NDEKTSV4RRFFQ69G5FAV";
        oxploy_infra::db::entities::user::ActiveModel {
            id: Set(user_id.to_string()),
            first_name: Set("Ws".to_string()),
            last_name: Set("Test".to_string()),
            is_registered: Set(true),
            expiration_date: Set("2099-12-31".to_string()),
            created_at_text: Set(now.to_string()),
            created_at_ts: Set(now),
            two_factor_enabled: Set(None),
            email: Set("ws-test@test".to_string()),
            email_verified: Set(true),
            image: Set(None),
            banned: Set(None),
            ban_reason: Set(None),
            ban_expires: Set(None),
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
        .insert(&db)
        .await
        .unwrap();
        let raw_key = "oxploy_wshandshaketestkey1";
        let key_body = raw_key.strip_prefix("oxploy_").unwrap();
        oxploy_infra::db::entities::api_key::ActiveModel {
            id: Set("ws-test-key".to_string()),
            name: Set(Some("ws-test".to_string())),
            start: Set(Some(key_body.get(..8).unwrap().to_string())),
            prefix: Set(Some(key_body.get(..8).unwrap().to_string())),
            key: Set(oxploy_auth::hash_api_key(raw_key)),
            config_id: Set("default".to_string()),
            reference_id: Set(user_id.to_string()),
            refill_interval: Set(None),
            refill_amount: Set(None),
            last_refill_at: Set(None),
            enabled: Set(Some(true)),
            rate_limit_enabled: Set(None),
            rate_limit_time_window: Set(None),
            rate_limit_max: Set(None),
            request_count: Set(None),
            remaining: Set(None),
            last_request: Set(None),
            expires_at: Set(None),
            created_at: Set(now),
            updated_at: Set(now),
            permissions: Set(None),
            metadata: Set(None),
            scopes: Set(Some(serde_json::json!(["root"]))),
            legacy_root_warning: Set(false),
            limit_projects: Set(None),
            limit_services: Set(None),
            expiration_warning_sent_at: Set(None),
        }
        .insert(&db)
        .await
        .unwrap();
        let state = oxploy_api::state::AppState::new_test(db);
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let app = oxploy_api::app(state);
        tokio::spawn(async move {
            axum::serve(
                listener,
                app.into_make_service_with_connect_info::<std::net::SocketAddr>(),
            )
            .await
            .unwrap();
        });
        let mut client = Client::anonymous(&format!("http://127.0.0.1:{port}")).unwrap();
        client.key = Some(raw_key.to_string());
        let opened = client
            .open(
                generated::operations::GetWsDockerContainerTerminalById,
                generated::operations::GetWsDockerContainerTerminalByIdParams {
                    id: "nonexistent-container".to_string(),
                },
                generated::operations::GetWsDockerContainerTerminalByIdQuery::default(),
            )
            .await;
        match opened {
            Ok(_socket) => {}
            Err(ClientError::Problem { .. }) => {}
            Err(other) => {
                panic!("the upgrade died in the handshake instead of reaching the handler: {other}")
            }
        }
    }
}
