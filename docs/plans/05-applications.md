# P05 — Applications and builds

**Depends on:** P00, P01, P02, P03, P04, P10

**Goal:** any app from any source builds with any builder that Dokploy or Coolify supports.

**Done means:** every builder and source below has a passing E2E scenario, and every option has a test that inspects the result.

## Feature status

### Application lifecycle

| ID | Feature | Src | Status | Evidence / gap | Step |
|---|---|---|---|---|---|
| APP-001 | Create, read, update, delete | DC | ✅ | `core/crates/oxploy-api/src/routers/application.rs:482`; live, and delete leaves nothing behind | — |
| APP-002 | Deploy, redeploy, stop, start, reload | DC | ✅ | `core/crates/oxploy-jobs/src/deploy.rs:202`; live once the network exists (REP-011); stop/start proven on the wire by `core/crates/oxploy-api/tests/api_project_tests.rs` — audit 1: the test's daemon-presence check pinged nothing (`connect_defaults().is_ok()` only proves the client constructs, so a host with a socket but a dead daemon expected 200 against the handlers' honest 500, D-13); presence is now ping-verified on the state's own client, and a regression test pins the dead-daemon world (detection says absent, stop and start answer 500) | — |
| APP-003 | Search | D | ✅ | `GET /applications/search` | — |
| APP-004 | Move to another environment | DC | ✅ | `POST /applications/{id}/move` | — |
| APP-005 | Move to another server, with data | DC | ❌ | Dokploy `transfer.start`, Coolify `MigrateResourceToDestination`; nothing here | P05.S09 |
| APP-006 | Clone an application | C | ❌ | Coolify `/applications/{uuid}/clone`; no route | P05.S09 |
| APP-007 | Runtime logs | DC | ✅ | `GET /applications/{id}/logs`; WS stream | — |
| APP-008 | Automatic rollback snapshot on every deploy | DC | 🟡 | Rollback rows are only created by `core/crates/oxploy-api/src/routers/rollbacks.rs:70`; the deploy never creates one | P05.S07 |
| APP-009 | Roll back to a previous version | DC | 🟡 | `core/crates/oxploy-api/src/routers/rollbacks.rs:124` works only on manually created rows | P05.S07 |
| APP-010 | Pre-deploy and post-deploy commands | C | ❌ | No columns; Coolify `pre_deployment_command` | P05.S08 |
| APP-011 | Deploy by token | DC | ✅ | `POST /deploy/{refresh_token}`, rate limited | — |
| APP-012 | Watch paths | DC | ✅ | `core/crates/oxploy-api/src/routers/git_provider.rs:199` | — |
| APP-013 | Skip deploy on `[skip ci]` | DC | ✅ | `core/crates/oxploy-api/src/routers/gitlab.rs:461` | — |
| APP-014 | Git patches on deploy | D | ✅ | Applied at `core/crates/oxploy-jobs/src/deploy.rs:67` | — |
| APP-015 | Patch editor: browse repo, save a file as a patch | D | ❌ | Upstream `patch.readRepoFile`, `saveFileAsPatch`; CRUD and apply only | P05.S10 |
| APP-016 | Nginx quickstart | D | ✅ | `POST /applications/nginx-quickstart` | — |
| APP-017 | Per-app proxy config read and edit | D | ✅ | `core/crates/oxploy-api/src/routers/application.rs:1555` | — |
| APP-018 | Per-app monitoring | D | ✅ | `GET /applications/{id}/monitoring` | — |
| APP-019 | Force rebuild without cache | DC | ✅ | `clean_cache`: `core/crates/oxploy-jobs/src/job.rs:65` | — |
| APP-020 | Check for a newer image and redeploy automatically | K | ❌ | `ref/komodo/docsite/docs/deploy/auto-update.md` | P05.S11 |
| APP-021 | Adopt a running container as a managed app | KT | ❌ | `ref/komodo/client/core/rs/src/api/write/deployment.rs`, `ref/temps/crates/temps-import-docker` | P05.S11 |
| APP-022 | Service dependencies: redeploying one redeploys its dependents | KP | ❌ | `ref/pier/crates/pier-core/src/api/dependencies.rs`, `ref/komodo/docsite/docs/automate/sync-resources.md` | P05.S12 |

### Preview deployments

