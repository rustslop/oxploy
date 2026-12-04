# P05 — Applications and builds

**Depends on:** P00, P01, P02, P03, P04, P10

**Goal:** any app from any source builds with any builder that Dokploy or Coolify supports.

**Done means:** every builder and source below has a passing E2E scenario, and every option has a test that inspects the result.

## Feature status

### Application lifecycle

| ID | Feature | Src | Status | Evidence / gap | Step |
|---|---|---|---|---|---|
| APP-001 | Create, read, update, delete | DC | ✅ | `core/crates/oxploy-api/src/routers/application.rs:482`; live, and delete leaves nothing behind | — |
| APP-002 | Deploy, redeploy, stop, start, reload | DC | ✅ | `core/crates/oxploy-jobs/src/deploy.rs:202`; live once the network exists (REP-011); stop/start proven on the wire by `core/crates/oxploy-api/tests/api_project_tests.rs` — audit 1: the test's daemon-presence check pinged nothing (`connect_defaults().is_ok()` only proves the client constructs, so a host with a socket but a dead daemon expected 200 against the handlers' honest 500, D-13); presence is now ping-verified on the state's own client, and a regression test pins the dead-daemon world (detection says absent, stop and start answer 500); audit 3: a 500 from stop on a daemon that was up was seen in the proof of P01.S14 and is APP-023's row now | — |
| APP-003 | Search | D | ✅ | `GET /applications/search` | — |
| APP-004 | Move to another environment | DC | ✅ | `POST /applications/{id}/move` | — |
| APP-005 | Move to another server, with data | DC | 🟡 | Implemented in the commit of P05.S09 on 2026-12-03: `POST /{resource}/{id}/move-server` and `/transfers/*` (`core/crates/oxploy-api/src/routers/transfer.rs`) enqueue a resumable `resource_transfer` job backed by `resource_transfer` checkpoints (forward migration `m20261203_000014`) across applications, compose stacks and all six databases. The worker (`core/crates/oxploy-jobs/src/transfer.rs`) stops the source, streams volumes and bind mounts with `tar` over SSH and SHA-256 tree checksums, starts and verifies the target, atomically switches the DB server pointer, and only then removes the source; any failure, cancel or worker crash before verify keeps the source intact and restarts it. Not yet verified: that is the final pass (D-21). | P05.S09 |
| APP-006 | Clone an application | C | 🟡 | Implemented in the commit of P05.S09 on 2026-12-03: `POST /applications/{id}/clone`, `POST /compose/{id}/clone` and `POST /transfers/clone` (`core/crates/oxploy-api/src/routers/transfer.rs`) copy config, env, mounts (rewriting named volumes to avoid sharing), middleware and patches while clearing domains to avoid conflicts. Setting `copy_volume_data` queues a `resource_transfer` job (`202`) that streams volumes with checksums (`core/crates/oxploy-jobs/src/transfer.rs`). Not yet verified: that is the final pass (D-21). | P05.S09 |
| APP-007 | Runtime logs | DC | ✅ | `GET /applications/{id}/logs`; WS stream | — |
| APP-008 | Automatic rollback snapshot on every deploy | DC | 🟡 | Implemented in ca47e8a on 2026-12-03: applications carry `rollback_active` and `rollback_registry_id`, platform settings carry `rollback_retention_count` (default 10, forward migration `m20261203_000012`), and a non-preview deploy of an application with `rollback_active` on stores its deployment id, version, image and runtime config, ports, mounts and resolved env in a `rollback` row, pushing the image to `rollback_registry_id` when set (a docker-source app without one gets a local `oxploy-rollback/<app>:vN` tag) and deleting snapshots beyond N (`core/crates/oxploy-jobs/src/rollback.rs`). Cleanup and the image-prune endpoints keep every image a snapshot names (`core/crates/oxploy-jobs/src/cleanup.rs`); read, not run: an application deployed to several servers (RUN-025) records every snapshot as version 1 and prunes none, and a failed push to the rollback registry fails a deploy that is already live. Not yet verified: that is the final pass (D-21). | P05.S07 |
| APP-009 | Roll back to a previous version | DC | 🟡 | Implemented in ca47e8a on 2026-12-03: `POST /rollbacks/{id}/restore` (`core/crates/oxploy-api/src/routers/rollbacks.rs`) answers `202` with the deployment and job ids and queues a deploy job carrying `rollback_id`, which deploys the recorded image, pulled only when absent locally, with the recorded env, ports, mounts and application options, and no clone and no build (`core/crates/oxploy-jobs/src/deploy.rs`). The application row's config is not changed, so domains are read as they are at restore time and the next normal deploy uses the config in the database. Not yet verified: that is the final pass (D-21). | P05.S07 |
| APP-010 | Pre-deploy and post-deploy commands | C | 🟡 | Implemented in the commit of P05.S08 on 2026-12-03: applications carry `pre_deploy_command`, `pre_deploy_container`, `post_deploy_command` and `post_deploy_container` (forward migration `m20261203_000013`; on create, update and the GET response, with a target container but no command a 422), and the deploy job (`core/crates/oxploy-jobs/src/deploy_hooks.rs`) runs the pre-deploy command through `sh -c` in a running container of the old version before anything is built, where a failure, or a command with no container it can run in, aborts the deploy, and the post-deploy command in a container of the new version once it is ready, where a failure marks the deployment failed and leaves the new version live; what either writes is streamed to the deploy log and each has an hour. With several containers of one kind running, the target names one by its full name or the start of it (`oxploy-app.1` for a Swarm task), and without a matching one the hook fails naming those that run. Not yet verified: that is the final pass (D-21). | P05.S08 |
| APP-011 | Deploy by token | DC | ✅ | `POST /deploy/{refresh_token}`, rate limited | — |
| APP-012 | Watch paths | DC | ✅ | `core/crates/oxploy-api/src/routers/git_provider.rs:199` | — |
| APP-013 | Skip deploy on `[skip ci]` | DC | ✅ | `core/crates/oxploy-api/src/routers/gitlab.rs:461` | — |
| APP-014 | Git patches on deploy | D | ✅ | Applied at `core/crates/oxploy-jobs/src/deploy.rs:67` | — |
| APP-015 | Patch editor: browse repo, save a file as a patch | D | 🟡 | Implemented in the commit of P05.S10 on 2026-12-03: added the seven patch-editor operations (ensure-repo, repo-directories, repo-file, save-file, mark-deletion, toggle, clean-repos) plus entity-scoped patch listing under `/applications/{id}/patches/*`, `/compose/{id}/patches/*` and `/patches/*` (`core/crates/oxploy-api/src/routers/patch.rs`), keeping a per-entity Git working copy under `{data_dir}/patch-repos/{kind}/{app_name}/code` with `OxployPath` and symlink-escape containment (`core/crates/oxploy-infra/src/git/patch.rs`). Not yet verified: that is the final pass (D-21). | P05.S10 |
| APP-016 | Nginx quickstart | D | ✅ | `POST /applications/nginx-quickstart` | — |
| APP-017 | Per-app proxy config read and edit | D | ✅ | `core/crates/oxploy-api/src/routers/application.rs:1555` | — |
| APP-018 | Per-app monitoring | D | ✅ | `GET /applications/{id}/monitoring` | — |
| APP-019 | Force rebuild without cache | DC | ✅ | `clean_cache`: `core/crates/oxploy-jobs/src/job.rs:65` | — |
| APP-020 | Check for a newer image and redeploy automatically | K | 🟡 | Implemented in the commit of P05.S11 on 2026-12-03: applications carry `image_update_mode` (`off`, `notify` or `redeploy`; an unknown value is a 422) and `image_digest` (forward migration `m20261203_000015`), and a check (`core/crates/oxploy-api/src/routers/image_update.rs`), run by the server every five minutes and by `POST /applications/image-update/run`, asks the registry for the digest of the image's tag (`RegistryClient::tag_digest`, with the Bearer token flow Docker Hub asks for) and, when it differs from the last digest seen or, at the first check, from the image on the application's server, records it and tells the channels subscribed to the `image_update_available` event, and in `redeploy` mode also queues a deploy of a running application. A digest-pinned image is skipped, and a deploy the check queued that fails is not queued again until the tag moves. Not yet verified: that is the final pass (D-21). | P05.S11 |
| APP-021 | Adopt a running container as a managed app | KT | 🟡 | Implemented in the commit of P05.S11 on 2026-12-03: `POST /applications/adopt` (`core/crates/oxploy-api/src/routers/adopt.rs`) inspects the container on its server through `ServerContext` and copies its image, env, published ports, bind and volume mounts, labels (not Traefik's, Caddy's or Docker's), entrypoint (only one that parses back into the same words) and command into a new docker-source application, refusing with 409 a container Oxploy already manages. The container is left running untouched, as Temps' importer does, so the first deploy needs it stopped first when it publishes ports. Not yet verified: that is the final pass (D-21). | P05.S11 |
| APP-022 | Service dependencies: redeploying one redeploys its dependents | KP | 🟡 | Implemented in f6f7091 on 2026-12-03: project-scoped `service_dependency` edges (forward migration `m20261203_000016`, removed with a deleted application, compose stack or project) with routes to list, add and remove them under `/projects/{id}/dependencies`, `/applications/{id}/dependencies` and `/compose/{id}/dependencies` (`core/crates/oxploy-api/src/routers/dependencies.rs`), where a self-dependency, a service of another project or a cycle answers `422` (`core/crates/oxploy-domain/src/service_dependency.rs`), checked and inserted in one transaction under the project's row lock, and an edge that stands already `409`. Every ordinary deploy of an application, a compose stack or a database carries its dependents in topological order on its job, and a worker that ends that job well queues the first of them with the rest (`core/crates/oxploy-jobs/src/dependencies.rs`, `core/crates/oxploy-jobs/src/worker.rs`); a failed or cancelled deploy queues nothing, an application on several servers starts its chain once every part is done, a preview deploy carries none, and only an application's deploy waits for health, so a compose or database trigger starts its chain as soon as its commands return; a dependent application on several servers is redeployed on its primary server only, and a dependent that cannot be queued is written to the trigger's deploy log and the server log without failing the trigger. Not yet verified: that is the final pass (D-21). | P05.S12 |
| APP-023 | Stop and start ask again when the daemon fails on the service | O | ✅ | P05.S16, closed 2026-12-02. Audit 3. Found in the proof of P01.S14, which wrote it down as an unrelated transient 500. In one run of the smoke on the Docker test bed the server answered `POST /applications/{id}/stop` with 500 from a daemon that was up, and the smoke's line said `FAIL   stop scales to zero: expected '0/0', got '1/1'` and nothing else (TST-025). What the daemon said is not known and cannot be recovered. The server log of the run kept three lines, one of them `tower_http`'s `response failed classification=Status code: 500 Internal Server Error latency=231 ms` four minutes in, where the lifecycle section falls, and none from the handler, which logged nothing; the route is read from the time, since neither the handler nor the smoke wrote it down. A 500 keeps its detail off the wire on purpose (`ApiError::Internal` answers `An unexpected error occurred` whatever it was given: `core/crates/oxploy-api/src/error.rs`). What the code did is known: `stop` and `start` (`core/crates/oxploy-api/src/routers/application.rs`) asked once whether the service was there and scaled it once, and answered 500 for any failure of that which was not a 404 or a 503. A scale is a read and then a write of what was read: a Swarm manager answers an update built on a version it has moved past with `update out of sequence`, a 500, and a read can fail the same way. Fix: both handlers go through `scale`, which tries three times at most, a quarter of a second after the first failure and half a second after the second, and only while the tries together have taken under ten seconds, so that a daemon which hangs is waited for once, as before, and not three times. A 404 or a 503 still says there is no service and is believed at once, wherever it comes. The last failure is still the answer, 500 (D-13). Every failure is written to the log with the daemon's words: two `WARN` lines and one `ERROR` line that name the service and the replicas, which the runner prints with a failed run, among the last 80 lines of the server log. Red first, against a daemon standing in on a local port (`core/crates/oxploy-api/tests/api_project_tests.rs`: an axum router that answers what it is told and remembers each request, reached through `DockerClient::connect_http`, which `core/crates/oxploy-infra/src/docker/client.rs` gains for it), with `OXPLOY_TEST_DATABASE_URL` naming the test Postgres at 127.0.0.1:55432, the handlers as they were: `stop_and_start_ask_again_when_the_daemon_fails_on_the_service_once` failed with `stop: {...,"status":500,"detail":"An unexpected error occurred"}` where 200 was expected; `a_stale_update_is_read_again_and_sent_with_the_new_version` the same; `stop_gives_up_after_three_tries` with one read where three were expected; `a_daemon_that_says_there_is_no_service_is_asked_once` passed, and pins what must not change. `1 passed; 3 failed`, exit 101. Green, the same wrapper: `test -p oxploy-api --test api_project_tests` passes 45 (41 before); `test -p oxploy-api --lib` 1062 (1060 before; the two new are the rule for trying again, and `a_scale_that_gives_up_logs_what_the_daemon_said`, which holds the log lines against a daemon that fails every read: two warnings, with `try_no=1` and `try_no=2`, and one error, each naming `oxploy-dead` and `replicas=0`); `clippy -p oxploy-api -p oxploy-infra -p oxploy-e2e --all-targets -- -D warnings` and `fmt --all -- --check` exit 0; `test -p oxploy-infra --lib` passes 133. The log is held in the crate's unit tests and could not be in that file: tracing decides a callsite's interest for the whole process on the thread that reaches it first, so beside the other stop and start tests, which reach the same lines with no subscriber, the test passed alone and failed twice in three beside them. On the wire the stand-in shows what a try is: a read, then `scale_service`'s own read for the version, then `POST /services/{name}/update?version=N&registryAuthFrom=spec`; a try whose read failed sends no update; and bollard 0.20 sends these with no version in front of the path. Mutations, each on the final code and each reverted by checksum: `SCALE_TRIES` at 1 fails three tests (500 where 200 was expected, and one read where three were); a 500 read as no service, the fake success D-13 forbids, applied by hand, fails the same three (200 where 500 was expected, and no retry on the wire); the error line not logged fails the unit test of the log, `left: 0` where `1` was expected; the ten seconds not kept to fails the unit test of the rule. A scripted run of the second mutation printed `4 passed` having rebuilt nothing, and is no evidence either way; the run by hand is. The two stop and start tests that were there still pass, so a daemon that is not there at all still gets its 500 after three refusals. Proof on a real stack, on the Docker test bed (software-emulated VM), 2026-12-02, on a fresh VM (`tb reset`: 0 containers, 0 volumes, the three default networks, Swarm inactive), through `OXPLOY_E2E_SSH`, with `CARGO` set to the cargo wrapper and `just` 1.58.0, on this tree before the commit and with no other cargo command running (the 1-minute load average 0.9 to 3.0): `just e2e smoke` printed `scenario smoke: PASS, 46 passed, 0 failed, 5 known bugs, in 969s` (1107 s for the recipe, exit 0), with `PASS   stop scales to zero` and `PASS   start restores service` in the lifecycle section, `E2E finished: no unexpected failures.`, the five known bugs as `BUG` lines and no `FAIL`, `FIXED` or `ABORT` line, and its teardown removing 3 containers and 0 networks; the daemon held 0 containers and 0 volumes afterwards. So the handlers ran on a real Swarm with the tries in place. What has not run on a real daemon is the failure itself, which none gives on demand: the three tries, the stale version and the log lines are proven against the stand-in alone. And `tb test -p oxploy-api --test api_project_tests` run in the VM, where the state's client is the real daemon and `OXPLOY_TEST_DATABASE_URL` names the host's test Postgres as the VM reaches it (10.0.2.2:55432): `45 passed; 0 failed` in 137.52 s, `api_project_tests: exit=0`, so `test_application_stop_and_start` took its real-daemon branch through `scale`: one read, the real daemon's 404, 200 and `idle`, then 200 and `running`.  Not changed: `reload` (`POST /applications/{id}/reload`) has the same shape and answers 500 at its first such failure, and the cancel of a deployment still ignores the result of its scale. Not known: what the daemon said in that run, and whether it would have said it three times. | — |

### Preview deployments

| ID | Feature | Src | Status | Evidence / gap | Step |
|---|---|---|---|---|---|
| PRV-001 | Preview deploy per pull request | DC | ✅ | `core/crates/oxploy-jobs/src/deploy.rs:1242`; webhook trigger at `core/crates/oxploy-api/src/routers/git_provider.rs:441` | — |
| PRV-002 | Preview domain, env, build args | DC | ✅ | `preview_*` columns are read by the preview path | — |
| PRV-003 | PR status comment | DC | ✅ | `core/crates/oxploy-api/src/routers/github.rs:274` | — |
| PRV-004 | Tear down on PR close | DC | 🟡 | Delete route exists; close-event cleanup needs proof. Found in P04.S10: on Standalone that route removes only a container named `{app}-preview-{id}` that no preview deploy creates (`core/crates/oxploy-api/src/routers/preview_deployment.rs`), while the deploy names it `oxploy-{app_name}-{deployment}` (`core/crates/oxploy-jobs/src/deploy.rs`), so the preview's container stays | P05.S06 |
| PRV-005 | Redeploy a preview | D | ❌ | Upstream `previewDeployment.redeploy`; no route | P05.S06 |
| PRV-006 | Preview limit | D | 🟡 | `preview_limit` column exists; enforcement unproven | P05.S06 |
| PRV-007 | Only collaborators can trigger | DC | 🟡 | `preview_require_collaborator_permissions` column; needs a test | P05.S06 |
| PRV-008 | Preview URL template | C | ❌ | Coolify `preview_url_template` | P05.S06 |
| PRV-009 | Public PR deployments toggle | C | ❌ | Coolify `is_pr_deployments_public_enabled` | P05.S06 |
| PRV-010 | Manual preview deploy from the API | C | 🟡 | `POST /applications/{id}/preview-deploy` exists; no PR-number input | P05.S06 |
| PRV-011 | A new push to a pull request rebuilds its preview | O | ❌ | Found in P04.S10: every preview deploy inserts a new `preview_deployment` row (`core/crates/oxploy-api/src/routers/git_provider.rs`, `core/crates/oxploy-api/src/routers/preview_deployment.rs`) with the subdomain the PR number always gives, and `app_name` is unique (`m20250511_000005_create_service_tables.rs`), so a `synchronize` webhook and a second manual deploy of the same PR fail on that key and queue nothing | P05.S17 |
| PRV-012 | A preview's deployment row names its preview | O | ❌ | Found in P04.S10: `new_deployment` (`core/crates/oxploy-infra/src/db/services/core.rs`) leaves `isPreviewDeployment` and `previewDeploymentId` empty and no caller sets them, so `GET /deployments/type/preview` is always empty, and the status poller counts the parent application as deploying while a preview deploys | P05.S17 |

### Sources

| ID | Feature | Src | Status | Evidence / gap | Step |
|---|---|---|---|---|---|
| SRC-001 | Public Git URL | DC | ✅ | Live on Linux in scripts/smoke.sh: builds from a local smart-HTTP repository written by the test, set through `custom_git_url`. No third-party repository was used | — |
| SRC-002 | Private Git with deploy key | DC | 🟡 | Implemented in the commit of P05.S05 on 2026-12-03: the key is resolved in `core/crates/oxploy-jobs/src/deploy.rs` and reaches both clone paths, git2 and the `git` CLI, which takes it through `GIT_SSH_COMMAND` for a Git LFS repository. Not yet verified: that is the final pass (D-21). | P05.S05 |
| SRC-003 | GitHub, GitLab, Gitea, Bitbucket | DC | ✅ | Clone with provider token; `save-*-provider` routes | — |
| SRC-004 | Docker image | DC | ✅ | `core/crates/oxploy-jobs/src/deploy.rs:1918`; live | — |
| SRC-005 | Inline Dockerfile | C | 🟡 | Implemented in the commit of P05.S03 on 2026-12-03: added `SourceType::Dockerfile`, `dockerfile_content` column and API fields (plus `POST /applications/{id}/save-dockerfile-provider`), and `prepare_inline_dockerfile` (`core/crates/oxploy-jobs/src/deploy.rs`) writes the Dockerfile to a deployment temp dir and builds with no Git clone. Not yet verified: that is the final pass (D-21). | P05.S03 |
| SRC-006 | Zip upload ("drop") | D | 🟡 | Implemented in the commit of P05.S04 on 2026-12-03: `POST /applications/{id}/upload` (`core/crates/oxploy-api/src/routers/application.rs`, `upload`) takes a multipart zip, cuts it off at the `max_upload_size_mb` setting (default 500, forward migration `m20261203_000010`) and refuses an archive whose entries escape, are symlinks or other special files, hold a null byte, are encrypted or use a method this build cannot decode (`core/crates/oxploy-infra/src/upload.rs`, carrying the 33 traversal, zip-slip, symlink and null-byte cases taken from `implementation`), then stores it under `data_dir/uploads/{id}.zip`, makes the application a `drop` source and queues the normal deploy, whose job extracts the archive into `oxploy-build-{deployment}` and builds it; the old `drop-deployment` route is gone. Not yet verified: that is the final pass (D-21). | P05.S04 |
| SRC-007 | Git submodules | DC | ✅ | `core/crates/oxploy-infra/src/git/mod.rs:8` | — |
| SRC-008 | Git LFS | C | 🟡 | Implemented in the commit of P05.S05 on 2026-12-03: the `git_lfs_enabled` application option (forward migration `m20261203_000011`) sends the clone through the `git` CLI (`core/crates/oxploy-infra/src/git/cli.rs`), which sets the LFS filter on its command line and fails the deploy when a tracked file is still a pointer. Not yet verified: that is the final pass (D-21). | P05.S05 |
| SRC-009 | Shallow clone | C | 🟡 | Implemented in the commit of P05.S05 on 2026-12-03: `git_shallow_clone_enabled` is on by default and gives a git2 clone a depth of one (`CloneOptions::shallow` in `core/crates/oxploy-infra/src/git/operations.rs`) and a CLI clone `--depth=1 --shallow-submodules`. Not yet verified: that is the final pass (D-21). | P05.S05 |
| SRC-010 | Clone a specific commit | C | 🟡 | Implemented in the commit of P05.S05 on 2026-12-03: `git_commit_sha` (4 to 64 hex digits, else 422) is checked out detached after the clone, and when a shallow clone does not hold it the whole history is fetched; a manual preview deploy pins the `commit_sha` of its request the same way. Not yet verified: that is the final pass (D-21). | P05.S05 |

### Builders

| ID | Feature | Src | Status | Evidence / gap | Step |
|---|---|---|---|---|---|
| BLD-001 | Dockerfile | DC | ✅ | `core/crates/oxploy-jobs/src/build.rs:73`; live, from a local Git repo | — |
| BLD-002 | Nixpacks | DC | 🟡 | Implemented in the commit of P05.S01 on 2026-12-03: the builder is as it was (`build_nixpacks`, `core/crates/oxploy-jobs/src/build.rs:434`), the image has carried the pinned `nixpacks` 1.41.0 since P18.S02, and the build-server provisioning now installs it from its pinned release. Not yet verified: that is the final pass (D-21). | P05.S01 |
| BLD-003 | Static site | DC | ✅ | `core/crates/oxploy-jobs/src/build.rs:430` | — |
| BLD-004 | Railpack | DC | 🟡 | Implemented in the commit of P05.S01 on 2026-12-03: `build_railpack` (`core/crates/oxploy-jobs/src/build.rs:689`) runs `railpack prepare`, then `docker buildx build` of the plan through the Railpack frontend, at the application's `railpack_version` or else at the release of the CLI in the image. The image ships `railpack` 0.45.0 pinned by sha256 per arch, and a Railpack build warns in the deploy log when the build host has under 4 GiB of RAM. Not yet verified: that is the final pass (D-21). | P05.S01 |
| BLD-005 | Heroku buildpacks | D | 🟡 | Implemented in the commit of P05.S02 on 2026-12-03: `build_heroku_buildpacks` (`core/crates/oxploy-jobs/src/build.rs:965`) runs `pack build` with `heroku/builder:<heroku_version>`, or `heroku/builder:24`, with the environment and the build args as build-time variables and `--clear-cache` for a clean build. The image ships `pack` 0.40.11 pinned by sha256 per arch. Not yet verified: that is the final pass (D-21). | P05.S02 |
| BLD-006 | Paketo buildpacks | D | 🟡 | Implemented in the commit of P05.S02 on 2026-12-03: `build_paketo_buildpacks` (`core/crates/oxploy-jobs/src/build.rs:981`) runs `pack build` with `paketobuildpacks/builder-jammy-full`, through the same command as the Heroku builder (`build_with_pack`). `GET /settings/build-types` lists both and answers an empty `unsupported`. Not yet verified: that is the final pass (D-21). | P05.S02 |
| BLD-007 | Build args and build secrets | DC | ✅ | `core/crates/oxploy-jobs/src/build.rs:102` | — |
| BLD-008 | Dockerfile target stage and context path | DC | ✅ | `core/crates/oxploy-jobs/src/deploy.rs:170` | — |
| BLD-009 | Publish directory and SPA fallback | DC | ✅ | `core/crates/oxploy-jobs/src/build.rs:430` | — |
| BLD-010 | Push image to a registry | DC | ✅ | `core/crates/oxploy-jobs/src/deploy.rs:435` | — |
| BLD-011 | Install, build and start command overrides | C | 🟡 | Implemented in the commit of P05.S03 on 2026-12-03: added `install_command`, `build_command` and `start_command` columns and API fields, mapped to `NIXPACKS_*_CMD` and `RAILPACK_*_CMD` build env vars in `core/crates/oxploy-jobs/src/build.rs`. Not yet verified: that is the final pass (D-21). | P05.S03 |
| BLD-012 | Base directory | DC | ✅ | `build_path` columns | — |
| BLD-013 | Choice of static server image | C | 🟡 | Implemented in the commit of P05.S03 on 2026-12-03: added `static_image` column, strict image validation (`core/crates/oxploy-domain/src/build_options.rs`) and `static_build_files` (`core/crates/oxploy-jobs/src/build.rs`) supporting nginx (default `nginx:alpine`), Caddy and httpd images. Not yet verified: that is the final pass (D-21). | P05.S03 |
| BLD-014 | Custom nginx config | C | 🟡 | Implemented in the commit of P05.S03 on 2026-12-03: added `custom_nginx_configuration` column and API fields; `build_static` writes the config into `/etc/nginx/conf.d/default.conf`, runs `RUN nginx -t` in the build step with plain progress, and fails the deploy with the parser output before touching the running service. Not yet verified: that is the final pass (D-21). | P05.S03 |
| BLD-015 | Include source commit in build | C | 🟡 | Implemented in the commit of P05.S03 on 2026-12-03: added `include_source_commit_in_build` column (default false), captured HEAD `commit_sha` in `CloneResult` (`core/crates/oxploy-infra/src/git/operations.rs`), and exposed `SOURCE_COMMIT` to Dockerfile, Nixpacks, Railpack and buildpack builds only when enabled. Not yet verified: that is the final pass (D-21). | P05.S03 |
| BLD-016 | Control over injecting build args | C | 🟡 | Implemented in the commit of P05.S03 on 2026-12-03: added `inject_build_args_to_dockerfile` column (default true) and `inject_build_args_into_dockerfile` (`core/crates/oxploy-domain/src/build_options.rs`), which injects `ARG <key>` after each `FROM` in a temp copy outside the build context when enabled and leaves the Dockerfile untouched when false. Not yet verified: that is the final pass (D-21). | P05.S03 |
| BLD-017 | Debug build output | C | 🟡 | Implemented in the commit of P05.S03 on 2026-12-03: added `is_debug_enabled` column (default false) and wired verbose build output (`--progress=plain` / `BUILDKIT_PROGRESS=plain` / `pack --verbose`) plus redacted `[debug]` command logs across all builders in `core/crates/oxploy-jobs/src/build.rs`. Not yet verified: that is the final pass (D-21). | P05.S03 |
| BLD-018 | Build cache cleanup per app type | D | ✅ | `cleanup_cache_*` in `core/crates/oxploy-infra/src/db/entities/web_server_settings.rs` | — |
| BLD-019 | Multi-platform images with Buildx | K | 🟡 | Implemented in the commit of P05.S13 on 2026-12-04: a build names its `platforms` (`linux/amd64`, `linux/arm64`), and with two or more the dockerfile, static and railpack builders run `docker buildx build --platform <list> --push` with every tag of the version on the one command (`buildx_args` in `core/crates/oxploy-jobs/src/build.rs`), so the manifest list goes to the registry as it is built and is never loaded into the daemon. The nixpacks and buildpack builders cannot do it, and nor can a build with no registry, so both are refused with `422` (`validate_build`, `core/crates/oxploy-domain/src/build_resource.rs`). Not yet verified: that is the final pass (D-21). | P05.S13 |
| BLD-020 | Versioned image tags: auto-increment, commit hash, postfix | K | 🟡 | Implemented in the commit of P05.S13 on 2026-12-04: a build carries `version_major`, `version_minor`, `version_patch` and `auto_increment`, and a run takes its version first, adding one to the patch in the same `UPDATE ... RETURNING` that reads it back (`take_version`, `core/crates/oxploy-jobs/src/build_resource.rs`). `image_tags` (`core/crates/oxploy-domain/src/build_resource.rs`) makes the full tag `1.2.3`, the rolling `1.2` and `1`, the short commit hash, `latest`, each with the `imageTag` postfix, and the postfix on its own; a run that fails has had its version, and the next one takes the next. Not yet verified: that is the final pass (D-21). | P05.S13 |
| BLD-021 | A build as its own resource that deployments can follow | K | 🟡 | Implemented in the commit of P05.S13 on 2026-12-04: the `build` table (forward migrations `m20261204_000001` for the `build` job kind and `m20261204_000002` for the table and `application.buildId`) holds a source (a Git URL with its branch, path and SSH key, or a Dockerfile written on the build), a builder and its options (`config`), the build server and the registry, with routes under `/builds` (`core/crates/oxploy-api/src/routers/build.rs`); `POST /builds/{id}/deploy` queues a `build` job (`core/crates/oxploy-jobs/src/build_resource.rs`) and `GET /builds/{id}/versions` lists its finished runs. An application with `buildId` deploys the build's newest version: its deploy pulls that image with the build's registry and builds nothing; one run of a build is on the queue at a time (a second is a `409`), and a preview of a following application fails saying it is not built yet. Not yet verified: that is the final pass (D-21). | P05.S13 |
| BLD-022 | On-demand cloud builders: start an instance, build, terminate | K | 🟡 | Implemented in 4372ed8 and the commit that follows it on 2026-12-04: a `builder` resource (`/builders`, `core/crates/oxploy-api/src/routers/builder.rs`, forward migrations `m20261204_000003` and `m20261204_000004`) is a server or an AWS account's EC2 settings behind `CloudProvider`, with `AwsEc2` as its one provider (`core/crates/oxploy-infra/src/cloud/`), and a build that names an AWS one with `builderId` writes its `cloud_builder_instance` row before it asks for the instance, builds through `ServerContext::from_ssh`, and asks to end the instance from `CloudSession::end` after the build, from each error path of `CloudSession::start` and from `Drop` when a run is dropped. `terminate_leftovers` (`core/crates/oxploy-jobs/src/cloud_builder.rs`) asks again for every row no live run holds, in `recovery::at_boot` and each worker sweep, and the second commit makes the parser read the state in EC2's `TerminateInstances` answer. Not yet verified: that is the final pass (D-21); no `cloud_builder_*` test exists and none has run. | P05.S14 |
| BLD-023 | Build statistics | K | 🟡 | Implemented in the commit of P05.S13 on 2026-12-04: `GET /builds/{id}/stats?month=YYYY-MM` (the current month when left out) reads the build's `job` rows that started in the month and answers `builds`, `build_errors`, `build_ms`, `last_run_at` and `last_run_ms` (`monthly_stats`, `core/crates/oxploy-jobs/src/build_resource.rs`), where `build_ms` is the sum of what the queue records as `duration_ms` on every job. Not yet verified: that is the final pass (D-21). | P05.S13 |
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
- **Implemented:** 2026-12-03. Verification is deferred to the final pass (D-21). Check first that the `app_git_railpack` scenario exists: the Verify line names it, it is not written yet, and no image has been built with the railpack pin.

### P05.S02 — Heroku and Paketo buildpacks
- **Features:** BLD-005, BLD-006
- **Depends on:** P05.S01
- **Refs:** `ref/dokploy/packages/server/src/utils/builders/heroku.ts`, `ref/dokploy/packages/server/src/utils/builders/paketo.ts`
- **Do:** Add the `pack` CLI. Implement both with `pack build` and the right builder image, honoring `heroku_version`, env and build args. Remove the stub errors and the "unsupported" list in `core/crates/oxploy-api/src/routers/settings.rs:159`.
- **Acceptance:** A sample app builds and serves with each. `GET /settings/build-types` returns an empty `unsupported`.
- **Verify:** `just e2e app_git_heroku app_git_paketo`
- **Size:** M
- **Implemented:** 2026-12-03. Verification is deferred to the final pass (D-21). Check first that the `app_git_heroku` and `app_git_paketo` scenarios exist: the Verify line names them, they are not written yet, and no image has been built with the pack pin.

### P05.S03 — Coolify build options
- **Features:** SRC-005, BLD-011, BLD-013, BLD-014, BLD-015, BLD-016, BLD-017
- **Depends on:** P05.S01
- **Refs:** `ref/coolify/app/Jobs/ApplicationDeploymentJob.php`, `ref/coolify/app/Enums/StaticImageTypes.php`
- **Do:** Add a forward migration and API fields for each option. Inline Dockerfile writes content to a temp dir and builds with no Git. Command overrides map to Nixpacks and Railpack env. Validate custom nginx config with `nginx -t` in a build step, and fail the deploy with the parser output.
- **Acceptance:** Each option has a test that proves its effect. A broken nginx config fails the deploy with a readable error, and the old version keeps serving.
- **Verify:** `just e2e app_build_options`
- **Size:** M
- **Implemented:** 2026-12-03. Verification is deferred to the final pass (D-21). Check first that the `app_build_options` scenario exists (it is not written yet), that a broken nginx config fails `RUN nginx -t` with readable parser output while keeping the old version serving, and that Railpack 0.45.0 honors `RAILPACK_BUILD_CMD` and `RAILPACK_START_CMD` via `--env`.

### P05.S04 — Zip upload
- **Features:** SRC-006
- **Depends on:** P02.S03
- **Refs:** `ref/dokploy/packages/server/src/utils/builders/drop.ts`
- **Do:** Replace the fake handler with a multipart `POST /applications/{id}/upload`. Limit the size with a setting (default 500 MB), reject path traversal and symlinks during extraction, extract to a job temp dir, then run the normal build path. `upload.rs` on `implementation` (P00.S07) carries 40 traversal, zip-slip, symlink and null-byte cases to take with it.
- **Acceptance:** A zip deploys. Tests reject `../` entries, symlinks that escape, and oversize uploads.
- **Verify:** `cargo test -p oxploy-infra upload_ && just e2e app_zip_upload`
- **Size:** M
- **Implemented:** 2026-12-03. Verification is deferred to the final pass (D-21). Check first that the Verify filter `upload_` names no test yet: the taken cases are `validate_*` and `sanitize_*` under `upload::tests`, so the Acceptance tests (`../` entries, symlinks that escape, oversize uploads) and the `app_zip_upload` scenario are still to be written.

### P05.S05 — Git options
- **Features:** SRC-002, SRC-008, SRC-009, SRC-010
- **Depends on:** P03.S02
- **Files:** `core/crates/oxploy-infra/src/git/mod.rs`
- **Do:** `git2` has no LFS support, so use the `git` CLI for LFS repos. Add shallow clone (on by default, as in Coolify) and pin-to-commit. Provisioning installs `git-lfs`.
- **Acceptance:** A private repo clones with a deploy key. An LFS repo materializes real files. A shallow clone has one commit. A pinned commit deploys that commit.
- **Verify:** `just e2e git_options`
- **Size:** S
- **Implemented:** 2026-12-03. Verification is deferred to the final pass (D-21). Check first that `git-lfs` is installed on the host the scenarios run on (it is not on the development machine today) and that the `git_options` scenario exists, then that an LFS clone materializes real files and a shallow clone has one commit.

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
- **Implemented:** 2026-12-03. All four sentences of the Do text have code in ca47e8a, for an application deployed to one server, and none is left out; the `app_rollback` scenario the Verify line names is not written. Verification is deferred to the final pass (D-21). Check first that `app_rollback` exists, that v1 serves again after a rollback with no build in its log and that a cleanup keeps the retained images, then the two known gaps: an application deployed to several servers (RUN-025) records every snapshot as version 1 and prunes none, and a failed push to `rollback_registry_id` fails a deploy that is already live.

### P05.S08 — Pre and post deploy commands
- **Features:** APP-010
- **Depends on:** P04.S03
- **Do:** Add a command and a target container for each hook. Pre-deploy runs in the old container, if there is one, and post-deploy in the new one. A pre-deploy failure aborts the deploy, and a post-deploy failure marks it failed while leaving the new version live. Stream output to the deploy log.
- **Acceptance:** Each hook's output appears in the log. A pre-deploy failure leaves the old version untouched.
- **Verify:** `just e2e app_deploy_hooks`
- **Size:** S
- **Implemented:** 2026-12-03. Verification is deferred to the final pass (D-21). Check first that the `app_deploy_hooks` scenario exists (the Verify line names it and it is not written yet), then that each hook's output reaches the log and that a failing pre-deploy command stops the deploy with the old version still serving.

### P05.S09 — Clone and move between servers
- **Features:** APP-005, APP-006, DBS-024
- **Depends on:** P03.S02, P03.S09
- **Refs:** `ref/coolify/app/Actions/Shared/MigrateResourceToDestination.php`, `ref/coolify/app/Jobs/FinalizeResourceMigrationJob.php`, `ref/dokploy/apps/dokploy/server/api/routers/transfer.ts`
- **Do:** Clone copies config, env, mounts and, by option, volume data; domains are cleared to avoid conflicts. Move stops the source, copies volumes with `tar` over SSH, starts the target, verifies, then removes the source. The move is resumable, and a failure before the verify step leaves the source intact. Applies to applications, compose and databases.
- **Acceptance:** A DB-backed app moves from node A to B with data intact. Killing the move midway leaves A's copy working.
- **Verify:** `just e2e two_node_resource_move`
- **Size:** XL
- **Implemented:** 2026-12-03. Verification is deferred to the final pass (D-21). Check first that the `two_node_resource_move` scenario exists (it is not written yet), that a DB-backed app moves from node A to B with data intact, and that killing or cancelling a move before verification leaves node A working and resumes cleanly from its copied-volume checkpoints.

### P05.S10 — Patch editor
- **Features:** APP-015
- **Depends on:** P05.S05
- **Refs:** `ref/dokploy/apps/dokploy/server/api/routers/patch.ts`
- **Do:** Add routes that keep a working copy per app: ensure repo, list directories, read a file, save an edited file as a patch, mark a file for deletion, toggle a patch, clean repos. Contain all paths with `SafePath`. The seven routes exist on `implementation` (P00.S07) with no tests of their own, so write them when taking the code.
- **Acceptance:** Edit a file through the API, and the next deploy includes the change. A traversal path returns 400.
- **Verify:** `just e2e patch_workflow`
- **Size:** M
- **Implemented:** 2026-12-03. Verification is deferred to the final pass (D-21). Check first that unit/API tests for the seven routes and the `patch_workflow` E2E scenario are written, that editing a file via `save-file` is included in the next deploy, and that traversal or symlink-escape paths return 400.

### P05.S11 — Image updates and adoption
- **Features:** APP-020, APP-021
- **Depends on:** P05.S07
- **Do:** Poll the registry digest for image-based apps. Offer per-app modes: off, notify, redeploy. Add a global run-now. Add an endpoint that turns a container found on a server into a managed app, copying image, env, ports, mounts and labels.
- **Acceptance:** Pushing a new digest to a local registry redeploys an app in redeploy mode, and only sends an alert in notify mode. An adopted container survives a redeploy with the same settings.
- **Verify:** `just e2e image_auto_update adopt_container`
- **Size:** M
- **Implemented:** 2026-12-03. Verification is deferred to the final pass (D-21). Check first that the `image_auto_update` and `adopt_container` scenarios exist (the Verify line names them and neither is written yet), then that a second digest pushed to a local registry queues a deploy in `redeploy` mode and only sends the alert in `notify` mode, and that a redeploy of an adopted application keeps its env, ports, mounts and labels.

### P05.S12 — Service dependencies
- **Features:** APP-022
- **Depends on:** P02.S03
- **Do:** Add dependency edges within a project, rejecting cycles on write. A deploy of a service queues its dependents in order, after the first is healthy.
- **Acceptance:** A cycle gets `422`. Redeploying A redeploys B after A is healthy, and a failed A stops the chain.
- **Verify:** `just e2e service_dependencies`
- **Size:** S
- **Implemented:** 2026-12-03. Both sentences of the Do text have code in f6f7091 and neither is left out; the `service_dependencies` E2E scenario the Verify line names is not written, and nothing of this step has run. Verification is deferred to the final pass (D-21). Check first that `service_dependencies` exists, that adding a cycle answers `422`, that redeploying A queues B only once A's new version is running and healthy and that a failing deploy of A queues nothing, then the limits the row names: a compose or database trigger starts its chain without waiting for health, and a dependent application on several servers is redeployed on its primary server only.

### P05.S13 — Builds as a resource
- **Features:** BLD-019, BLD-020, BLD-021, BLD-023
- **Depends on:** P05.S01
- **Do:** Add a `build` resource with source, builder, tag rules and registry. A deployment may follow a build and take its newest version. Add Buildx for multi-platform output. Add monthly build counts and duration.
- **Acceptance:** A build produces `linux/amd64` and `linux/arm64` manifests. Versions increment. A following deployment picks up the new version. Stats show the run.
- **Verify:** `just e2e build_resource`
- **Size:** L
- **Implemented:** 2026-12-04. Verification is deferred to the final pass (D-21). Check first that the `build_resource` E2E scenario the Verify line names is written (it is not), then that a dockerfile build with `platforms` `linux/amd64` and `linux/arm64` pushes a manifest list holding both, that two runs give `1.0.1` and then `1.0.2`, that a deploy of an application with `buildId` pulls the second, and that `GET /builds/{id}/stats` counts both runs.

### P05.S14 — On-demand cloud builders
- **Features:** BLD-022
- **Depends on:** P03.S06
- **Do:** Add a builder type that starts a cloud instance, connects through `ServerContext`, builds, and always terminates the instance, including after a failed build or a panel restart. Design from Komodo's docs only, because its code is GPL. Start with AWS, behind a provider trait.
- **Acceptance:** Against a fake cloud API, every path ends with the instance terminated. A panel restart mid-build still terminates it.
- **Verify:** `cargo test -p oxploy-jobs cloud_builder_`
- **Size:** L
- **Implemented:** 2026-12-04. Every Do sentence that asks for code has it in 4372ed8 (the builder type that starts an instance, connects through `ServerContext`, builds and terminates it; AWS behind `CloudProvider`), with one parser fix in the commit that follows it; the `cloud_builder_*` tests the Acceptance and the Verify line name do not exist, so no test of the step has run and "always terminates" is unproven; the workspace compile, clippy and rustfmt pass, and none of them runs the step. Verification is deferred to the final pass (D-21). Check first that `cloud_builder_*` tests exist against a stand-in `CloudProvider` (a run that ends well, a failed build, a refused start, a cancel while the instance boots, a termination the cloud refuses once and the sweep ends, and `recovery::at_boot` ending an instance a stopped panel left `up`), and that `AwsEc2` signs with SigV4 and reads `TerminateInstances` answers, whose state is `currentState`. One known gap: `validate_builder` (`core/crates/oxploy-domain/src/cloud_builder.rs`) refuses instance types with a hyphen, as `m7i-flex.large` and `c7a.metal-48xl`, which EC2 has.

### P05.S15 — Build presets and external images
- **Features:** BLD-024, BLD-025, BLD-026
- **Depends on:** P05.S01
- **Do:** Detect the framework and monorepo layout from a repository and prefill build settings. Temps' MIT or Apache presets may be reused with attribution. Warn when the host has too little memory for the chosen builder, and cap parallel builds per server. Add scoped CI tokens that register an already-built image against an app.
- **Acceptance:** Fixture repos for Next.js, Vite, Go, Python, Rust and a pnpm workspace get correct settings. A host under the limit shows a warning. A CI token can only touch its own app.
- **Verify:** `cargo test -p oxploy-jobs preset_`
- **Size:** L

### P05.S16 — Make stop and start survive a daemon that fails on the service
- **Features:** APP-023
- **Depends on:** P01.S07
- **Files:** `core/crates/oxploy-api/src/routers/application.rs`, `core/crates/oxploy-api/tests/api_project_tests.rs`, `core/crates/oxploy-infra/src/docker/client.rs`
- **Do:** Audit 3, 2026-12-02 (APP-023 has the measurements). `stop` and `start` answered 500 at the first failure of the daemon on the service that was not a 404 or a 503, and logged nothing; a 500 seen once on the Docker test bed could not be said what it was. Both handlers go through `scale`: three tries at most, only while the tries together take under ten seconds, a 404 or 503 believed at once, the last failure still the answer, and every failure in the log with the daemon's words. The proof of the failure path is against a daemon standing in on a local port, because a real one does not fail on the service on demand; `test_application_stop_and_start` and the smoke's lifecycle section are the proof on the real one. Done, 2026-12-02 (APP-023 has the lines): red first against the stand-in, green through the cargo wrapper, `just e2e smoke` passing on a fresh VM of the Docker test bed with `stop scales to zero` and `start restores service` among its passes, and the application tests passing in that VM, where the daemon is the real one.
- **Acceptance:** Against a daemon that fails once on the service, `POST /applications/{id}/stop` and `POST /applications/{id}/start` answer 200 and the daemon was asked again; against one that goes on failing they answer 500 after three tries, and the log says what the daemon said; a 404 or a 503 is asked once and answered 200. On the Docker test bed `just e2e smoke` passes, with `stop scales to zero` and `start restores service` among its passes.
- **Verify:** `cd core && cargo test -p oxploy-api --test api_project_tests stop` with `OXPLOY_TEST_DATABASE_URL` set, then `just e2e smoke` on the Docker test bed
- **Size:** S

### P05.S17 — A preview deploy keeps its records straight
- **Features:** PRV-011, PRV-012
- **Depends on:** P10.S02
- **Files:** `core/crates/oxploy-api/src/routers/git_provider.rs`, `core/crates/oxploy-api/src/routers/preview_deployment.rs`, `core/crates/oxploy-infra/src/db/services/core.rs`, `core/crates/oxploy-infra/src/db/services/infra.rs`
- **Do:** Found in P04.S10; the rows have the evidence. Reuse the `preview_deployment` row of a pull request instead of inserting a second one with the same `app_name`: write its branch and title again, set its status back to `idle`, and let the new deploy supersede the one running. Write `isPreviewDeployment` and `previewDeploymentId` on the deployment row of a preview deploy.
- **Acceptance:** A PR opened, then pushed to again, rebuilds one preview under the same id and subdomain and the webhook answers 200 both times; `GET /deployments/type/preview` lists that deploy.
- **Verify:** `just e2e preview_lifecycle`
- **Size:** S
