//! The MCP server of the panel (PLT-017, P16.S06): the API of the panel as tools of the Model
//! Context Protocol, over Streamable HTTP at `/mcp`.
//!
//! No tool is written by hand. [`catalog`] reads the document of [`crate::docs::openapi_json`],
//! the one `GET /api/openapi.json` serves, so a tool cannot drift from the API: an operation the
//! document does not have cannot be found, described or called, and a parameter is described as
//! the document states it. A call is a request to the router of the panel itself
//! ([`crate::build_app`]) with the caller's API token, so it meets every check a request from
//! the network meets: the scopes of the token against the method, the rights of its owner, the
//! masking of secrets, the rate limits and the audit log.
//!
//! Four tools open the whole API. `search_api_operations` and `describe_api_operation` find an
//! operation and state what it takes; `call_read_operation` calls one that reads and
//! `call_write_operation` one that writes. Read operations are there for every token. A write
//! needs the `write` scope of the token and the instance toggle `is_mcp_write_enabled`, which is
//! off until an administrator turns it on at `PUT /api/v1/settings/mcp`; without both, the
//! write tool is absent and a call of it is refused.

#![allow(missing_docs)]

use axum::Json;
use axum::Router;
use axum::body::Body;
use axum::extract::{ConnectInfo, Extension, Request, State};
use axum::http::header::{ACCEPT, ALLOW, AUTHORIZATION, CONTENT_TYPE, ORIGIN};
use axum::http::request::Parts;
use axum::http::{HeaderValue, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::post;
use garde::Validate;
use oxploy_auth::TokenScopes;
use oxploy_infra::db::entities::web_server_settings;
use sea_orm::{ActiveModelTrait, Set};
use serde::Deserialize;
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write as _;
use std::net::{IpAddr, SocketAddr};
use std::sync::{Arc, LazyLock};
use std::time::Duration;
use tower::ServiceExt as _;
use tracing::instrument;

use crate::error::ApiError;
use crate::extractors::AuthUser;
use crate::state::AppState;

/// The protocol revisions this server speaks. Every method it answers is the same in the three.
const PROTOCOL_VERSIONS: [&str; 3] = ["2025-03-26", "2025-06-18", "2025-11-25"];
/// The revision a request that names none is answered as, as the specification asks.
const FIRST_PROTOCOL_VERSION: &str = "2025-03-26";
/// What `initialize` answers when it asks for a revision this server does not speak.
const LATEST_PROTOCOL_VERSION: &str = "2025-11-25";

/// JSON-RPC 2.0 error codes.
const INVALID_REQUEST: i64 = -32600;
const METHOD_NOT_FOUND: i64 = -32601;
const INVALID_PARAMS: i64 = -32602;

/// The tool that finds operations.
const SEARCH: &str = "search_api_operations";
/// The tool that describes one operation.
const DESCRIBE: &str = "describe_api_operation";
/// The tool that calls an operation that reads.
const READ: &str = "call_read_operation";
/// The tool that calls an operation that writes.
const WRITE: &str = "call_write_operation";

/// The largest request the endpoint reads: what the API allows a request body.
const MAX_REQUEST_BYTES: usize = 2 * 1024 * 1024;
/// The largest answer of the API a tool returns, in bytes. A larger one is cut and says so.
const MAX_ANSWER_BYTES: usize = 1024 * 1024;
/// How long a tool call waits for the API. The operation goes on when the call stops waiting.
const CALL_TIMEOUT: Duration = Duration::from_secs(50);
/// How many operations `search_api_operations` returns when `limit` is left out, and at most.
const DEFAULT_LIMIT: usize = 40;
const MAX_LIMIT: usize = 100;
/// How far a description follows a `$ref` before it leaves the `$ref` as it is.
const INLINE_DEPTH: u8 = 8;

/// The methods of the operations, the ones that read first.
const METHODS: [&str; 6] = ["get", "head", "post", "put", "patch", "delete"];
/// The methods that read. Every other method writes.
const READ_METHODS: [&str; 2] = ["get", "head"];

/// The OpenAPI document the tools are read from, built once: it changes only with the build.
static DOCUMENT: LazyLock<Result<Value, serde_json::Error>> =
    LazyLock::new(crate::docs::openapi_json);

/// `POST /mcp`, `GET /mcp` and `DELETE /mcp`.
pub fn routes(state: AppState) -> Router<AppState> {
    let api = Arc::new(crate::build_app(state.clone(), false));
    Router::new()
        .route("/mcp", post(mcp_post).get(mcp_get).delete(mcp_delete))
        .layer(Extension(api))
        .route_layer(axum::middleware::from_fn(crate::error::shape_problem_json))
        .with_state(state)
}

/// What the handlers of `/mcp` work with: the state of the panel, and the router a tool call is
/// sent to.
#[derive(Debug)]
struct McpState {
    state: AppState,
    api: Arc<Router>,
}

/// Whether a token may call an operation that writes, and when not, why.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Writes {
    Allowed,
    ToggleOff,
    NoScope,
}

impl Writes {
    fn allowed(self) -> bool {
        self == Self::Allowed
    }

    /// Why `call_write_operation` is absent, when it is.
    fn refusal(self) -> Option<&'static str> {
        match self {
            Self::Allowed => None,
            Self::ToggleOff => Some(
                "MCP writes are off on this instance. An administrator turns them on with PUT /api/v1/settings/mcp",
            ),
            Self::NoScope => Some("this token has no `write` scope"),
        }
    }
}

/// What a request to the endpoint established before its body was read.
#[derive(Debug, Clone)]
struct Admitted {
    /// The `Authorization` header of the request, put on every call the request makes.
    authorization: HeaderValue,
    /// The protocol revision the answer is written for.
    protocol: &'static str,
    /// Whether the token may call an operation that writes.
    writes: Writes,
    /// The address the request came from, put on every call the request makes.
    client_ip: Option<IpAddr>,
}

