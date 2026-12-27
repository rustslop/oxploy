//! GitHub API client.

use std::fmt;

use octocrab::Octocrab;
use reqwest::header::{ACCEPT, USER_AGENT};
use serde::{Deserialize, Serialize};
use tracing::instrument;

use crate::connection::{ConnectionFailure, Refusal};
use crate::error::ProviderError;
use crate::file::RepositoryFile;
use crate::webhook::{GitProvider, Webhook, WebhookEvent, WebhookEventKind};

/// Pages of branches [`GitHubClient::list_branches`] reads at most.
const BRANCH_PAGES: u32 = 10;
/// Branches asked for per page; the most GitHub gives.
const BRANCHES_PER_PAGE: u8 = 100;

// ---------------------------------------------------------------------------
// Data types returned by the GitHub API
// ---------------------------------------------------------------------------

/// Information about a GitHub repository.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RepoInfo {
    /// Full name (e.g. `owner/repo`).
    pub full_name: String,
    /// Whether the repository is private.
    pub private: bool,
    /// Default branch name.
    pub default_branch: String,
    /// Repository description.
    pub description: Option<String>,
    /// URL to clone over HTTPS.
    pub clone_url: String,
    /// URL to clone over SSH.
    pub ssh_url: String,
}

/// A branch in a GitHub repository.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Branch {
    /// Branch name.
    pub name: String,
    /// SHA of the tip commit.
    pub commit_sha: String,
}

/// A pull request of a GitHub repository, as GitHub's API answers of it.
#[derive(Debug, Clone)]
pub struct PullRequest {
    /// The title of the pull request.
    pub title: String,
    /// Where the pull request is on GitHub.
    pub html_url: String,
    /// The branch the head of the pull request is on, in the repository that
    /// has it.
    pub head_branch: Option<String>,
    /// SHA of the head commit.
    pub head_sha: Option<String>,
    /// The login of who opened the pull request.
    pub author: Option<String>,
    /// Whether the head is another repository than the base: one from a fork.
    pub from_fork: bool,
}

/// A deployment on a GitHub repository.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Deployment {
    /// Deployment ID.
    pub id: i64,
    /// The ref (branch/tag/sha) the deployment targets.
    pub r#ref: String,
    /// Environment (e.g. `production`).
    pub environment: String,
    /// Description.
    pub description: Option<String>,
    /// SHA of the commit.
    pub sha: String,
    /// Creator login.
    pub creator: String,
}

/// A change to propose as a pull request.
#[derive(Debug, Clone, Copy)]
pub struct Proposal<'a> {
    /// The branch the pull request asks to merge into. It is not written to.
    pub base_branch: &'a str,
    /// The commit of the base branch the files were read at.
    pub base_sha: &'a str,
    /// The branch to create for the change.
    pub new_branch: &'a str,
    /// Title of the pull request and message of its commit.
    pub title: &'a str,
    /// Text of the pull request.
    pub body: &'a str,
    /// Each existing file to replace, as its path and its new content.
    pub files: &'a [(String, String)],
}

// ---------------------------------------------------------------------------
// Client
// ---------------------------------------------------------------------------

/// Install the ring rustls provider once, before an octocrab or reqwest
/// client is built. The workspace graph carries both ring and aws-lc-rs
/// providers (the latter through saml-rs), so rustls chooses none by
/// default and a client build panics without an installed provider.
fn ensure_crypto_provider() {
    static CRYPTO: std::sync::Once = std::sync::Once::new();
    CRYPTO.call_once(|| {
        let _ = rustls::crypto::CryptoProvider::install_default(
            rustls::crypto::ring::default_provider(),
        );
    });
}

/// A client of the API of GitHub.
///
/// It asks as a personal access token, as a GitHub App itself or as the
/// installation of a GitHub App ([`GitHubClient::installation`]). A client of
/// an installation sends requests of its own, each carrying an installation
/// access token of the App, to the API the account is on: GitHub's own, or
/// another, as on GitHub Enterprise (P10.S07). The other two ask through
/// octocrab.
#[derive(Debug)]
pub struct GitHubClient {
    auth: Auth,
}

/// What a [`GitHubClient`] asks GitHub as.
#[derive(Debug)]
enum Auth {
    /// A personal access token, through octocrab.
    Token(Octocrab),
    /// A GitHub App itself, through octocrab, with what the client of one of
    /// its installations is made of.
    App { inner: Octocrab, app_id: i64, private_key_pem: Secret, api_base: String },
    /// The installation of a GitHub App, which sends requests of its own.
    Installation(Box<Installation>),
}

/// The client of the installation of a GitHub App, on the API at `api_base`.
///
/// Each request carries an installation access token of the App, which the
/// first request mints and the ones after it keep, until GitHub answers one
/// with `401`: GitHub no longer knows that token, so the request after it
/// mints another.
#[derive(Debug)]
struct Installation {
    http: reqwest::Client,
    api_base: String,
    app_id: i64,
    private_key_pem: Secret,
    id: u64,
    token: tokio::sync::Mutex<Option<Secret>>,
}

