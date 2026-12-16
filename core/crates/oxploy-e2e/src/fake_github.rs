//! A fake GitHub: the API the preview flows ask, and git over HTTP.
//!
//! One loopback server stands in for a GitHub Enterprise instance: an
//! App account names its URL, installation tokens are minted for any
//! installation id as `fake-inst-{id}`, pull requests and collaborator
//! permissions are answered from what the scenario configured, comments
//! are recorded, and repositories clone over smart HTTP from the
//! runner's own sample repositories (a fork's head is served under
//! `refs/pull/<number>/head`). An installation reads only the
//! repositories it was granted, when any were granted to it.

use std::collections::{HashMap, HashSet};
use std::net::SocketAddr;
use std::sync::{Arc, Mutex, PoisonError};

use axum::Router;
use axum::body::Body;
use axum::extract::{Request, State};
use axum::http::header::CONTENT_TYPE;
use axum::http::{HeaderMap, Method, StatusCode};
use axum::response::{IntoResponse, Response};
use base64::Engine as _;
use base64::engine::general_purpose::STANDARD as BASE64;
use serde_json::{Value, json};
use tokio::net::TcpListener;
use tokio::task::JoinHandle;

use crate::E2eError;
use crate::git::{CAPABILITIES, GitRepo, parse_fetch, pkt_line, upload_pack_response};

/// What a pull request of the fake says.
#[derive(Debug, Clone)]
pub struct PullConfig {
    /// Its title.
    pub title: String,
    /// The branch of its head.
    pub head_ref: String,
    /// The commit of its head.
    pub head_sha: String,
    /// The repository its head is in (`owner/repo` for a branch of the base).
    pub head_full_name: String,
    /// The branch it is opened against.
    pub base_ref: String,
    /// Who opened it, as a login.
    pub author: String,
}

/// A comment the product left on a pull request, and through which
/// installation it left it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Comment {
    /// The installation that posted it, as the token named it.
    pub installation: String,
    /// The repository, as `owner/repo`.
    pub owner_repo: String,
    /// The pull request number.
    pub number: u64,
    /// What it says.
    pub body: String,
}

/// Everything the fake was configured with and has seen.
#[derive(Debug, Default)]
struct FakeState {
    base_url: String,
    pulls: HashMap<(String, String, u64), PullConfig>,
    permissions: HashMap<(String, String, String), String>,
    readable: HashMap<String, HashSet<(String, String)>>,
    comments: Vec<Comment>,
    repos: HashMap<(String, String), Arc<GitRepo>>,
    forks: HashMap<(String, String, u64), Arc<GitRepo>>,
    clone_auths: Vec<String>,
    private: HashSet<(String, String)>,
}

/// The fake GitHub of one run, on one loopback port.
#[derive(Debug, Clone)]
pub struct FakeGitHub {
    addr: SocketAddr,
    state: Arc<Mutex<FakeState>>,
    server: Arc<Mutex<Option<JoinHandle<()>>>>,
}

impl FakeGitHub {
    /// Start the fake on a free loopback port.
    ///
    /// # Errors
    ///
    /// When no loopback port can be bound.
    pub async fn start() -> Result<Self, E2eError> {
        let state = Arc::new(Mutex::new(FakeState::default()));
        let router = Router::new().fallback(serve).with_state(state.clone());
        let listener = TcpListener::bind("127.0.0.1:0").await?;
        let addr = listener.local_addr()?;
        state.lock().unwrap_or_else(PoisonError::into_inner).base_url = format!("http://{addr}");
        let server = tokio::spawn(async move {
            let _ = axum::serve(listener, router).await;
        });
        Ok(Self { addr, state, server: Arc::new(Mutex::new(Some(server))) })
    }

    /// The base URL an account names as its GitHub's API.
    #[must_use]
    pub fn url(&self) -> String {
        format!("http://{addr}", addr = self.addr)
    }