impl Admitted {
    /// What the request may do, once the instance setting `toggle` is read.
    fn new(
        parts: &Parts,
        auth: &AuthUser,
        protocol: &'static str,
        toggle: bool,
    ) -> Result<Self, Response> {
        let authorization = parts.headers.get(AUTHORIZATION).cloned().ok_or_else(|| {
            ApiError::Internal("the token was read from a header that is gone".to_owned())
                .into_response()
        })?;
        let scope = auth.token_scopes().is_some_and(TokenScopes::allows_write);
        let writes = match (toggle, scope) {
            (true, true) => Writes::Allowed,
            (false, _) => Writes::ToggleOff,
            (true, false) => Writes::NoScope,
        };
        Ok(Self {
            authorization,
            protocol,
            writes,
            client_ip: crate::extractors::extract_client_ip(parts),
        })
    }

    /// Whether an operation of the API is one this token may call: every operation that reads,
    /// and one that writes only when the token may write.
    fn allows(&self, operation: Operation<'_>) -> bool {
        !operation.write || self.writes.allowed()
    }
}

/// The checks every request to the endpoint passes, whatever its method: the origin, the token
/// and the protocol revision. Answers the request itself when one of them fails.
async fn authenticate(
    parts: &Parts,
    state: &AppState,
) -> Result<(AuthUser, &'static str), Response> {
    let own_origin = crate::admin_origin(&state.config.admin_url);
    if let Some(origin) = parts.headers.get(ORIGIN).and_then(|value| value.to_str().ok())
        && origin != own_origin
    {
        return Err(ApiError::Forbidden(format!("origin {origin} may not call the MCP endpoint"))
            .into_response());
    }
    let auth = crate::extractors::authenticate_api_token(parts, &state.db)
        .await
        .map_err(ApiError::into_response)?
        .ok_or_else(|| ApiError::Unauthorized.into_response())?;
    let requested = parts.headers.get("mcp-protocol-version").and_then(|value| value.to_str().ok());
    if let Some(version) = requested
        && !PROTOCOL_VERSIONS.contains(&version)
    {
        return Err(ApiError::BadRequest(format!(
            "MCP protocol version {version} is not supported; this server speaks {}",
            PROTOCOL_VERSIONS.join(", ")
        ))
        .into_response());
    }
    let protocol = PROTOCOL_VERSIONS
        .iter()
        .copied()
        .find(|known| Some(*known) == requested)
        .unwrap_or(FIRST_PROTOCOL_VERSION);
    Ok((auth, protocol))
}

/// `POST /mcp`: one JSON-RPC request, answered with JSON, or with the one event of a stream
/// for a client that takes no JSON.
#[instrument(skip_all)]
#[utoipa::path(
    post,
    path = "/mcp",
    operation_id = "mcp_mcp_post",
    tag = "mcp",
    servers((url = "/")),
    security(("bearerAuth" = [])),
    responses(
        (status = OK, description = "The answer to `initialize`, `ping`, `tools/list` or `tools/call`, as JSON or as one SSE event."),
        (status = ACCEPTED, description = "A notification, which is not answered."),
        (status = BAD_REQUEST, description = "The body is not one JSON-RPC request, or the protocol revision is not supported."),
        (status = UNAUTHORIZED, description = "No API token, or one that is disabled or expired."),
        (status = FORBIDDEN, description = "An origin the panel does not serve, or a token the API refuses."),
    ),
)]
async fn mcp_post(
    State(state): State<AppState>,
    Extension(api): Extension<Arc<Router>>,
    req: Request,
) -> Response {
    let mcp = McpState { state, api };
    let (parts, body) = req.into_parts();
    let (auth, protocol) = match authenticate(&parts, &mcp.state).await {
        Ok(admitted) => admitted,
        Err(response) => return response,
    };
    let toggle = match is_mcp_write_enabled(&mcp.state.db).await {
        Ok(toggle) => toggle,
        Err(error) => return error.into_response(),
    };
    let admitted = match Admitted::new(&parts, &auth, protocol, toggle) {
        Ok(admitted) => admitted,
        Err(response) => return response,
    };
    let bytes = match axum::body::to_bytes(body, MAX_REQUEST_BYTES).await {
        Ok(bytes) => bytes,
        Err(error) => {
            return rpc_error(
                None,
                INVALID_REQUEST,
                format!("the body is not read: {error}"),
                &parts,
                &admitted,
            );
        }
    };
    let request: Value = match serde_json::from_slice(&bytes) {
        Ok(request) => request,
        Err(error) => {
            return rpc_error(
                None,
                INVALID_REQUEST,
                format!("the body is not JSON: {error}"),
                &parts,
                &admitted,
            );
        }
    };
    match reply(&request, &admitted, &mcp).await {
        Reply::Notification => StatusCode::ACCEPTED.into_response(),
        Reply::Result(result) => rpc_result(request_id(&request), result, &parts, &admitted),
        Reply::Error(code, message) => {
            rpc_error(request_id(&request), code, message, &parts, &admitted)
        }
    }
}

/// `GET /mcp`: this server opens no stream.
#[instrument(skip_all)]
#[utoipa::path(
    get,
    path = "/mcp",
    operation_id = "mcp_mcp_get",
    tag = "mcp",
    servers((url = "/")),
    security(("bearerAuth" = [])),
    responses((status = METHOD_NOT_ALLOWED, description = "The server is stateless and opens no stream: send every request to `POST /mcp`.")),
)]
async fn mcp_get(
    State(state): State<AppState>,
    Extension(api): Extension<Arc<Router>>,
    req: Request,
) -> Response {
    let mcp = McpState { state, api };
    let (parts, _body) = req.into_parts();
    match authenticate(&parts, &mcp.state).await {
        Ok(_) => no_stream(),
        Err(response) => response,
    }
}

/// `DELETE /mcp`: this server holds no session to end.
#[instrument(skip_all)]
#[utoipa::path(
    delete,
    path = "/mcp",
    operation_id = "mcp_mcp_delete",
    tag = "mcp",
    servers((url = "/")),
    security(("bearerAuth" = [])),
    responses((status = METHOD_NOT_ALLOWED, description = "The server is stateless and holds no session: send every request to `POST /mcp`.")),
)]
async fn mcp_delete(
    State(state): State<AppState>,
    Extension(api): Extension<Arc<Router>>,
    req: Request,
) -> Response {
    let mcp = McpState { state, api };
    let (parts, _body) = req.into_parts();
    match authenticate(&parts, &mcp.state).await {
        Ok(_) => no_stream(),
        Err(response) => response,
    }
}