/// A private key or a token, which `Debug` does not show.
#[derive(Clone)]
struct Secret(String);

impl fmt::Debug for Secret {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Secret(..)")
    }
}

/// Why a request to GitHub gave nothing usable.
#[derive(Debug)]
enum RequestError {
    /// GitHub answered and refused: with what status, and what it said.
    Refused { status: u16, message: String },
    /// GitHub answered, but not what the request asked for.
    BadAnswer(String),
    /// GitHub was not reached, or the client has nothing to ask with.
    Unreachable(String),
}

/// The most of GitHub's refusal that is read back.
const REFUSAL_MAX_CHARS: usize = 500;

impl GitHubClient {
    /// Create a new GitHub client authenticated with a personal access token.
    pub fn new(token: &str) -> Result<Self, ProviderError> {
        ensure_crypto_provider();
        let inner = Octocrab::builder().personal_token(token.to_owned()).build().map_err(|e| {
            ProviderError::Auth { provider: "github".to_owned(), reason: e.to_string() }
        })?;
        Ok(Self { auth: Auth::Token(inner) })
    }

    /// Create a GitHub App client (notifications-git task 5).
    ///
    /// Authenticates as the GitHub App itself (JWT RS256 signed with the app's
    /// private key). A client of one of its installations is made from it with
    /// [`Self::installation`].
    ///
    /// `private_key_pem` is the PEM body stored on the `github` entity
    /// (`github_private_key`).
    pub fn new_app(app_id: i64, private_key_pem: &str) -> Result<Self, ProviderError> {
        Self::app_client(app_id, private_key_pem, crate::github_app::GITHUB_API_BASE)
    }

    /// Create a GitHub App client for an API other than GitHub's own.
    ///
    /// The clients of the App's installations ask the API at `api_base`,
    /// which is the `github_url` of an account on GitHub Enterprise.
    pub fn new_app_on(
        app_id: i64,
        private_key_pem: &str,
        api_base: &str,
    ) -> Result<Self, ProviderError> {
        Self::app_client(app_id, private_key_pem, api_base)
    }

    fn app_client(
        app_id: i64,
        private_key_pem: &str,
        api_base: &str,
    ) -> Result<Self, ProviderError> {
        ensure_crypto_provider();
        let auth = |reason: String| ProviderError::Auth { provider: "github".to_owned(), reason };
        let key = jsonwebtoken::EncodingKey::from_rsa_pem(private_key_pem.as_bytes())
            .map_err(|e| auth(format!("invalid GitHub App private key: {e}")))?;
        let builder =
            octocrab::Octocrab::builder().app(octocrab::models::AppId(app_id.unsigned_abs()), key);
        let inner = builder
            .base_uri(api_base)
            .map_err(|e| auth(format!("invalid GitHub API base URL: {e}")))?
            .build()
            .map_err(|e| auth(e.to_string()))?;
        Ok(Self {
            auth: Auth::App {
                inner,
                app_id,
                private_key_pem: Secret(private_key_pem.to_owned()),
                api_base: api_base.trim_end_matches('/').to_owned(),
            },
        })
    }

    /// Return a client authenticated as the given installation (task 5).
    ///
    /// Its requests are sent to the API the App is on, each with an
    /// installation access token of the App ([`installation_access_token`]).
    /// The first request mints the token and the ones after it keep it.
    pub fn installation(&self, installation_id: u64) -> Result<Self, ProviderError> {
        let Auth::App { app_id, private_key_pem, api_base, .. } = &self.auth else {
            return Err(ProviderError::Auth {
                provider: "github".to_owned(),
                reason: "Github App authorization is required to target an installation".to_owned(),
            });
        };
        Ok(Self {
            auth: Auth::Installation(Box::new(Installation {
                http: reqwest::Client::new(),
                api_base: api_base.clone(),
                app_id: *app_id,
                private_key_pem: private_key_pem.clone(),
                id: installation_id,
                token: tokio::sync::Mutex::new(None),
            })),
        })
    }

    /// `GET path` on the API the client is of, and what GitHub answered.
    async fn get(&self, path: &str) -> Result<serde_json::Value, RequestError> {
        match &self.auth {
            Auth::Token(inner) | Auth::App { inner, .. } => {
                inner.get(path, None::<&()>).await.map_err(|error| octo_error(&error))
            }
            Auth::Installation(installation) => {
                installation.json(reqwest::Method::GET, path, None).await
            }
        }
    }

    /// `POST path` with `body`, and what GitHub answered.
    async fn post(
        &self,
        path: &str,
        body: &serde_json::Value,
    ) -> Result<serde_json::Value, RequestError> {
        match &self.auth {
            Auth::Token(inner) | Auth::App { inner, .. } => {
                inner.post(path, Some(body)).await.map_err(|error| octo_error(&error))
            }
            Auth::Installation(installation) => {
                installation.json(reqwest::Method::POST, path, Some(body)).await
            }
        }
    }

