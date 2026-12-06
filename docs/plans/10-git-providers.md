# P10 — Git providers and webhooks

**Depends on:** P00, P01

**Goal:** connect any supported Git host and deploy on push, with no manual token handling where the host offers an app.

**Done means:** against fake provider servers, each provider can connect, list repos and branches, and trigger a signed-webhook deploy.

## Feature status

| ID | Feature | Src | Status | Evidence / gap | Step |
|---|---|---|---|---|---|
| GIT-001 | Provider records: create, read, update, delete | DC | ✅ | `core/crates/oxploy-api/src/routers/git_provider.rs:45` | — |
| GIT-002 | List repositories | DC | ✅ | `GET /{github,gitlab,gitea,bitbucket}/repositories` | — |
| GIT-003 | List branches: GitLab, Gitea, Bitbucket | DC | ✅ | `core/crates/oxploy-providers/src/gitlab.rs:222` | — |
| GIT-004 | List GitHub branches | DC | 🟡 | Implemented in the commit of P10.S01 on 2026-12-06: `GET /github/{id}/branches?repo=owner/repo` (`core/crates/oxploy-api/src/routers/github.rs:552`) takes the git provider's id like the other three hosts, reads through its GitHub App installation, a hundred branches at a time and at most ten pages, and answers `branches`, `total`, `provider_id` and `repo`, or `404`, `403`, `400` and `502` as problem+json. The admin form still takes a GitHub repository's default branch instead of calling it. Not yet verified: that is the final pass (D-21). | P10.S01 |
| GIT-005 | Test a provider connection | DC | 🟡 | Implemented in the commit of P10.S01 on 2026-12-06: `POST /git-providers/{id}/test` (`core/crates/oxploy-api/src/routers/git_provider.rs:441`) asks each of the four hosts for the first page of the repositories its stored credentials may read and always answers `200` with `ok`, `status` (`ok`, `not_configured`, `expired_token`, `missing_scope`, `not_found`, `rate_limited`, `rejected`, `unreachable`, `bad_answer`), `message`, `repositories_count` and, for a missing scope, `missing_scope`: a 401 is an expired or revoked token, a 403 a missing scope, each said in the host's own words (`core/crates/oxploy-providers/src/connection.rs:57`). A GitHub App has no token that expires, so its test proves the private key, the App id and the installation, and not the permissions the installation was given. Not yet verified: that is the final pass (D-21). | P10.S01 |
| GIT-006 | Share a provider across an organization | D | 🟡 | Implemented in the commit of P10.S01 on 2026-12-06: `POST /git-providers/{id}/toggle-share` with `shared_with_organization` (`core/crates/oxploy-api/src/routers/git_provider.rs:303`), and that field of `PATCH /git-providers/{id}`, answer `404` for a provider of another organization and `403` for anyone but the member who made it. `test`, the four `branches` routes and the GitLab, Gitea and Bitbucket `repositories` listings serve only a provider the caller made, one shared with its organization, or for an admin any of the organization's; no route answers a provider's credentials to anyone, its maker included, and the test's answer never repeats a token, while `GET /git-providers` and `GET /github/repositories` still list every provider on the instance as before. Not yet verified: that is the final pass (D-21). | P10.S01 |
| GIT-007 | Signed push webhooks | DC | ✅ | `core/crates/oxploy-api/src/routers/github.rs:16`; fails closed on unsigned requests | — |
| GIT-008 | Pull request webhooks | DC | ✅ | `core/crates/oxploy-api/src/routers/git_provider.rs:441` | — |
| GIT-009 | GitHub App installations and tokens | DC | ✅ | `core/crates/oxploy-api/src/routers/github.rs:350` | — |
| GIT-010 | GitHub App manifest flow: one-click create | DC | 🟡 | Implemented in the commit of P10.S02 on 2026-12-06: `POST /github/{id}/manifest` (`core/crates/oxploy-api/src/routers/github_manifest.rs`) answers the page of GitHub the manifest is posted to, the manifest and a signed state; `GET /github/manifest/{id}/callback` refuses a state that was not issued for this provider, this step and the member who asks, exchanges the code for the App id, the private key and the webhook secret and stores them encrypted under `OXPLOY_DATA_KEY`, refusing with `503` without one, then answers the page where the App is installed; `GET /github/manifest/{id}/installed` writes the installation only when GitHub, asked as the App, says it is of this App, and `GET /github/{id}/manifest/install` leads to that page again. Every reader of the private key and the webhook secret reads them back under the key (`core/crates/oxploy-api/src/routers/github.rs`, `patch.rs`, `core/crates/oxploy-jobs/src/deploy.rs`); the form the browser posts is for the admin UI of P17.S06, and the API asked is GitHub's own unless the account's `github_url` says another, which no route writes before P10.S06. Not yet verified: that is the final pass (D-21). | P10.S02 |
| GIT-011 | GitLab OAuth and token refresh | DC | 🟡 | Implemented in the commit of P10.S03 on 2026-12-06: the access token of a GitLab account is read through `usable_token` (`core/crates/oxploy-providers/src/token_refresh.rs`), which refreshes it first when it is expired or within 60 seconds of expiry and lets one refresh at a time through for an account, a use that waited reading the token again under the lock, and every use goes through `oxploy_jobs::git_token` (`core/crates/oxploy-jobs/src/git_token.rs`): the repository and branch listings, the connection test, the clones of the patch editor, `POST /gitlab/access-token` (now `GitLabClient::exchange_code`, storing `expires_at`) and `POST /gitlab/refresh-token` (the account whose stored refresh token is sent). When GitLab gives no new token the provider is marked broken (`brokenReason` and `brokenAt` on `git_provider`, forward migration `m20261206_000005`), the members are told once through the `app_build_error` channels, and the next token takes the mark off; the one refresh at a time is per process. Not yet verified: that is the final pass (D-21). | P10.S03 |
| GIT-012 | Bitbucket API tokens | DC | 🟡 | Implemented in the commit of P10.S03 on 2026-12-06: checked against Bitbucket Cloud's "Using API tokens" page, where an API token goes as `Authorization: Bearer {token}` to the API, as `BitbucketClient::with_api_token` already sent it, and clones as `x-bitbucket-api-token-auth:{token}`, which `resolve_bitbucket_auth_and_url` (`core/crates/oxploy-api/src/routers/patch.rs`) now prefers over the app password. An app password keeps working, and `POST /git-providers/{id}/test` answers `warning` with `APP_PASSWORD_DEPRECATION` for it, while `POST /bitbucket/access-token` and `POST /bitbucket/refresh-token` answer `501`, since no OAuth code is exchanged and nothing expires. The page gives no date for the end of app passwords, and no route stores an API token before P10.S06. Not yet verified: that is the final pass (D-21). | P10.S03 |
| GIT-013 | Gitea tokens and refresh | DC | 🟡 | Implemented in the commit of P10.S03 on 2026-12-06: the access token of a Gitea account is read through the same `usable_token` as GIT-011, refreshed first when it is expired or within 300 seconds of expiry, one refresh at a time for an account, and the listings, the connection test, the clones of the patch editor and `POST /gitea/refresh-token` go through it; `POST /gitea/access-token` now calls `GiteaClient::exchange_code` and stores `expires_at` as now plus `expires_in`, where it stored `expires_in` itself as if it were an expiry. A host that gives no new token marks the provider broken and tells the members once, as for GitLab. Not yet verified: that is the final pass (D-21). | P10.S03 |
| GIT-014 | Per-app manual webhook secret | C | 🟡 | Implemented in the commit of P10.S04 on 2026-12-06: five encrypted columns on `application` (forward migration `m20261206_000006`), `GET /applications/{id}/manual-webhook` with `PUT` and `DELETE /applications/{id}/manual-webhook/{host}` for `github`, `gitlab`, `gitea`, `bitbucket` and `soft-serve` (`core/crates/oxploy-api/src/routers/manual_webhook.rs`), and `deliver` there, through which the four receivers and `POST /soft-serve/webhook` deploy the applications with no connected account whose own secret signed the push (HMAC-SHA256 for GitHub, Gitea and Soft Serve, `X-Hub-Signature` for Bitbucket, `X-Gitlab-Token` for GitLab), answering `401` when a push names applications with a secret and is signed with none of theirs; a `git` source is matched by the end of the path of its `custom_git_url` and by its `custom_git_branch`. Only a `push` is carried: a `pull_request` signed with a manual secret gets no preview (GIT-026). Not yet verified: that is the final pass (D-21). | P10.S04 |
| GIT-015 | Detect public repos and default branches | C | 🟡 | Implemented in the commit of P10.S04 on 2026-12-06: `GET /repositories/detect?url=` (`core/crates/oxploy-api/src/routers/repository_detect.rs`) runs `git ls-remote --symref <url> HEAD` on the host of the API with no credential helper, no system or global configuration and a limit of 20 seconds, and answers `public: true` with the branch `HEAD` points at and its commit; where that is refused and `provider_id` is given, the API of that provider is asked for the default branch and whether the repository is public there, and where nothing could read it `public` and `default_branch` are absent with `reason`. Which files a repository holds is not read here: that is GIT-020 in P10.S05. Not yet verified: that is the final pass (D-21). | P10.S04 |
| GIT-016 | Sync GitHub App permissions | C | 🟡 | Implemented in the commit of P10.S02 on 2026-12-06: `run_pass` (`core/crates/oxploy-jobs/src/github_app.rs`), on the cron `0 30 */6 * * *` that the scheduler registers at startup, asks GitHub as each App what it may do (`GET /app`) and writes to the account its permissions, its events, the ones Oxploy needs that it lacks (`contents: read`, `metadata: read`, `pull_requests: read`) and when they were read, or only why the reading failed; a reading is taken also when an App is installed. `GET /github/{id}/permissions` answers what the last reading wrote, with `ok` false while a permission is missing or the reading failed. Not yet verified: that is the final pass (D-21). | P10.S02 |
| GIT-017 | Deploy on Docker registry push | D | 🟡 | Implemented in the commit of P10.S04 on 2026-12-06: a Docker Hub (`repository.repo_name` with `push_data.tag`), Harbor (`PUSH_ARTIFACT`) or generic (`repository` or `image` with `tag`) webhook posted to `POST /deploy/{refresh_token}` with the application's deploy token deploys only an application whose source is the Docker image at the tag pushed (`registry_push` in `core/crates/oxploy-providers/src/webhook.rs`, `registry_push_refusal` in `core/crates/oxploy-api/src/routers/application.rs`), and answers `deployed: false` with the reason otherwise. A GHCR push still goes through the GitHub `registry_package` webhook, which deploys the docker-source applications of the repository with no check of the image or the tag. Not yet verified: that is the final pass (D-21). | P10.S04 |
| GIT-018 | Registries: create, edit, delete, test | DC | ✅ | `core/crates/oxploy-api/src/routers/registry.rs`; passwords encrypted | — |
| GIT-019 | Webhook delivery history | Y | ❌ | `ref/ployer/crates/ployer-api/src/routes/webhooks.rs` | P10.S05 |
| GIT-020 | Read a repository to prefill settings | PT | ❌ | `ref/temps/crates/temps-git`, `ref/pier/crates/pier-core/src/api/sources.rs` | P10.S05 |
| GIT-022 | Create, update and delete a provider's account | D | ❌ | Found in P10.S01: no route writes a row of `github`, `gitlab`, `gitea` or `bitbucket`, so a provider made through `POST /git-providers` can hold no host URL and no credentials, and `POST /git-providers/{id}/test` answers `not_configured` for it; the GitLab and Gitea token routes only update a row that exists (`core/crates/oxploy-api/src/routers/gitlab.rs:324`). Upstream `gitlab.create`, `gitlab.update`, `bitbucket.create`, `bitbucket.update`, `gitea.create` and `gitea.update` are filed under GIT-001, whose ✅ rests on the record alone | P10.S06 |
| GIT-023 | GitHub App calls on another API than GitHub's own | O | ❌ | Found in P10.S02: octocrab 0.50 attaches an Authorization header only to a request whose authority is `api.github.com` (`execute` in its `src/lib.rs`), so `GitHubClient::new_app_on` (`core/crates/oxploy-providers/src/github.rs:100`) sends none and an account whose `github_url` names another API is refused as unauthenticated by `GET /github/{id}/branches`, `POST /git-providers/{id}/test` and `GET /github/repositories`. `installation_access_token` and `delete_webhook` in the same file ask `https://api.github.com` whatever the account says, so a deploy clone and a patch push of such an account go to GitHub itself. The manifest flow of P10.S02 sends its own requests to the account's API and is not affected | P10.S07 |
| GIT-024 | GitHub App manifest flow on GitHub Enterprise Server | DC | ❌ | Found in P10.S02: the flow posts the manifest to `{host}/settings/apps/new` and installs from `{host}/apps/{slug}/installations/new` on every host (`manifest_post_url` and `install_url` in `core/crates/oxploy-providers/src/github_app.rs`), the pages of GitHub itself, while Coolify sends GitHub Enterprise Server to `{host}/github-apps/{slug}/installations/new` (`ref/coolify/bootstrap/helpers/github.php`); whether the page the manifest is posted to differs there was not read. The three API calls of the flow already go to the account's `github_url` | P10.S08 |
| GIT-021 | Deploy on a Soft Serve push | D | 🟡 | Implemented in the commit of P10.S04 on 2026-12-06: `POST /soft-serve/webhook` (`soft_serve_webhook` in `core/crates/oxploy-api/src/routers/manual_webhook.rs`) reads a `push` under `x-softserve-event` through `core/crates/oxploy-providers/src/soft_serve.rs` (taken from `implementation`, declared as a module and compiling now) and deploys the applications with a `git` source whose `custom_git_url` ends in the name of the repository and whose `custom_git_branch` is the branch pushed to, each only when `X-SoftServe-Signature` is the HMAC-SHA256 of the body under its own manual secret, `401` otherwise. The 13 tests of `soft_serve.rs` have never run. Not yet verified: that is the final pass (D-21). | P10.S04 |
| GIT-025 | A deploy clones a private GitLab, Gitea or Bitbucket application with the token of its provider | O | ❌ | Found in P10.S03: the job of a deploy is queued with `git_token: None` (`core/crates/oxploy-api/src/routers/application.rs`) and its clone takes `job.owner` with `job.git_token`, so a `gitlab`, `gitea` or `bitbucket` source clones with no credential and a private repository is refused, and only the clones of the patch editor read the token of the provider (`resolve_app_clone_spec` in `core/crates/oxploy-api/src/routers/patch.rs`). The job would read it when it runs through `oxploy_jobs::git_token::access_token`, which P10.S03 wrote | P10.S09 |
| GIT-026 | Previews from a `pull_request` webhook signed with a manual secret | D | ❌ | Found in P10.S04: `deliver` (`core/crates/oxploy-api/src/routers/manual_webhook.rs`) carries a `push` alone and the GitHub receiver reads a `pull_request` only after the secret of a GitHub App signed it, so an application with no connected GitHub account gets no preview from a pull request webhook signed with its manual secret, where the manual webhook of Coolify queues one (`ref/coolify/app/Http/Controllers/Webhook/Github.php`, `manual`) | P10.S10 |

