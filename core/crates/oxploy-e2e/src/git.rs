//! Sample Git repositories, written and served by the runner.
//!
//! They are served over smart HTTP, so a build clones and builds nothing
//! third-party. The runner needs no `git` executable: each repository and its
//! packfile come from libgit2. Every repository has its own name in the URL,
//! and a scenario can add a commit to one, which the next clone gets.

use std::collections::HashMap;
use std::net::SocketAddr;
use std::path::{Path, PathBuf};
use std::sync::{Arc, PoisonError, RwLock};

use axum::Router;
use axum::body::Body;
use axum::extract::Request;
use axum::extract::State;
use axum::http::StatusCode;
use axum::http::header::CONTENT_TYPE;
use axum::response::{IntoResponse, Response};
use git2::Oid;
use tokio::net::TcpListener;
use tokio::task::JoinHandle;

use crate::E2eError;

/// The repository with a Dockerfile.
pub const DOCKERFILE_REPO: &str = "dockerfile";

/// The same page with no Dockerfile, for a builder that writes its own.
pub const NIXPACKS_REPO: &str = "nixpacks";

/// A small Python program with a Procfile, for the buildpack builders.
pub const PY_REPO: &str = "pyapp";

/// The Python program of [`PY_REPO`]: it serves the page beside it on
/// the port the platform names, or 80 when it names none.
pub const PY_SERVER: &str = "import os\nfrom http.server import BaseHTTPRequestHandler, HTTPServer\n\nclass Handler(BaseHTTPRequestHandler):\n    def do_GET(self):\n        with open('index.html', 'rb') as page:\n            body = page.read()\n        self.send_response(200)\n        self.send_header('Content-Type', 'text/html')\n        self.send_header('Content-Length', str(len(body)))\n        self.end_headers()\n        self.wfile.write(body)\n\n    def log_message(self, *args):\n        pass\n\nHTTPServer(('0.0.0.0', int(os.environ.get('PORT', '80'))), Handler).serve_forever()\n";

/// The Procfile of [`PY_REPO`].
pub const PY_PROCFILE: &str = "web: python3 server.py\n";

/// The file both repositories serve.
pub const PAGE: &str = "index.html";

/// What the page says when the runner writes a repository.
pub const FIRST_PAGE: &str = "<h1>oxploy-e2e first</h1>\n";

/// The Dockerfile of [`DOCKERFILE_REPO`]: a page server on BusyBox, small
/// enough to build in seconds. Alpine's BusyBox has no `httpd`, so this is
/// the BusyBox image.
pub const DOCKERFILE: &str = "FROM busybox:1.37\n\
     COPY index.html /www/index.html\n\
     CMD [\"/bin/busybox\", \"httpd\", \"-f\", \"-p\", \"80\", \"-h\", \"/www\"]\n";

/// The repository with the env_flags Dockerfile (P15.S02).
///
/// Its Dockerfile writes the build arguments it was given into the page it
/// serves: BUILD_ONLY and BOTH are declared ARG, RUNTIME_ONLY is not, so
/// the page says what the build got.
pub const ENVFLAGS_REPO: &str = "envflags";

/// The Dockerfile of [`ENVFLAGS_REPO`].
pub const ENVFLAGS_DOCKERFILE: &str = "FROM busybox:1.37\n\
     ARG BUILD_ONLY\n\
     ARG BOTH\n\
     RUN mkdir -p /www && printf 'BUILD_ONLY=%s BOTH=%s RUNTIME_ONLY=%s\\n' \"$BUILD_ONLY\" \"$BOTH\" \"$RUNTIME_ONLY\" > /www/index.html\n\
     CMD [\"/bin/busybox\", \"httpd\", \"-f\", \"-p\", \"80\", \"-h\", \"/www\"]\n";
/// A repository whose Dockerfile writes the build's SOURCE_COMMIT as
/// its page, for the include-source-commit build option.
pub const COMMIT_REPO: &str = "commitapp";

/// The Dockerfile of [`COMMIT_REPO`].
pub const COMMIT_DOCKERFILE: &str = "FROM busybox:1.37\nARG SOURCE_COMMIT=none\nRUN mkdir -p /www && printf '%s\\n' \"${SOURCE_COMMIT:-none}\" > /www/index.html\nCMD [\"/bin/busybox\", \"httpd\", \"-f\", \"-p\", \"80\", \"-h\", \"/www\"]\n";

