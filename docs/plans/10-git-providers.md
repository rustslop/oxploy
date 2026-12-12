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
| GIT-004 | List GitHub branches | DC | ✅ | Verified 2026-12-11: p10_git_providers_tests git_provider_github_branches_via_fake on real Postgres against a fake GitHub App API (4 passed in file run); branches listed with token minted at the fake, 400 for a bad repo, 403 for a non-maker | — |
| GIT-005 | Test a provider connection | DC | ✅ | Verified 2026-12-11: p10_git_providers_tests git_provider_test_connection_refusals_and_share_403 against fake GitLab and Gitea: 401 answers expired_token, 403 answers missing_scope with the scope named, 200 answers ok with the count, and no answer contains the stored token | — |
| GIT-006 | Share a provider across an organization | D | ✅ | Verified 2026-12-11: same test: a non-maker member gets 403 from toggle-share (naming the maker rule) and from test while unshared; after the maker shares, test succeeds and the provider answer still holds no token | — |
| GIT-007 | Signed push webhooks | DC | ✅ | `core/crates/oxploy-api/src/routers/github.rs:16`; fails closed on unsigned requests | — |
| GIT-008 | Pull request webhooks | DC | ✅ | `core/crates/oxploy-api/src/routers/git_provider.rs:441` | — |
| GIT-009 | GitHub App installations and tokens | DC | ✅ | `core/crates/oxploy-api/src/routers/github.rs:350` | — |
| GIT-010 | GitHub App manifest flow: one-click create | DC | ✅ | Verified 2026-12-11: p10_git_providers_tests github_manifest_flow_stores_app_and_installation against a fake GitHub at the account github_url: state for another provider, member or the install step answers 400 with nothing asked or stored; the callback stores App id 4242 with private key and webhook secret as enc: values that open back; the installed callback writes installation 77 | — |
| GIT-011 | GitLab OAuth and token refresh | DC | ✅ | Verified 2026-12-11: p10_git_providers_tests token_refresh_concurrent_one_refresh_and_broken on real Postgres: 10 concurrent access_token reads of an expired GitLab account made exactly 1 POST /oauth/token at the fake; a 400 invalid_grant marked the provider broken (broken_reason and broken_at set, newly_broken true then false) and a later successful refresh took the mark off | — |
| GIT-012 | Bitbucket API tokens | DC | ✅ | Verified 2026-12-11: same test: bitbucket_clone_credentials prefers the API token (x-bitbucket-api-token-auth) over the app password, and Bitbucket-shaped 401/403 bodies read through connection::refusal as expired_token and missing_scope | — |
| GIT-013 | Gitea tokens and refresh | DC | ✅ | Verified 2026-12-11: same test: an expired Gitea account refreshed once through POST /login/oauth/access_token at its fake and handed the new access token to the use | — |
| GIT-014 | Per-app manual webhook secret | C | ✅ | Verified 2026-12-11: p10_git_providers_tests webhook_manual_github_push_deploys_and_bad_signature_401 on real Postgres: a push signed with the application manual GitHub secret queued its deploy (triggered, deployment row written), a wrong signature and no signature answered 401 with no new deployment | — |
| GIT-015 | Detect public repos and default branches | C | ✅ | Verified 2026-12-11: p10_git_providers_tests webhook_manual_registry_softserve_and_detect: GET /repositories/detect against a fake GitLab instance answers public true with default_branch trunk; an unreadable URL with no provider answers with public and default_branch absent and a reason | — |
| GIT-016 | Sync GitHub App permissions | C | ✅ | Verified 2026-12-11: same test: the installed callback reads GET /app at the fake, stores permissions with missing [] and a synced-at, and GET /github/{id}/permissions answers ok true with app_id 4242 | — |
| GIT-017 | Deploy on Docker registry push | D | ✅ | Verified 2026-12-11: same test: POST /deploy/{token} with a Docker Hub push of acme/api:v1 deploys the docker application of that image and tag, and tag v2 answers deployed false with the reason and queues nothing | — |
| GIT-018 | Registries: create, edit, delete, test | DC | ✅ | `core/crates/oxploy-api/src/routers/registry.rs`; passwords encrypted | — |
| GIT-019 | Webhook delivery history | Y | ✅ | Verified 2026-12-11: p10_git_providers_tests webhook_deliveries_record_signed_and_unsigned_pushes on real Postgres: the signed push leaves a success/triggered/200 row naming acme/api, main and abc123, the bad-signed push a rejected/401 row with deployed 0, both in GET /webhook-deliveries | — |
| GIT-020 | Read a repository to prefill settings | PT | ✅ | Verified 2026-12-11: p10_git_providers_tests webhook_deliveries_repository_file_via_fake_gitlab: GET /gitlab/{id}/file answers docker-compose.yml at the default branch main from the fake, 404 for missing.txt, and 400 for a repo holding a question mark | — |
| GIT-022 | Create, update and delete a provider's account | D | ✅ | Verified 2026-12-11: p10_git_providers_tests git_provider_account_create_exchange_test_and_forbidden on real Postgres against a fake GitLab, after fixing the account routes 500 (handlers took a two-capture Path from one-capture per-host routes; they now take the id and read the host from the URI): create stores the secret as enc:, exchange opens it at the fake, provider test answers ok, no answer holds a secret, non-maker gets 403 from POST PATCH DELETE | — |
| GIT-023 | GitHub App calls on another API than GitHub's own | O | ✅ | Verified 2026-12-11: cargo test -p oxploy-providers --test p10_github_app_tests github_app_ (2 passed) with wiremock: api_base_of maps empty and github.com (with or without slash) to https://api.github.com and passes another API through; the installation client mints POST /app/installations/99/access_tokens signed as the App at the fake github_url, then reads branches with the minted Bearer token | — |
| GIT-024 | GitHub App manifest flow on GitHub Enterprise Server | DC | ✅ | Verified 2026-12-11: p10_git_providers_tests github_manifest_ghes_flow_and_github_com_install_url on real Postgres against a fake GHES at {fake}/api/v3: start answers {fake}/settings/apps/new?state=, callback asks {fake}/api/v3/app-manifests/code999/conversions and answers {fake}/github-apps/oxploy-ghes/installations/new?state=, installed writes installation 88, provider test then reads repos; an empty github_url still gets https://github.com/apps/oxploy-plain/installations/new | — |
| GIT-021 | Deploy on a Soft Serve push | D | ✅ | Verified 2026-12-11: same test: a Soft Serve push signed with the application manual secret deploys its git application, a bad signature answers 401; oxploy-providers soft_serve tests also pass (cargo test -p oxploy-providers soft_serve, exit 0) | — |
| GIT-025 | A deploy clones a private GitLab, Gitea or Bitbucket application with the token of its provider | O | ✅ | Verified 2026-12-11: oxploy-jobs deploy_clone_token_gitlab_refreshes_once_and_clones_on_instance on real Postgres against a fake token host (5 concurrent clones, exactly 1 POST /oauth/token, clone {fake}/acme/api.git as oauth2 with the refreshed token, Gitea as owner with its token, Bitbucket API token preferred, no token in any clone URL) plus p10_git_providers_tests deploy_clone_token_payload_holds_no_token (queued deploy job payloads contain neither token) | — |
| GIT-026 | Previews from a `pull_request` webhook signed with a manual secret | D | ✅ | Verified 2026-12-11: p10_git_providers_tests webhook_manual_pull_request_previews on real Postgres with DOCKER_HOST=tcp://127.0.0.1:2375 (testbed): an opened pull_request signed with the manual secret queues that application preview only, a bad signature answers 401 with none, a closed one tears down only that application preview and leaves the other standing; no GitHub account is asked (none configured) | — |
| GIT-027 | Take only a plain repository name in the branch routes of GitLab, Gitea and Bitbucket | O | ✅ | Verified 2026-12-11: p10_git_providers_tests branch_repo_plain_names_only on real Postgres against fake GitLab and Gitea: ?, #, space, empty segment, bad char and one/three-segment repos answer 400 on the GitLab, Gitea and Bitbucket branch routes with no request to either fake host, plain group/sub/project and owner/repo still list branches, and the file route answers the same 400 (webhook_deliveries_repository_file_via_fake_gitlab) | — |
| GIT-028 | Take the account with its provider | O | ✅ | Verified 2026-12-11: p10_git_providers_tests git_provider_delete_takes_accounts_with_it on real Postgres: DELETE answers ok true and leaves no github or gitlab row naming the provider, the application still names its github_id, the previously signing push is then refused with no deploy queued, a second delete and another organization provider answer 404 | — |
| GIT-029 | Deploy of a GitHub Enterprise application clones github.com | O | ✅ | Verified 2026-12-11: cargo test -p oxploy-jobs github_clone_host (github_clone_host_and_token_scope passed): a github job carrying github_host builds {host}/{owner}/{repo}.git and github.com for one carrying none; github_token_good_on refuses a github.com URL for a GHES account and a GHES URL for a github.com account | — |
| GIT-030 | A deploy clones a GitLab, Gitea or Bitbucket application from the owner and repository of its host | O | ✅ | Verified 2026-12-11: cargo test -p oxploy-jobs build_git_url_host_columns passed: a gitlab job with empty shared owner/repository builds https://gitlab.com/acme/api.git from gitlab_path_namespace and gitlab_repository, prefers host columns over shared ones, reads branch dev and build path app from them, and a github job still builds from the shared columns | — |
| GIT-031 | The kind of a provider changes under its account | O | ✅ | Verified 2026-12-11: p10_git_providers_tests git_provider_retype_refused_under_account on real Postgres: PATCH naming gitlab under a GitHub account answers 409 naming DELETE /github/{id}/account?confirm=true and leaves kind and name unchanged, naming the kind it has renames it, and after the account is deleted the same retype changes kind and name | — |
| GIT-032 | The manifest flow stores an account for a provider deleted meanwhile | O | ✅ | Verified 2026-12-11: p10_git_providers_tests github_manifest_deleted_provider_stores_nothing on real Postgres with a gated fake GitHub: the provider is deleted while the callback conversion is held, the callback then answers 404 saying the App is stored nowhere and leaves no github row, and POST manifest for the deleted provider answers 404 | — |
| GIT-033 | The links of a GitHub Enterprise application point at github.com | O | ✅ | Verified 2026-12-11: p10_git_providers_tests repo_url_host_ghes_and_github_com on real Postgres: GET /applications/{id}, the list and GET /compose/{id} answer repo_url https://ghe.example.com/acme/api for an account on GHES (github_url https://ghe.example.com/api/v3), and https://github.com/acme/api with no account or one on GitHub's own | — |
| GIT-034 | A `gitlab`, `gitea` or `bitbucket` compose is cloned from `//.git` | O | ✅ | Verified 2026-12-11: cargo test -p oxploy-jobs build_compose_git_url_shared_columns passed: a gitlab compose with shared owner/repository/branch alone clones https://gitlab.com/acme/api.git of branch main, host columns win over shared ones, a blank host column falls back, bitbucket reads bitbucket_repository_slug before bitbucket_repository, and gitea builds on its custom_git_url | — |
| GIT-035 | The update of an application changes columns that the clone of its host does not read | O | ✅ | Verified 2026-12-11: p10_git_providers_tests update_application_host_branch on real Postgres: PATCH branch dev on a gitlab application with gitlab_branch set writes gitlab_branch (shared branch unchanged), answers branch dev, and its next deploy job carries host_columns.branch dev; owner/repository go to gitlab_path_namespace/gitlab_repository; gitea_branch and bitbucket_branch take a branch the same way; a github application keeps writing the shared columns | — |
| GIT-036 | A `PATCH` of an account and the installed callback write with no lock, and the installed callback answers `500` for a provider deleted meanwhile | O | ✅ | Verified 2026-12-11: p10_git_providers_tests git_provider_account_patch_race on real Postgres with a gated fake GitHub: an installed callback held at the fake while a PATCH replaces the App answers 409 and writes no installation, and a GitLab PATCH changing gitlab_url takes the tokens away (sending the old instance back does not resurrect them) | — |
| GIT-037 | A `PATCH` of an account never reads the value a column holds | O | ✅ | Verified 2026-12-11: p10_git_providers_tests git_provider_account_patch_held on real Postgres: PATCH application_id alone on a GitLab account and client_id alone on a Gitea account each leave the account with no access or refresh token, and a GitHub PATCH sending the held App id keeps github_permissions_synced_at unchanged | — |
| GIT-038 | The repository link of a GitLab, Gitea or Bitbucket application is on github.com or missing | O | ✅ | Verified 2026-12-11: p10_git_providers_tests repo_url_of_source on real Postgres, after fixing a missing slash in hosted_pull_request_url (host and path were concatenated with none): gitlab answers https://gitlab.com/{namespace}/{repository} alone and https://gitlab.example.com/... with its account, gitea answers on its account gitea_url and none without one, bitbucket on bitbucket.org, docker answers none, and a hand-made preview carries https://gitlab.example.com/ns/repo/-/merge_requests/7 | — |
| GIT-039 | The answer of an application names the shared `branch` alone | O | ✅ | Verified 2026-12-11: p10_git_providers_tests application_branch_of_source on real Postgres: a gitlab application with gitlab_branch and no shared branch answers branch dev on GET, in the list and in PATCH (PATCH dev answers dev, then release answers release), gitea and bitbucket answer their host branch, a blank host branch falls back to shared, and PATCH repo_url lands in gitlab_repository (answered as the written URL) | — |
| GIT-040 | A push is matched to an application by the shared `owner`, `repository` and `branch` alone | O | ✅ | Verified 2026-12-11: p10_git_providers_tests push_matches_host_columns on real Postgres with DOCKER_HOST=tcp://127.0.0.1:2375: a GitLab push to dev deploys the gitlab application naming owner/repository/branch in its host columns alone, one with shared branch dev and gitlab_branch main is deployed by main alone (401 and nothing on dev), a Bitbucket host-columns application deploys through its manual secret, and a github application still matches by the shared three | — |
| GIT-041 | A token refreshed while a `PATCH` changes the instance or the OAuth application of its account is stored on the new one | O | ✅ | Verified 2026-12-11: cargo test -p oxploy-jobs refresh_kept_with_instance passed on real Postgres against gated fake token hosts: a refresh answered after gitlab_url changed (tokens taken by the PATCH) writes nothing, hands out TokenError::NotConfigured, asks the new instance nothing, and a secret-only change while a refresh is in flight leaves the refreshed tokens stored and reusable with no second request | — |
| GIT-042 | The `repo_url` of a `git` application is a link on github.com made of the shared `owner` and `repository`, and never its Git URL | O | ✅ | Verified 2026-12-11: p10_git_providers_tests repo_url_of_git_source on real Postgres: save-git style git applications and composes answer repo_url as custom_git_url, and with an empty custom_git_url as the URL their shared repository holds, never a github.com link from leftover owner/repository | — |
| GIT-043 | The `branch` of a `git` application or compose is the shared `branch`, and never its `custom_git_branch` | O | ✅ | Verified 2026-12-11: p10_git_providers_tests branch_of_git_source on real Postgres: a git application saved with custom_git_branch main and no shared branch answers branch main (as does its git compose), one with no custom branch answers the shared branch, and the deploy a manual-secret push triggers is titled with the custom branch | — |
| GIT-044 | A push deploys a `git`, `docker` or `dockerfile` application by columns an earlier source left | O | ✅ | Verified 2026-12-11: p10_git_providers_tests push_matches_clone_source on real Postgres: a github.com push deploys no git application whose custom_git_url is on git.example.com (and no docker or dockerfile application keeping shared owner/repository/branch), while a push on the custom host deploys the git application | — |
| GIT-045 | A code exchanged while a `PATCH` changes the instance or the OAuth application of its account has its tokens stored on the new one | O | ✅ | Verified 2026-12-11: cargo test -p oxploy-jobs exchange_kept_with_instance passed on real Postgres against gated fake token hosts: a code answered after gitlab_url changed writes nothing and answers NotStored(NotConfigured) asking the new instance nothing, a secret-only change leaves the exchanged tokens stored, and a Gitea account is kept the same way | — |
| GIT-053 | The OAuth callback answers a code the host exchanged and Oxploy did not store as refused by the host | O | ✅ | Verified 2026-12-11: p10_git_providers_tests exchange_not_stored_answered on real Postgres with a gated fake GitLab: a code answered after PATCH changed gitlab_url is answered by POST /gitlab/access-token with 409 and 'GitLab exchanged the code, but its tokens were not stored: the gitlab account has no token: authorize it with gitlab first', and a refused code still answers 502 as the host refusing it | — |
| GIT-046 | A `git` compose is cloned from its `custom_git_url` alone, where its `repo_url` goes on to the URL its `repository` holds | O | ✅ | Verified 2026-12-11: cargo test -p oxploy-jobs compose_git_url_of_repository passed (build_compose_git_url gives the shared repository URL for a git compose with no custom_git_url, the custom URL where set, and refuses with 'git-sourced compose has no custom git URL' where neither names one) plus p10_git_providers_tests compose_git_deploy_queues_from_repository_url: POST /compose/{id}/deploy clones from that repository URL (502 naming git.example.com, not the no-git-URL refusal) | — |
| GIT-054 | A `git` application whose `custom_git_url` is an `ssh://` address is refused by its deploy as holding no Git URL | O | ✅ | Verified 2026-12-11: cargo test -p oxploy-jobs git_url_of_ssh_custom_url passed: build_git_url after apply_custom_git hands ssh://git@git.example.com/group/project.git for a git application with that custom_git_url, and one naming none of the four addresses is still refused with 'this application has no Git URL: set custom_git_url' | — |
| GIT-055 | The clone spec of the API trims the branch of a `git` source, where the clone of the worker and its answer read it as it is stored | O | ✅ | Verified 2026-12-11: cargo test -p oxploy-api --lib clone_spec_branch_as_worker_reads passed on real Postgres: resolve_app_clone_spec and resolve_compose_clone_spec hand 'main ' (custom_git_branch as stored, trailing blank kept) for a git application and compose whose branch is dev, as the worker reads it | — |
| GIT-047 | The clone of a `git` compose is handed a `custom_git_branch` that is empty as its branch | O | ✅ | Verified 2026-12-11: cargo test -p oxploy-jobs compose_clone_branch_of_shared_branch passed: compose_clone_branch answers main for a git compose whose custom_git_branch is an empty string and whose branch is main, and dev where custom_git_branch is dev | — |
| GIT-048 | The update of a `git` application writes the shared `branch`, which its clone reads only where its `custom_git_branch` is empty | O | ✅ | Verified 2026-12-11: p10_git_providers_tests patch_branch_of_git_source on real Postgres: PATCH branch dev on a git application with custom_git_branch main writes custom_git_branch (shared branch unchanged) and answers dev, one with an empty custom branch keeps writing the shared branch, and a request naming git as the source writes where the clone then reads | — |
| GIT-049 | A deploy that a cascade or a move queues for a `git` application carries neither the shared `repository` nor the shared `branch` that its clone falls back on | O | ✅ | Verified 2026-12-11: cargo test -p oxploy-jobs cascade_job_of_git_source passed on real Postgres: build_application_deploy_job carries the shared branch main and repository URL for a git application with an empty custom_git_branch, apply_custom_git leaves main there and puts dev over it where custom_git_branch is dev, and build_git_url goes to the shared repository URL | — |
| GIT-050 | A `pull_request` webhook queues a preview of an application by columns an earlier source left | O | ✅ | Verified 2026-12-11: p10_git_providers_tests preview_matches_clone_source on real Postgres with DOCKER_HOST=tcp://127.0.0.1:2375: a docker application with previews on keeping owner/repository/branch from a github source gets no preview from its pull_request webhook and a closed one takes none of its seeded previews down, while a git application cloned from github.com still gets its preview | — |
| GIT-051 | A `git` application that reads its repository or its branch from the shared columns is deployed by no push | O | ✅ | Verified 2026-12-11: p10_git_providers_tests push_matches_clone_fallback on real Postgres: a git application with custom_git_url and no custom branch is deployed by a push to its shared branch main and by none on dev, and one with an empty custom_git_url whose shared repository is its clone URL is deployed the same way | — |
| GIT-052 | A push from one host deploys an application of another host under the same names | O | ✅ | Verified 2026-12-11: p10_git_providers_tests push_matches_its_host on real Postgres: an App-signed GitHub push deploys the github application of acme/api and neither the gitlab application of it nor a git application at gitlab.com, and the gitlab.com git application is deployed by a push of its own host | — |
| GIT-056 | The update of a `git` application writes the shared `repository` for a `repo_url`, which its clone reads only where its `custom_git_url` is empty | O | ✅ | Verified 2026-12-11: p10_git_providers_tests patch_repo_url_of_git_source on real Postgres: PATCH repo_url on a git application with custom_git_url writes custom_git_url (shared repository unchanged) and answers the new URL, one with an empty custom_git_url keeps writing the shared repository | — |
| GIT-057 | The update of a compose writes the shared `branch`, `owner` and `repository`, which the clone of a `gitlab`, `gitea`, `bitbucket` or `git` compose reads last or never | O | ✅ | Verified 2026-12-11: p10_git_providers_tests update_compose_clone_columns on real Postgres: PATCH branch dev on a git compose writes custom_git_branch (shared unchanged, answer dev), on a gitlab compose writes gitlab_branch and owner/repository to gitlab_path_namespace/gitlab_repository, and GET answers the gitlab compose branch from its host column | — |
| GIT-058 | A deploy that a cascade or a move queues for a `git` application builds from the root of its clone where its deploy from the API builds from the shared `build_path` | O | ✅ | Verified 2026-12-11: cargo test -p oxploy-jobs cascade_job_of_git_build_path passed on real Postgres: build_application_deploy_job carries the shared build_path app for a git application with an empty custom_git_build_path, apply_custom_git leaves it there and puts a custom build path over it where set | — |
| GIT-059 | A `git` application that reads its repository or its branch from the shared columns gets no preview from a pull request | O | ✅ | Verified 2026-12-11: p10_git_providers_tests preview_matches_clone_fallback on real Postgres: a git application with no custom_git_url, shared repository https://github.com/acme/api.git and shared branch main gets previews from pull_request webhooks on main (job payload carries the shared repository) and none on dev; the App-installation path asks a real api.github.com account, which a hermetic fake cannot stand in for, so it is proven through the manual-secret path that reads the same fallback | — |
| GIT-060 | The address of the pull request on a preview made by hand of a `git` application names no repository where its clone reads the shared `repository` | O | ✅ | Verified 2026-12-11: p10_git_providers_tests manual_preview_url_clone_fallback on real Postgres: POST /applications/{id}/preview-deploy for pull request 7 of a git application with no custom_git_url writes pull_request_url https://git.example.com/acme/api/pull/7 from its shared repository, a custom_git_url wins alone, and a repository that is no URL of its own keeps none | — |
| GIT-061 | A push from GitHub's own deploys a `github` application whose account is on GitHub Enterprise | O | ✅ | Verified 2026-12-11: p10_git_providers_tests push_matches_its_instance on real Postgres: a github.com push deploys no GHES-account github application and a GHES push deploys it and no github.com one, a gitlab application naming no account is deployed by gitlab.com alone (a gitlab.example.com push deploys nothing), and a gitea application naming no account is matched by no push | — |
| GIT-062 | The OAuth callback answers a code the host exchanged and Oxploy stored as refused by the host where the broken mark could not be taken off | O | ✅ | Verified 2026-12-11: p10_git_providers_tests exchange_stored_unmark_failed on real Postgres with a trigger refusing git_provider brokenReason clearing: POST /gitlab/access-token answers 200 ok (not 502) with tokens stored and the broken mark kept, the second GitLab account is never asked, and a Gitea account answers 200 the same way | — |
| GIT-063 | The clone spec of the patch editor goes to a `file://` address that the deploy of a `git` application refuses | O | ✅ | Verified 2026-12-11: cargo test -p oxploy-api --lib clone_spec_refuses_file_url passed on real Postgres: resolve_app_clone_spec refuses file:///srv/git/project.git in custom_git_url and in the shared repository with 400, hands an ssh:// custom URL through, and a file:// custom URL wins over a shared repository naming its own address | — |
| GIT-064 | The clone spec of the API trims the shared `branch` of a `github`, `gitlab`, `gitea` or `bitbucket` application or compose, where the clone of the worker and its answer read it as it is stored | O | ✅ | Verified 2026-12-11: cargo test -p oxploy-api --lib clone_spec_shared_branch_as_worker_reads passed on real Postgres: a gitlab application with empty gitlab_branch and shared 'dev ' hands 'dev ' as stored, a host(branch) 'devx ' hands trimmed devx, and a github source reads its branch as stored | — |
| GIT-065 | A pull request on GitHub's own queues a preview of a `github` application whose account is on GitHub Enterprise | O | ✅ | Verified 2026-12-12: p10_git_providers_tests pull_request_matches_its_instance on real Postgres: a github.com pull_request signed by the GHES App secret queues no preview of the GHES-account application (and a closed one takes none down), the same PR on the GHES host queues it and no github.com one, a no-account github application is matched by github.com through its manual secret, and a gitlab application naming no account by gitlab.com alone | — |
| GIT-066 | A refresh that stored its tokens is answered as not stored where the broken mark could not be taken off | O | ✅ | Verified 2026-12-12: p10_git_providers_tests refresh_stored_unmark_failed on real Postgres with a trigger refusing brokenReason clearing: GET /gitlab/repositories answers 200 with the refreshed token handed to the listing, POST /gitlab/refresh-token answers 200 ok, the provider keeps its broken mark under the failing trigger, and after dropping it the next store takes the mark off | — |
| GIT-067 | The clone of a `git` compose in the worker goes to a `file://` address its `custom_git_url` holds | O | 🟡 | Implemented in the commit of P10.S51 on 2026-12-07: `build_compose_git_url` (`core/crates/oxploy-jobs/src/deploy.rs:1887`) takes for a `git` compose the URL its `custom_git_url` holds where that is not empty and else the one its shared `repository` holds, each as it is stored, and asks the one it takes through `is_own_url` (`deploy.rs:4033`), as `apply_custom_git` and `build_git_url` read the address of a `git` application, answering `git-sourced compose has no custom git URL` where it is none of the four addresses, so that the deploy of such a compose (`compose_clone_source`, `deploy.rs:2954`) and a cascade (`core/crates/oxploy-jobs/src/dependencies.rs:299`), which clone the repository in the worker, refuse `file:///srv/git/project.git` in either column where the `custom_git_url` was taken unasked, and one whose `custom_git_url` is `ssh://git@git.example.com/group/project.git` is cloned from it as before. Decided by reading and not by a run: a `custom_git_url` that is not empty wins over the shared `repository`, as it has since GIT-046 and as the clone spec of the API reads it since GIT-063, so a `file://` address beside an address of its own in `repository` is refused and not cloned from that address; found and not fixed: the address of a `gitea` compose that names no account is still built on the base its `custom_git_url` holds (GIT-068, P10.S52). Not yet verified: that is the final pass (D-21). | P10.S51 |
| GIT-068 | A `gitea` application or compose that names no account is cloned by the API on a `file://` base its `custom_git_url` holds | O | 🟡 | Implemented in the commit of P10.S52 on 2026-12-07: `resolve_gitea_auth_and_url` (`core/crates/oxploy-api/src/routers/patch.rs:489`), through which the clone spec of a `gitea` application and of a `gitea` compose builds its address, takes the `custom_git_url` of the application or compose as the base of the address where it names no account only where it is one of its own (`is_own_url`, `core/crates/oxploy-jobs/src/deploy.rs:4050`) and answers `400` "gitea application has no Gitea account and its custom_git_url is not an http://, https://, ssh:// or git@ address" where it holds something else, and `build_compose_git_url` (`deploy.rs:1893`), through which the deploy of a `gitea` compose clones it, reads the base of a compose that names no account the same way, refusing it with the like message where the base is none of the four addresses and building the address of one that names an account on `https://gitea.example.com` where it is, as the Gitea of its account is its clone's base since GIT-025, so that the working copy of the patch editor, the commit of an edit, the reading before a deploy, the preset detection and the deploy of a compose read no path of the Oxploy host named as a Git URL, and one whose `custom_git_url` is `https://gitea.example.com` is cloned from `https://gitea.example.com/{owner}/{repository}.git` as before. Decided by reading and not by a run: the clone spec of the API refuses the application and the worker its compose where the base is none of the four addresses, as the step is named to refuse it, and neither goes on to `https://gitea.example.com`; a compose that names an account is refused by nothing, for its clone goes to the Gitea of that account; and an empty `custom_git_url`, whose address the worker built on no base at all, `/{owner}/{repository}.git`, a path of its host as git reads it, is built on `https://gitea.example.com` as one that is unset; found and not fixed: a `gitlab`, `gitea` or `bitbucket` compose whose repository is a URL of its own is still cloned from `{base}/{owner}/{url}.git` (GIT-071, P10.S55). Not yet verified: that is the final pass (D-21). | P10.S52 |
| GIT-069 | The clone spec of the API trims the shared `owner` and `repository` of a `github`, `gitlab`, `gitea` or `bitbucket` application or compose, where the clone of the worker and its answer read them as they are stored | O | 🟡 | Implemented in the commit of P10.S53 on 2026-12-07: `resolve_app_clone_spec` (`core/crates/oxploy-api/src/routers/patch.rs:684`) and `resolve_compose_clone_spec` (`patch.rs:818`) read the shared `owner` and `repository` of a `github`, `gitlab`, `gitea` or `bitbucket` source as they are stored, the blanks around them included, where the columns of its host hold nothing but blanks, and keep reading the columns of the host through `non_empty`, as the clone of the worker (`compose_source_columns`, `core/crates/oxploy-jobs/src/deploy.rs:2997`, and `source_columns`, `deploy.rs:3963`) and `repo_url` of the answer (`application_repo_url`, `core/crates/oxploy-api/src/routers/github.rs:1403`; `compose_repo_url`, `github.rs:1420`) read them, so that the clone the API makes before it queues a deploy (`deployable_compose`) and the working copy of its patch editor are handed the owner and the repository the worker is handed and the answer names. Decided by reading and not by a run: a shared `owner` or `repository` that is stored empty or as nothing but blanks is handed as it is stored, as the worker reads it and as `branch` has been read since GIT-064, where the clone spec answered `400` that it has no owner or no repository before; found and not fixed: a `github` application or compose whose `repository` is a URL of its own is still cloned by the API from `{base}/{owner}/{url}.git` (GIT-072, P10.S56). Not yet verified: that is the final pass (D-21), and no test was written or run. | P10.S53 |
| GIT-070 | A pull request is asked of GitHub through an application of another instance under the same names | O | 🟡 | Implemented in the commit of P10.S54 on 2026-12-07: `webhook_account` (`core/crates/oxploy-api/src/routers/github.rs:1057`), through which `spawn_matching_previews` (`core/crates/oxploy-api/src/routers/git_provider.rs:1132`) takes the account the preview of an application with a `git` source is queued with and asks what the author of a fork may do (`fork_preview`, `github.rs:678`), and through which `post_pr_comments` (`github.rs:590`) leaves the comments of a pull request, takes the host the pull request came from (`push_host`, `git_provider.rs:749`, kept by `PullRequestWebhook::instance`), finds the applications of `owner/repo` among those of that host alone (`application_of_repository`, `git_provider.rs:1043`, as a closed pull request matches them since GIT-065) and asks through the accounts of that host alone: the account an application of the repository names, else the first of that host whose client can be built (`repository_account_among`, `github.rs:545`, by the pages of its GitHub standing on that host, `on_came_from`, `github.rs:862`), and where no application names an account, the accounts on GitHub's own in turn as before (PRV-023), so that a pull request to `acme/api` on github.com, where a `github` application of `acme/api` names an account on GitHub Enterprise Server and one with a `git` source is cloned from github.com, is asked of GitHub through an account on GitHub's own alone. Decided by reading and not by a run: the applications of the repository are matched without the base branch, for the account speaks for the repository whatever branch an application deploys; where no application names an account, only a pull request of github.com reaches the accounts asked in turn, and one of another host, or that names none, is asked of none; and where the account an application names is gone or cannot be used, the first account of the same host whose client can be built answers, as the first of any instance did. Found and not fixed: `repository_account` (`github.rs:533`), through which `pull_request_of` (`github.rs:987`) and `fork_preview` of an application that names an account ask of its repository, still answers the first account whose client can be built whatever its instance where the account the application names is gone or cannot be used (GIT-073, P10.S57). Not yet verified: that is the final pass (D-21). | P10.S54 |
| GIT-071 | A compose of a host whose repository is a URL of its own is cloned from `{base}/{owner}/{url}.git` | O | 🟡 | Implemented in the commit of P10.S55 on 2026-12-07: `build_compose_git_url` (`core/crates/oxploy-jobs/src/deploy.rs:1899`), through which the deploy of a compose, the reading of its compose files before a deploy and a cascade clone it (`compose_clone_source`, `deploy.rs:2970`), answers the repository of a `gitlab`, `gitea` or `bitbucket` compose as it is written where it is a URL of its own (`is_own_url`, `deploy.rs:4063`), as the deploy of an application answers it (`build_git_url`, `deploy.rs:4011`), and puts the base of its host, its owner and `.git` around a name alone, so that a `gitlab` compose naming an account and whose `gitlab_repository` is `https://git.example.com/group/project.git` is cloned from that address, where it was cloned from `https://gitlab.com/{owner}/https://git.example.com/group/project.git.git`, and one whose `gitlab_repository` is `project` from the GitLab of its account as before; and `resolve_gitlab_auth_and_url`, `resolve_gitea_auth_and_url` and `resolve_bitbucket_auth_and_url` (`core/crates/oxploy-api/src/routers/patch.rs:465`), through which the clone spec of the API builds the address of a compose and of an application of the three hosts (`repository_url`, `patch.rs:434`), answer it the same way, so that the clone the API makes before it queues a deploy, the working copy of the patch editor and the commit of an edit of a compose clone it from that address, as its deploy in the worker does. Decided by reading and not by a run: the clone spec of the API gives the token of the account to a clone on the host of that account alone (`on_instance`, `patch.rs:447`, and `same_http_host` with `https://bitbucket.org`), as the worker does since GIT-025, so that a repository that is a URL of its own on another host is cloned from as it is written and without the token, which would else be given to the host that address names; a repository that is a URL of its own is answered before the base is asked for, so a `gitea` compose that names no account is refused for its `file://` `custom_git_url` (GIT-068) where its repository is a name alone; and as the three are the functions of an application too, a `gitlab`, `gitea` or `bitbucket` application whose repository is a URL of its own is cloned by the working copy of its patch editor from that address, as its deploy is. Found and not fixed: `repo_url` of the answer of a `gitlab`, `gitea` or `bitbucket` application or compose whose repository is a URL of its own is still a link made of the pages of its host, its owner and that address (GIT-074, P10.S58). Not yet verified: that is the final pass (D-21). | P10.S55 |
| GIT-072 | A `github` application or compose whose `repository` is a URL of its own is cloned by the API from `{base}/{owner}/{url}.git` | O | 🟡 | Implemented in the commit of P10.S56 on 2026-12-07: `resolve_github_auth_and_url` (`core/crates/oxploy-api/src/routers/patch.rs:645`), through which the clone spec of the API of a `github` application and of a `github` compose builds its address, and `build_compose_git_url` (`core/crates/oxploy-jobs/src/deploy.rs:1899`), through which the deploy of a `github` compose clones it, answer the repository of the source as it is written where it is a URL of its own (`is_own_url`, `deploy.rs:4068`), as the deploy of an application answers it (`build_git_url`), and put the pages of the GitHub of its account, its owner and `.git` around a name alone, so that a `github` application or compose whose `repository` is `https://github.com/acme/api.git` is cloned from that address by the working copy of its patch editor, by the clone spec of the API and by the deploy of the compose in the worker, where each cloned it from `https://github.com/acme/https://github.com/acme/api.git.git`, and one whose `repository` is `api` is cloned from the GitHub of its account as before. Decided by reading and not by a run: the installation token of the App of the account is still given to a clone on the pages of that GitHub alone (`github_token_good_on`, `deploy.rs:2710`), by the API as by the worker, so that a repository that is a URL of its own on another host is cloned from as it is written and without the token, and the owner is still asked for, as for a source of the three other hosts. Found and not fixed: `repo_url` of the answer of a `github` application or compose whose repository is a URL of its own is still a link on the pages of its GitHub made of that address (GIT-075, P10.S59); not yet verified: that is the final pass (D-21). | P10.S56 |
| GIT-073 | A `github` application whose account is gone or cannot be used is asked of GitHub through the first account whose client can be built, whatever its instance | O | 🟡 | Implemented in the commit of P10.S57 on 2026-12-07: `repository_account` (`core/crates/oxploy-api/src/routers/github.rs:543`), through which `pull_request_of` (`github.rs:1038`) and `fork_preview` (`github.rs:725`) ask of the repository of an application that names an account, takes the account the application names and, where that one is gone or its client cannot be built, the first account whose client can be built among those on the host of the application alone, the pages of the GitHub of its account (`application_pages`, `github.rs:563`; `on_came_from`, `github.rs:913`) and github.com where its account is gone, where it took the first of any instance. A `github` application of github.com whose account's private key cannot be read, where an account on GitHub Enterprise Server is configured, is asked of GitHub through no account, so nothing is asked of that server and `POST /applications/{id}/preview-deploy` answers why the App of its own account could not be used. Not yet verified: that is the final pass (D-21). | P10.S57 |
| GIT-074 | The `repo_url` of a `gitlab`, `gitea` or `bitbucket` application or compose whose repository is a URL of its own is a link on its host made of that address | O | 🟡 | Implemented in the commit of P10.S58 on 2026-12-07: `repo_url_of` (`core/crates/oxploy-api/src/routers/github.rs:1557`), through which `application_repo_url` and `compose_repo_url` (`github.rs:1518`, `github.rs:1537`) answer `repo_url` of `ApplicationResponse` and of `ComposeResponse` on `GET /applications/{id}`, `GET /composes/{id}` and in every list, answers, for a `gitlab`, `gitea` or `bitbucket` source whose repository is a URL of its own (`oxploy_jobs::deploy::is_own_url`), that address as it is written, the repository read as its clone reads it (`oxploy_jobs::job::HostColumns::of` and `compose_source_columns`), so that a `gitlab` application and a `gitlab` compose whose `gitlab_repository` is `https://git.example.com/group/project.git` answer that address, where each answered `https://gitlab.com/acme/https://git.example.com/group/project.git`, and one whose repository is a name answers the link on the pages of its host as before (GIT-038). Decided by reading and not by a run: the address is answered before the pages of its host are asked for, as `build_git_url` and `build_compose_git_url` answer it before their base, so a `gitea` source that names no account answers it where it answered none; `custom_git_url` is not read for the three hosts, as their clone reads no repository in it; and a `github` source still answers the link on the pages of its GitHub made of that address (GIT-075, P10.S59). Not yet verified: that is the final pass (D-21). | P10.S58 |
| GIT-075 | The `repo_url` of a `github` application or compose whose `repository` is a URL of its own is a link on its GitHub made of that address | O | 🟡 | Implemented in the commit of P10.S59 on 2026-12-07: `repo_url_of` (`core/crates/oxploy-api/src/routers/github.rs:1557`), through which `application_repo_url` and `compose_repo_url` (`github.rs:1518`, `github.rs:1537`) answer `repo_url` of `ApplicationResponse` and of `ComposeResponse` on `GET /applications/{id}`, `GET /composes/{id}` and in every list, answers, for a `github` source whose `repository` is a URL of its own (`oxploy_jobs::deploy::is_own_url`), that address as it is written before it asks for the pages of the GitHub of its account, so that a `github` application and a `github` compose whose `repository` is `https://github.com/acme/api.git` answer that address, where each answered `https://github.com/acme/https://github.com/acme/api.git`, and one whose `repository` is `api` answers the link on the GitHub of its account as before (GIT-033). The repository is the shared `repository` as it is stored, the one a `github` source has, as `build_git_url` and `build_compose_git_url` read it (GIT-072). Decided by reading and not by a run: `custom_git_url` is not read for a `github` source, as its clone reads no repository in it, as `git_repo_url` reads it for a `git` source alone; and the address is answered where no owner is named, as the deploy of the worker answers it before the owner. Not yet verified: that is the final pass (D-21). | P10.S59 |