## Steps

### P10.S01 — Fill API gaps
- **Features:** GIT-004, GIT-005, GIT-006
- **Depends on:** P01.S01
- **Refs:** `ref/dokploy/apps/dokploy/server/api/routers/github.ts`, `ref/dokploy/apps/dokploy/server/api/routers/git-provider.ts`
- **Do:** Add `GET /github/{id}/branches`. Add `POST /git-providers/{id}/test` for all four, returning the missing scope or the reason it failed. Add a share toggle with permission checks; shared credentials stay masked for everyone but the owner. `implementation` (P00.S07) has `list_github_branches`, the `test_*_connection` handlers, the provider share toggle and the provider list for permission assignment, with tests.
- **Acceptance:** Tests with fake servers cover success, expired token and missing scope. A member cannot read a shared provider's secret.
- **Verify:** `cargo test -p oxploy-api git_provider_`
- **Size:** S
- **Implemented:** 2026-12-06. Verification is deferred to the final pass (D-21). Check first that `POST /git-providers/{id}/test` against a fake GitLab, Gitea and Bitbucket answers `expired_token` on a 401 and `missing_scope` with the scope on a 403, and that a member who did not make a provider gets `403` from `toggle-share` and from `test` of it while it is not shared.

### P10.S02 — GitHub App manifest flow
- **Features:** GIT-010, GIT-016
- **Depends on:** P10.S01
- **Refs:** `ref/coolify/app/Models/GithubApp.php`, `ref/coolify/app/Jobs/GithubAppPermissionJob.php`
- **Do:** Implement GitHub's public manifest flow: redirect to GitHub, then a callback exchanges the code for app id, private key and webhook secret. Store them encrypted, then lead the user to install the app. A periodic job syncs permissions and flags missing ones.
- **Acceptance:** Against a fake GitHub, the full flow stores working credentials, and a state mismatch is rejected.
- **Verify:** `cargo test -p oxploy-api github_manifest_`
- **Size:** M
- **Implemented:** 2026-12-06. Verification is deferred to the final pass (D-21). Check first that `GET /github/manifest/{id}/callback` answers `400` and writes nothing for a state signed for another provider, for another member or for the install step, then that the flow against a fake GitHub whose API is the account's `github_url` stores an App id with the private key and the webhook secret under `enc:`, and an installation id that `POST /git-providers/{id}/test` then reads a repository with.