| ID | Feature | Src | Status | Evidence / gap | Step |
|---|---|---|---|---|---|
| PRV-001 | Preview deploy per pull request | DC | ✅ | `core/crates/oxploy-jobs/src/deploy.rs:1242`; webhook trigger at `core/crates/oxploy-api/src/routers/git_provider.rs:441` | — |
| PRV-002 | Preview domain, env, build args | DC | ✅ | `preview_*` columns are read by the preview path | — |
| PRV-003 | PR status comment | DC | ✅ | `core/crates/oxploy-api/src/routers/github.rs:274` | — |
| PRV-004 | Tear down on PR close | DC | 🟡 | Delete route exists; close-event cleanup needs proof | P05.S06 |
| PRV-005 | Redeploy a preview | D | ❌ | Upstream `previewDeployment.redeploy`; no route | P05.S06 |
| PRV-006 | Preview limit | D | 🟡 | `preview_limit` column exists; enforcement unproven | P05.S06 |
| PRV-007 | Only collaborators can trigger | DC | 🟡 | `preview_require_collaborator_permissions` column; needs a test | P05.S06 |
| PRV-008 | Preview URL template | C | ❌ | Coolify `preview_url_template` | P05.S06 |
| PRV-009 | Public PR deployments toggle | C | ❌ | Coolify `is_pr_deployments_public_enabled` | P05.S06 |
| PRV-010 | Manual preview deploy from the API | C | 🟡 | `POST /applications/{id}/preview-deploy` exists; no PR-number input | P05.S06 |

### Sources

| ID | Feature | Src | Status | Evidence / gap | Step |
|---|---|---|---|---|---|
| SRC-001 | Public Git URL | DC | ✅ | Live on Linux in `scripts/smoke.sh`: builds from a local smart-HTTP repository written by the test, set through `custom_git_url`. No third-party repository was used | — |
| SRC-002 | Private Git with deploy key | DC | 🟡 | The URL bug is fixed, and the key is resolved in `core/crates/oxploy-jobs/src/deploy.rs`. Not run live with a real private repository | P05.S05 |
| SRC-003 | GitHub, GitLab, Gitea, Bitbucket | DC | ✅ | Clone with provider token; `save-*-provider` routes | — |
| SRC-004 | Docker image | DC | ✅ | `core/crates/oxploy-jobs/src/deploy.rs:1918`; live | — |
| SRC-005 | Inline Dockerfile | C | ❌ | Coolify `/applications/dockerfile`; `dockerfile` here is a path | P05.S03 |
| SRC-006 | Zip upload ("drop") | D | ❌ | `core/crates/oxploy-api/src/routers/application.rs:1637` takes a path, not an upload | P05.S04 |
| SRC-007 | Git submodules | DC | ✅ | `core/crates/oxploy-infra/src/git/mod.rs:8` | — |
| SRC-008 | Git LFS | C | ❌ | No LFS handling in the clone path | P05.S05 |
| SRC-009 | Shallow clone | C | ❌ | No depth option | P05.S05 |
| SRC-010 | Clone a specific commit | C | ❌ | Coolify `git_commit_sha` | P05.S05 |

### Builders