    /// `DELETE path` on the API the client is of.
    async fn delete(&self, path: &str) -> Result<(), RequestError> {
        match &self.auth {
            Auth::Token(inner) | Auth::App { inner, .. } => {
                let response =
                    inner._delete(path, None::<&()>).await.map_err(|error| octo_error(&error))?;
                octocrab::map_github_error(response)
                    .await
                    .map(|_| ())
                    .map_err(|error| octo_error(&error))
            }
            Auth::Installation(installation) => {
                installation.send(reqwest::Method::DELETE, path, None).await.map(|_| ())
            }
        }
    }

    /// List repositories visible to the authenticated identity (task 4).
    ///
    /// With a PAT this lists the user's repositories; with an installation
    /// token it lists the repositories the installation can access — the
    /// parity equivalent of dokploy `utils/providers/github.ts`
    /// `getUserRepositories`.
    #[instrument(skip_all)]
    pub async fn list_repositories(&self, per_page: u32) -> Result<Vec<RepoInfo>, ProviderError> {
        Ok(self.repositories(per_page).await?)
    }

    /// The repositories the authenticated identity may see, the first
    /// `per_page` of them, the newest changed first.
    async fn repositories(&self, per_page: u32) -> Result<Vec<RepoInfo>, RequestError> {
        let answer = self.get(&format!("/user/repos?per_page={per_page}&sort=updated")).await?;
        let Some(repositories) = answer.as_array() else {
            return Err(RequestError::BadAnswer(
                "GitHub did not answer a list of repositories".to_owned(),
            ));
        };
        Ok(repositories.iter().map(repository_info).collect())
    }

    /// Post a comment on an issue or pull request (task 6 preview comments).
    #[instrument(skip_all)]
    pub async fn post_issue_comment(
        &self,
        owner: &str,
        repo: &str,
        issue_number: u64,
        body: &str,
    ) -> Result<(), ProviderError> {
        let path = format!("/repos/{owner}/{repo}/issues/{issue_number}/comments");
        let comment = serde_json::json!({ "body": body });
        Ok(self.post(&path, &comment).await.map(|_| ())?)
    }

    /// Get information about a repository.
    #[instrument(skip_all)]
    pub async fn get_repo(&self, owner: &str, repo: &str) -> Result<RepoInfo, ProviderError> {
        let found: RepositoryAnswer = read_as(self.get(&format!("/repos/{owner}/{repo}")).await?)?;
        Ok(RepoInfo {
            full_name: found.full_name.unwrap_or_else(|| format!("{owner}/{repo}")),
            private: found.private.unwrap_or(false),
            default_branch: found.default_branch.unwrap_or_else(|| "main".to_owned()),
            description: found.description,
            clone_url: found
                .clone_url
                .unwrap_or_else(|| format!("https://github.com/{owner}/{repo}.git")),
            ssh_url: found.ssh_url.unwrap_or_else(|| format!("git@github.com:{owner}/{repo}.git")),
        })
    }

    /// What a user may do in a repository, as GitHub says of a collaborator:
    /// `admin`, `write`, `read` or `none`.
    ///
    /// `None` when GitHub says the user is no collaborator of it. `owner`,
    /// `repo` and `username` go into the path of the request as they are.
    ///
    /// # Errors
    ///
    /// [`ProviderError`] when GitHub answered anything but a permission or
    /// that the user is no collaborator, or could not be reached.
    pub async fn collaborator_permission(
        &self,
        owner: &str,
        repo: &str,
        username: &str,
    ) -> Result<Option<String>, ProviderError> {
        let path = format!("/repos/{owner}/{repo}/collaborators/{username}/permission");
        match self.get(&path).await {
            Ok(answer) => Ok(answer
                .get("permission")
                .and_then(|p| p.as_str())
                .filter(|p| !p.is_empty() && *p != "none")
                .map(str::to_owned)),
            Err(RequestError::Refused { status: 404, .. }) => Ok(None),
            Err(e) => Err(e.into()),
        }
    }

    /// What GitHub says of pull request `number` of `owner/repo`: the commit
    /// and the branch of its head, who opened it, and whether it comes from a
    /// fork, which is read as the head being another repository than the base
    /// ([`crate::webhook::github_pull_request_from_fork`]).
    ///
    /// `owner`, `repo` and `number` go into the path of the request as they
    /// are.
    ///
    /// # Errors
    ///
    /// [`ProviderError::NotFound`] when GitHub answered `404`, which it does
    /// as well for a repository the caller may not read; [`ProviderError`]
    /// when GitHub could not be reached or answered anything but a pull
    /// request.
    #[instrument(skip_all)]
    pub async fn pull_request(
        &self,
        owner: &str,
        repo: &str,
        number: u64,
    ) -> Result<PullRequest, ProviderError> {
        let path = format!("/repos/{owner}/{repo}/pulls/{number}");
        match self.get(&path).await {
            Ok(answer) => {
                let text = |keys: &[&str]| {
                    keys.iter()
                        .try_fold(&answer, |value, key| value.get(key))
                        .and_then(|v| v.as_str())
                        .filter(|s| !s.is_empty())
                        .map(str::to_owned)
                };
                Ok(PullRequest {
                    title: text(&["title"]).unwrap_or_default(),
                    html_url: text(&["html_url"]).unwrap_or_default(),
                    head_branch: text(&["head", "ref"]),
                    head_sha: text(&["head", "sha"]),
                    author: text(&["user", "login"]),
                    from_fork: crate::webhook::github_pull_request_from_fork(&answer),
                })
            }
            Err(RequestError::Refused { status: 404, .. }) => Err(ProviderError::NotFound {
                provider: "github".to_owned(),
                resource: format!("pull request {number} of {owner}/{repo}"),
            }),
            Err(e) => Err(e.into()),
        }
    }