## Steps

### P10.S01 — Fill API gaps
- **Features:** GIT-004, GIT-005, GIT-006
- **Depends on:** P01.S01
- **Refs:** `ref/dokploy/apps/dokploy/server/api/routers/github.ts`, `ref/dokploy/apps/dokploy/server/api/routers/git-provider.ts`
- **Do:** Add `GET /github/{id}/branches`. Add `POST /git-providers/{id}/test` for all four, returning the missing scope or the reason it failed. Add a share toggle with permission checks; shared credentials stay masked for everyone but the owner. `implementation` (P00.S07) has `list_github_branches`, the `test_*_connection` handlers, the provider share toggle and the provider list for permission assignment, with tests. Done, 2026-12-11: Ran p10_git_providers_tests on real Postgres with fake GitLab, Gitea and GitHub hosts: expired-token and missing-scope refusals, share rules and branch listing all answered as required.
- **Acceptance:** Tests with fake servers cover success, expired token and missing scope. A member cannot read a shared provider's secret.
- **Verify:** `cargo test -p oxploy-api git_provider_`
- **Size:** S

### P10.S02 — GitHub App manifest flow
- **Features:** GIT-010, GIT-016
- **Depends on:** P10.S01
- **Refs:** `ref/coolify/app/Models/GithubApp.php`, `ref/coolify/app/Jobs/GithubAppPermissionJob.php`
- **Do:** Implement GitHub's public manifest flow: redirect to GitHub, then a callback exchanges the code for app id, private key and webhook secret. Store them encrypted, then lead the user to install the app. A periodic job syncs permissions and flags missing ones. Done, 2026-12-11: Ran the manifest flow test on real Postgres against a fake GitHub: mismatched states refused with nothing written, App credentials stored encrypted, installation written and read back through the provider test.
- **Acceptance:** Against a fake GitHub, the full flow stores working credentials, and a state mismatch is rejected.
- **Verify:** `cargo test -p oxploy-api github_manifest_`
- **Size:** M