/// The branch every repository has.
pub const BRANCH: &str = "main";

/// What the server tells a client it can do.
pub(crate) const CAPABILITIES: &str =
    "multi_ack_detailed side-band-64k thin-pack ofs-delta agent=oxploy-e2e";

/// A flush packet: the end of a pkt-line sequence.
pub const FLUSH_PKT: &[u8] = b"0000";

/// The most pack bytes one side-band packet carries.
const SIDE_BAND_CHUNK: usize = 65_515;

/// One pkt-line: its payload behind its own length in four hex digits.
#[must_use]
pub fn pkt_line(payload: &[u8]) -> Vec<u8> {
    let mut line = format!("{:04x}", payload.len() + 4).into_bytes();
    line.extend_from_slice(payload);
    line
}

fn not_pkt_lines(why: &str) -> E2eError {
    E2eError::Other(format!("not a Git request: {why}"))
}

fn read_pkt_lines(mut body: &[u8]) -> Result<Vec<&[u8]>, E2eError> {
    let mut lines = Vec::new();
    while body.len() >= 4 {
        let digits = std::str::from_utf8(&body[..4]).map_err(|_| not_pkt_lines("bad length"))?;
        let length = usize::from_str_radix(digits, 16).map_err(|_| not_pkt_lines("bad length"))?;
        if length == 0 {
            // A flush packet ends a list, not the request: `done` follows the wants.
            body = &body[4..];
            continue;
        }
        if length < 4 {
            break;
        }
        let line = body.get(..length).ok_or_else(|| not_pkt_lines("truncated"))?;
        lines.push(&line[4..]);
        body = &body[length..];
    }
    Ok(lines)
}

/// What a client asked for in one `git-upload-pack` request.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Fetch {
    /// The commits it wants.
    pub wants: Vec<Oid>,
    /// Whether it asked for the pack in side-band frames.
    pub side_band: bool,
    /// Whether it is done saying what it already has.
    pub done: bool,
}

/// Read a `git-upload-pack` request.
///
/// # Errors
///
/// When the body is not pkt-lines, or names an object that is not an id.
pub fn parse_fetch(body: &[u8]) -> Result<Fetch, E2eError> {
    let mut fetch = Fetch::default();
    let mut first = true;
    for line in read_pkt_lines(body)? {
        let line = String::from_utf8_lossy(line);
        let line = line.trim_end_matches('\n');
        if let Some(rest) = line.strip_prefix("want ") {
            let (id, capabilities) = rest.split_once(' ').unwrap_or((rest, ""));
            let id = Oid::from_str(id).map_err(|_| {
                E2eError::Other(format!("not a Git request: unknown object id {id}"))
            })?;
            fetch.wants.push(id);
            if first {
                fetch.side_band = capabilities
                    .split(' ')
                    .any(|capability| capability == "side-band-64k" || capability == "side-band");
            }
            first = false;
        } else if line == "done" {
            fetch.done = true;
        }
        // `have` lines need no answer: every pack holds the whole history.
    }
    Ok(fetch)
}

/// The answer to `GET /info/refs?service=git-upload-pack`: what there is to fetch.
#[must_use]
pub fn advertisement(head: Oid, branch: &str) -> Vec<u8> {
    let mut body = pkt_line(b"# service=git-upload-pack\n");
    body.extend_from_slice(FLUSH_PKT);
    body.extend_from_slice(&pkt_line(format!("{head} HEAD\0{CAPABILITIES}\n").as_bytes()));
    body.extend_from_slice(&pkt_line(format!("{head} refs/heads/{branch}\n").as_bytes()));
    body.extend_from_slice(FLUSH_PKT);
    body
}

/// The answer to a fetch request: `NAK`, then the pack, in side-band frames when the client asked for them.
#[must_use]
pub fn upload_pack_response(pack: &[u8], side_band: bool) -> Vec<u8> {
    let mut body = b"0008NAK\n".to_vec();
    if side_band {
        for chunk in pack.chunks(SIDE_BAND_CHUNK) {
            let mut frame = vec![1];
            frame.extend_from_slice(chunk);
            body.extend_from_slice(&pkt_line(&frame));
        }
        body.extend_from_slice(FLUSH_PKT);
    } else {
        body.extend_from_slice(pack);
    }
    body
}