### P10.S03 — Token lifecycle
- **Features:** GIT-011, GIT-012, GIT-013
- **Depends on:** P10.S01, P00.S07
- **Refs:** `ref/dokploy/packages/server/src/utils/providers/bitbucket.ts`, `ref/dokploy/packages/server/src/utils/providers/gitlab.ts`
- **Do:** Refresh tokens before use when they are close to expiry, and serialize refreshes per provider so a one-use refresh token is not burned by a race. Consider `token_refresh.rs` from P00.S07, together with the OAuth `authorize_url`, `exchange_code` and `refresh_access_token` methods and the token columns they need. Move Bitbucket to API tokens and keep app passwords working with a deprecation warning. Mark the provider broken and notify when refresh fails.
- **Acceptance:** 10 concurrent clones with an expired token perform exactly one refresh. A revoked token marks the provider broken.
- **Verify:** `cargo test -p oxploy-providers token_refresh_`
- **Size:** M
- **Implemented:** 2026-12-06. Verification is deferred to the final pass (D-21). Check first that ten concurrent reads of an account whose token expired make one request to the fake host's token endpoint, and that a `400` there marks the provider broken and tells the members once.

### P10.S04 — Webhook and detection extras
- **Features:** GIT-014, GIT-015, GIT-017, GIT-021
- **Depends on:** P10.S01
- **Refs:** `ref/coolify/app/Services/RepositoryDetector.php`, `ref/coolify/app/Http/Controllers/Webhook/Github.php`
- **Do:** Add per-provider manual webhook secrets for apps with no connected provider. Detect public repos and default branches through `git ls-remote` and provider APIs. Accept Docker Hub and generic registry webhooks with a token, with the Coolify-style `/deploy` API by tag or uuid handled in P16.S02. Accept Soft Serve pushes (`x-softserve-event`). `soft_serve.rs` on `implementation` (P00.S07) is a draft that has never compiled; make its 13 tests pass before trusting it.
- **Acceptance:** A signed manual webhook deploys, and a bad signature gets 401 with no deploy. A public URL returns its default branch. A Soft Serve push deploys.
- **Verify:** `cargo test -p oxploy-api webhook_manual_`
- **Size:** S
- **Implemented:** 2026-12-06. Verification is deferred to the final pass (D-21). Check first that `POST /github/webhook` signed with the manual secret of an application with no GitHub account queues its deploy, that a bad signature gets `401` with none queued, and that the 13 tests of `soft_serve.rs` pass.