### P10.S03 — Token lifecycle
- **Features:** GIT-011, GIT-012, GIT-013
- **Depends on:** P10.S01, P00.S07
- **Refs:** `ref/dokploy/packages/server/src/utils/providers/bitbucket.ts`, `ref/dokploy/packages/server/src/utils/providers/gitlab.ts`
- **Do:** Refresh tokens before use when they are close to expiry, and serialize refreshes per provider so a one-use refresh token is not burned by a race. Consider `token_refresh.rs` from P00.S07, together with the OAuth `authorize_url`, `exchange_code` and `refresh_access_token` methods and the token columns they need. Move Bitbucket to API tokens and keep app passwords working with a deprecation warning. Mark the provider broken and notify when refresh fails. Done, 2026-12-11: Ran the token lifecycle test on real Postgres against fake GitLab and Gitea token endpoints: one refresh for ten concurrent uses, broken marking once on refusal, unmarking on a later store.
- **Acceptance:** 10 concurrent clones with an expired token perform exactly one refresh. A revoked token marks the provider broken.
- **Verify:** `cargo test -p oxploy-providers token_refresh_`
- **Size:** M

### P10.S04 — Webhook and detection extras
- **Features:** GIT-014, GIT-015, GIT-017, GIT-021
- **Depends on:** P10.S01
- **Refs:** `ref/coolify/app/Services/RepositoryDetector.php`, `ref/coolify/app/Http/Controllers/Webhook/Github.php`
- **Do:** Add per-provider manual webhook secrets for apps with no connected provider. Detect public repos and default branches through `git ls-remote` and provider APIs. Accept Docker Hub and generic registry webhooks with a token, with the Coolify-style `/deploy` API by tag or uuid handled in P16.S02. Accept Soft Serve pushes (`x-softserve-event`). `soft_serve.rs` on `implementation` (P00.S07) is a draft that has never compiled; make its 13 tests pass before trusting it. Done, 2026-12-11: Ran webhook_manual tests on real Postgres: signed manual GitHub push deploys and bad signatures get 401, registry push matches image and tag, Soft Serve push deploys, detection reads through a provider.
- **Acceptance:** A signed manual webhook deploys, and a bad signature gets 401 with no deploy. A public URL returns its default branch. A Soft Serve push deploys.
- **Verify:** `cargo test -p oxploy-api webhook_manual_`
- **Size:** S