    /// Stop serving.
    pub async fn stop(&self) {
        let server = self.server.lock().unwrap_or_else(PoisonError::into_inner).take();
        if let Some(server) = server {
            server.abort();
            let _ = server.await;
        }
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, FakeState> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Serve clones of `owner/repo` from `repo`.
    pub fn add_repository(&self, owner: &str, repo: &str, git_repo: &Arc<GitRepo>) {
        self.lock().repos.insert((owner.to_owned(), repo.to_owned()), git_repo.clone());
    }

    /// Serve pull request `number`'s head clone from `fork`, under
    /// `refs/pull/<number>/head` of `owner/repo`.
    pub fn add_fork(&self, owner: &str, repo: &str, number: u64, fork: &Arc<GitRepo>) {
        self.lock().forks.insert((owner.to_owned(), repo.to_owned(), number), fork.clone());
    }

    /// Answer pull request `number` of `owner/repo` with `pull`.
    pub fn add_pull(&self, owner: &str, repo: &str, number: u64, pull: PullConfig) {
        self.lock().pulls.insert((owner.to_owned(), repo.to_owned(), number), pull);
    }

    /// Let `user`'s permission in `owner/repo` be `permission`.
    pub fn set_permission(&self, owner: &str, repo: &str, user: &str, permission: &str) {
        self.lock()
            .permissions
            .insert((owner.to_owned(), repo.to_owned(), user.to_owned()), permission.to_owned());
    }

    /// Refuse clones of `owner/repo` that carry no installation token of
    /// this fake, as GitHub refuses a private repository: the clone is
    /// answered 401 and must send its credentials to get in.
    pub fn require_clone_auth(&self, owner: &str, repo: &str) {
        self.lock().private.insert((owner.to_owned(), repo.to_owned()));
    }

    /// Grant installation `installation` read access to `owner/repo`.
    ///
    /// An installation granted nothing here (no call at all) may read
    /// every repository, which keeps single-account scenarios terse.
    pub fn grant(&self, installation: &str, owner: &str, repo: &str) {
        self.lock()
            .readable
            .entry(installation.to_owned())
            .or_default()
            .insert((owner.to_owned(), repo.to_owned()));
    }

    /// Every comment posted so far, in order.
    #[must_use]
    pub fn comments(&self) -> Vec<Comment> {
        self.lock().comments.clone()
    }

    /// The clone credentials seen so far, as `user:token` pairs.
    #[must_use]
    pub fn clone_auths(&self) -> Vec<String> {
        self.lock().clone_auths.clone()
    }
}

/// The installation a request speaks for, from the token it carries:
/// a Bearer token this fake minted, or the password of a Basic pair
/// (what a clone sends for `x-access-token`).
fn installation_of(headers: &HeaderMap) -> Option<String> {
    let header = headers.get(axum::http::header::AUTHORIZATION)?.to_str().ok()?;
    let token = header
        .strip_prefix("Bearer ")
        .or_else(|| header.strip_prefix("bearer "))
        .map(ToOwned::to_owned)
        .or_else(|| {
            let encoded = header.strip_prefix("Basic ")?;
            let decoded = BASE64.decode(encoded).ok()?;
            let text = String::from_utf8(decoded).ok()?;
            text.split_once(':').map(|(_, password)| password.to_owned())
        })?;
    token.strip_prefix("fake-inst-").map(ToOwned::to_owned)
}

/// Whether `installation` may read `owner/repo`: only constrained once
/// the scenario granted it something.
fn may_read(state: &FakeState, installation: &str, owner: &str, repo: &str) -> bool {
    state
        .readable
        .get(installation)
        .is_none_or(|set| set.contains(&(owner.to_owned(), repo.to_owned())))
}

fn json_reply(status: StatusCode, body: &Value) -> Response {
    Response::builder()
        .status(status)
        .header(CONTENT_TYPE, "application/json")
        .body(Body::from(body.to_string()))
        .unwrap_or_else(|_| StatusCode::INTERNAL_SERVER_ERROR.into_response())
}

fn not_found() -> Response {
    json_reply(StatusCode::NOT_FOUND, &json!({ "message": "Not Found" }))
}

fn lock(state: &Arc<Mutex<FakeState>>) -> std::sync::MutexGuard<'_, FakeState> {
    state.lock().unwrap_or_else(PoisonError::into_inner)
}