### P10.S05 — Deliveries and repository inspection
- **Features:** GIT-019, GIT-020
- **Depends on:** P10.S01
- **Do:** Record each webhook with its status, commit and outcome, with a retention limit. Add routes that read a file from a repository, so the UI can detect a compose file, `.env.example` or Dockerfile.
- **Acceptance:** A signed and an unsigned delivery both appear with the right status. Reading a file from a fake provider returns it, and a missing file returns `404`.
- **Verify:** `cargo test -p oxploy-api webhook_deliveries`
- **Size:** S

### P10.S06 — Provider accounts
- **Features:** GIT-022
- **Depends on:** P10.S01
- **Refs:** `ref/dokploy/apps/dokploy/server/api/routers/gitlab.ts`, `ref/dokploy/apps/dokploy/server/api/routers/git-provider.ts`
- **Do:** Add create, update and delete for the account of a git provider, for each of the four hosts: the instance URL and the OAuth application id and secret for GitLab and Gitea, the username with an app password or an API token for Bitbucket, and the GitHub App's id, private key and webhook secret for GitHub, which the manifest flow of P10.S02 also writes. Encrypt the new secret values and keep the values already stored readable. Answer an account only with its secrets masked, to the maker as to everyone else, and let only the maker and an admin write it.
- **Acceptance:** A GitLab account created through the API passes `POST /git-providers/{id}/test` once its token is exchanged, and no answer of the account routes holds a secret.
- **Verify:** `cargo test -p oxploy-api git_provider_account_`
- **Size:** M