### P10.S05 — Deliveries and repository inspection
- **Features:** GIT-019, GIT-020
- **Depends on:** P10.S01
- **Do:** Record each webhook with its status, commit and outcome, with a retention limit. Add routes that read a file from a repository, so the UI can detect a compose file, `.env.example` or Dockerfile. Done, 2026-12-11: Ran the delivery and file-read tests on real Postgres with a fake GitLab: signed and unsigned pushes both recorded with the right status, and a repository file reads through the provider with 404 for a missing one.
- **Acceptance:** A signed and an unsigned delivery both appear with the right status. Reading a file from a fake provider returns it, and a missing file returns `404`.
- **Verify:** `cargo test -p oxploy-api webhook_deliveries`
- **Size:** S

### P10.S06 — Provider accounts
- **Features:** GIT-022
- **Depends on:** P10.S01
- **Refs:** `ref/dokploy/apps/dokploy/server/api/routers/gitlab.ts`, `ref/dokploy/apps/dokploy/server/api/routers/git-provider.ts`
- **Do:** Add create, update and delete for the account of a git provider, for each of the four hosts: the instance URL and the OAuth application id and secret for GitLab and Gitea, the username with an app password or an API token for Bitbucket, and the GitHub App's id, private key and webhook secret for GitHub, which the manifest flow of P10.S02 also writes. Encrypt the new secret values and keep the values already stored readable. Answer an account only with its secrets masked, to the maker as to everyone else, and let only the maker and an admin write it. Done, 2026-12-11: Ran the provider account test on real Postgres against a fake GitLab and fixed the account-route Path arity bug it exposed (500 on every account route): create, exchange, masked reads, writer checks and delete all answer as required.
- **Acceptance:** A GitLab account created through the API passes `POST /git-providers/{id}/test` once its token is exchanged, and no answer of the account routes holds a secret.
- **Verify:** `cargo test -p oxploy-api git_provider_account_`
- **Size:** M

### P10.S07 — GitHub App calls on another API than GitHub's own
- **Features:** GIT-023
- **Depends on:** P10.S01, P10.S02
- **Do:** Send the calls of a GitHub App account to the API its `github_url` names, as the manifest flow of P10.S02 does with requests of its own: take the installation client off octocrab, which attaches an Authorization header only to a request for `api.github.com`, and give `installation_access_token` and `delete_webhook` the account's API instead of `https://api.github.com`. Keep GitHub's own API the one asked when `github_url` is empty or names the pages of GitHub. Done, 2026-12-11: Ran the providers wiremock test: App calls go to the API github_url names, signed mint then Bearer reads, and GitHub's own API is the default for an empty or github.com github_url.
- **Acceptance:** Against a fake GitHub, `POST /git-providers/{id}/test` of an account whose `github_url` is the fake's API answers `ok`, and a deploy clone of it takes an installation token from the fake.
- **Verify:** `cargo test -p oxploy-providers github_app_api_base`
- **Size:** S

### P10.S08 — GitHub App manifest flow on GitHub Enterprise Server
- **Features:** GIT-024
- **Depends on:** P10.S02, P10.S07
- **Do:** Give the manifest flow the pages of GitHub Enterprise Server, read from its documentation and not from Coolify's helper: where the manifest is posted and where the App is installed from on such a host, chosen from the account's `github_url` as the three API calls of P10.S02 already are. Done, 2026-12-11: Ran the GHES manifest flow test against a fake GitHub Enterprise API: manifest post, conversion, install page and installed callback all on the Enterprise host, with github.com pages kept for GitHub's own.
- **Acceptance:** Against a fake host that serves the pages of GitHub Enterprise Server, the flow stores an App and then an installation.
- **Verify:** `cargo test -p oxploy-api github_manifest_`
- **Size:** S

### P10.S09 — Deploy clones of a private GitLab, Gitea or Bitbucket application
- **Features:** GIT-025
- **Depends on:** P10.S03
- **Do:** Have the clone of a deploy, of a preview deploy and of a compose whose source is `gitlab`, `gitea` or `bitbucket` carry the token of its provider, read when the job runs through `oxploy_jobs::git_token::access_token` (refreshed first when it is about to expire) and never stored in the job's payload: `oauth2` with the access token for GitLab, the owner with the token for Gitea, and `x-bitbucket-api-token-auth` with the API token or the Bitbucket username with the app password for Bitbucket. Take the account from the application's `gitlab_id`, `gitea_id` or `bitbucket_id` as the GitHub clone takes `github_id`, and clone a GitLab application by the URL of its account rather than `https://gitlab.com`. Done, 2026-12-11: Ran the clone-token tests: GitLab/Gitea/Bitbucket clones read their account token at run time on the account instance with one refresh, and no queued job payload holds a token.
- **Acceptance:** Against a fake GitLab, a deploy of a private application clones with the token of its account, and an expired token is refreshed once.
- **Verify:** `cargo test -p oxploy-jobs deploy_clone_token_`
- **Size:** S

### P10.S10 — Previews from a manually signed pull request
- **Features:** GIT-026
- **Depends on:** P10.S04
- **Refs:** `ref/coolify/app/Http/Controllers/Webhook/Github.php`
- **Do:** Let a `pull_request` webhook signed with the manual GitHub secret of an application with no connected account get the preview a webhook of an App installation gets: one opened or synchronized queues its preview through `spawn_matching_previews`, and a closed one takes it down. Ask no GitHub account of a repository the application names none for. Done, 2026-12-11: Ran the manual pull-request preview test on real Postgres against the Docker test bed: opened queues, bad signature 401, closed takes only the signing application's preview down.
- **Acceptance:** A `pull_request` webhook signed with the manual secret of an application queues its preview, and one with a bad signature gets 401 with none.
- **Verify:** `cargo test -p oxploy-api webhook_manual_`
- **Size:** S

### P10.S11 — Plain repository names in the branch routes
- **Features:** GIT-027
- **Depends on:** P10.S01
- **Do:** Take `repo` of `GET /gitlab/{id}/branches`, `GET /gitea/{id}/branches` and `GET /bitbucket/{id}/branches` only as an owner and a repository name of letters, digits, `.`, `-` and `_` (the path with its namespace for GitLab), as `GET /github/{id}/branches` and the `file` routes of P10.S05 do, answering `400` for any other. Done, 2026-12-11: Ran the plain-repo-name tests: bad repos are refused before any host or token is touched, plain names still list branches, file routes agree.
- **Acceptance:** A `repo` holding `?` or `#` answers `400` and nothing is asked of the host.
- **Verify:** `cargo test -p oxploy-api branch_repo_plain`
- **Size:** S

### P10.S12 — Take the account with its provider
- **Features:** GIT-028
- **Depends on:** P10.S06
- **Do:** Have `DELETE /git-providers/{id}` take the account of the provider with it, in one transaction, as `DELETE /{host}/{id}/account` takes the account away alone, and leave the applications and composes that name the account as that route does. Done, 2026-12-11: Ran the provider-delete test on real Postgres: accounts go with the provider in one transaction, the application keeps naming the gone account, and its old webhook secret verifies nothing.
- **Acceptance:** A deleted provider leaves no row in `github`, `gitlab`, `gitea` or `bitbucket`, and its webhook secret verifies no webhook any more.
- **Verify:** `cargo test -p oxploy-api git_provider_delete`
- **Size:** S