async fn serve(State(state): State<Arc<Mutex<FakeState>>>, request: Request) -> Response {
    let owned: Vec<String> = request
        .uri()
        .path()
        .split('/')
        .filter(|part| !part.is_empty())
        .map(ToOwned::to_owned)
        .collect();
    let segments: Vec<&str> = owned.iter().map(String::as_str).collect();
    let method = request.method().clone();
    let headers = request.headers().clone();
    match segments.as_slice() {
        ["app", "installations", installation, "access_tokens"] if method == Method::POST => {
            let token = format!("fake-inst-{installation}");
            json_reply(
                StatusCode::CREATED,
                &json!({ "token": token, "expires_at": "2099-01-01T00:00:00Z" }),
            )
        }
        ["repos", org, proj, "pulls", number] if method == Method::GET => {
            let Ok(number) = number.parse::<u64>() else { return not_found() };
            let installation = installation_of(&headers);
            let state = lock(&state);
            let Some(installation) = installation.filter(|inst| may_read(&state, inst, org, proj))
            else {
                return not_found();
            };
            let _ = installation;
            let Some(pull) = state.pulls.get(&(org.to_string(), proj.to_string(), number)).cloned()
            else {
                return not_found();
            };
            let base_url = state.base_url.clone();
            drop(state);
            let full_name = format!("{org}/{proj}");
            let from_fork = !pull.head_full_name.eq_ignore_ascii_case(&full_name);
            json_reply(
                StatusCode::OK,
                &json!({
                    "number": number,
                    "title": pull.title,
                    "html_url": format!("{base_url}/{org}/{proj}/pull/{number}"),
                    "head": { "ref": pull.head_ref, "sha": pull.head_sha, "repo": { "full_name": pull.head_full_name, "fork": from_fork } },
                    "base": { "ref": pull.base_ref, "repo": { "full_name": full_name, "fork": false } },
                    "user": { "login": pull.author },
                }),
            )
        }
        ["repos", org, proj, "collaborators", user, "permission"] if method == Method::GET => {
            let installation = installation_of(&headers);
            let state = lock(&state);
            let Some(installation) = installation.filter(|inst| may_read(&state, inst, org, proj))
            else {
                return not_found();
            };
            let _ = installation;
            let permission = state
                .permissions
                .get(&(org.to_string(), proj.to_string(), user.to_string()))
                .cloned();
            drop(state);
            permission.map_or_else(not_found, |permission| {
                json_reply(StatusCode::OK, &json!({ "permission": permission }))
            })
        }
        ["repos", org, proj, "issues", number, "comments"] if method == Method::POST => {
            let Ok(number) = number.parse::<u64>() else { return not_found() };
            let body = axum::body::to_bytes(request.into_body(), 1024 * 1024).await;
            let Ok(body) = body else { return StatusCode::BAD_REQUEST.into_response() };
            let text: Value = serde_json::from_slice(&body).unwrap_or(Value::Null);
            let comment = text.get("body").and_then(Value::as_str).unwrap_or_default().to_owned();
            let installation = installation_of(&headers).unwrap_or_default();
            let mut state = lock(&state);
            if !may_read(&state, &installation, org, proj) {
                return not_found();
            }
            state.comments.push(Comment {
                installation,
                owner_repo: format!("{org}/{proj}"),
                number,
                body: comment,
            });
            {
                let count = state.comments.len();
                drop(state);
                json_reply(StatusCode::CREATED, &json!({ "id": count }))
            }
        }
        ["repos", org, proj, "pulls"] if method == Method::POST => {
            let body = axum::body::to_bytes(request.into_body(), 1024 * 1024).await;
            let Ok(body) = body else { return StatusCode::BAD_REQUEST.into_response() };
            let payload: Value = serde_json::from_slice(&body).unwrap_or(Value::Null);
            let mut state = lock(&state);
            let number = (state.comments.len() as u64) + (state.pulls.len() as u64) + 1;
            let base_url = state.base_url.clone();
            let title =
                payload.get("title").and_then(Value::as_str).unwrap_or("Agent PR").to_owned();
            state.pulls.insert(
                (org.to_string(), proj.to_string(), number),
                PullConfig {
                    title: title.clone(),
                    head_ref: "agent/fix".to_owned(),
                    head_sha: "deadbeef".to_owned(),
                    head_full_name: format!("{org}/{proj}"),
                    base_ref: "main".to_owned(),
                    author: "oxploy-agent".to_owned(),
                },
            );
            drop(state);
            json_reply(
                StatusCode::CREATED,
                &json!({
                    "number": number,
                    "pull_request_url": format!("{base_url}/{org}/{proj}/pull/{number}"),
                    "html_url": format!("{base_url}/{org}/{proj}/pull/{number}"),
                    "title": title,
                }),
            )
        }
        [org, proj, "info", "refs"] if method == Method::GET => {
            git_advertise(&state, &headers, org, repo_name(proj))
        }
        [org, proj, "git-upload-pack"] if method == Method::POST => {
            git_upload_pack(&state, &headers, org, repo_name(proj), request).await
        }
        _ => not_found(),
    }
}