/// What a repository serves right now. A new commit replaces it whole, so a
/// client is never offered a head that its pack does not hold.
#[derive(Debug)]
struct Served {
    head: Oid,
    pack: Arc<Vec<u8>>,
    branches: Vec<(String, Oid)>,
}

/// A sample repository, its whole history already packed for serving.
#[derive(Debug)]
pub struct GitRepo {
    path: PathBuf,
    served: RwLock<Served>,
}

impl GitRepo {
    /// Write [`DOCKERFILE_REPO`] to `path`: one branch, one commit, a
    /// Dockerfile and the page it copies.
    ///
    /// # Errors
    ///
    /// When the repository cannot be written or packed.
    pub fn init(path: &Path) -> Result<Self, E2eError> {
        Self::write(path, &[(PAGE, FIRST_PAGE), ("Dockerfile", DOCKERFILE)])
    }

    /// Write a repository with these files, on one branch, in one commit.
    ///
    /// # Errors
    ///
    /// When the repository cannot be written or packed.
    pub fn write(path: &Path, files: &[(&str, &str)]) -> Result<Self, E2eError> {
        let repo = git2::Repository::init_opts(
            path,
            git2::RepositoryInitOptions::new().initial_head(BRANCH)?.mkpath(true),
        )?;
        let author = git2::Signature::now("oxploy-e2e", "e2e@oxploy.invalid")?;
        let head = commit_files(&repo, &author, files, "The sample application", &[])?;
        let pack = pack_history(&repo, head)?;
        Ok(Self {
            path: path.to_owned(),
            served: RwLock::new(Served {
                head,
                pack: Arc::new(pack),
                branches: vec![(BRANCH.to_owned(), head)],
            }),
        })
    }

    /// The commit at the head of the branch.
    #[must_use]
    pub fn head(&self) -> Oid {
        self.served.read().unwrap_or_else(PoisonError::into_inner).head
    }

    /// The pack of the whole history, as served now.
    #[must_use]
    pub fn pack(&self) -> Arc<Vec<u8>> {
        self.served.read().unwrap_or_else(PoisonError::into_inner).pack.clone()
    }

    /// Point a branch name at a commit of this history, so a clone of
    /// that branch gets it. The pack already holds such a commit.
    pub fn add_branch(&self, name: &str, at: Oid) {
        let mut served = self.served.write().unwrap_or_else(PoisonError::into_inner);
        if let Some((_, oid)) = served.branches.iter_mut().find(|(n, _)| n == name) {
            *oid = at;
        } else {
            served.branches.push((name.to_owned(), at));
        }
    }

    /// The branches served, as (name, head) pairs.
    #[must_use]
    pub fn branches(&self) -> Vec<(String, Oid)> {
        self.served.read().unwrap_or_else(PoisonError::into_inner).branches.clone()
    }

    /// Where the repository is.
    #[must_use]
    pub fn path(&self) -> &Path {
        &self.path
    }

    /// Add a commit that writes these files, and serve it from now on. The
    /// next clone gets the new head and everything before it.
    ///
    /// # Errors
    ///
    /// When the commit or its pack cannot be written.
    pub fn commit(&self, files: &[(&str, &str)], message: &str) -> Result<Oid, E2eError> {
        let repo = git2::Repository::open(&self.path)?;
        let author = git2::Signature::now("oxploy-e2e", "e2e@oxploy.invalid")?;
        let parent = repo.head()?.peel_to_commit()?;
        let head = commit_files(&repo, &author, files, message, &[&parent])?;
        let pack = pack_history(&repo, head)?;
        let mut served = self.served.write().unwrap_or_else(PoisonError::into_inner);
        served.head = head;
        served.pack = Arc::new(pack);
        for (name, oid) in &mut served.branches {
            if name == BRANCH {
                *oid = head;
            }
        }
        drop(served);
        Ok(head)
    }
}