### P10.S13 — Clone a GitHub Enterprise application from its host
- **Features:** GIT-029
- **Depends on:** P10.S07
- **Do:** Have the clone of a deploy, of a preview deploy, of a compose and of the clones and pushes of the patch editor for a `github` source go to the host of the application's account, which is the pages of the API its `github_url` names (`html_base_of`), as the job of a Gitea source carries `gitea_url`, so that the installation token minted on that API is given to that host alone and never to github.com. An application with no account, or one whose account is on GitHub's own, clones github.com as it does now. Done, 2026-12-11: Ran the clone-host unit test: Enterprise jobs clone from their host and tokens are scoped to their own GitHub's pages.
- **Acceptance:** The job of a `github` application whose account is on another API carries that host and builds its clone URL on it, the token it is given was minted by that API, and a clone URL on github.com is given no token minted on another API.
- **Verify:** `cargo test -p oxploy-jobs github_clone_host`
- **Size:** M

### P10.S14 — Clone an application from the owner and repository of its host
- **Features:** GIT-030
- **Depends on:** P10.S09
- **Do:** Have the clone of a deploy and of a preview deploy of a `gitlab`, `gitea` or `bitbucket` application read the owner and the repository of its host (`gitlab_path_namespace` or `gitlab_owner` with `gitlab_repository`, `gitea_owner` with `gitea_repository`, `bitbucket_owner` with `bitbucket_repository_slug` or `bitbucket_repository`), the branch and the build path of the host too, where the shared columns are empty, as `resolve_app_clone_spec` reads them for the patch editor and `build_compose_git_url` for a compose. Done, 2026-12-11: Ran the host-columns unit test: clones read owner, repository, branch and build path from the columns of their host first.
- **Acceptance:** An application saved through `save-gitlab-provider` alone clones `{owner}/{repository}.git` of its `gitlab_branch`, where its `owner` and `repository` columns are empty.
- **Verify:** `cargo test -p oxploy-jobs build_git_url_host_columns`
- **Size:** S

### P10.S15 — Refuse a change of kind under an account
- **Features:** GIT-031
- **Depends on:** P10.S06
- **Do:** Have `PATCH /git-providers/{id}` answer `409` and write nothing, not the name and not the sharing either, for a change of `provider_type` while the provider holds an account with any host, saying that the account is to be taken away first with `DELETE /{host}/{id}/account`. A request that keeps the kind changes the name and the sharing as it does now. Done, 2026-12-11: Ran the retype test on real Postgres: kind changes under an account are refused whole, and go through once the account is gone.
- **Acceptance:** A provider holding a GitHub account answers `409` to a `PATCH` naming `gitlab` and keeps its kind, its name and its account, and the same request changes the kind once `DELETE /github/{id}/account` took the account away.
- **Verify:** `cargo test -p oxploy-api git_provider_retype`
- **Size:** S

### P10.S16 — Hold the provider's row while the manifest flow stores its account
- **Features:** GIT-032
- **Depends on:** P10.S02, P10.S12
- **Do:** Have `POST /github/{id}/manifest` and `GET /github/manifest/{id}/callback` write the account they make in one transaction that locks the row of the provider first, as `POST /{host}/{id}/account` does, and answer `404` when the provider is gone by then, saying that the App was made on GitHub and is stored nowhere. Done, 2026-12-11: Ran the deleted-provider manifest test with a held fake conversion: delete lands first, callback stores nothing and says so.
- **Acceptance:** A provider deleted between the callback's reading of it and its write leaves no row in `github`, and the callback answers `404`.
- **Verify:** `cargo test -p oxploy-api github_manifest_deleted_provider`
- **Size:** S

### P10.S17 — Point the links of a GitHub Enterprise application at its host
- **Features:** GIT-033
- **Depends on:** P10.S13
- **Do:** Have `repo_url` of `ApplicationResponse` and of `ComposeResponse`, and the address `manual_pull_request_url` builds for a `github` application, stand on the pages of the GitHub whose API the `github_url` of its account names (`html_base_of`), as its clone does since GIT-029, and stay on github.com for an application with no account or one on GitHub's own. Done, 2026-12-11: Ran the repo_url host test on real Postgres: application and compose links stand on their GitHub Enterprise host.
- **Acceptance:** A `github` application whose account is on GitHub Enterprise Server answers `repo_url` and the address of its pull request on that host, and one on GitHub's own answers github.com.
- **Verify:** `cargo test -p oxploy-api repo_url_host`
- **Size:** S

### P10.S18 — Clone a compose from the owner and repository that it names
- **Features:** GIT-034
- **Depends on:** P10.S14
- **Do:** Have `build_compose_git_url` and `compose_clone_source` read, for a `gitlab`, `gitea` or `bitbucket` compose, the owner, the repository and the branch that the compose names: the columns of its host where they are set (`gitlab_path_namespace` or `gitlab_owner` with `gitlab_repository`, `gitea_owner` with `gitea_repository`, `bitbucket_owner` with `bitbucket_repository_slug` or `bitbucket_repository`), and else `owner`, `repository` and `branch`, as the clone of an application reads them since GIT-030.
- **Acceptance:** A compose created with `source_type` `gitlab` and `repository`, `owner` and `branch` alone clones `{owner}/{repository}.git` of its `branch`.
- **Verify:** `cargo test -p oxploy-jobs build_compose_git_url_shared_columns`
- **Size:** S

### P10.S19 — Let the update of an application change the branch of its host
- **Features:** GIT-035
- **Depends on:** P10.S14
- **Do:** Have `PATCH /applications/{id}` write `gitlab_branch`, `gitea_branch` or `bitbucket_branch` for a `branch`, and the owner and the repository of the host for `owner` and `repository`, where the application's source is that host and its columns of the host are set, so that what is changed there is what every clone reads. Done, 2026-12-11: Ran the host-branch update test on real Postgres: PATCH writes where the clone reads, for GitLab, Gitea and Bitbucket alike.
- **Acceptance:** A `gitlab` application with `gitlab_branch` set answers `PATCH` with `branch: "dev"` by cloning `dev` on its next deploy, and its `gitlab_branch` reads `dev`.
- **Verify:** `cargo test -p oxploy-api update_application_host_branch`
- **Size:** S

### P10.S20 — Write an account's changes under the provider's lock, and only those
- **Features:** GIT-036
- **Depends on:** P10.S02, P10.S06, P10.S16
- **Do:** Have `PATCH /{host}/{id}/account` and `GET /github/manifest/{id}/installed` write in one transaction that locks the row of the provider first, reading the account again under the lock and writing only the columns they change, so that what another request wrote meanwhile stays: a token refreshed, an App stored by the callback of the manifest or an installation written. Have the installed callback answer `404` when the provider is gone by then, as the callback that makes the App does. Done, 2026-12-11: Ran the patch-race test with a held fake GitHub: writes under the provider lock keep a replaced App's installation out and judge an account PATCH on the row it read.
- **Acceptance:** A token refreshed between the reading and the writing of a `PATCH` of a GitLab account is the one stored afterwards, a change made by `PATCH` while the installed callback asks GitHub stays, and that callback answers `404` for a provider deleted meanwhile.
- **Verify:** `cargo test -p oxploy-api git_provider_account_patch_race`
- **Size:** S

### P10.S21 — Read what a patched account holds
- **Features:** GIT-037
- **Depends on:** P10.S06
- **Do:** Have `assign` and `write_github` read the value a column holds from the account the `PATCH` was read as, and not from an `Unchanged` value, so that a `PATCH /gitlab/{id}/account` or `PATCH /gitea/{id}/account` that changes `application_id` or `client_id` takes the tokens of the old OAuth application away, as a change of the instance does, and one that sends the App id a GitHub account holds keeps the readings of its permissions. Done, 2026-12-11: Ran the held-account patch test on real Postgres: a changed OAuth application takes its tokens, an unchanged App id keeps its permission reading.
- **Acceptance:** A `PATCH` changing `application_id` alone leaves a GitLab account with no access token and no refresh token, and a `PATCH /github/{id}/account` sending the App id the account holds keeps its `synced_at`.
- **Verify:** `cargo test -p oxploy-api git_provider_account_patch_held`
- **Size:** S

### P10.S22 — Point the repository link of a GitLab, Gitea or Bitbucket application at its host
- **Features:** GIT-038
- **Depends on:** P10.S14, P10.S17
- **Do:** Have `repo_url` of `ApplicationResponse` and of `ComposeResponse`, for a `gitlab`, `gitea` or `bitbucket` source, name the owner and the repository its clone reads since GIT-030, the columns of its host where they are set and else `owner` and `repository`, on the host its clone goes to: `https://gitlab.com`, `https://bitbucket.org` or the `gitea_url` of its account. Have `manual_pull_request_url` build the address of its pull request on that host, and both answer nothing for a source that clones none, such as `docker`, whatever columns an earlier source left in `owner` and `repository`. Done, 2026-12-11: Ran the repo_url-of-source test on real Postgres and fixed the missing slash in hosted pull-request URLs it exposed: links stand on the clone host for GitLab, Gitea and Bitbucket, and none for docker.
- **Acceptance:** A `gitlab` application with `gitlab_path_namespace` and `gitlab_repository` set and no shared `owner` answers `repo_url` as `https://gitlab.com/{namespace}/{repository}`, a `gitea` application with the shared columns alone answers it on the `gitea_url` of its account, and a `docker` application that keeps `owner` and `repository` answers none.
- **Verify:** `cargo test -p oxploy-api repo_url_of_source`
- **Size:** S

### P10.S23 — Answer the branch an application is cloned from
- **Features:** GIT-039
- **Depends on:** P10.S19
- **Do:** Have `branch` of `ApplicationResponse`, for a `gitlab`, `gitea` or `bitbucket` source, name the branch its clone reads since GIT-030, the column of its host where it holds something and else the shared `branch`, so that an update answers the branch it wrote. Have `repo_url` of `PATCH /applications/{id}` go to the column `repository` goes to since GIT-035, and the title of the deploy a push triggers name the same branch. Done, 2026-12-11: Ran the branch-of-source test on real Postgres: answers name the branch the clone reads, and updates answer what they wrote.
- **Acceptance:** A `gitlab` application with `gitlab_branch` set and no shared `branch` answers `branch` as its `gitlab_branch`, and a `PATCH` with `branch: "dev"` answers `branch: "dev"`.
- **Verify:** `cargo test -p oxploy-api application_branch_of_source`
- **Size:** S

### P10.S24 — Match a push to an application by the columns its clone reads
- **Features:** GIT-040
- **Depends on:** P10.S14
- **Do:** Have `spawn_matching_deploys` and `names` of a manual secret match an application of a `gitlab`, `gitea` or `bitbucket` source to the owner, the repository and the branch of a push as its clone reads them since GIT-030: the columns of its host where they hold something (`gitlab_path_namespace` or `gitlab_owner` with `gitlab_repository` and `gitlab_branch`, `gitea_owner` with `gitea_repository` and `gitea_branch`, `bitbucket_owner` with `bitbucket_repository_slug` or `bitbucket_repository` and `bitbucket_branch`) and else the shared `owner`, `repository` and `branch`. A `github` application is matched by the shared three as now. Done, 2026-12-11: Ran the push-matching test on real Postgres: pushes match applications by the columns their clones read, for GitLab, Bitbucket and GitHub.
- **Acceptance:** A push to `dev` deploys a `gitlab` application that names its owner, its repository and its branch in the columns of its host alone, and one whose shared `branch` is `dev` and whose `gitlab_branch` is `main` is deployed by a push to `main` alone.
- **Verify:** `cargo test -p oxploy-api push_matches_host_columns`
- **Size:** S

### P10.S25 — Keep a refreshed token with the instance and the application that gave it
- **Features:** GIT-041
- **Depends on:** P10.S03, P10.S06, P10.S20
- **Do:** Have the refresh of a GitLab or Gitea token (`refresh` and `store` of `StoredAccount`, `core/crates/oxploy-jobs/src/git_token.rs`) ask the host and the OAuth application of the row the refresh token was read from, and write the tokens only where the account still names that host, that application and that refresh token, so that a `PATCH /{host}/{id}/account` which changed the instance or the application meanwhile, and took the tokens, is left without them and is sent nothing of the old ones. Done, 2026-12-11: Ran the refresh-keeping test with a held fake token host: an instance change meanwhile takes the refresh with it.
- **Acceptance:** A refresh of a GitLab token that is answered after a `PATCH` changed the instance of the account leaves the account with no access token and no refresh token, and the new instance is asked nothing.
- **Verify:** `cargo test -p oxploy-jobs refresh_kept_with_instance`
- **Size:** S

### P10.S26 — Answer the Git URL of a `git` application as its `repo_url`
- **Features:** GIT-042
- **Depends on:** P10.S22
- **Do:** Have `repo_url` of `ApplicationResponse` and of `ComposeResponse` of a `git` source name the URL its clone goes to, `custom_git_url` and else the URL its `repository` holds where it is one of its own, and no link on github.com built from the shared `owner` and `repository`, so that the Git URL field of the form of the admin UI, which it fills from `repo_url`, opens with the address of the repository. Done, 2026-12-11: Ran the git repo_url test on real Postgres: git answers name the Git URL they clone from.
- **Acceptance:** A `git` application saved through `save-git-provider` answers `repo_url` as its `custom_git_url`, and one that keeps `owner` and `repository` from an earlier source answers no link on github.com.
- **Verify:** `cargo test -p oxploy-api repo_url_of_git_source`
- **Size:** S

