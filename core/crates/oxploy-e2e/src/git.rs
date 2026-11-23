//! A sample Git repository, written and served by the runner.
//!
//! It is served over smart HTTP, so the build check clones and builds nothing
//! third-party. The runner needs no `git` executable: the repository and its
//! packfile come from libgit2.

use std::net::SocketAddr;
use std::path::{Path, PathBuf};
use std::sync::Arc;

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

/// The only file in the repository: an image that already exists, so the build
/// has nothing to download but that image.
pub const DOCKERFILE: &str = "FROM traefik/whoami:v1.10\nLABEL smoke=1\n";

/// The branch the repository has.
pub const BRANCH: &str = "main";

/// What the server tells a client it can do.
const CAPABILITIES: &str = "multi_ack_detailed side-band-64k thin-pack ofs-delta agent=oxploy-e2e";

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
        // `have` lines need no answer: the repository has one commit and the client has none.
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

/// The sample repository, with its one commit already packed for serving.
#[derive(Debug, Clone)]
pub struct GitRepo {
    path: PathBuf,
    head: Oid,
    pack: Arc<Vec<u8>>,
}

impl GitRepo {
    /// Write the repository to `path`: one branch, one commit, a Dockerfile.
    ///
    /// # Errors
    ///
    /// When the repository cannot be written or packed.
    pub fn init(path: &Path) -> Result<Self, E2eError> {
        let repo = git2::Repository::init_opts(
            path,
            git2::RepositoryInitOptions::new().initial_head(BRANCH).mkpath(true),
        )?;
        let blob = repo.blob(DOCKERFILE.as_bytes())?;
        let size = u32::try_from(DOCKERFILE.len())
            .map_err(|_| E2eError::Other("the sample Dockerfile is too large".to_owned()))?;
        let mut index = repo.index()?;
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
                path: b"Dockerfile".to_vec(),
            },
            DOCKERFILE.as_bytes(),
        )?;
        let tree = repo.find_tree(index.write_tree()?)?;
        let author = git2::Signature::now("oxploy-e2e", "e2e@oxploy.invalid")?;
        let head =
            repo.commit(Some("HEAD"), &author, &author, "The sample application", &tree, &[])?;
        let mut pack = git2::Buf::new();
        let mut builder = repo.packbuilder()?;
        builder.insert_commit(head)?;
        builder.write_buf(&mut pack)?;
        Ok(Self { path: path.to_owned(), head, pack: Arc::new(pack.iter().copied().collect()) })
    }

    /// The commit at the head of the branch.
    #[must_use]
    pub fn head(&self) -> Oid {
        self.head
    }

    /// Where the repository is.
    #[must_use]
    pub fn path(&self) -> &Path {
        &self.path
    }
}

/// The repository served over smart HTTP on a free loopback port.
#[derive(Debug)]
pub struct GitServer {
    addr: SocketAddr,
    server: Option<JoinHandle<std::io::Result<()>>>,
}

impl GitServer {
    /// Serve `repo`.
    ///
    /// # Errors
    ///
    /// When no loopback port can be bound.
    pub async fn start(repo: Arc<GitRepo>) -> Result<Self, E2eError> {
        let router = Router::new().fallback(serve).with_state(repo);
        let listener = TcpListener::bind("127.0.0.1:0").await?;
        let addr = listener.local_addr()?;
        let server = tokio::spawn(async move { axum::serve(listener, router).await });
        Ok(Self { addr, server: Some(server) })
    }

    /// Where the server under test clones from.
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

fn reply(content_type: &'static str, body: Vec<u8>) -> Response {
    Response::builder()
        .status(StatusCode::OK)
        .header(CONTENT_TYPE, content_type)
        .body(Body::from(body))
        .unwrap_or_else(|_| StatusCode::INTERNAL_SERVER_ERROR.into_response())
}

async fn serve(State(repo): State<Arc<GitRepo>>, request: Request) -> Response {
    let path = request.uri().path();
    if path.ends_with("/info/refs") {
        if request.uri().query() != Some("service=git-upload-pack") {
            return StatusCode::FORBIDDEN.into_response();
        }
        return reply(
            "application/x-git-upload-pack-advertisement",
            advertisement(repo.head(), BRANCH),
        );
    }
    if path.ends_with("/git-upload-pack") {
        let body = axum::body::to_bytes(request.into_body(), 1024 * 1024).await;
        let Ok(body) = body else {
            return StatusCode::BAD_REQUEST.into_response();
        };
        // The repository has one commit: anything else is not what the client was offered.
        return match parse_fetch(&body) {
            Ok(fetch) if fetch.wants.contains(&repo.head()) => reply(
                "application/x-git-upload-pack-result",
                upload_pack_response(&repo.pack, fetch.side_band),
            ),
            _ => StatusCode::BAD_REQUEST.into_response(),
        };
    }
    StatusCode::NOT_FOUND.into_response()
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

    #[tokio::test]
    async fn a_libgit2_client_clones_the_served_repository() {
        let dir = tempfile::tempdir().unwrap();
        let repo = GitRepo::init(&dir.path().join("repo")).unwrap();
        let server = GitServer::start(Arc::new(repo.clone())).await.unwrap();
        let url = format!("{}/", server.url());

        // libgit2 blocks, so it runs off the runtime thread that serves it.
        let clone = tokio::task::spawn_blocking({
            let url = url.clone();
            let into = dir.path().join("clone");
            move || git2::Repository::clone(&url, into)
        })
        .await
        .unwrap()
        .unwrap();

        assert_eq!(
            std::fs::read_to_string(dir.path().join("clone").join("Dockerfile")).unwrap(),
            DOCKERFILE
        );
        assert_eq!(clone.head().unwrap().target().unwrap(), repo.head());
        assert!(clone.find_branch(BRANCH, git2::BranchType::Local).is_ok());

        // The server is not spent by one clone, and it serves the bare path too.
        let again = dir.path().join("again");
        let bare = server.url();
        tokio::task::spawn_blocking(move || git2::Repository::clone(&bare, again))
            .await
            .unwrap()
            .unwrap();

        server.stop().await;
        let never = dir.path().join("never");
        let refused = tokio::task::spawn_blocking(move || git2::Repository::clone(&url, never))
            .await
            .unwrap();
        assert!(refused.is_err(), "nothing is served once the server is stopped");
    }

    #[tokio::test]
    async fn anything_that_is_not_a_git_request_is_refused() {
        let dir = tempfile::tempdir().unwrap();
        let repo = GitRepo::init(&dir.path().join("repo")).unwrap();
        let server = GitServer::start(Arc::new(repo)).await.unwrap();
        let http = reqwest::Client::new();
        let plain = http.get(format!("{}/info/refs", server.url())).send().await.unwrap().status();
        assert_eq!(plain.as_u16(), 403, "the dumb protocol is not served");
        let root = http.get(server.url()).send().await.unwrap().status();
        assert_eq!(root.as_u16(), 404);
        let garbage = http
            .post(format!("{}/git-upload-pack", server.url()))
            .body("not pkt-lines")
            .send()
            .await
            .unwrap()
            .status();
        assert_eq!(garbage.as_u16(), 400);
        server.stop().await;
    }
}