/// The whole history from `head` down, as a clone of the branch needs it.
/// Packing the head commit alone would leave out every commit before it.
fn pack_history(repo: &git2::Repository, head: Oid) -> Result<Vec<u8>, E2eError> {
    let mut walk = repo.revwalk()?;
    walk.push(head)?;
    let mut builder = repo.packbuilder()?;
    builder.insert_walk(&mut walk)?;
    let mut pack = git2::Buf::new();
    builder.write_buf(&mut pack)?;
    Ok(pack.iter().copied().collect())
}

/// Commit `files` on top of `parents` and return the commit's id.
fn commit_files(
    repo: &git2::Repository,
    author: &git2::Signature<'_>,
    files: &[(&str, &str)],
    message: &str,
    parents: &[&git2::Commit<'_>],
) -> Result<Oid, E2eError> {
    let mut index = repo.index()?;
    // The index on disk is not kept between commits, so a commit starts from
    // its parent's tree: what it does not write stays as it was.
    if let Some(parent) = parents.first() {
        index.read_tree(&parent.tree()?)?;
    }
    for (path, content) in files {
        let blob = repo.blob(content.as_bytes())?;
        let size = u32::try_from(content.len())
            .map_err(|_| E2eError::Other(format!("the sample file {path} is too large")))?;
        index.add_frombuffer(
            &git2::IndexEntry {
                ctime: git2::IndexTime::new(0, 0),
                mtime: git2::IndexTime::new(0, 0),
                dev: 0,
                ino: 0,
                mode: 0o100644,
                uid: 0,
                gid: 0,
                file_size: size,
                id: blob,
                flags: 0,
                flags_extended: 0,
                path: path.as_bytes().to_vec(),
            },
            content.as_bytes(),
        )?;
    }
    let tree = repo.find_tree(index.write_tree()?)?;
    Ok(repo.commit(Some("HEAD"), author, author, message, &tree, parents)?)
}

/// What a request path names: a repository, and what to do with it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Endpoint {
    /// `GET /NAME/info/refs`: what there is to fetch.
    Advertise,
    /// `POST /NAME/git-upload-pack`: the pack.
    UploadPack,
}

/// Split a request path into its repository and the kind of request.
/// `None` for anything that is not a smart-HTTP path.
#[must_use]
pub fn endpoint(path: &str) -> Option<(&str, Endpoint)> {
    for (suffix, endpoint) in
        [("/info/refs", Endpoint::Advertise), ("/git-upload-pack", Endpoint::UploadPack)]
    {
        if let Some(name) = path.strip_suffix(suffix) {
            return Some((name.trim_matches('/'), endpoint));
        }
    }
    None
}

/// Every repository is behind its name.
type Repos = Arc<HashMap<String, Arc<GitRepo>>>;

/// The repositories served over smart HTTP on a free loopback port.
#[derive(Debug)]
pub struct GitServer {
    addr: SocketAddr,
    server: Option<JoinHandle<std::io::Result<()>>>,
}

impl GitServer {
    /// Serve each repository as `http://<addr>/<name>`.
    ///
    /// # Errors
    ///
    /// When no loopback port can be bound.
    pub async fn start(repos: &[(/* name */ &str, Arc<GitRepo>)]) -> Result<Self, E2eError> {
        let repos: Repos =
            Arc::new(repos.iter().map(|(name, repo)| ((*name).to_owned(), repo.clone())).collect());
        let router = Router::new().fallback(serve).with_state(repos.clone());
        let listener = TcpListener::bind("127.0.0.1:0").await?;
        let addr = listener.local_addr()?;
        let server = tokio::spawn(async move { axum::serve(listener, router).await });
        Ok(Self { addr, server: Some(server) })
    }

    /// Where the server under test clones the repository `name` from.
    #[must_use]
    pub fn url(&self, name: &str) -> String {
        format!("http://{}/{}", self.addr, name)
    }

    /// Stop serving.
    pub async fn stop(mut self) {
        if let Some(server) = self.server.take() {
            server.abort();
            let _ = server.await;
        }
    }
}

/// What a fake GitHub saw: tokens minted, and clone attempts with and
/// without the minted token.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct FakeGitHubSeen {
    /// Installation tokens minted at the fake API.
    pub minted: usize,
    /// Clone requests that carried the minted token.
    pub authorized_clones: usize,
    /// Clone requests refused for carrying no (or a wrong) token.
    pub rejected_clones: usize,
}