### P10.S07 — GitHub App calls on another API than GitHub's own
- **Features:** GIT-023
- **Depends on:** P10.S01, P10.S02
- **Do:** Send the calls of a GitHub App account to the API its `github_url` names, as the manifest flow of P10.S02 does with requests of its own: take the installation client off octocrab, which attaches an Authorization header only to a request for `api.github.com`, and give `installation_access_token` and `delete_webhook` the account's API instead of `https://api.github.com`. Keep GitHub's own API the one asked when `github_url` is empty or names the pages of GitHub.
- **Acceptance:** Against a fake GitHub, `POST /git-providers/{id}/test` of an account whose `github_url` is the fake's API answers `ok`, and a deploy clone of it takes an installation token from the fake.
- **Verify:** `cargo test -p oxploy-providers github_app_api_base`
- **Size:** S

### P10.S08 — GitHub App manifest flow on GitHub Enterprise Server
- **Features:** GIT-024
- **Depends on:** P10.S02, P10.S07
- **Do:** Give the manifest flow the pages of GitHub Enterprise Server, read from its documentation and not from Coolify's helper: where the manifest is posted and where the App is installed from on such a host, chosen from the account's `github_url` as the three API calls of P10.S02 already are.
- **Acceptance:** Against a fake host that serves the pages of GitHub Enterprise Server, the flow stores an App and then an installation.
- **Verify:** `cargo test -p oxploy-api github_manifest_`
- **Size:** S