/// The answer to a request for the stream or the session of a stateless server, which the
/// specification lets a server give.
fn no_stream() -> Response {
    let status = StatusCode::METHOD_NOT_ALLOWED;
    (
        status,
        [(ALLOW, "POST"), (CONTENT_TYPE, "application/problem+json")],
        json!({
            "type": "about:blank",
            "title": "Method Not Allowed",
            "status": status.as_u16(),
            "detail": "this MCP server is stateless: it opens no stream and holds no session. Send every request to POST /mcp",
        })
        .to_string(),
    )
        .into_response()
}

/// What came of reading one JSON-RPC request.
enum Reply {
    /// A notification, which the specification says not to answer.
    Notification,
    Result(Value),
    Error(i64, String),
}

/// The `id` of a request, or `None` for a notification.
fn request_id(request: &Value) -> Option<Value> {
    request.get("id").filter(|id| !id.is_null()).cloned()
}

/// One JSON-RPC request, answered.
async fn reply(request: &Value, admitted: &Admitted, mcp: &McpState) -> Reply {
    let Some(object) = request.as_object() else {
        return Reply::Error(
            INVALID_REQUEST,
            "the body is one JSON-RPC 2.0 request object".to_owned(),
        );
    };
    if object.get("jsonrpc").and_then(Value::as_str) != Some("2.0") {
        return Reply::Error(INVALID_REQUEST, "jsonrpc is \"2.0\"".to_owned());
    }
    let Some(method) = object.get("method").and_then(Value::as_str) else {
        return Reply::Error(INVALID_REQUEST, "the request names no method".to_owned());
    };
    if request_id(request).is_none() {
        return Reply::Notification;
    }
    let params = object.get("params").cloned().unwrap_or(Value::Null);
    let result = match method {
        "initialize" => initialize(&params),
        "ping" => json!({}),
        "tools/list" => json!({ "tools": tool_list(admitted.writes.allowed()) }),
        "tools/call" => match call_tool(&params, admitted, mcp).await {
            Ok(result) => result,
            Err((code, message)) => return Reply::Error(code, message),
        },
        other => {
            return Reply::Error(
                METHOD_NOT_FOUND,
                format!("this MCP server has no method {other}"),
            );
        }
    };
    Reply::Result(result)
}

/// What `initialize` answers: the revision agreed on, what the server can do, and its name. A
/// revision this server does not speak is answered with the newest one it does.
fn initialize(params: &Value) -> Value {
    let asked = params.get("protocolVersion").and_then(Value::as_str);
    let agreed = PROTOCOL_VERSIONS
        .iter()
        .copied()
        .find(|known| Some(*known) == asked)
        .unwrap_or(LATEST_PROTOCOL_VERSION);
    json!({
        "protocolVersion": agreed,
        "capabilities": { "tools": { "listChanged": false } },
        "serverInfo": { "name": "oxploy", "title": "Oxploy", "version": env!("CARGO_PKG_VERSION") },
    })
}

/// The tools, with the one that writes only for a token that may call an operation that writes.
fn tool_list(writes: bool) -> Vec<Value> {
    let path = json!({ "type": "string", "description": "The path of the operation, with its {parameters}, as search_api_operations returned it." });
    let path_params = json!({
        "type": "object",
        "description": "A value for each {parameter} of the path.",
        "additionalProperties": { "type": ["string", "number", "boolean"] },
    });
    let query = json!({
        "type": "object",
        "description": "The query string, as names and values. An array gives the name more than once.",
    });
    let mut tools = vec![
        json!({
            "name": SEARCH,
            "title": "Search the API of the panel",
            "description": "Find the operations of this Oxploy panel's API by words of their path, operation id (the module of the handler and its name, such as application_list_applications) or tag; every word must match, whatever its case. It lists what this token may call: read operations always, write operations only when the instance lets MCP write and the token has the `write` scope. Describe an operation before you call it. With no `query` and no `tag`, it lists the tags.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "query": { "type": "string", "description": "The words to find in the path, the operation id and the tags." },
                    "tag": { "type": "string", "description": "Only the operations of this tag." },
                    "kind": { "type": "string", "enum": ["read", "write"], "description": "Only the operations that read, or only those that write." },
                    "limit": { "type": "integer", "minimum": 1, "maximum": MAX_LIMIT, "description": "How many to return. 40 when left out." }
                },
                "additionalProperties": false
            },
            "annotations": { "title": "Search the API of the panel", "readOnlyHint": true }
        }),
        json!({
            "name": DESCRIBE,
            "title": "Describe an operation of the API",
            "description": "Describe one operation of this panel's API as its OpenAPI document states it: every path and query parameter with what it takes, the request body, and what it answers. Call it before call_read_operation or call_write_operation. It names only what this token may call.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "method": { "type": "string", "enum": METHODS, "description": "Left out when the path has one operation." },
                    "path": path
                },
                "required": ["path"],
                "additionalProperties": false
            },
            "annotations": { "title": "Describe an operation of the API", "readOnlyHint": true }
        }),
        json!({
            "name": READ,
            "title": "Call an operation that reads",
            "description": "Call a read operation (`GET` or `HEAD`) of this panel's API. The call is made with this token, so it returns what the token's scopes and its owner's rights allow, and secrets stay masked without `read:sensitive`. It answers the status and the body.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "method": { "type": "string", "enum": READ_METHODS, "description": "`get` when left out." },
                    "path": path,
                    "path_params": path_params,
                    "query": query
                },
                "required": ["path"],
                "additionalProperties": false
            },
            "annotations": { "title": "Call an operation that reads", "readOnlyHint": true }
        }),
    ];
    if writes {
        tools.push(json!({
            "name": WRITE,
            "title": "Call an operation that writes",
            "description": "Call a write operation (`POST`, `PUT`, `PATCH` or `DELETE`) of this panel's API. The call is made with this token: the API holds it to the `write` scope and to the rights of its owner, and the write goes into the audit log. Describe the operation first to know what its body holds. `body` is sent as JSON unless `content_type` says otherwise; a string body is sent as it is.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "method": { "type": "string", "enum": ["post", "put", "patch", "delete"] },
                    "path": path,
                    "path_params": path_params,
                    "query": query,
                    "body": { "type": ["object", "array", "string", "null"], "description": "The request body, as describe_api_operation states it." },
                    "content_type": { "type": "string", "description": "The Content-Type of `body`. `application/json` when left out." }
                },
                "required": ["method", "path"],
                "additionalProperties": false
            },
            "annotations": { "title": "Call an operation that writes", "readOnlyHint": false, "destructiveHint": true }
        }));
    }
    tools
}