    /// List the branches of a repository.
    ///
    /// They are read a hundred at a time and at most [`BRANCH_PAGES`] pages
    /// of them.
    #[instrument(skip_all)]
    pub async fn list_branches(
        &self,
        owner: &str,
        repo: &str,
    ) -> Result<Vec<Branch>, ProviderError> {
        let mut result = Vec::new();
        for page in 1..=BRANCH_PAGES {
            let path =
                format!("/repos/{owner}/{repo}/branches?per_page={BRANCHES_PER_PAGE}&page={page}");
            let branches: Vec<BranchAnswer> = read_as(self.get(&path).await?)?;
            let count = branches.len();
            result.extend(
                branches
                    .into_iter()
                    .map(|branch| Branch { name: branch.name, commit_sha: branch.commit.sha }),
            );

            if count < usize::from(BRANCHES_PER_PAGE) {
                break;
            }
        }

        Ok(result)
    }

    /// Ask for the repositories the installation may read, as a check.
    ///
    /// It is a connection check (P10.S01): how many there are when GitHub
    /// answered, and its refusal in its own words when it did not. A GitHub
    /// App has no token that expires, so a refusal here is a private key, an
    /// App id or an installation that GitHub no longer knows.
    #[instrument(skip_all)]
    pub async fn check_connection(&self) -> Result<usize, ConnectionFailure> {
        self.repositories(100).await.map(|repositories| repositories.len()).map_err(|error| {
            match error {
                RequestError::Refused { status, message } => {
                    crate::connection::refusal(status, &message)
                }
                RequestError::BadAnswer(detail) => {
                    ConnectionFailure::other(Refusal::BadAnswer, detail)
                }
                RequestError::Unreachable(detail) => {
                    ConnectionFailure::other(Refusal::Unreachable, detail)
                }
            }
        })
    }

    /// Get a specific branch of a repository.
    #[instrument(skip_all)]
    pub async fn get_branch(
        &self,
        owner: &str,
        repo: &str,
        branch: &str,
    ) -> Result<Branch, ProviderError> {
        let found: BranchAnswer =
            read_as(self.get(&format!("/repos/{owner}/{repo}/branches/{branch}")).await?)?;

        Ok(Branch { name: found.name, commit_sha: found.commit.sha })
    }

    /// Read a file of a repository at `reference`, a branch, a tag or a
    /// commit (GIT-020): `GET /repos/{owner}/{repo}/contents/{path}`.
    ///
    /// `owner` and `repo` are the two path segments GitHub is asked for. A
    /// file that is not there, or a path that is a directory, is
    /// [`ProviderError::NotFound`]; a file GitHub gives no content of,
    /// which is one over 1 MiB, is [`ProviderError::TooLarge`].
    ///
    /// # Errors
    ///
    /// [`ProviderError`] when GitHub could not be reached or answered
    /// anything but a file.
    #[instrument(skip_all)]
    pub async fn read_file(
        &self,
        owner: &str,
        repo: &str,
        path: &str,
        reference: &str,
    ) -> Result<RepositoryFile, ProviderError> {
        let url = format!(
            "/repos/{owner}/{repo}/contents/{}?ref={}",
            crate::file::path_of(path),
            crate::token_refresh::percent_encode(reference)
        );
        match self.get(&url).await {
            Ok(answer) => crate::file::from_base64("github", path, &answer),
            Err(RequestError::Refused { status: 404, .. }) => Err(ProviderError::NotFound {
                provider: "github".to_owned(),
                resource: path.to_owned(),
            }),
            Err(e) => Err(e.into()),
        }
    }

    /// The commit `branch` is at.
    ///
    /// # Errors
    ///
    /// [`ProviderError`] when GitHub could not be reached or has no such
    /// branch.
    #[instrument(skip_all)]
    pub async fn branch_head(
        &self,
        owner: &str,
        repo: &str,
        branch: &str,
    ) -> Result<String, ProviderError> {
        let branch = crate::file::path_of(branch);
        let found = self.get(&format!("/repos/{owner}/{repo}/git/ref/heads/{branch}")).await?;
        Ok(text_at(&found, "/object/sha")?)
    }