### P10.S27 — Answer the branch of a `git` application as its `custom_git_branch`
- **Features:** GIT-043
- **Depends on:** P10.S23
- **Do:** Have `branch` of `ApplicationResponse` and of `ComposeResponse` of a `git` source name the branch its clone reads, `custom_git_branch` where it holds something and else the shared `branch`, and the title of the deploy a push triggers name the same, so that the branch field of the Git form of the admin UI, which it fills from `branch`, opens with the branch the application is cloned from. Done, 2026-12-11: Ran the git branch test on real Postgres: answers and deploy titles name the branch the clone reads.
- **Acceptance:** A `git` application saved through `save-git-provider` with `custom_git_branch` `main` and no shared `branch` answers `branch` as `main`.
- **Verify:** `cargo test -p oxploy-api branch_of_git_source`
- **Size:** S

### P10.S28 — Deploy no application by columns its clone does not read
- **Features:** GIT-044
- **Depends on:** P10.S24
- **Do:** Have `spawn_matching_deploys` match an application only as its clone reads its repository: by the repository its `custom_git_url` names and its `custom_git_branch` for a `git` source, as `names` of a manual secret does, and never for a `docker` or `dockerfile` source, whatever an earlier source left in `owner`, `repository` and `branch`. A `github`, `gitlab`, `gitea` or `bitbucket` application is matched as since GIT-040. Done, 2026-12-11: Ran the clone-source push test on real Postgres: pushes deploy only what their clone reads.
- **Acceptance:** A `git` application saved through `save-git-provider` from a `github` one that keeps `owner`, `repository` and `branch` is deployed by no push to that repository, and a `docker` application that keeps the three is deployed by none.
- **Verify:** `cargo test -p oxploy-api push_matches_clone_source`
- **Size:** S

### P10.S29 — Keep an exchanged token with the instance and the application that gave it
- **Features:** GIT-045
- **Depends on:** P10.S25
- **Do:** Have `exchange_code` (`core/crates/oxploy-jobs/src/git_token.rs`) write the tokens a code was exchanged for only where the account still names the instance and the OAuth application of the row the code was exchanged with, as the store of a refresh does since GIT-041, and answer that they were not stored where it names another. Done, 2026-12-11: Ran the exchange-keeping test with a held fake token host: an instance change meanwhile takes the exchange with it.
- **Acceptance:** A code exchanged with a GitLab instance that is answered after a `PATCH` changed the instance of the account leaves the account with no access token and no refresh token.
- **Verify:** `cargo test -p oxploy-jobs exchange_kept_with_instance`
- **Size:** S

### P10.S30 — Clone a `git` compose from the address its `repo_url` names
- **Features:** GIT-046
- **Depends on:** P10.S26
- **Do:** Have the clone of a `git` compose (`build_compose_git_url`, `core/crates/oxploy-jobs/src/deploy.rs`) go to its `custom_git_url` where that is not empty and else to the URL its shared `repository` holds where it is one of its own, as the clone of a `git` application does (`apply_custom_git`, `build_git_url`), so that a compose is cloned from the address its `repo_url` names since GIT-042 and is refused only where neither names one. Done, 2026-12-11: Ran the git compose clone-url tests in oxploy-jobs and through the API: a compose clones from the address its repo_url names.
- **Acceptance:** A `git` compose with no `custom_git_url` whose `repository` is `https://git.example.com/group/project.git` is cloned from that URL, and one with neither is refused as before.
- **Verify:** `cargo test -p oxploy-jobs compose_git_url_of_repository`
- **Size:** S

### P10.S31 — Clone a `git` compose from the branch its `branch` names
- **Features:** GIT-047
- **Depends on:** P10.S27
- **Do:** Have the clone of a `git` compose (`compose_clone_branch`, `core/crates/oxploy-jobs/src/deploy.rs`) read its `custom_git_branch` where that is not empty and else its shared `branch`, as the clone of a `git` application does (`git_clone_branch`, `apply_custom_git`), so that a compose is cloned from the branch its `branch` names since GIT-043, by its deploy and by the clone of the patch editor. Done, 2026-12-11: Ran the compose clone-branch unit test: a git compose clones from the branch its answer names.
- **Acceptance:** A `git` compose whose `custom_git_branch` is an empty string and whose `branch` is `main` is cloned from `main`.
- **Verify:** `cargo test -p oxploy-jobs compose_clone_branch_of_shared_branch`
- **Size:** S

### P10.S32 — Let the update of a `git` application change the branch it is cloned from
- **Features:** GIT-048
- **Depends on:** P10.S27
- **Do:** Have `PATCH /applications/{id}` write a `branch` of a `git` application to the column its clone reads first, `custom_git_branch` where that holds something and else the shared `branch` (`SourceColumns::of`, `apply_custom_git`), as it writes it to the column of the host of a `gitlab`, `gitea` or `bitbucket` application since GIT-035, so that the `PATCH` changes the branch the application is cloned from and answers the branch it wrote. Done, 2026-12-11: Ran the git PATCH branch test on real Postgres: updates change the branch the application is cloned from.
- **Acceptance:** A `git` application whose `custom_git_branch` is `main` answers `PATCH` with `branch` `dev` by writing `custom_git_branch` and answers `branch` as `dev`.
- **Verify:** `cargo test -p oxploy-api patch_branch_of_git_source`
- **Size:** S

### P10.S33 — Let a cascade or a move clone a `git` application as the API does
- **Features:** GIT-049
- **Depends on:** P10.S27
- **Do:** Have `build_application_deploy_job` (`core/crates/oxploy-jobs/src/transfer.rs`) give the job of a `git` application the shared `repository` and `branch`, as the job the API queues does and as `apply_custom_git` reads them where `custom_git_url` and `custom_git_branch` are empty, so that a cascade and a move to another server clone a `git` application from the address and the branch its answer names. Done, 2026-12-11: Ran the cascade job test on real Postgres: a cascade or move clones a git application as the API does.
- **Acceptance:** A cascade's deploy of a `git` application with an empty `custom_git_branch` and a shared `branch` `main` is cloned from `main`, and one with an empty `custom_git_url` whose `repository` is a URL of its own is cloned from that URL.
- **Verify:** `cargo test -p oxploy-jobs cascade_job_of_git_source`
- **Size:** S

### P10.S34 — Queue no preview by columns the application's clone does not read
- **Features:** GIT-050
- **Depends on:** P10.S28
- **Do:** Have `application_of_pull_request` and `application_of_repository` (`core/crates/oxploy-api/src/routers/git_provider.rs`), which `spawn_matching_previews`, `close_pull_request_previews` and `names_pull_request` match an application through, ask what its source is as `application_of_push` does since GIT-044: a `github` application by the shared `owner`, `repository` and `branch`, a `git` source by the repository its `custom_git_url` names on github.com, and no other source, whatever an earlier source left in the shared three. Done, 2026-12-11: Ran the preview clone-source test on real Postgres against the Docker test bed: no preview is queued or taken down by columns the clone does not read.
- **Acceptance:** A `docker` application that keeps `owner`, `repository` and `branch` from an earlier `github` source and has its previews on gets no preview from a `pull_request` webhook of that repository, and one closed takes none of its previews down.
- **Verify:** `cargo test -p oxploy-api preview_matches_clone_source`
- **Size:** S

### P10.S35 — Deploy a `git` application by the repository and the branch its clone falls back on
- **Features:** GIT-051
- **Depends on:** P10.S28
- **Do:** Have `git_source_of_push`, and with it `application_of_push` and `names` of a manual secret, read a `git` source as its clone reads it: the repository its `custom_git_url` names where that is not empty and else the URL its shared `repository` holds where it is one of its own (`is_own_url`), and its `custom_git_branch` where that is not empty and else its shared `branch` (`git_clone_branch`), so that a push to what the application is cloned from deploys it and no other push does. Done, 2026-12-11: Ran the clone-fallback push test on real Postgres: pushes deploy a git application by exactly what its clone falls back on.
- **Acceptance:** A `git` application with `custom_git_url` `https://git.example.com/acme/api.git`, no `custom_git_branch` and a shared `branch` `main` is deployed by a push to `acme/api` on `main` and by none on `dev`.
- **Verify:** `cargo test -p oxploy-api push_matches_clone_fallback`
- **Size:** S

### P10.S36 — Match no application of another host
- **Features:** GIT-052
- **Depends on:** P10.S28
- **Do:** Have the four receivers and `names` of a manual secret, which know the host a push came from and hand only its owner, its repository and its branch to `application_of_push`, match an application only where its clone goes to that host: the repository its `custom_git_url` names by its host as well as its path, and a `github`, `gitlab`, `gitea` or `bitbucket` application by a push of its own host alone. Done, 2026-12-11: Ran the push-host test on real Postgres: an application is matched only by a push of the host its clone goes to.
- **Acceptance:** A GitHub push to `acme/api` deploys a `github` application of `acme/api` and neither a `gitlab` application of `acme/api` nor a `git` application at `https://gitlab.com/acme/api.git`.
- **Verify:** `cargo test -p oxploy-api push_matches_its_host`
- **Size:** M

### P10.S37 — Answer a code the host exchanged and Oxploy did not store as not stored
- **Features:** GIT-053
- **Depends on:** P10.S29
- **Do:** Have `exchange_code` of the API route (`core/crates/oxploy-api/src/routers/git_provider.rs`), and with it `POST /gitlab/access-token` and `POST /gitea/access-token`, answer a code an account exchanged and did not store (GIT-045) as not stored, saying why in the words of the error `oxploy-jobs` answers, and not as refused by the host. Done, 2026-12-11: Ran the exchange-not-stored test with a held fake GitLab exchange: not-stored is answered as not stored, not as refused.
- **Acceptance:** A code the old instance answers after `PATCH /gitlab/{id}/account` changed `gitlab_url` is answered by `POST /gitlab/access-token` with an error saying that the tokens were not stored, and not that GitLab refused the code.
- **Verify:** `cargo test -p oxploy-api exchange_not_stored_answered`
- **Size:** S

### P10.S38 — Clone a `git` application from an `ssh://` Git URL
- **Features:** GIT-054
- **Depends on:** P10.S30
- **Do:** Have the deploy of a `git` application (`build_git_url`, `core/crates/oxploy-jobs/src/deploy.rs`) go to the `custom_git_url` it holds where that is not empty and is an `http://`, `https://`, `git@` or `ssh://` address, `ssh://` being the one `is_own_url` refuses today, and read it as today in every other case, so that an application is cloned from the address its `repo_url` names since GIT-042 and from the one the clone of the patch editor goes to. Done, 2026-12-11: Ran the ssh clone-url unit test: a git application clones from its ssh:// address as written.
- **Acceptance:** A `git` application whose `custom_git_url` is `ssh://git@git.example.com/group/project.git` is cloned from that URL, and one whose `custom_git_url` and `repository` name no address is refused as before.
- **Verify:** `cargo test -p oxploy-jobs git_url_of_ssh_custom_url`
- **Size:** S

### P10.S39 — Hand the clone spec of the API the branch of a `git` source as the worker reads it
- **Features:** GIT-055
- **Depends on:** P10.S27, P10.S31
- **Do:** Have `resolve_app_clone_spec` and `resolve_compose_clone_spec` (`core/crates/oxploy-api/src/routers/patch.rs`) read the branch of a `git` source through `git_clone_branch` of `oxploy-jobs`, as the clone of the worker and the `branch` of the answer read it (GIT-043, GIT-047), and not through the `non_empty` that trims it, so that the clone the API makes before it queues a deploy (`deployable_compose`) and the working copy of its patch editor are handed the branch the worker is handed and the answer names. Done, 2026-12-11: Ran the clone-spec branch test in patch.rs on real Postgres: the API hands the clone the branch the worker is handed.
- **Acceptance:** A `git` compose and a `git` application whose `custom_git_branch` is `main` followed by a blank and whose `branch` is `dev` have the clone spec of the API hand `main` followed by a blank, as their deploy in the worker is handed.
- **Verify:** `cargo test -p oxploy-api clone_spec_branch_as_worker_reads`
- **Size:** S

### P10.S40 — Let the update of a `git` application change the address it is cloned from
- **Features:** GIT-056
- **Depends on:** P10.S19, P10.S26
- **Do:** Have `PATCH /applications/{id}` write a `repo_url` and a `repository` of a `git` application to the column its clone reads first, `custom_git_url` where that is not empty and else the shared `repository` (`SourceColumns::of`, `apply_custom_git`, `build_git_url`), as it writes a `branch` since GIT-048, so that the `PATCH` changes the address the application is cloned from and answers the `repo_url` it wrote. Done, 2026-12-11: Ran the git repo_url PATCH test on real Postgres: updates change the address the application clones from.
- **Acceptance:** A `git` application whose `custom_git_url` is `https://git.example.com/old.git` answers `PATCH` with `repo_url` `https://git.example.com/new.git` by writing `custom_git_url` and answers `repo_url` as the new one.
- **Verify:** `cargo test -p oxploy-api patch_repo_url_of_git_source`
- **Size:** S