| ID | Feature | Src | Status | Evidence / gap | Step |
|---|---|---|---|---|---|
| BLD-001 | Dockerfile | DC | ✅ | `core/crates/oxploy-jobs/src/build.rs:73`; live, from a local Git repo | — |
| BLD-002 | Nixpacks | DC | 🟡 | `core/crates/oxploy-jobs/src/build.rs:412`; needs the binary, so unproven without the image | P05.S01 |
| BLD-003 | Static site | DC | ✅ | `core/crates/oxploy-jobs/src/build.rs:430` | — |
| BLD-004 | Railpack | DC | ❌ | Error stub: `core/crates/oxploy-jobs/src/build.rs:553` | P05.S01 |
| BLD-005 | Heroku buildpacks | D | ❌ | Error stub: `core/crates/oxploy-jobs/src/build.rs:572` | P05.S02 |
| BLD-006 | Paketo buildpacks | D | ❌ | Error stub: `core/crates/oxploy-jobs/src/build.rs:590` | P05.S02 |
| BLD-007 | Build args and build secrets | DC | ✅ | `core/crates/oxploy-jobs/src/build.rs:102` | — |
| BLD-008 | Dockerfile target stage and context path | DC | ✅ | `core/crates/oxploy-jobs/src/deploy.rs:170` | — |
| BLD-009 | Publish directory and SPA fallback | DC | ✅ | `core/crates/oxploy-jobs/src/build.rs:430` | — |
| BLD-010 | Push image to a registry | DC | ✅ | `core/crates/oxploy-jobs/src/deploy.rs:435` | — |
| BLD-011 | Install, build and start command overrides | C | ❌ | Coolify `install_command`, `build_command`, `start_command` | P05.S03 |
| BLD-012 | Base directory | DC | ✅ | `build_path` columns | — |
| BLD-013 | Choice of static server image | C | ❌ | Coolify `static_image` | P05.S03 |
| BLD-014 | Custom nginx config | C | ❌ | Coolify `custom_nginx_configuration` | P05.S03 |
| BLD-015 | Include source commit in build | C | ❌ | Coolify `include_source_commit_in_build` | P05.S03 |
| BLD-016 | Control over injecting build args | C | ❌ | Coolify `inject_build_args_to_dockerfile` | P05.S03 |
| BLD-017 | Debug build output | C | ❌ | Coolify `is_debug_enabled` | P05.S03 |
| BLD-018 | Build cache cleanup per app type | D | ✅ | `cleanup_cache_*` in `core/crates/oxploy-infra/src/db/entities/web_server_settings.rs` | — |
| BLD-019 | Multi-platform images with Buildx | K | ❌ | `ref/komodo/docsite/docs/build.md` | P05.S13 |
| BLD-020 | Versioned image tags: auto-increment, commit hash, postfix | K | ❌ | `ref/komodo/docsite/docs/build.md` | P05.S13 |
| BLD-021 | A build as its own resource that deployments can follow | K | ❌ | `ref/komodo/client/core/rs/src/api/execute/build.rs`, `ref/komodo/client/core/rs/src/api/write/build.rs` | P05.S13 |
| BLD-022 | On-demand cloud builders: start an instance, build, terminate | K | ❌ | `ref/komodo/bin/core/src/cloud/aws` | P05.S14 |
| BLD-023 | Build statistics | K | ❌ | `ref/komodo/client/core/rs/src/api/read/build.rs` | P05.S13 |
| BLD-024 | Framework and monorepo detection presets | T | ❌ | `ref/temps/crates/temps-presets/src` | P05.S15 |
| BLD-025 | Builder memory warnings and a parallel build cap | P | ❌ | `ref/pier/crates/pier-core/src/api/settings_railpack.rs` | P05.S15 |
| BLD-026 | Register images built by external CI, with scoped tokens | T | ❌ | `ref/temps/crates/temps-ci-tokens` | P05.S15 |

## Steps

### P05.S01 — Ship and prove Nixpacks and Railpack
- **Features:** BLD-002, BLD-004
- **Depends on:** P04.S01
- **Files:** `core/crates/oxploy-jobs/src/build.rs`, `core/Dockerfile`
- **Refs:** `ref/dokploy/packages/server/src/utils/builders/railpack.ts`, `ref/dokploy/packages/server/src/utils/builders/nixpacks.ts`
- **Do:** Add the `railpack` CLI to the image, pinned with a checksum, next to `nixpacks`. On remote servers, install both during provisioning (P11.S02). Implement `build_railpack`: run `railpack prepare`, then build with BuildKit. Honor `railpack_version`. Warn in the deploy log when the host has under 4 GB of RAM, a limit Pier documents.
- **Acceptance:** One sample app builds and serves through each builder, inside the published image.
- **Verify:** `just e2e app_git_nixpacks app_git_railpack`
- **Size:** M

### P05.S02 — Heroku and Paketo buildpacks
- **Features:** BLD-005, BLD-006
- **Depends on:** P05.S01
- **Refs:** `ref/dokploy/packages/server/src/utils/builders/heroku.ts`, `ref/dokploy/packages/server/src/utils/builders/paketo.ts`
- **Do:** Add the `pack` CLI. Implement both with `pack build` and the right builder image, honoring `heroku_version`, env and build args. Remove the stub errors and the "unsupported" list in `core/crates/oxploy-api/src/routers/settings.rs:159`.
- **Acceptance:** A sample app builds and serves with each. `GET /settings/build-types` returns an empty `unsupported`.
- **Verify:** `just e2e app_git_heroku app_git_paketo`
- **Size:** M