/// Call one tool with its arguments. An `Err` is a protocol error: the call was not made.
async fn call_tool(
    params: &Value,
    admitted: &Admitted,
    mcp: &McpState,
) -> Result<Value, (i64, String)> {
    #[derive(Deserialize)]
    #[serde(deny_unknown_fields)]
    struct Call {
        name: String,
        #[serde(default)]
        arguments: Value,
    }
    let call: Call = parse(params).map_err(|Refused(message)| (INVALID_PARAMS, message))?;
    let arguments = if call.arguments.is_null() { json!({}) } else { call.arguments };
    let refused = |Refused(message)| (INVALID_PARAMS, message);
    match call.name.as_str() {
        SEARCH => search(&arguments, admitted).map_err(refused),
        DESCRIBE => describe(&arguments, admitted).map_err(refused),
        READ => called(call_api(&arguments, admitted, mcp, false).await),
        WRITE => match admitted.writes.refusal() {
            Some(why) => Err((INVALID_PARAMS, format!("{WRITE} is absent for this token: {why}"))),
            None => called(call_api(&arguments, admitted, mcp, true).await),
        },
        other => Err((
            INVALID_PARAMS,
            format!("tool {other} is not one of this MCP server's: tools/list names its tools"),
        )),
    }
}

/// Why a tool call was not made: its arguments do not name an operation the token may call.
struct Refused(String);

/// The answer to the call of an API as the answer to the tool, or the protocol error of a call
/// that was not made.
fn called(outcome: Result<Value, CallError>) -> Result<Value, (i64, String)> {
    match outcome {
        Ok(result) => Ok(result),
        Err(CallError::Refused(message)) => Err((INVALID_PARAMS, message)),
        Err(CallError::Failed(message)) => Ok(tool_failure(message)),
    }
}

/// Why a tool call has no result.
enum CallError {
    /// The arguments do not name an operation the token may call: a protocol error.
    Refused(String),
    /// The API was called and did not give what was asked: a failed tool result, which the
    /// model reads and answers to.
    Failed(String),
}

/// The arguments of a tool as the type they must fit.
fn parse<T: serde::de::DeserializeOwned>(value: &Value) -> Result<T, Refused> {
    serde_json::from_value(value.clone())
        .map_err(|error| Refused(format!("the arguments do not fit the tool: {error}")))
}

/// `search_api_operations`: the operations that match, one a line, or the tags when nothing is
/// asked for.
fn search(arguments: &Value, admitted: &Admitted) -> Result<Value, Refused> {
    #[derive(Deserialize)]
    #[serde(deny_unknown_fields)]
    struct Arguments {
        query: Option<String>,
        tag: Option<String>,
        kind: Option<Kind>,
        limit: Option<usize>,
    }
    let arguments: Arguments = parse(arguments)?;
    let document = document()?;
    let operations = catalog(document);
    let words: Vec<String> = arguments
        .query
        .iter()
        .flat_map(|query| query.split_whitespace())
        .map(str::to_lowercase)
        .collect();
    if words.is_empty() && arguments.tag.is_none() {
        let tags = tags(document, &operations, admitted);
        let lines: Vec<String> = tags.iter().map(Value::to_string).collect();
        return Ok(said(lines.join("\n"), json!({ "tags": tags })));
    }
    let limit = arguments.limit.unwrap_or(DEFAULT_LIMIT).clamp(1, MAX_LIMIT);
    let found: Vec<Operation<'_>> = operations
        .iter()
        .copied()
        .filter(|operation| admitted.allows(*operation))
        .filter(|operation| is_match(*operation, &words, arguments.tag.as_deref(), arguments.kind))
        .take(limit + 1)
        .collect();
    let more = found.len() > limit;
    let found: Vec<Operation<'_>> = found.into_iter().take(limit).collect();
    let entries: Vec<Value> = found.iter().copied().map(operation_entry).collect();
    let lines: Vec<String> = found.iter().copied().map(line_of).collect();
    Ok(said(
        lines.join("\n"),
        json!({
            "operations": entries,
            "returned": found.len(),
            "more": more,
            "hint": "Describe one with describe_api_operation, then call it. Narrow `query`, or send `tag`, to see others.",
        }),
    ))
}

/// Whether a search asks for the operations that read or for those that write.
#[derive(Debug, Deserialize, Clone, Copy)]
#[serde(rename_all = "lowercase")]
enum Kind {
    Read,
    Write,
}

impl Kind {
    fn writes(self) -> bool {
        matches!(self, Self::Write)
    }
}

/// Whether an operation is what the search asks for.
fn is_match(
    operation: Operation<'_>,
    words: &[String],
    tag: Option<&str>,
    kind: Option<Kind>,
) -> bool {
    if kind.is_some_and(|kind| kind.writes() != operation.write) {
        return false;
    }
    let tags = tags_of(operation);
    if tag.is_some_and(|tag| !tags.contains(&tag)) {
        return false;
    }
    let haystack =
        format!("{} {} {} {}", operation.method, operation.path, operation.id, tags.join(" "))
            .to_lowercase();
    words.iter().all(|word| haystack.contains(word))
}

/// The tags of the document, each with how many operations the token may call under it.
fn tags(document: &Value, operations: &[Operation<'_>], admitted: &Admitted) -> Vec<Value> {
    document
        .get("tags")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|tag| {
            let name = tag.get("name")?.as_str()?;
            let under = |writes: bool| {
                operations
                    .iter()
                    .filter(|operation| admitted.allows(**operation))
                    .filter(|operation| {
                        operation.write == writes && tags_of(**operation).contains(&name)
                    })
                    .count()
            };
            Some(json!({
                "tag": name,
                "description": tag.get("description").and_then(Value::as_str),
                "read": under(false),
                "write": under(true),
            }))
        })
        .collect()
}