    /// Put `proposal` on a new branch as one commit and open a pull request
    /// for it, and answer the address of the pull request. A branch left
    /// without a pull request is deleted again.
    ///
    /// # Errors
    ///
    /// [`ProviderError::Auth`] names the permission the GitHub App lacks;
    /// any other [`ProviderError`] is what GitHub answered.
    #[instrument(skip_all)]
    pub async fn open_pull_request(
        &self,
        owner: &str,
        repo: &str,
        proposal: Proposal<'_>,
    ) -> Result<String, ProviderError> {
        const CONTENTS: &str = "contents: write";
        const PULLS: &str = "pull_requests: write";
        let api = format!("/repos/{owner}/{repo}");
        let parent = self
            .get(&format!("{api}/git/commits/{}", proposal.base_sha))
            .await
            .map_err(|e| lacking(e, CONTENTS))?;
        let base_tree = text_at(&parent, "/tree/sha")?;
        let mut entries = Vec::new();
        for (path, content) in proposal.files {
            let mode = self.file_mode(&api, &base_tree, path).await?;
            entries.push(serde_json::json!({
                "path": path, "mode": mode, "type": "blob", "content": content,
            }));
        }
        let tree = self
            .post(
                &format!("{api}/git/trees"),
                &serde_json::json!({ "base_tree": base_tree, "tree": entries }),
            )
            .await
            .map_err(|e| lacking(e, CONTENTS))?;
        let commit = self
            .post(
                &format!("{api}/git/commits"),
                &serde_json::json!({
                    "message": proposal.title,
                    "tree": text_at(&tree, "/sha")?,
                    "parents": [proposal.base_sha],
                }),
            )
            .await
            .map_err(|e| lacking(e, CONTENTS))?;
        self.post(
            &format!("{api}/git/refs"),
            &serde_json::json!({
                "ref": format!("refs/heads/{}", proposal.new_branch),
                "sha": text_at(&commit, "/sha")?,
            }),
        )
        .await
        .map_err(|e| lacking(e, CONTENTS))?;
        let opened = self
            .post(
                &format!("{api}/pulls"),
                &serde_json::json!({
                    "title": proposal.title,
                    "head": proposal.new_branch,
                    "base": proposal.base_branch,
                    "body": proposal.body,
                }),
            )
            .await
            .map_err(|e| lacking(e, PULLS))
            .and_then(|answer| Ok(text_at(&answer, "/html_url")?));
        match opened {
            Ok(url) => Ok(url),
            Err(error) => {
                let branch = crate::file::path_of(proposal.new_branch);
                if let Err(left) = self.delete(&format!("{api}/git/refs/heads/{branch}")).await {
                    tracing::warn!(error = ?left, branch = proposal.new_branch, "branch left behind");
                }
                Err(error)
            }
        }
    }

    /// The mode `path` has in the tree `root`, so that a commit keeps an
    /// executable file executable. Anything but a regular file is refused.
    async fn file_mode(&self, api: &str, root: &str, path: &str) -> Result<String, ProviderError> {
        let refused = || ProviderError::NotText {
            provider: "github".to_owned(),
            resource: format!("{path}: not a regular file of the branch"),
        };
        let mut tree = root.to_owned();
        let mut segments = path.split('/').peekable();
        while let Some(segment) = segments.next() {
            let listing = self.get(&format!("{api}/git/trees/{tree}")).await?;
            let entry = listing
                .get("tree")
                .and_then(|t| t.as_array())
                .and_then(|entries| {
                    entries.iter().find(|e| e.get("path").and_then(|p| p.as_str()) == Some(segment))
                })
                .ok_or_else(refused)?;
            if segments.peek().is_some() {
                tree = text_at(entry, "/sha")?;
                continue;
            }
            return match entry.get("mode").and_then(|m| m.as_str()) {
                Some(mode @ ("100644" | "100755")) => Ok(mode.to_owned()),
                _ => Err(refused()),
            };
        }
        Err(refused())
    }