### P10.S09 — Deploy clones of a private GitLab, Gitea or Bitbucket application
- **Features:** GIT-025
- **Depends on:** P10.S03
- **Do:** Have the clone of a deploy, of a preview deploy and of a compose whose source is `gitlab`, `gitea` or `bitbucket` carry the token of its provider, read when the job runs through `oxploy_jobs::git_token::access_token` (refreshed first when it is about to expire) and never stored in the job's payload: `oauth2` with the access token for GitLab, the owner with the token for Gitea, and `x-bitbucket-api-token-auth` with the API token or the Bitbucket username with the app password for Bitbucket. Take the account from the application's `gitlab_id`, `gitea_id` or `bitbucket_id` as the GitHub clone takes `github_id`, and clone a GitLab application by the URL of its account rather than `https://gitlab.com`.
- **Acceptance:** Against a fake GitLab, a deploy of a private application clones with the token of its account, and an expired token is refreshed once.
- **Verify:** `cargo test -p oxploy-jobs deploy_clone_token_`
- **Size:** S

### P10.S10 — Previews from a manually signed pull request
- **Features:** GIT-026
- **Depends on:** P10.S04
- **Refs:** `ref/coolify/app/Http/Controllers/Webhook/Github.php`
- **Do:** Let a `pull_request` webhook signed with the manual GitHub secret of an application with no connected account get the preview a webhook of an App installation gets: one opened or synchronized queues its preview through `spawn_matching_previews`, and a closed one takes it down. Ask no GitHub account of a repository the application names none for.
- **Acceptance:** A `pull_request` webhook signed with the manual secret of an application queues its preview, and one with a bad signature gets 401 with none.
- **Verify:** `cargo test -p oxploy-api webhook_manual_`
- **Size:** S