/// The token the fake GitHub mints. A test-only string, never a secret.
pub const FAKE_GITHUB_TOKEN: &str = "ghs_e2e_fake_token";

/// A GitHub lookalike on one origin: token minting API plus private clone.
///
/// The clone answers only clones carrying the minted token. One origin,
/// because a token is given only to a clone on the pages of the GitHub
/// that minted it, port included.
#[derive(Debug)]
pub struct FakeGitHub {
    addr: SocketAddr,
    server: Option<JoinHandle<std::io::Result<()>>>,
    seen: Arc<std::sync::Mutex<FakeGitHubSeen>>,
}

type FakeState = (Arc<GitRepo>, Arc<std::sync::Mutex<FakeGitHubSeen>>);

impl FakeGitHub {
    /// Serve the fake GitHub on a free loopback port.
    ///
    /// # Errors
    ///
    /// When no loopback port can be bound.
    pub async fn start(repo: Arc<GitRepo>) -> Result<Self, E2eError> {
        let seen = Arc::new(std::sync::Mutex::new(FakeGitHubSeen::default()));
        let router = Router::new()
            .route("/app/installations/{id}/access_tokens", axum::routing::post(mint_token))
            .fallback(fake_git_serve)
            .with_state((repo, seen.clone()) as FakeState);
        let listener = TcpListener::bind("127.0.0.1:0").await?;
        let addr = listener.local_addr()?;
        let server = tokio::spawn(async move { axum::serve(listener, router).await });
        Ok(Self { addr, server: Some(server), seen })
    }

    /// The GitHub's base URL, as an account's `github_url` names it.
    #[must_use]
    pub fn url(&self) -> String {
        format!("http://{addr}", addr = self.addr)
    }