    /// List deployments of a repository.
    #[instrument(skip_all)]
    pub async fn list_deployments(
        &self,
        owner: &str,
        repo: &str,
    ) -> Result<Vec<Deployment>, ProviderError> {
        let answer = self.get(&format!("/repos/{owner}/{repo}/deployments")).await?;
        let Some(response) = answer.as_array() else {
            return Err(RequestError::BadAnswer(
                "GitHub did not answer a list of deployments".to_owned(),
            )
            .into());
        };

        let deployments = response
            .iter()
            .filter_map(|v| {
                let id = v.get("id")?.as_i64()?;
                let r#ref = v.get("ref")?.as_str()?.to_owned();
                let environment = v
                    .get("environment")
                    .and_then(|e| e.as_str())
                    .unwrap_or("production")
                    .to_owned();
                let description =
                    v.get("description").and_then(|d| d.as_str()).map(|s| s.to_owned());
                let sha = v.get("sha").and_then(|s| s.as_str()).unwrap_or_default().to_owned();
                let creator = v
                    .get("creator")
                    .and_then(|c| c.get("login"))
                    .and_then(|l| l.as_str())
                    .unwrap_or_default()
                    .to_owned();
                Some(Deployment { id, r#ref, environment, description, sha, creator })
            })
            .collect();

        Ok(deployments)
    }

    /// Create a webhook on a repository.
    #[instrument(skip_all)]
    pub async fn create_webhook(
        &self,
        owner: &str,
        repo: &str,
        url: &str,
        events: &[String],
    ) -> Result<Webhook, ProviderError> {
        let body = serde_json::json!({
            "name": "web",
            "config": {
                "url": url,
                "content_type": "json",
            },
            "events": events,
            "active": true,
        });

        let response = self.post(&format!("/repos/{owner}/{repo}/hooks"), &body).await?;

        let id = response.get("id").and_then(|v| v.as_i64()).unwrap_or(0);

        Ok(Webhook { id, url: url.to_owned(), events: events.to_vec() })
    }

    /// Delete a webhook from a repository.
    ///
    /// It is deleted on the API the client is of: GitHub's own, or for the
    /// installation of an account on GitHub Enterprise the API its
    /// `github_url` names (P10.S07).
    #[instrument(skip_all)]
    pub async fn delete_webhook(
        &self,
        owner: &str,
        repo: &str,
        hook_id: i64,
    ) -> Result<(), ProviderError> {
        Ok(self.delete(&format!("/repos/{owner}/{repo}/hooks/{hook_id}")).await?)
    }

    /// Parse an incoming GitHub webhook payload.
    ///
    /// Verifies the `X-Hub-Signature-256` header when `secret` is `Some`.
    pub fn parse_webhook_payload(
        headers: &reqwest::header::HeaderMap,
        body: &[u8],
        secret: Option<&str>,
    ) -> Result<WebhookEvent, ProviderError> {
        if let Some(secret) = secret {
            verify_github_signature(headers, body, secret)?;
        }

        let body_str = std::str::from_utf8(body).map_err(|e| ProviderError::Parse {
            provider: "github".to_owned(),
            reason: e.to_string(),
        })?;

        let value: serde_json::Value = serde_json::from_str(body_str).map_err(|e| {
            ProviderError::Parse { provider: "github".to_owned(), reason: e.to_string() }
        })?;

        let event_type =
            crate::webhook::header_value_str(headers, "x-github-event").unwrap_or_default();

        let (kind, r#ref, commit_sha) = match event_type.as_str() {
            "push" => {
                let r = value.get("ref").and_then(|v| v.as_str()).map(|s| s.to_owned());
                let sha = value.get("after").and_then(|v| v.as_str()).map(|s| s.to_owned());
                (WebhookEventKind::Push, r, sha)
            }
            "pull_request" => {
                let pr = value.get("pull_request").unwrap_or(&value);
                let r = pr
                    .get("head")
                    .and_then(|h| h.get("ref"))
                    .and_then(|v| v.as_str())
                    .map(|s| s.to_owned());
                let sha = pr
                    .get("head")
                    .and_then(|h| h.get("sha"))
                    .and_then(|v| v.as_str())
                    .map(|s| s.to_owned());
                (WebhookEventKind::PullRequest, r, sha)
            }
            "create" => {
                let ref_type = value.get("ref_type").and_then(|v| v.as_str()).unwrap_or("");
                if ref_type == "tag" {
                    let r = value.get("ref").and_then(|v| v.as_str()).map(|s| s.to_owned());
                    let sha = value.get("sha").and_then(|v| v.as_str()).map(|s| s.to_owned());
                    (WebhookEventKind::Tag, r, sha)
                } else {
                    let r = value.get("ref").and_then(|v| v.as_str()).map(|s| s.to_owned());
                    let sha = value.get("sha").and_then(|v| v.as_str()).map(|s| s.to_owned());
                    (WebhookEventKind::Push, r, sha)
                }
            }
            "deployment" => {
                let deployment = value.get("deployment").unwrap_or(&value);
                let r = deployment.get("ref").and_then(|v| v.as_str()).map(|s| s.to_owned());
                let sha = deployment.get("sha").and_then(|v| v.as_str()).map(|s| s.to_owned());
                (WebhookEventKind::Deployment, r, sha)
            }
            other => {
                tracing::debug!(event_type = other, "unhandled GitHub webhook event type");
                let r = value.get("ref").and_then(|v| v.as_str()).map(|s| s.to_owned());
                let sha = value.get("after").and_then(|v| v.as_str()).map(|s| s.to_owned());
                (WebhookEventKind::Push, r, sha)
            }
        };

        let repo_name = value
            .get("repository")
            .and_then(|r| r.get("full_name"))
            .and_then(|v| v.as_str())
            .unwrap_or_default()
            .to_owned();

        Ok(WebhookEvent {
            provider: GitProvider::Github,
            kind,
            repository: repo_name,
            r#ref,
            commit_sha,
            raw_body: value,
        })
    }
}

impl Installation {
    /// Send the request and read what GitHub answered as JSON.
    ///
    /// A refusal is the status GitHub answered with and what it said.
    async fn json(
        &self,
        method: reqwest::Method,
        path: &str,
        body: Option<&serde_json::Value>,
    ) -> Result<serde_json::Value, RequestError> {
        let response = self.send(method, path, body).await?;
        let status = response.status().as_u16();
        let text =
            response.text().await.map_err(|error| RequestError::Unreachable(error.to_string()))?;
        if !(200..300).contains(&status) {
            return Err(RequestError::Refused {
                status,
                message: text.chars().take(REFUSAL_MAX_CHARS).collect(),
            });
        }
        serde_json::from_str(&text).map_err(|error| {
            RequestError::BadAnswer(format!("GitHub did not answer JSON: {error}"))
        })
    }

    /// Send the request with the installation token.
    ///
    /// GitHub answering `401` means it no longer knows that token, which is
    /// then forgotten, so that the request after it mints another.
    async fn send(
        &self,
        method: reqwest::Method,
        path: &str,
        body: Option<&serde_json::Value>,
    ) -> Result<reqwest::Response, RequestError> {
        let token = self.token().await?;
        let mut request = self
            .http
            .request(method, format!("{}{path}", self.api_base))
            .bearer_auth(token)
            .header(ACCEPT, "application/vnd.github+json")
            .header(USER_AGENT, "oxploy");
        if let Some(body) = body {
            request = request.json(body);
        }
        let response =
            request.send().await.map_err(|error| RequestError::Unreachable(error.to_string()))?;
        if response.status().as_u16() == 401 {
            *self.token.lock().await = None;
        }
        Ok(response)
    }

    /// The token the requests carry: the one kept from an earlier request,
    /// else one minted now.
    async fn token(&self) -> Result<String, RequestError> {
        let mut kept = self.token.lock().await;
        if let Some(token) = kept.as_ref() {
            return Ok(token.0.clone());
        }
        let minted = installation_access_token(
            &self.api_base,
            self.app_id,
            &self.private_key_pem.0,
            self.id,
        )
        .await
        .map_err(token_error)?;
        *kept = Some(Secret(minted.clone()));
        drop(kept);
        Ok(minted)
    }
}

// ---------------------------------------------------------------------------
// Helpers
// ---------------------------------------------------------------------------

/// A repository, as GitHub's API answers of one: what [`RepoInfo`] is read
/// of.
#[derive(Debug, Deserialize)]
struct RepositoryAnswer {
    full_name: Option<String>,
    private: Option<bool>,
    default_branch: Option<String>,
    description: Option<String>,
    clone_url: Option<String>,
    ssh_url: Option<String>,
}

/// A branch, as GitHub's API answers of one: what [`Branch`] is read of.
#[derive(Debug, Deserialize)]
struct BranchAnswer {
    name: String,
    commit: CommitAnswer,
}

/// The commit a branch is at, as GitHub's API answers of it.
#[derive(Debug, Deserialize)]
struct CommitAnswer {
    sha: String,
}

/// The repositories of one page, as GitHub answered them.
fn repository_info(repository: &serde_json::Value) -> RepoInfo {
    let text = |name: &str| repository.get(name).and_then(|value| value.as_str());
    RepoInfo {
        full_name: text("full_name").unwrap_or_default().to_owned(),
        private: repository.get("private").and_then(|value| value.as_bool()).unwrap_or(false),
        default_branch: text("default_branch").unwrap_or("main").to_owned(),
        description: text("description").map(str::to_owned),
        clone_url: text("clone_url").unwrap_or_default().to_owned(),
        ssh_url: text("ssh_url").unwrap_or_default().to_owned(),
    }
}

/// Read GitHub's answer as what it should hold, or say that it held no such
/// thing.
fn read_as<T: serde::de::DeserializeOwned>(answer: serde_json::Value) -> Result<T, RequestError> {
    serde_json::from_value(answer).map_err(|error| {
        RequestError::BadAnswer(format!("GitHub's answer could not be read: {error}"))
    })
}

/// The text at `pointer` of GitHub's answer.
fn text_at(answer: &serde_json::Value, pointer: &str) -> Result<String, RequestError> {
    answer
        .pointer(pointer)
        .and_then(|v| v.as_str())
        .filter(|v| !v.is_empty())
        .map(str::to_owned)
        .ok_or_else(|| RequestError::BadAnswer(format!("GitHub's answer has no {pointer}")))
}

/// A refusal of a write, naming `permission` where GitHub says the App may
/// not do it.
fn lacking(error: RequestError, permission: &str) -> ProviderError {
    match error {
        RequestError::Refused { status: 403, message }
            if message.contains("not accessible by integration") =>
        {
            ProviderError::Auth {
                provider: "github".to_owned(),
                reason: format!(
                    "the GitHub App lacks the permission \"{permission}\"; grant it to the App and \
                     accept the new permissions on its installation"
                ),
            }
        }
        error => error.into(),
    }
}

/// Why a request through octocrab gave nothing usable.
fn octo_error(error: &octocrab::Error) -> RequestError {
    match error {
        octocrab::Error::GitHub { source, .. } => RequestError::Refused {
            status: source.status_code.as_u16(),
            message: source.message.clone(),
        },
        octocrab::Error::Serde { .. }
        | octocrab::Error::Json { .. }
        | octocrab::Error::InvalidUtf8 { .. } => RequestError::BadAnswer(error.to_string()),
        _ => RequestError::Unreachable(error.to_string()),
    }
}

impl From<RequestError> for ProviderError {
    fn from(error: RequestError) -> Self {
        let provider = "github".to_owned();
        match error {
            RequestError::Refused { status: 401 | 403, message } => {
                Self::Auth { provider, reason: message }
            }
            RequestError::Refused { status: 404, message } => {
                Self::NotFound { provider, resource: message }
            }
            RequestError::Refused { status: 429, message } => {
                Self::RateLimit { provider, details: message }
            }
            RequestError::Refused { status, message } => Self::Api { provider, status, message },
            RequestError::BadAnswer(message) | RequestError::Unreachable(message) => {
                Self::Api { provider, status: 0, message }
            }
        }
    }
}

/// Why no installation token came back, as the failure of the request that
/// needed it.
fn token_error(error: ProviderError) -> RequestError {
    match error {
        ProviderError::Api { status, message, .. } => RequestError::Refused { status, message },
        ProviderError::Parse { reason, .. } => RequestError::BadAnswer(reason),
        error => RequestError::Unreachable(error.to_string()),
    }
}

fn verify_github_signature(
    headers: &reqwest::header::HeaderMap,
    body: &[u8],
    secret: &str,
) -> Result<(), ProviderError> {
    use hmac::{Hmac, Mac};
    use sha2::Sha256;

    let signature =
        crate::webhook::header_value_str(headers, "x-hub-signature-256").ok_or_else(|| {
            ProviderError::InvalidSignature {
                provider: "github".to_owned(),
                reason: "missing X-Hub-Signature-256 header".to_owned(),
            }
        })?;

    let expected =
        signature.strip_prefix("sha256=").ok_or_else(|| ProviderError::InvalidSignature {
            provider: "github".to_owned(),
            reason: "invalid signature prefix".to_owned(),
        })?;

    let mut mac =
        Hmac::<Sha256>::new_from_slice(secret.as_bytes()).map_err(|e| ProviderError::Auth {
            provider: "github".to_owned(),
            reason: format!("failed to create HMAC: {e}"),
        })?;

    mac.update(body);

    let result = mac.finalize();
    let computed = hex::encode(result.into_bytes());

    if computed == expected {
        Ok(())
    } else {
        Err(ProviderError::InvalidSignature {
            provider: "github".to_owned(),
            reason: "signature mismatch".to_owned(),
        })
    }
}

// ---------------------------------------------------------------------------
// Installation access token
// ---------------------------------------------------------------------------

/// Mint an installation access token of a GitHub App, which lets git push to
/// the repositories the installation can reach.
///
/// It is asked for at the API `github_url` names, which is the account's:
/// GitHub's own when that is empty or names the pages of GitHub, and on
/// GitHub Enterprise the one it names (P10.S07). The request is signed as the
/// App itself, and the token lives for the hour GitHub gives it.
/// `private_key_pem` is the PEM body stored on the `github` entity.
#[instrument(skip_all, fields(github_url, app_id, installation_id))]
pub async fn installation_access_token(
    github_url: &str,
    app_id: i64,
    private_key_pem: &str,
    installation_id: u64,
) -> Result<String, ProviderError> {
    #[derive(Deserialize)]
    struct Token {
        token: String,
    }

    ensure_crypto_provider();
    let signed = super::github_app::app_jwt(app_id, private_key_pem)?;
    let api_base = super::github_app::api_base_of(github_url);

    let url = format!("{api_base}/app/installations/{installation_id}/access_tokens");
    let response = reqwest::Client::new()
        .post(&url)
        .bearer_auth(signed)
        .header(reqwest::header::ACCEPT, "application/vnd.github+json")
        .header(reqwest::header::USER_AGENT, "oxploy")
        .send()
        .await
        .map_err(|e| crate::error::reqwest_to_provider_error("github", e))?;
    let status = response.status().as_u16();
    let body =
        response.text().await.map_err(|e| crate::error::reqwest_to_provider_error("github", e))?;
    if !(200..300).contains(&status) {
        return Err(ProviderError::Api { provider: "github".to_owned(), status, message: body });
    }
    let token: Token = serde_json::from_str(&body).map_err(|e| ProviderError::Parse {
        provider: "github".to_owned(),
        reason: e.to_string(),
    })?;
    Ok(token.token)
}