### P05.S03 — Coolify build options
- **Features:** SRC-005, BLD-011, BLD-013, BLD-014, BLD-015, BLD-016, BLD-017
- **Depends on:** P05.S01
- **Refs:** `ref/coolify/app/Jobs/ApplicationDeploymentJob.php`, `ref/coolify/app/Enums/StaticImageTypes.php`
- **Do:** Add a forward migration and API fields for each option. Inline Dockerfile writes content to a temp dir and builds with no Git. Command overrides map to Nixpacks and Railpack env. Validate custom nginx config with `nginx -t` in a build step, and fail the deploy with the parser output.
- **Acceptance:** Each option has a test that proves its effect. A broken nginx config fails the deploy with a readable error, and the old version keeps serving.
- **Verify:** `just e2e app_build_options`
- **Size:** M

### P05.S04 — Zip upload
- **Features:** SRC-006
- **Depends on:** P02.S03
- **Refs:** `ref/dokploy/packages/server/src/utils/builders/drop.ts`
- **Do:** Replace the fake handler with a multipart `POST /applications/{id}/upload`. Limit the size with a setting (default 500 MB), reject path traversal and symlinks during extraction, extract to a job temp dir, then run the normal build path. `upload.rs` on `implementation` (P00.S07) carries 40 traversal, zip-slip, symlink and null-byte cases to take with it.
- **Acceptance:** A zip deploys. Tests reject `../` entries, symlinks that escape, and oversize uploads.
- **Verify:** `cargo test -p oxploy-infra upload_ && just e2e app_zip_upload`
- **Size:** M

### P05.S05 — Git options
- **Features:** SRC-002, SRC-008, SRC-009, SRC-010
- **Depends on:** P03.S02
- **Files:** `core/crates/oxploy-infra/src/git/mod.rs`
- **Do:** `git2` has no LFS support, so use the `git` CLI for LFS repos. Add shallow clone (on by default, as in Coolify) and pin-to-commit. Provisioning installs `git-lfs`.
- **Acceptance:** A private repo clones with a deploy key. An LFS repo materializes real files. A shallow clone has one commit. A pinned commit deploys that commit.
- **Verify:** `just e2e git_options`
- **Size:** S

### P05.S06 — Finish preview deployments
- **Features:** PRV-004, PRV-005, PRV-006, PRV-007, PRV-008, PRV-009, PRV-010
- **Depends on:** P10.S02
- **Refs:** `ref/coolify/app/Jobs/ProcessGithubPullRequestWebhook.php`, `ref/coolify/app/Actions/Application/CleanupPreviewDeployment.php`
- **Do:** On PR close, remove service, domain, image and build dir. Enforce `preview_limit` and return a clear PR comment when over it. Check collaborator permission before building a PR from a fork, and post a blocked comment otherwise. Add a URL template with `{{pr_id}}` and `{{domain}}`.
- **Acceptance:** Open, push and close a PR against a fake GitHub: build, rebuild, then zero leftover Docker objects. A non-collaborator's PR does not build.
- **Verify:** `just e2e preview_lifecycle preview_fork_blocked`
- **Size:** M

### P05.S07 — Real rollback
- **Features:** APP-008, APP-009
- **Depends on:** P04.S01
- **Refs:** `ref/coolify/app/Actions/Application/GetRollbackImages.php`, `ref/dokploy/apps/dokploy/server/api/routers/rollbacks.ts`
- **Do:** When `rollback_active` is on, each successful deploy records the image, the full app config and the deployment id. Honor `rollback_registry_id`, and keep images from being pruned. Keep the last N (a setting). Restore redeploys the recorded image and config with no rebuild.
- **Acceptance:** Deploy v1, then v2, then roll back: v1 serves without a build. A pruning run keeps retained images.
- **Verify:** `just e2e app_rollback`
- **Size:** M

### P05.S08 — Pre and post deploy commands
- **Features:** APP-010
- **Depends on:** P04.S03
- **Do:** Add a command and a target container for each hook. Pre-deploy runs in the old container, if there is one, and post-deploy in the new one. A pre-deploy failure aborts the deploy, and a post-deploy failure marks it failed while leaving the new version live. Stream output to the deploy log.
- **Acceptance:** Each hook's output appears in the log. A pre-deploy failure leaves the old version untouched.
- **Verify:** `just e2e app_deploy_hooks`
- **Size:** S