/// The repository a clone URL names, without the `.git` suffix.
fn repo_name(segment: &str) -> &str {
    segment.strip_suffix(".git").unwrap_or(segment)
}

/// Whether a clone request carries an installation token of this fake
/// that may read `owner/repo`.
fn clone_authorized(state: &FakeState, headers: &HeaderMap, owner: &str, repo: &str) -> bool {
    if !state.private.contains(&(owner.to_owned(), repo.to_owned())) {
        return true;
    }
    installation_of(headers).is_some_and(|inst| may_read(state, &inst, owner, repo))
}

fn unauthorized() -> Response {
    Response::builder()
        .status(StatusCode::UNAUTHORIZED)
        .header(axum::http::header::WWW_AUTHENTICATE, "Basic realm=GitHub")
        .body(Body::from("Authentication required"))
        .unwrap_or_else(|_| StatusCode::INTERNAL_SERVER_ERROR.into_response())
}

fn git_advertise(
    state: &Arc<Mutex<FakeState>>,
    headers: &HeaderMap,
    owner: &str,
    repo: &str,
) -> Response {
    let state = lock(state);
    if !clone_authorized(&state, headers, owner, repo) {
        drop(state);
        return unauthorized();
    }
    let Some(principal) = state.repos.get(&(owner.to_owned(), repo.to_owned())) else {
        return not_found();
    };
    let head = principal.head();
    let branches = principal.branches();
    let forks: Vec<(u64, String)> = state
        .forks
        .iter()
        .filter(|((fork_owner, fork_repo, _), _)| fork_owner == owner && fork_repo == repo)
        .map(|((_, _, number), fork)| (*number, fork.head().to_string()))
        .collect();
    drop(state);
    let mut body = pkt_line(b"# service=git-upload-pack\n");
    body.extend_from_slice(crate::git::FLUSH_PKT);
    body.extend_from_slice(&pkt_line(format!("{head} HEAD\0{CAPABILITIES}\n").as_bytes()));
    for (name, oid) in &branches {
        body.extend_from_slice(&pkt_line(format!("{oid} refs/heads/{name}\n").as_bytes()));
    }
    for (number, fork_head) in &forks {
        body.extend_from_slice(&pkt_line(
            format!("{fork_head} refs/pull/{number}/head\n").as_bytes(),
        ));
    }
    body.extend_from_slice(crate::git::FLUSH_PKT);
    Response::builder()
        .status(StatusCode::OK)
        .header(CONTENT_TYPE, "application/x-git-upload-pack-advertisement")
        .body(Body::from(body))
        .unwrap_or_else(|_| StatusCode::INTERNAL_SERVER_ERROR.into_response())
}

async fn git_upload_pack(
    state: &Arc<Mutex<FakeState>>,
    headers: &HeaderMap,
    owner: &str,
    repo: &str,
    request: Request,
) -> Response {
    if let Some(auth) = headers.get(axum::http::header::AUTHORIZATION).and_then(|v| v.to_str().ok())
        && let Some(encoded) = auth.strip_prefix("Basic ")
        && let Ok(decoded) = BASE64.decode(encoded)
        && let Ok(text) = String::from_utf8(decoded)
    {
        lock(state).clone_auths.push(text);
    }
    {
        let state = lock(state);
        if !clone_authorized(&state, headers, owner, repo) {
            drop(state);
            return unauthorized();
        }
    }
    let body = axum::body::to_bytes(request.into_body(), 16 * 1024 * 1024).await;
    let Ok(body) = body else { return StatusCode::BAD_REQUEST.into_response() };
    let Ok(fetch) = parse_fetch(&body) else { return StatusCode::BAD_REQUEST.into_response() };
    let state = lock(state);
    let Some(principal) = state.repos.get(&(owner.to_owned(), repo.to_owned())) else {
        return not_found();
    };
    let pack = if fetch.wants.contains(&principal.head()) {
        principal.pack()
    } else {
        match state.forks.values().find(|fork| fetch.wants.contains(&fork.head())) {
            Some(fork) => fork.pack(),
            None => return StatusCode::BAD_REQUEST.into_response(),
        }
    };
    Response::builder()
        .status(StatusCode::OK)
        .header(CONTENT_TYPE, "application/x-git-upload-pack-result")
        .body(Body::from(upload_pack_response(&pack, fetch.side_band)))
        .unwrap_or_else(|_| StatusCode::INTERNAL_SERVER_ERROR.into_response())
}