/// One operation as the tools name it.
fn operation_entry(operation: Operation<'_>) -> Value {
    json!({
        "method": upper(operation.method),
        "path": operation.path,
        "operation_id": operation.id,
        "tags": tags_of(operation),
    })
}

/// One operation as a line: `GET /applications  list_applications  [application]`.
fn line_of(operation: Operation<'_>) -> String {
    format!(
        "{} {}  {}  [{}]",
        upper(operation.method),
        operation.path,
        operation.id,
        tags_of(operation).join(",")
    )
}

/// `describe_api_operation`: the operation as the document states it, with what a call of it
/// takes.
fn describe(arguments: &Value, admitted: &Admitted) -> Result<Value, Refused> {
    #[derive(Deserialize)]
    #[serde(deny_unknown_fields)]
    struct Arguments {
        method: Option<String>,
        path: String,
    }
    let arguments: Arguments = parse(arguments)?;
    let document = document()?;
    let method = arguments.method.as_deref().map(str::to_ascii_lowercase);
    let operation = locate(&catalog(document), method.as_deref(), &arguments.path, None, admitted)?;
    let parameters: Vec<Value> = operation
        .body
        .get("parameters")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .map(|parameter| inline(parameter, document, 0))
        .collect();
    let content = operation.body.pointer("/requestBody/content").and_then(Value::as_object);
    let schema_of = |media: &Value| {
        media.get("schema").map_or(Value::Null, |schema| inline(schema, document, 0))
    };
    let body_schema = content
        .and_then(|content| content.get("application/json").or_else(|| content.values().next()))
        .map_or(Value::Null, schema_of);
    let mut responses = BTreeMap::new();
    for (status, response) in
        operation.body.get("responses").and_then(Value::as_object).into_iter().flatten()
    {
        responses.insert(
            status.clone(),
            json!({
                "description": response.get("description").and_then(Value::as_str),
                "schema": response.pointer("/content/application~1json/schema").map_or(Value::Null, |schema| inline(schema, document, 0)),
            }),
        );
    }
    let takes = |place: &str, required_only: bool| {
        parameters
            .iter()
            .filter(|parameter| parameter.get("in").and_then(Value::as_str) == Some(place))
            .filter(|parameter| {
                !required_only || parameter.get("required").and_then(Value::as_bool) == Some(true)
            })
            .map(|parameter| {
                let schema = parameter.get("schema").unwrap_or(&Value::Null);
                (text(parameter, "name").to_owned(), short_type(schema))
            })
            .collect::<BTreeMap<String, String>>()
    };
    let described = json!({
        "method": upper(operation.method),
        "path": operation.path,
        "operation_id": operation.id,
        "tags": tags_of(operation),
        "parameters": parameters,
        "request_body": content.map(|content| {
            let types: BTreeMap<String, Value> = content
                .iter()
                .map(|(media_type, media)| (media_type.clone(), json!({ "schema": schema_of(media) })))
                .collect();
            json!({
                "required": operation.body.pointer("/requestBody/required").and_then(Value::as_bool) == Some(true),
                "content": types,
            })
        }),
        "responses": responses,
        "call_with": {
            "tool": if operation.write { WRITE } else { READ },
            "method": upper(operation.method),
            "path": operation.path,
            "path_params": takes("path", true),
            "query": takes("query", true),
            "body": body_schema,
        },
    });
    let shown = serde_json::to_string_pretty(&described)
        .map_err(|error| Refused(format!("the description is not written: {error}")))?;
    Ok(said(shown, described))
}

/// `value` with every `$ref` into the document replaced by what it points to, so a description
/// says what a body holds without the reader looking anything up. A schema that refers back to
/// itself is left as a `$ref` once it is [`INLINE_DEPTH`] deep.
fn inline(value: &Value, document: &Value, depth: u8) -> Value {
    match value {
        Value::Object(object) => {
            let pointed = object
                .get("$ref")
                .and_then(Value::as_str)
                .and_then(|reference| reference.strip_prefix("#/"))
                .filter(|_| depth < INLINE_DEPTH)
                .and_then(|target| document.pointer(target));
            if let Some(pointed) = pointed {
                let mut merged = pointed.as_object().cloned().unwrap_or_default();
                for (key, item) in object {
                    if key != "$ref" {
                        merged.insert(key.clone(), item.clone());
                    }
                }
                return inline(&Value::Object(merged), document, depth + 1);
            }
            Value::Object(
                object
                    .iter()
                    .map(|(key, item)| (key.clone(), inline(item, document, depth)))
                    .collect(),
            )
        }
        Value::Array(items) => {
            Value::Array(items.iter().map(|item| inline(item, document, depth)).collect())
        }
        _ => value.clone(),
    }
}

/// The type a parameter takes, in a few words: `string`, `array of string`, or the options.
fn short_type(schema: &Value) -> String {
    let words = |values: &Value| {
        values
            .as_array()
            .into_iter()
            .flatten()
            .map(|value| value.as_str().map_or_else(|| value.to_string(), str::to_owned))
            .collect::<Vec<_>>()
            .join("|")
    };
    if let Some(options) = schema.get("enum").filter(|options| options.is_array()) {
        return words(options);
    }
    if let Some(types) = schema.get("type").filter(|types| types.is_array()) {
        return words(types);
    }
    if let Some(variants) = ["anyOf", "oneOf"]
        .iter()
        .find_map(|key| schema.get(key))
        .filter(|variants| variants.is_array())
    {
        return variants
            .as_array()
            .into_iter()
            .flatten()
            .map(short_type)
            .collect::<Vec<_>>()
            .join("|");
    }
    match schema.get("type").and_then(Value::as_str) {
        Some("array") => {
            format!("array of {}", schema.get("items").map_or_else(|| "any".to_owned(), short_type))
        }
        Some(kind) => kind.to_owned(),
        None if schema.get("properties").is_some() => "object".to_owned(),
        None => "any".to_owned(),
    }
}