### P10.S41 — Let the update of a compose change the columns its clone reads
- **Features:** GIT-057
- **Depends on:** P10.S18, P10.S30, P10.S31
- **Do:** Have `PATCH /compose/{id}` write a `branch`, an `owner` and a `repository` to the columns the clone of the compose reads first, as `PATCH /applications/{id}` does since GIT-035 and GIT-048: those of the host of a `gitlab`, `gitea` or `bitbucket` compose where they hold something and else the shared ones (`compose_source_columns`), and for a `git` compose `custom_git_branch` and `custom_git_url` where those are not empty and else the shared `branch` and `repository` (`compose_clone_branch`, `build_compose_git_url`), so that the `PATCH` changes what its deploy and the clone of the patch editor read and answers the branch it wrote. Done, 2026-12-11: Ran the compose PATCH columns test on real Postgres: compose updates write where their clones read.
- **Acceptance:** A `git` compose whose `custom_git_branch` is `main` answers `PATCH` with `branch` `dev` by writing `custom_git_branch` and answers `branch` as `dev`, and a `gitlab` compose whose `gitlab_branch` is set answers it by writing `gitlab_branch`.
- **Verify:** `cargo test -p oxploy-api update_compose_clone_columns`
- **Size:** S

### P10.S42 — Let a cascade or a move build a `git` application from the path its deploy from the API builds from
- **Features:** GIT-058
- **Depends on:** P10.S33
- **Do:** Have `build_application_deploy_job` (`core/crates/oxploy-jobs/src/transfer.rs`) give the job of a `git` application the shared `build_path`, as the job the API queues does and as `apply_custom_git` reads the two where `custom_git_build_path` is empty, so that a cascade and a move to another server build a `git` application from the directory its deploy from the API builds from. Done, 2026-12-11: Ran the cascade build-path test on real Postgres: a cascade or move builds a git application from the path its API deploy builds from.
- **Acceptance:** A cascade's deploy of a `git` application with an empty `custom_git_build_path` and a shared `build_path` `app` builds from `app`, as its deploy from the API does.
- **Verify:** `cargo test -p oxploy-jobs cascade_job_of_git_build_path`
- **Size:** S

### P10.S43 — Queue a preview of a `git` application by the repository and the branch its clone falls back on
- **Features:** GIT-059
- **Depends on:** P10.S34, P10.S35
- **Do:** Have `git_source_of_repository` and `git_source_of_pull_request` (`core/crates/oxploy-api/src/routers/git_provider.rs`), and `github_repository_of` (`core/crates/oxploy-api/src/routers/preview_deployment.rs`), read a `git` source as its clone reads it, as `git_source_of_push` does since GIT-051: the repository its `custom_git_url` names on github.com where that is not empty and else the one its shared `repository` holds where it is a URL of github.com (`is_own_url`), and its `custom_git_branch` where that is not empty and else its shared `branch` (`git_clone_branch`), so that a pull request of what the application is cloned from queues a preview of it, through an App installation and through its own manual secret, and no other does. Done, 2026-12-11: Ran the preview fallback test on real Postgres: a git application previews by the repository and branch its clone falls back on.
- **Acceptance:** A `git` application with no `custom_git_url`, a shared `repository` `https://github.com/acme/api.git`, no `custom_git_branch` and a shared `branch` `main`, with its previews on, gets a preview from a `pull_request` webhook of `acme/api` whose base branch is `main`, and from none on `dev`.
- **Verify:** `cargo test -p oxploy-api preview_matches_clone_fallback`
- **Size:** S

### P10.S44 — Build the address of a preview made by hand from the repository the clone of a `git` application reads
- **Features:** GIT-060
- **Depends on:** P10.S35
- **Do:** Have `manual_pull_request_url` (`core/crates/oxploy-api/src/routers/preview_deployment.rs`), through which `POST /applications/{id}/preview-deploy` builds the address of a new preview made by hand (PRV-021), read the repository of a `git` source as its clone reads it, as `git_source_of_push` does since GIT-051: the URL its `custom_git_url` holds where that is not empty and else the one its shared `repository` holds where it is one of its own (`git_repo_url`, `is_own_url`), so that the address names the repository the application is cloned from. Done, 2026-12-11: Ran the manual preview URL test on real Postgres: hand-made preview addresses build from the repository the clone reads.
- **Acceptance:** A `git` application with no `custom_git_url`, a shared `repository` `https://git.example.com/acme/api.git` and its previews on gets from `POST /applications/{id}/preview-deploy` for pull request `7`, with no `pull_request_url` in the request, a preview whose `pull_request_url` is `https://git.example.com/acme/api/pull/7`, where it keeps none today.
- **Verify:** `cargo test -p oxploy-api manual_preview_url_clone_fallback`
- **Size:** S

### P10.S45 — Match no application of an account on another instance
- **Features:** GIT-061
- **Depends on:** P10.S36
- **Do:** Have `application_of_push` (`core/crates/oxploy-api/src/routers/git_provider.rs`), through which `spawn_matching_deploys` and `names` of a manual secret match a `github`, `gitlab`, `gitea` or `bitbucket` application, match it only where the host its clone goes to, the pages of the account it names (`SourceHosts::pages_of`, GIT-025, GIT-029), is the host the push came from (`push_host`). Done, 2026-12-11: Ran the push-instance test on real Postgres: applications match only pushes of the instance their clone goes to.
- **Acceptance:** A push to `acme/api` on github.com deploys no `github` application of `acme/api` whose account is on GitHub Enterprise Server, and one to `acme/api` on that server deploys it.
- **Verify:** `cargo test -p oxploy-api push_matches_its_instance`
- **Size:** S

### P10.S46 — Answer a code the host exchanged and Oxploy stored as exchanged where the broken mark could not be taken off
- **Features:** GIT-062
- **Depends on:** P10.S37
- **Do:** Have `git_token::exchange_code` (`core/crates/oxploy-jobs/src/git_token.rs`) answer a code the host exchanged whose tokens it stored as exchanged where only the broken mark could not be taken off its provider, saying so in its log and leaving the mark for the next store to take off, so that `POST /gitlab/access-token` and `POST /gitea/access-token` answer that the token was obtained and stored. Done, 2026-12-11: Ran the unmark-failure exchange test with a forced failing trigger: stored tokens are answered as stored.
- **Acceptance:** A code GitLab exchanges whose tokens are stored, where the statement that takes the broken mark off its provider fails, is answered by `POST /gitlab/access-token` with `200`, and not with `502` "GitLab did not exchange the code: ".
- **Verify:** `cargo test -p oxploy-api exchange_stored_unmark_failed`
- **Size:** S

### P10.S47 — Refuse a `file://` Git URL in the clone spec of the patch editor as the deploy of an application refuses it
- **Features:** GIT-063
- **Depends on:** P10.S30, P10.S38
- **Do:** Have `resolve_app_clone_spec` and `resolve_compose_clone_spec` (`core/crates/oxploy-api/src/routers/patch.rs`), through which the working copy of the patch editor of an application and of a compose is cloned, refuse a `file://` address, whether its shared `repository` or its `custom_git_url` holds it, as the deploy of a `git` application does (`is_own_url`, `core/crates/oxploy-jobs/src/deploy.rs`), so that no clone of the API reads a path of the Oxploy host named as a Git URL. Done, 2026-12-11: Ran the clone-spec file URL test in patch.rs on real Postgres: no clone of the API reads a host path named as a Git URL.
- **Acceptance:** A `git` application and a `git` compose whose `custom_git_url` is `file:///srv/git/project.git`, and a `git` application whose `repository` alone holds that address, are refused by the clone spec of the patch editor, and one whose `custom_git_url` is `ssh://git@git.example.com/group/project.git` is cloned from it as before.
- **Verify:** `cargo test -p oxploy-api clone_spec_refuses_file_url`
- **Size:** S

### P10.S48 — Hand the clone spec of the API the shared `branch` of a source of a host as the worker reads it
- **Features:** GIT-064
- **Depends on:** P10.S39
- **Do:** Have `resolve_app_clone_spec` and `resolve_compose_clone_spec` (`core/crates/oxploy-api/src/routers/patch.rs`) read the shared `branch` of a `github`, `gitlab`, `gitea` or `bitbucket` source as it is stored, where the column of its host holds nothing but blanks, as the clone of the worker (`compose_source_columns`, `source_columns`) and `branch` of the answer (`application_branch`, `compose_branch`) read it, and keep reading the column of the host through `non_empty` as before, so that the clone the API makes before it queues a deploy (`deployable_compose`) and the working copy of its patch editor are handed the branch the worker is handed and the answer names. Done, 2026-12-11: Ran the shared-branch clone-spec test in patch.rs on real Postgres: the API clone is handed the branch the worker is handed.
- **Acceptance:** A `gitlab` compose and a `gitlab` application whose `gitlab_branch` is empty and whose `branch` is `dev` followed by a blank have the clone spec of the API hand `dev` followed by a blank, as their deploy in the worker is handed.
- **Verify:** `cargo test -p oxploy-api clone_spec_shared_branch_as_worker_reads`
- **Size:** S

### P10.S49 — Match no application of an account on another instance for a pull request
- **Features:** GIT-065
- **Depends on:** P10.S36, P10.S45
- **Do:** Have `application_of_pull_request` and `application_of_repository` (`core/crates/oxploy-api/src/routers/git_provider.rs`), through which `spawn_matching_previews` and `close_pull_request_previews` (`core/crates/oxploy-api/src/routers/preview_deployment.rs`) match a `github` application, and `names_pull_request` of a manual secret (`core/crates/oxploy-api/src/routers/manual_webhook.rs`), match it only where the host its clone goes to, the pages of the account it names (`SourceHosts::pages_of`, GIT-029), is the host the pull request came from (`push_host`), as `application_of_push` does since GIT-061, so that a pull request queues a preview of an application of its own instance alone and takes one down on none other. Done, 2026-12-11: Ran the PR instance test on real Postgres: pull requests match only applications of their own instance.
- **Acceptance:** A pull request to `acme/api` on github.com queues no preview of a `github` application of `acme/api` with its previews on whose account is on GitHub Enterprise Server, and one closed takes none of its previews down.
- **Verify:** `cargo test -p oxploy-api pull_request_matches_its_instance`
- **Size:** S

### P10.S50 — Answer a refresh that stored its tokens as stored where the broken mark could not be taken off
- **Features:** GIT-066
- **Depends on:** P10.S03
- **Do:** Have `StoredAccount::store` (`core/crates/oxploy-jobs/src/git_token.rs`), through which a refresh puts the tokens a host gave back on the account, answer the refresh as stored where only the broken mark could not be taken off its provider, saying so in its log and leaving the mark for the next store to take off, as `exchange_code` does since GIT-062, so that a use that refreshed the token gets it and `POST /gitlab/refresh-token` and `POST /gitea/refresh-token` answer that it was refreshed. Done, 2026-12-11: Ran the refresh unmark-failure test with a forced failing trigger: a stored refresh is answered as stored.
- **Acceptance:** A token the host refreshed whose new tokens are stored, where the statement that takes the broken mark off its provider fails, is handed to `GET /gitlab/{id}/repositories`, and `POST /gitlab/refresh-token` answers `200`, and not `500` "the tokens of the gitlab account could not be read or stored".
- **Verify:** `cargo test -p oxploy-api refresh_stored_unmark_failed`
- **Size:** S

### P10.S51 — Refuse a `file://` Git URL in the clone of a `git` compose in the worker as the deploy of an application refuses it
- **Features:** GIT-067
- **Depends on:** P10.S30, P10.S38
- **Do:** Have `build_compose_git_url` (`core/crates/oxploy-jobs/src/deploy.rs`), through which the deploy of a `git` compose and a cascade clone its repository, ask the `custom_git_url` of a `git` compose through `is_own_url` as the deploy of a `git` application does, taking the URL it holds where that is not empty and else the one the shared `repository` holds, and refusing with `git-sourced compose has no custom git URL` where the one it takes is none of the four addresses, so that no clone of the worker reads a path of its host named as a Git URL.
- **Acceptance:** A `git` compose whose `custom_git_url` is `file:///srv/git/project.git` is refused by its deploy with `git-sourced compose has no custom git URL`, and one whose `custom_git_url` is `ssh://git@git.example.com/group/project.git` is cloned from it as before.
- **Verify:** `cargo test -p oxploy-jobs compose_git_url_refuses_file_url`
- **Size:** S
- **Implemented:** 2026-12-07. Verification is deferred to the final pass (D-21). Check first that a `git` compose whose `custom_git_url` is `file:///srv/git/project.git` is refused by its deploy and by the clone a cascade makes of it with `git-sourced compose has no custom git URL`, that one whose `custom_git_url` is empty and whose `repository` holds that address is refused the same way, and that one whose `custom_git_url` is `ssh://git@git.example.com/group/project.git` is still cloned from it.