### P05.S09 — Clone and move between servers
- **Features:** APP-005, APP-006, DBS-024
- **Depends on:** P03.S02, P03.S09
- **Refs:** `ref/coolify/app/Actions/Shared/MigrateResourceToDestination.php`, `ref/coolify/app/Jobs/FinalizeResourceMigrationJob.php`, `ref/dokploy/apps/dokploy/server/api/routers/transfer.ts`
- **Do:** Clone copies config, env, mounts and, by option, volume data; domains are cleared to avoid conflicts. Move stops the source, copies volumes with `tar` over SSH, starts the target, verifies, then removes the source. The move is resumable, and a failure before the verify step leaves the source intact. Applies to applications, compose and databases.
- **Acceptance:** A DB-backed app moves from node A to B with data intact. Killing the move midway leaves A's copy working.
- **Verify:** `just e2e two_node_resource_move`
- **Size:** XL

### P05.S10 — Patch editor
- **Features:** APP-015
- **Depends on:** P05.S05
- **Refs:** `ref/dokploy/apps/dokploy/server/api/routers/patch.ts`
- **Do:** Add routes that keep a working copy per app: ensure repo, list directories, read a file, save an edited file as a patch, mark a file for deletion, toggle a patch, clean repos. Contain all paths with `SafePath`. The seven routes exist on `implementation` (P00.S07) with no tests of their own, so write them when taking the code.
- **Acceptance:** Edit a file through the API, and the next deploy includes the change. A traversal path returns 400.
- **Verify:** `just e2e patch_workflow`
- **Size:** M

### P05.S11 — Image updates and adoption
- **Features:** APP-020, APP-021
- **Depends on:** P05.S07
- **Do:** Poll the registry digest for image-based apps. Offer per-app modes: off, notify, redeploy. Add a global run-now. Add an endpoint that turns a container found on a server into a managed app, copying image, env, ports, mounts and labels.
- **Acceptance:** Pushing a new digest to a local registry redeploys an app in redeploy mode, and only sends an alert in notify mode. An adopted container survives a redeploy with the same settings.
- **Verify:** `just e2e image_auto_update adopt_container`
- **Size:** M

### P05.S12 — Service dependencies
- **Features:** APP-022
- **Depends on:** P02.S03
- **Do:** Add dependency edges within a project, rejecting cycles on write. A deploy of a service queues its dependents in order, after the first is healthy.
- **Acceptance:** A cycle gets `422`. Redeploying A redeploys B after A is healthy, and a failed A stops the chain.
- **Verify:** `just e2e service_dependencies`
- **Size:** S

### P05.S13 — Builds as a resource
- **Features:** BLD-019, BLD-020, BLD-021, BLD-023
- **Depends on:** P05.S01
- **Do:** Add a `build` resource with source, builder, tag rules and registry. A deployment may follow a build and take its newest version. Add Buildx for multi-platform output. Add monthly build counts and duration.
- **Acceptance:** A build produces `linux/amd64` and `linux/arm64` manifests. Versions increment. A following deployment picks up the new version. Stats show the run.
- **Verify:** `just e2e build_resource`
- **Size:** L

### P05.S14 — On-demand cloud builders
- **Features:** BLD-022
- **Depends on:** P03.S06
- **Do:** Add a builder type that starts a cloud instance, connects through `ServerContext`, builds, and always terminates the instance, including after a failed build or a panel restart. Design from Komodo's docs only, because its code is GPL. Start with AWS, behind a provider trait.
- **Acceptance:** Against a fake cloud API, every path ends with the instance terminated. A panel restart mid-build still terminates it.
- **Verify:** `cargo test -p oxploy-jobs cloud_builder_`
- **Size:** L

### P05.S15 — Build presets and external images
- **Features:** BLD-024, BLD-025, BLD-026
- **Depends on:** P05.S01
- **Do:** Detect the framework and monorepo layout from a repository and prefill build settings. Temps' MIT or Apache presets may be reused with attribution. Warn when the host has too little memory for the chosen builder, and cap parallel builds per server. Add scoped CI tokens that register an already-built image against an app.
- **Acceptance:** Fixture repos for Next.js, Vite, Go, Python, Rust and a pnpm workspace get correct settings. A host under the limit shows a warning. A CI token can only touch its own app.
- **Verify:** `cargo test -p oxploy-jobs preset_`
- **Size:** L