/// What one call of the API takes.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct CallArguments {
    method: Option<String>,
    path: String,
    #[serde(default)]
    path_params: BTreeMap<String, Value>,
    #[serde(default)]
    query: BTreeMap<String, Value>,
    #[serde(default)]
    body: Option<Value>,
    content_type: Option<String>,
}

/// `call_read_operation`, and `call_write_operation` with `write` set. The path, the parameters
/// and the body are checked against the document, then the call is a request to the router of
/// the panel with the token of the caller.
async fn call_api(
    arguments: &Value,
    admitted: &Admitted,
    mcp: &McpState,
    write: bool,
) -> Result<Value, CallError> {
    let refused = |Refused(message)| CallError::Refused(message);
    let arguments: CallArguments = parse(arguments).map_err(refused)?;
    if !write && arguments.body.is_some() {
        return Err(CallError::Refused(format!(
            "{READ} takes no body: it calls an operation that reads"
        )));
    }
    let method = arguments.method.as_deref().map(str::to_ascii_lowercase);
    let method = if write { method } else { method.or_else(|| Some("get".to_owned())) };
    let document = document().map_err(refused)?;
    let operation =
        locate(&catalog(document), method.as_deref(), &arguments.path, Some(write), admitted)
            .map_err(refused)?;
    let uri = target(operation, &arguments).map_err(refused)?;
    let body = body_of(&arguments).map_err(refused)?;
    let mut builder = axum::http::Request::builder()
        .method(upper(operation.method).as_str())
        .uri(uri)
        .header(AUTHORIZATION, admitted.authorization.clone());
    if let Some((content_type, _)) = &body {
        builder = builder.header(CONTENT_TYPE, content_type);
    }
    if let Some(ip) = admitted.client_ip {
        builder = builder.extension(ConnectInfo(SocketAddr::new(ip, 0)));
    }
    let request =
        builder.body(Body::from(body.map_or_else(Vec::new, |(_, bytes)| bytes))).map_err(
            |error| CallError::Refused(format!("the request to the API is not built: {error}")),
        )?;
    let api = mcp.api.as_ref().clone();
    let call = tokio::spawn(async move { api.oneshot(request).await });
    match tokio::time::timeout(CALL_TIMEOUT, call).await {
        Ok(joined) => match joined {
            Ok(Ok(response)) => Ok(answered(response).await),
            // The call of a router cannot fail; the other `Err` is the task that did not run to its end.
            Ok(Err(never)) => match never {},
            Err(error) => {
                Err(CallError::Failed(format!("the call to the API did not complete: {error}")))
            }
        },
        Err(_) => Err(CallError::Failed(format!(
            "the API did not answer within {} seconds. The operation goes on: read what came of it with a read operation.",
            CALL_TIMEOUT.as_secs()
        ))),
    }
}

/// The path of a call under `/api/v1`, with its `{parameters}` filled and the query string after
/// it.
fn target(operation: Operation<'_>, arguments: &CallArguments) -> Result<String, Refused> {
    let expected = templates(operation.path);
    for name in arguments.path_params.keys() {
        if !expected.contains(name) {
            return Err(Refused(format!(
                "path parameter `{name}` is not one of this path, which takes {}",
                list(&expected)
            )));
        }
    }
    let mut path = String::with_capacity(operation.path.len() + 64);
    let mut rest = operation.path;
    while let Some((before, after)) = rest.split_once('{') {
        let Some((name, tail)) = after.split_once('}') else {
            return Err(Refused("the path of the operation is not a template".to_owned()));
        };
        let Some(value) = arguments.path_params.get(name).and_then(value_text) else {
            return Err(Refused(format!(
                "path parameter `{name}` has no value: this path takes {}",
                list(&expected)
            )));
        };
        path.push_str(before);
        path.push_str(&encode_segment(&value));
        rest = tail;
    }
    path.push_str(rest);
    let query = query_string(&arguments.query);
    Ok(format!("/api/v1{path}{query}"))
}

/// The `{parameters}` of a path.
fn templates(path: &str) -> BTreeSet<String> {
    let mut names = BTreeSet::new();
    let mut rest = path;
    while let Some((_, after)) = rest.split_once('{')
        && let Some((name, tail)) = after.split_once('}')
    {
        names.insert(name.to_owned());
        rest = tail;
    }
    names
}

/// The names, between commas, or `none`.
fn list(names: &BTreeSet<String>) -> String {
    if names.is_empty() {
        "none".to_owned()
    } else {
        names.iter().map(|name| format!("`{name}`")).collect::<Vec<_>>().join(", ")
    }
}

/// The text the API takes for a value of a parameter, or `None` when it is empty or not a scalar.
fn value_text(value: &Value) -> Option<String> {
    match value {
        Value::String(text) => Some(text.clone()).filter(|text| !text.is_empty()),
        Value::Number(number) => Some(number.to_string()),
        Value::Bool(flag) => Some(flag.to_string()),
        _ => None,
    }
}

/// `value` as one path segment: nothing in it can end the segment or be read as an escape.
fn encode_segment(value: &str) -> String {
    let mut out = String::with_capacity(value.len());
    for byte in value.bytes() {
        if byte.is_ascii_alphanumeric() || b"-._~".contains(&byte) {
            out.push(char::from(byte));
        } else {
            let _ = write!(out, "%{byte:02X}");
        }
    }
    out
}

/// The query string of `query`, with a leading `?`, or empty.
fn query_string(query: &BTreeMap<String, Value>) -> String {
    let mut out = url::form_urlencoded::Serializer::new(String::new());
    for (key, value) in query {
        match value {
            Value::Null => {}
            Value::Array(items) => {
                for item in items {
                    out.append_pair(key, &scalar(item));
                }
            }
            value => {
                out.append_pair(key, &scalar(value));
            }
        }
    }
    let query = out.finish();
    if query.is_empty() { String::new() } else { format!("?{query}") }
}

/// A value of the query string as text.
fn scalar(value: &Value) -> String {
    value.as_str().map_or_else(|| value.to_string(), str::to_owned)
}