### P10.S52 — Refuse a `file://` base in the address of a `gitea` application or compose that names no account
- **Features:** GIT-068
- **Depends on:** P10.S47
- **Do:** Have `resolve_gitea_auth_and_url` (`core/crates/oxploy-api/src/routers/patch.rs`), through which the clone spec of a `gitea` application and of a `gitea` compose builds its address, and `build_compose_git_url` (`core/crates/oxploy-jobs/src/deploy.rs`) for a `gitea` compose, take the `custom_git_url` of the application or compose as the base of the address where it names no account only where it begins with `http://`, `https://`, `ssh://` or `git@` (`is_own_url`), so that no clone of the API or of the worker reads a path of the host named as a Git URL.
- **Acceptance:** A `gitea` application that names no account and whose `custom_git_url` is `file:///srv/git` is refused by the clone spec of the patch editor, and one whose `custom_git_url` is `https://gitea.example.com` is cloned from `https://gitea.example.com/{owner}/{repository}.git` as before.
- **Verify:** `cargo test -p oxploy-api clone_spec_refuses_file_gitea_base`
- **Size:** S
- **Implemented:** 2026-12-07. Verification is deferred to the final pass (D-21). Check first that a `gitea` application and a `gitea` compose that name no account and whose `custom_git_url` is `file:///srv/git` are refused by the clone spec of the patch editor with `400`, that one whose `custom_git_url` is `https://gitea.example.com` is handed `https://gitea.example.com/{owner}/{repository}.git` and one whose `custom_git_url` is empty the same address as before, that one naming an account is cloned from the Gitea of that account whatever its `custom_git_url`, and that the deploy of a `gitea` compose in the worker refuses `file:///srv/git` where it names no account and clones from the Gitea of its account where it names one.

### P10.S53 — Hand the clone spec of the API the shared `owner` and `repository` of a source of a host as the worker reads them
- **Features:** GIT-069
- **Depends on:** P10.S48
- **Do:** Have `resolve_app_clone_spec` and `resolve_compose_clone_spec` (`core/crates/oxploy-api/src/routers/patch.rs`) read the shared `owner` and `repository` of a `github`, `gitlab`, `gitea` or `bitbucket` source as they are stored, where the columns of its host hold nothing but blanks, as the clone of the worker (`compose_source_columns`, `source_columns`) and `repo_url` of the answer (`application_repo_url`, `compose_repo_url`) read them, and keep reading the columns of the host through `non_empty` as before, so that the clone the API makes before it queues a deploy (`deployable_compose`) and the working copy of its patch editor are handed the owner and the repository the worker is handed and the answer names.
- **Acceptance:** A `gitlab` compose and a `gitlab` application whose `gitlab_path_namespace`, `gitlab_owner` and `gitlab_repository` are empty and whose `owner` is `acme` followed by a blank have the clone spec of the API hand the owner `acme` followed by a blank, as their deploy in the worker is handed.
- **Verify:** `cargo test -p oxploy-api clone_spec_shared_owner_as_worker_reads`
- **Size:** S
- **Implemented:** 2026-12-07. Verification is deferred to the final pass (D-21). Check first that a `gitlab` compose and a `gitlab` application whose `gitlab_path_namespace`, `gitlab_owner` and `gitlab_repository` are empty and whose `owner` is `acme` followed by a blank have the clone spec of the API hand `acme` followed by a blank as the owner, in its address and in its username, as their deploy in the worker is handed; that the same holds of a shared `repository` with a blank around it, of a `gitea` or `bitbucket` source and of a `github` source, whose shared `owner` and `repository` are read as they are stored; and that a column of the host that holds something still wins, with the blanks around it taken off.

### P10.S54 — Ask of a pull request through an account on its own instance alone
- **Features:** GIT-070
- **Depends on:** P10.S49
- **Do:** Have `webhook_account` (`core/crates/oxploy-api/src/routers/github.rs`), through which `spawn_matching_previews` (`core/crates/oxploy-api/src/routers/git_provider.rs`) takes the account the preview of an application with a `git` source is queued with and asks what the author of a fork may do (`fork_preview`), and `post_pr_comments` (`github.rs`) leaves the comments of a pull request, find the applications of `owner/repo` among those of the host the pull request came from (`push_host`), as `application_of_pull_request` matches them since GIT-065, and ask through none whose account is on another instance, so that a pull request is asked of GitHub through an account of its own instance alone.
- **Acceptance:** A pull request to `acme/api` on github.com, where a `github` application of `acme/api` names an account on GitHub Enterprise Server and one with a `git` source is cloned from github.com, queues a preview of the latter through an account on GitHub's own, and its comments are left on github.com alone.
- **Verify:** `cargo test -p oxploy-api pull_request_asked_of_its_instance`
- **Size:** S
- **Implemented:** 2026-12-07. Verification is deferred to the final pass (D-21). Check first that a pull request to `acme/api` on github.com, where a `github` application of `acme/api` names an account on GitHub Enterprise Server and one with a `git` source is cloned from github.com, queues a preview of the latter with the `github_id` of an account on GitHub's own, that a comment it is told is left on github.com alone, that a fork of it is asked of its author through an account on GitHub's own alone, that a pull request on GitHub Enterprise Server is still asked through the account of the application of that host, and that where the account an application names cannot be used the first account of the same host answers and none of another.

### P10.S55 — Clone a compose of a host whose repository is a URL of its own from it as it is written
- **Features:** GIT-071
- **Depends on:** P10.S09, P10.S18
- **Do:** Have `build_compose_git_url` (`core/crates/oxploy-jobs/src/deploy.rs`) and `resolve_gitlab_auth_and_url`, `resolve_gitea_auth_and_url` and `resolve_bitbucket_auth_and_url` (`core/crates/oxploy-api/src/routers/patch.rs`), through which the deploy of a `gitlab`, `gitea` or `bitbucket` compose and the clone spec of the API build its address, answer the repository of the compose as it is written where it is a URL of its own (`is_own_url`), as the deploy of an application does (`build_git_url`), and build `{base}/{owner}/{repository}.git` only where it is a name.
- **Acceptance:** A `gitlab` compose naming an account and whose `gitlab_repository` is `https://git.example.com/group/project.git` is cloned by its deploy and by the clone spec of the API from that address, and one whose `gitlab_repository` is `project` is cloned from the GitLab of its account as before.
- **Verify:** `cargo test -p oxploy-jobs compose_git_url_own_repository`
- **Size:** S
- **Implemented:** 2026-12-07. Verification is deferred to the final pass (D-21). Check first that a `gitlab` compose naming an account and whose `gitlab_repository` is `https://git.example.com/group/project.git` is cloned by its deploy in the worker from that address, with the token of its account where it is on the GitLab of that account and without it where it is on another host, that the clone spec of the API hands that address and withholds the token the same way, and that one whose `gitlab_repository` is `project` is cloned from the GitLab of its account as before.

### P10.S56 — Answer a repository of a `github` source that is a URL of its own as the deploy of an application answers it
- **Features:** GIT-072
- **Depends on:** P10.S14, P10.S18
- **Do:** Have `resolve_github_auth_and_url` (`core/crates/oxploy-api/src/routers/patch.rs`), through which the clone spec of the API of a `github` application and of a `github` compose builds its address, and `build_compose_git_url` (`core/crates/oxploy-jobs/src/deploy.rs`) for a `github` compose, answer the repository of the source as it is written where it is a URL of its own (`is_own_url`), as the deploy of an application does (`build_git_url`), and build `{base}/{owner}/{repository}.git` only where it is a name, so that a `github` source whose `repository` is a URL is cloned from it by the API and by the worker alike.
- **Acceptance:** A `github` application whose `repository` is `https://github.com/acme/api.git` is cloned by the working copy of its patch editor from that address, as its deploy is, and a `github` compose whose `repository` is that address is cloned from it by the clone spec of the API and by its deploy in the worker.
- **Verify:** `cargo test -p oxploy-api github_clone_spec_own_repository`
- **Size:** S
- **Implemented:** 2026-12-07. Verification is deferred to the final pass (D-21). Check first that a `github` application whose `repository` is `https://github.com/acme/api.git` has the clone spec of the patch editor hand that address, as the deploy of the application in the worker builds it, and that a `github` compose whose `repository` is that address is handed it by the clone spec of the API and cloned from it by its deploy in the worker; then that one whose `repository` is `api` is still cloned from `https://github.com/{owner}/api.git`, or from the pages of the GitHub of its account where it is on GitHub Enterprise Server, and that the installation token of that account goes to none of the clones of an address on another host.

### P10.S57 — Ask of the repository of a `github` application through an account of its own instance alone where the account it names cannot be used
- **Features:** GIT-073
- **Depends on:** P10.S54
- **Do:** Have `repository_account` (`core/crates/oxploy-api/src/routers/github.rs`), through which `pull_request_of` and `fork_preview` (`github.rs`) ask of the repository of an application that names an account, take, where the account the application names is gone or its client cannot be built, the first account whose client can be built among those on the host of that application alone (the pages of its GitHub, `on_came_from`), which is github.com where its account is gone, so that the application is asked of GitHub through an account of its own instance alone.
- **Acceptance:** A `github` application of github.com whose account's private key cannot be read, where an account on GitHub Enterprise Server is configured, has `POST /applications/{id}/preview-deploy` answer that the App of its own account cannot be used, and nothing is asked of that server.
- **Verify:** `cargo test -p oxploy-api repository_account_stays_on_its_instance`
- **Size:** S
- **Implemented:** 2026-12-07. Verification is deferred to the final pass (D-21). Check first that a `github` application of github.com whose account's private key cannot be read, where an account on GitHub Enterprise Server is configured, has `POST /applications/{id}/preview-deploy` answer why the App of its own account could not be used with nothing asked of that server; then that one whose account is gone is asked through the first account on github.com whose client can be built, and one on GitHub Enterprise Server whose account cannot be used is asked through no account on github.com.

### P10.S58 — Answer the repository link of a source of GitLab, Gitea or Bitbucket that is a URL of its own as its clone goes to it
- **Features:** GIT-074
- **Depends on:** P10.S22, P10.S55
- **Do:** Have `application_repo_url` and `compose_repo_url` (`core/crates/oxploy-api/src/routers/github.rs`), through which `repo_url` of `ApplicationResponse` and of `ComposeResponse` is read, answer, for a `gitlab`, `gitea` or `bitbucket` source whose repository is a URL of its own (`oxploy_jobs::deploy::is_own_url`), that address as it is written, as the `repo_url` of a `git` source names its Git URL (GIT-042) and as its clone goes to it (`build_git_url` and `build_compose_git_url`), and the link on the pages of its host only where the repository is a name.
- **Acceptance:** A `gitlab` application and a `gitlab` compose whose `gitlab_repository` is `https://git.example.com/group/project.git` answer `repo_url` as that address on `GET /applications/{id}` and `GET /composes/{id}` and in their lists, and one whose `gitlab_repository` is `project` answers the link on the GitLab of its account as before.
- **Verify:** `cargo test -p oxploy-api repo_url_of_own_repository`
- **Size:** S
- **Implemented:** 2026-12-07. Verification is deferred to the final pass (D-21). Check first that a `gitlab` application and a `gitlab` compose whose `gitlab_repository` is `https://git.example.com/group/project.git` answer `repo_url` as that address on `GET /applications/{id}`, `GET /composes/{id}` and in their lists, and that one whose `gitlab_repository` is `project` answers the link on the GitLab of its account as before; then that the shared `repository` is answered the same way where the column of the host holds nothing, that a `gitea` or `bitbucket` source answers its address, and that a `github` source whose `repository` is a URL of its own still answers the link on its GitHub (GIT-075, P10.S59).

### P10.S59 — Answer the repository link of a `github` source that is a URL of its own as its clone goes to it
- **Features:** GIT-075
- **Depends on:** P10.S17, P10.S56
- **Do:** Have `application_repo_url` and `compose_repo_url` (`core/crates/oxploy-api/src/routers/github.rs`), through which `repo_url` of `ApplicationResponse` and of `ComposeResponse` is read, answer, for a `github` source whose `repository` is a URL of its own (`oxploy_jobs::deploy::is_own_url`), that address as it is written, as the `repo_url` of a `git` source names its Git URL (GIT-042) and as its clone goes to it (`build_git_url` and `build_compose_git_url`, GIT-072), and the link on the pages of its GitHub only where the repository is a name.
- **Acceptance:** A `github` application and a `github` compose whose `repository` is `https://github.com/acme/api.git` answer `repo_url` as that address on `GET /applications/{id}` and `GET /composes/{id}` and in their lists, and one whose `repository` is `api` answers the link on the GitHub of its account as before.
- **Verify:** `cargo test -p oxploy-api github_repo_url_of_own_repository`
- **Size:** S
- **Implemented:** 2026-12-07. Verification is deferred to the final pass (D-21). Check first that a `github` application and a `github` compose whose `repository` is `https://github.com/acme/api.git` answer `repo_url` as that address on `GET /applications/{id}`, `GET /composes/{id}` and in their lists, and that one whose `repository` is `api` answers the link on the GitHub of its account as before; then that a source of the three other hosts still answers as P10.S58 says, and that the address is answered too where the account is gone or no owner is named.