    /// What the fake GitHub has seen so far.
    #[must_use]
    pub fn seen(&self) -> FakeGitHubSeen {
        *self.seen.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Stop serving.
    pub async fn stop(mut self) {
        if let Some(server) = self.server.take() {
            server.abort();
            let _ = server.await;
        }
    }
}

async fn mint_token(State((_, seen)): State<FakeState>, request: Request) -> Response {
    let bearer = request.headers().get(axum::http::header::AUTHORIZATION);
    let signed = bearer.and_then(|v| v.to_str().ok()).is_some_and(|v| v.starts_with("Bearer "));
    if !signed {
        return StatusCode::UNAUTHORIZED.into_response();
    }
    seen.lock().unwrap_or_else(PoisonError::into_inner).minted += 1;
    axum::Json(serde_json::json!({
        "token": FAKE_GITHUB_TOKEN,
        "expires_at": "2099-01-01T00:00:00Z",
    }))
    .into_response()
}

async fn fake_git_serve(State((repo, seen)): State<FakeState>, request: Request) -> Response {
    use base64::Engine;
    let expected = base64::engine::general_purpose::STANDARD
        .encode(format!("x-access-token:{FAKE_GITHUB_TOKEN}"));
    let presented = request
        .headers()
        .get(axum::http::header::AUTHORIZATION)
        .and_then(|v| v.to_str().ok())
        .unwrap_or_default();
    if presented != format!("Basic {expected}") {
        seen.lock().unwrap_or_else(PoisonError::into_inner).rejected_clones += 1;
        return Response::builder()
            .status(StatusCode::UNAUTHORIZED)
            .header(axum::http::header::WWW_AUTHENTICATE, "Basic realm=\"fake github\"")
            .body(Body::from("authentication required"))
            .unwrap_or_else(|_| StatusCode::INTERNAL_SERVER_ERROR.into_response());
    }
    seen.lock().unwrap_or_else(PoisonError::into_inner).authorized_clones += 1;
    let Some((_, endpoint)) = endpoint(request.uri().path()) else {
        return StatusCode::NOT_FOUND.into_response();
    };
    if endpoint == Endpoint::Advertise {
        if request.uri().query() != Some("service=git-upload-pack") {
            return StatusCode::FORBIDDEN.into_response();
        }
        return reply(
            "application/x-git-upload-pack-advertisement",
            advertisement(repo.head(), BRANCH),
        );
    }
    let body = axum::body::to_bytes(request.into_body(), 1024 * 1024).await;
    let Ok(body) = body else {
        return StatusCode::BAD_REQUEST.into_response();
    };
    let served = repo.served.read().unwrap_or_else(PoisonError::into_inner);
    match parse_fetch(&body) {
        Ok(fetch) if fetch.wants.contains(&served.head) => reply(
            "application/x-git-upload-pack-result",
            upload_pack_response(&served.pack, fetch.side_band),
        ),
        _ => StatusCode::BAD_REQUEST.into_response(),
    }
}

fn reply(content_type: &'static str, body: Vec<u8>) -> Response {
    Response::builder()
        .status(StatusCode::OK)
        .header(CONTENT_TYPE, content_type)
        .body(Body::from(body))
        .unwrap_or_else(|_| StatusCode::INTERNAL_SERVER_ERROR.into_response())
}

async fn serve(State(repos): State<Repos>, request: Request) -> Response {
    let Some((name, endpoint)) = endpoint(request.uri().path()) else {
        return StatusCode::NOT_FOUND.into_response();
    };
    let Some(repo) = repos.get(name) else {
        return StatusCode::NOT_FOUND.into_response();
    };
    if endpoint == Endpoint::Advertise {
        if request.uri().query() != Some("service=git-upload-pack") {
            return StatusCode::FORBIDDEN.into_response();
        }
        let head = repo.head();
        return reply("application/x-git-upload-pack-advertisement", advertisement(head, BRANCH));
    }
    let body = axum::body::to_bytes(request.into_body(), 1024 * 1024).await;
    let Ok(body) = body else {
        return StatusCode::BAD_REQUEST.into_response();
    };
    // The head is read after the body: a commit made while the client was
    // writing is never offered without its pack.
    let served = repo.served.read().unwrap_or_else(PoisonError::into_inner);
    // A client is offered one head, so anything else is not what it was offered.
    match parse_fetch(&body) {
        Ok(fetch) if fetch.wants.contains(&served.head) => reply(
            "application/x-git-upload-pack-result",
            upload_pack_response(&served.pack, fetch.side_band),
        ),
        _ => StatusCode::BAD_REQUEST.into_response(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const HEAD: &str = "0123456789abcdef0123456789abcdef01234567";

    #[test]
    fn a_pkt_line_prefixes_its_payload_with_its_own_length_in_hex() {
        assert_eq!(pkt_line(b"NAK\n"), b"0008NAK\n");
        assert_eq!(pkt_line(b"# service=git-upload-pack\n"), b"001e# service=git-upload-pack\n");
        assert_eq!(FLUSH_PKT, b"0000");
        assert_eq!(pkt_line(&vec![b'x'; 65_516]).len(), 65_520);
    }

    #[test]
    fn a_fetch_request_is_read_into_wants_capabilities_and_done() {
        let request = [
            pkt_line(
                b"want 0123456789abcdef0123456789abcdef01234567 multi_ack_detailed no-done side-band-64k thin-pack ofs-delta agent=git/2.39.5\n",
            ),
            FLUSH_PKT.to_vec(),
            pkt_line(b"done\n"),
        ]
        .concat();
        let fetch = parse_fetch(&request).unwrap();
        assert_eq!(fetch.wants, [Oid::from_str(HEAD).unwrap()]);
        assert!(fetch.side_band);
        assert!(fetch.done);
    }

    #[test]
    fn a_request_that_is_not_pkt_lines_is_rejected() {
        assert!(parse_fetch(b"GET / HTTP/1.1").is_err());
        assert!(parse_fetch(b"00zznope").is_err());
        assert!(parse_fetch(&pkt_line(b"want not-an-id\n")).is_err());
        assert!(parse_fetch(b"000aabc").is_err(), "a length past the end of the body");
    }

    #[test]
    fn a_client_that_did_not_ask_for_side_band_is_answered_without_it() {
        let request = [
            pkt_line(b"want 0123456789abcdef0123456789abcdef01234567 ofs-delta\n"),
            FLUSH_PKT.to_vec(),
        ]
        .concat();
        let fetch = parse_fetch(&request).unwrap();
        assert!(!fetch.side_band);
        assert!(!fetch.done);
    }

    #[test]
    fn the_advertisement_offers_the_head_and_the_branch_with_the_capabilities() {
        let ad = advertisement(Oid::from_str(HEAD).unwrap(), BRANCH);
        let ad = String::from_utf8(ad).unwrap();
        assert!(ad.starts_with("001e# service=git-upload-pack\n0000"), "{ad}");
        assert!(
            ad.contains(&format!(
                "{HEAD} HEAD\0multi_ack_detailed side-band-64k thin-pack ofs-delta agent=oxploy-e2e\n"
            )),
            "{ad}"
        );
        assert!(ad.contains(&format!("{HEAD} refs/heads/main\n")), "{ad}");
        assert!(ad.ends_with("0000"), "{ad}");
    }

    #[test]
    fn the_pack_travels_in_side_band_when_the_client_asked_for_it() {
        let pack: Vec<u8> = (0..70_000_u32).map(|n| (n % 251) as u8).collect();
        let response = upload_pack_response(&pack, true);
        assert!(response.starts_with(b"0008NAK\n"));
        assert!(response.ends_with(b"0000"));
        let framed = &response[8..response.len() - 4];
        let mut carried = Vec::new();
        let mut rest = framed;
        let mut packets = 0;
        while !rest.is_empty() {
            let length =
                usize::from_str_radix(std::str::from_utf8(&rest[..4]).unwrap(), 16).unwrap();
            assert!(length <= 65_520, "one pkt-line is at most 65 520 bytes");
            assert_eq!(rest[4], 1, "every packet is pack data");
            carried.extend_from_slice(&rest[5..length]);
            rest = &rest[length..];
            packets += 1;
        }
        assert_eq!(carried, pack);
        assert_eq!(packets, 2);
    }

    #[test]
    fn without_side_band_the_pack_follows_the_nak_directly() {
        assert_eq!(upload_pack_response(b"PACK", false), b"0008NAK\nPACK");
    }

    #[test]
    fn a_request_path_names_one_repository_and_what_to_do_with_it() {
        assert_eq!(endpoint("/dockerfile/info/refs"), Some(("dockerfile", Endpoint::Advertise)));
        assert_eq!(
            endpoint("/dockerfile/git-upload-pack"),
            Some(("dockerfile", Endpoint::UploadPack))
        );
        // What libgit2 asks for after a URL with and without a trailing slash.
        assert_eq!(endpoint("/nixpacks/info/refs"), Some(("nixpacks", Endpoint::Advertise)));
        assert_eq!(endpoint("/info/refs"), Some(("", Endpoint::Advertise)), "no repository");
        assert_eq!(endpoint("/"), None);
        assert_eq!(endpoint("/dockerfile/HEAD"), None);
    }

    /// The two repositories the runner writes: one with a Dockerfile, one
    /// with the page alone.
    fn samples(dir: &Path) -> [(/* name */ &'static str, Arc<GitRepo>); 2] {
        [
            (DOCKERFILE_REPO, Arc::new(GitRepo::init(&dir.join("dockerfile")).unwrap())),
            (
                NIXPACKS_REPO,
                Arc::new(
                    GitRepo::write(
                        &dir.join("nixpacks"),
                        &[(PAGE, "<h1>no Dockerfile here</h1>\n")],
                    )
                    .unwrap(),
                ),
            ),
        ]
    }

    /// Clone `url` and return where its working tree is, with the repository.
    async fn clone(url: &str, into: &Path) -> (PathBuf, git2::Repository) {
        let url = url.to_owned();
        let into = into.to_path_buf();
        // libgit2 blocks, so it runs off the runtime thread that serves it.
        let repo = tokio::task::spawn_blocking(move || git2::Repository::clone(&url, into))
            .await
            .unwrap()
            .unwrap();
        let workdir = repo.workdir().unwrap().to_path_buf();
        (workdir, repo)
    }

    fn file(dir: &Path, name: &str) -> String {
        std::fs::read_to_string(dir.join(name))
            .unwrap_or_else(|error| panic!("{name} in {dir:?}: {error}"))
    }

    #[tokio::test]
    async fn a_libgit2_client_clones_each_repository_under_its_name() {
        let dir = tempfile::tempdir().unwrap();
        let server = GitServer::start(&samples(dir.path())).await.unwrap();

        let (built, repo) =
            clone(&server.url(DOCKERFILE_REPO), &dir.path().join("dockerfile-clone")).await;
        assert_eq!(file(&built, PAGE), FIRST_PAGE);
        assert_eq!(file(&built, "Dockerfile"), DOCKERFILE);
        assert!(repo.find_branch(BRANCH, git2::BranchType::Local).is_ok());

        let (page, _) = clone(&server.url(NIXPACKS_REPO), &dir.path().join("nixpacks-clone")).await;
        assert_eq!(file(&page, PAGE), "<h1>no Dockerfile here</h1>\n");
        assert!(!page.join("Dockerfile").exists(), "a builder writes its own");

        let http = reqwest::Client::new();
        let status = http
            .get(format!("{}/info/refs?service=git-upload-pack", server.url("nobody")))
            .send()
            .await
            .unwrap()
            .status();
        assert_eq!(status.as_u16(), 404, "there is no such repository");
        // The bare URL names no repository either.
        let status = http
            .get(format!("{}/info/refs?service=git-upload-pack", server.url("")))
            .send()
            .await
            .unwrap()
            .status();
        assert_eq!(status.as_u16(), 404);

        let url = server.url(DOCKERFILE_REPO);
        server.stop().await;
        let never = dir.path().join("never");
        let refused = tokio::task::spawn_blocking(move || git2::Repository::clone(&url, never))
            .await
            .unwrap();
        assert!(refused.is_err(), "nothing is served once the server is stopped");
    }

    #[tokio::test]
    async fn a_new_commit_moves_the_branch_and_the_next_clone_sees_it() {
        let dir = tempfile::tempdir().unwrap();
        let repo = Arc::new(GitRepo::init(&dir.path().join("repo")).unwrap());
        let first = repo.head();
        let server = GitServer::start(&[(DOCKERFILE_REPO, repo.clone())]).await.unwrap();
        let url = server.url(DOCKERFILE_REPO);

        let (before, _) = clone(&url, &dir.path().join("before")).await;
        assert_eq!(file(&before, PAGE), FIRST_PAGE);
        assert_eq!(repo.head(), first);

        let second =
            repo.commit(&[(PAGE, "<h1>oxploy-e2e second</h1>\n")], "The second page").unwrap();
        assert_ne!(second, first, "the branch moved");
        assert_eq!(repo.head(), second);

        let (after, repo) = clone(&url, &dir.path().join("after")).await;
        assert_eq!(file(&after, PAGE), "<h1>oxploy-e2e second</h1>\n");
        // The file the commit did not touch is still there, and so is the history.
        assert_eq!(file(&after, "Dockerfile"), DOCKERFILE);
        let head = repo.head().unwrap().peel_to_commit().unwrap();
        assert_eq!(head.id(), second);
        assert_eq!(head.parents().next().unwrap().id(), first);
        assert_eq!(head.summary().unwrap(), Some("The second page"));

        // A third clone gets the same head: one commit is not spent by one clone.
        let (_, again) = clone(&url, &dir.path().join("again")).await;
        assert_eq!(again.head().unwrap().target().unwrap(), second);

        server.stop().await;
    }

    #[tokio::test]
    async fn anything_that_is_not_a_git_request_is_refused() {
        let dir = tempfile::tempdir().unwrap();
        let server = GitServer::start(&samples(dir.path())).await.unwrap();
        let http = reqwest::Client::new();
        let base = server.url(DOCKERFILE_REPO);
        let plain = http.get(format!("{base}/info/refs")).send().await.unwrap().status();
        assert_eq!(plain.as_u16(), 403, "the dumb protocol is not served");
        let root = http.get(server.url(DOCKERFILE_REPO)).send().await.unwrap().status();
        assert_eq!(root.as_u16(), 404);
        let garbage = http
            .post(format!("{base}/git-upload-pack"))
            .body("not pkt-lines")
            .send()
            .await
            .unwrap()
            .status();
        assert_eq!(garbage.as_u16(), 400);
        // The head another commit replaced is not served to a client that asks for it by name.
        let stale = http
            .post(format!("{base}/git-upload-pack"))
            .body(pkt_line(format!("want {HEAD} ofs-delta\n").as_bytes()))
            .send()
            .await
            .unwrap()
            .status();
        assert_eq!(stale.as_u16(), 400);
        server.stop().await;
    }
}