/// The content type and the bytes of the body of a call, or `None` when it has no body. A body
/// that is a string under another content type than JSON is sent as it is.
fn body_of(arguments: &CallArguments) -> Result<Option<(String, Vec<u8>)>, Refused> {
    let Some(body) = &arguments.body else {
        return Ok(None);
    };
    let content_type = arguments.content_type.as_deref().unwrap_or("application/json");
    let sent = match body {
        Value::String(text) if !content_type.eq_ignore_ascii_case("application/json") => {
            Ok((content_type, text.as_bytes().to_vec()))
        }
        _ => serde_json::to_vec(body)
            .map(|bytes| (content_type, bytes))
            .map_err(|error| Refused(format!("the body is not written as JSON: {error}"))),
    };
    sent.map(|(content_type, bytes)| Some((content_type.to_owned(), bytes)))
}

/// The answer of the API as the result of the tool: the status and the body, and an error when
/// the API answered with one.
async fn answered(response: Response) -> Value {
    let (parts, body) = response.into_parts();
    let status = parts.status;
    let content_type = parts
        .headers
        .get(CONTENT_TYPE)
        .and_then(|value| value.to_str().ok())
        .unwrap_or("")
        .to_owned();
    let bytes = match axum::body::to_bytes(body, MAX_ANSWER_BYTES + 1).await {
        Ok(bytes) => bytes,
        Err(error) => {
            return tool_failure(format!("the API answered, but its answer is not read: {error}"));
        }
    };
    let truncated = bytes.len() > MAX_ANSWER_BYTES;
    let bytes = &bytes[..bytes.len().min(MAX_ANSWER_BYTES)];
    let is_error = status.is_client_error() || status.is_server_error();
    let (text, structured) = match std::str::from_utf8(bytes) {
        Ok(text) => {
            let kind = content_type.split(';').next().unwrap_or("").trim();
            let parsed = (kind == "application/json" || kind.ends_with("+json"))
                .then(|| serde_json::from_slice::<Value>(bytes).ok())
                .flatten();
            let structured = json!({
                "status": status.as_u16(),
                "content_type": content_type,
                "body": parsed.unwrap_or_else(|| Value::String(text.to_owned())),
                "truncated": truncated,
            });
            (text.to_owned(), structured)
        }
        Err(_) => (
            format!(
                "The answer is binary, {} bytes of {content_type}, and is not returned.",
                bytes.len()
            ),
            json!({ "status": status.as_u16(), "content_type": content_type, "binary_bytes": bytes.len() }),
        ),
    };
    let text = format!(
        "HTTP {}{}\ncontent-type: {content_type}\n\n{text}{}",
        status.as_u16(),
        status.canonical_reason().map_or(String::new(), |reason| format!(" {reason}")),
        if truncated { "\n[the answer is cut at one mebibyte]" } else { "" },
    );
    json!({ "content": [{ "type": "text", "text": text }], "isError": is_error, "structuredContent": structured })
}

/// A tool result that says what came of the call.
fn said(text: String, structured: Value) -> Value {
    json!({
        "content": [{ "type": "text", "text": text }],
        "isError": false,
        "structuredContent": structured,
    })
}

/// A tool result that says the call failed, for the model to read.
fn tool_failure(message: String) -> Value {
    json!({ "content": [{ "type": "text", "text": message }], "isError": true })
}

/// The operation that `method` and `path` name among those the token may call. `write` asks for
/// an operation that writes, or for one that reads.
fn locate<'a>(
    operations: &[Operation<'a>],
    method: Option<&str>,
    path: &str,
    write: Option<bool>,
    admitted: &Admitted,
) -> Result<Operation<'a>, Refused> {
    let of = |operations: &[Operation<'a>]| {
        operations.iter().map(|operation| upper(operation.method)).collect::<Vec<_>>().join(", ")
    };
    let at_path: Vec<Operation<'a>> =
        operations.iter().copied().filter(|operation| operation.path == path).collect();
    let named: Vec<Operation<'a>> = at_path
        .iter()
        .copied()
        .filter(|operation| method.is_none_or(|method| method == operation.method))
        .collect();
    let fitting: Vec<Operation<'a>> = named
        .iter()
        .copied()
        .filter(|operation| write.is_none_or(|write| write == operation.write))
        .collect();
    if let [operation] = fitting.as_slice()
        && admitted.allows(*operation)
    {
        return Ok(*operation);
    }
    let asked =
        method.map_or_else(String::new, |method| format!(" with the method `{}`", upper(method)));
    let message = match fitting.as_slice() {
        [operation] => refusal_for(*operation, admitted),
        [_, ..] => format!(
            "`{path}` has more than one such operation: send `method`, one of {}",
            of(&fitting)
        ),
        [] if !named.is_empty() => {
            let operation = named[0];
            if operation.write {
                format!(
                    "{} {path} is an operation that writes: call it with {WRITE}",
                    upper(operation.method)
                )
            } else {
                format!(
                    "{} {path} is an operation that reads: call it with {READ}",
                    upper(operation.method)
                )
            }
        }
        [] if !at_path.is_empty() => {
            format!("the path `{path}` has no operation{asked}: it has {}", of(&at_path))
        }
        _ => format!("no operation of the API is at `{path}`{asked}. {SEARCH} names what there is"),
    };
    Err(Refused(message))
}

/// Why an operation that is there is not this token's to call.
fn refusal_for(operation: Operation<'_>, admitted: &Admitted) -> String {
    format!(
        "{} {} is an operation that writes, and {}. It takes a token with the `write` scope, and an administrator who turned MCP writes on.",
        upper(operation.method),
        operation.path,
        admitted.writes.refusal().unwrap_or("this token may not call it"),
    )
}

/// A JSON-RPC response with a result.
fn rpc_result(id: Option<Value>, result: Value, parts: &Parts, admitted: &Admitted) -> Response {
    rpc(json!({ "jsonrpc": "2.0", "id": id, "result": result }), parts, admitted.protocol)
}

/// A JSON-RPC response with an error.
fn rpc_error(
    id: Option<Value>,
    code: i64,
    message: String,
    parts: &Parts,
    admitted: &Admitted,
) -> Response {
    rpc(
        json!({ "jsonrpc": "2.0", "id": id, "error": { "code": code, "message": message } }),
        parts,
        admitted.protocol,
    )
}

/// The answer as the client takes it: JSON, or the one event of a stream.
fn rpc(body: Value, parts: &Parts, protocol: &str) -> Response {
    let accepts_json =
        parts.headers.get(ACCEPT).and_then(|value| value.to_str().ok()).is_none_or(|accept| {
            accept.split(',').any(|part| {
                let part = part.trim();
                part.starts_with("application/json") || part == "*/*"
            })
        });
    let mut response = if accepts_json {
        ([(CONTENT_TYPE, "application/json")], body.to_string()).into_response()
    } else {
        ([(CONTENT_TYPE, "text/event-stream")], format!("event: message\ndata: {body}\n\n"))
            .into_response()
    };
    response.headers_mut().insert(
        "mcp-protocol-version",
        HeaderValue::from_str(protocol)
            .unwrap_or_else(|_| HeaderValue::from_static(FIRST_PROTOCOL_VERSION)),
    );
    response
}

/// One operation of the document that the API takes a token for.
#[derive(Debug, Clone, Copy)]
struct Operation<'a> {
    method: &'a str,
    /// The path as the document writes it, with its `{parameters}`.
    path: &'a str,
    /// The `operationId` of the document: the module of the handler and its name, then the
    /// slug of the path where the document copies it (PLT-028). An operation is still told
    /// apart by its method and its path.
    id: &'a str,
    write: bool,
    /// The operation itself: its parameters, body and responses.
    body: &'a Value,
}

/// Every operation the API takes a token for, in the order of the document.
fn catalog(document: &Value) -> Vec<Operation<'_>> {
    let mut operations = Vec::new();
    let Some(paths) = document.get("paths").and_then(Value::as_object) else {
        return operations;
    };
    for (path, item) in paths {
        for method in METHODS {
            let Some(body) = item.get(method) else { continue };
            if !takes_a_token(body) {
                continue;
            }
            operations.push(Operation {
                method,
                path,
                id: text(body, "operationId"),
                write: !READ_METHODS.contains(&method),
                body,
            });
        }
    }
    operations
}

/// Whether the API takes a token for `operation`: its `security` names `bearerAuth`, and it is
/// served under `/api/v1` and not from a server of its own. The WebSocket streams carry a token
/// too, but they upgrade the connection instead of answering a request.
fn takes_a_token(operation: &Value) -> bool {
    operation.get("servers").is_none()
        && operation.get("security").and_then(Value::as_array).is_some_and(|requirements| {
            requirements.iter().any(|requirement| requirement.get("bearerAuth").is_some())
        })
}

/// The tags of an operation.
fn tags_of(operation: Operation<'_>) -> Vec<&str> {
    operation
        .body
        .get("tags")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .collect()
}

/// The string `value` keeps under `key`, or empty.
fn text<'a>(value: &'a Value, key: &str) -> &'a str {
    value.get(key).and_then(Value::as_str).unwrap_or("")
}

/// `method` as the tools write it.
fn upper(method: &str) -> String {
    method.to_ascii_uppercase()
}

/// The OpenAPI document, or why no tool can be called without it.
fn document() -> Result<&'static Value, Refused> {
    DOCUMENT.as_ref().map_err(|_| Refused("the OpenAPI document does not serialize".to_owned()))
}

/// Whether MCP write tools are exposed: off until an administrator turns them on.
async fn is_mcp_write_enabled(db: &sea_orm::DatabaseConnection) -> Result<bool, ApiError> {
    let settings =
        oxploy_infra::db::services::core::find_web_server_settings(db, "default").await?;
    Ok(settings.is_some_and(|settings| settings.is_mcp_write_enabled))
}

/// Request body for the MCP write toggle.
#[derive(Debug, Deserialize, Validate)]
#[serde(deny_unknown_fields)]
#[derive(utoipa::ToSchema)]
pub struct McpWriteToggleRequest {
    /// Whether MCP clients may call write tools from now on; a write then still needs the `write` scope of the token.
    #[garde(skip)]
    pub enabled: bool,
}

/// Return whether MCP write tools are exposed (administrator only, PLT-017).
#[instrument(skip_all)]
#[utoipa::path(
    get,
    path = "/settings/mcp",
    operation_id = "mcp_get_mcp_settings",
    tag = "mcp",
    responses((status = OK, body = Object)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn get_mcp_settings(
    auth: AuthUser,
    State(state): State<AppState>,
) -> Result<Json<Value>, ApiError> {
    auth.require_admin_read()?;
    crate::tenancy::require_operator(&auth, &state.db).await?;
    let enabled = is_mcp_write_enabled(&state.db).await?;
    Ok(Json(json!({ "is_mcp_write_enabled": enabled })))
}

/// Turn the MCP write tools on or off (administrator only, PLT-017).
#[instrument(skip_all)]
#[utoipa::path(
    put,
    path = "/settings/mcp",
    operation_id = "mcp_set_mcp_settings",
    tag = "mcp",
    request_body = McpWriteToggleRequest,
    responses((status = OK, body = Object)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn set_mcp_settings(
    auth: AuthUser,
    State(state): State<AppState>,
    Json(body): Json<McpWriteToggleRequest>,
) -> Result<Json<Value>, ApiError> {
    crate::tenancy::require_instance_admin(&auth, &state.db).await?;
    body.validate()?;

    let existing =
        oxploy_infra::db::services::core::find_web_server_settings(&state.db, "default").await?;
    let creating = existing.is_none();
    let mut active: web_server_settings::ActiveModel = match existing {
        Some(model) => model.into(),
        None => {
            web_server_settings::ActiveModel { id: Set("default".to_owned()), ..Default::default() }
        }
    };
    active.is_mcp_write_enabled = Set(body.enabled);
    if creating {
        active.insert(&state.db).await?;
    } else {
        active.update(&state.db).await?;
    }

    crate::routers::admin::record_auth_audit(
        &state.db,
        None,
        Some(&auth.user_id()),
        "",
        "admin",
        "settings.mcp_write_enabled",
        "settings",
        Some("default"),
        None,
        Some(if body.enabled { "true" } else { "false" }),
    )
    .await;

    Ok(Json(json!({ "is_mcp_write_enabled": body.enabled })))
}
