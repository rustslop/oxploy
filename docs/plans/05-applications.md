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
| APP-008 | Automatic rollback snapshot on every deploy | DC | ✅ | `just e2e app_rollback` PASS, 22 passed 0 failed in 283s on the Docker test bed, 2026-12-11: deploy v1 then v2 records both snapshots (the local `oxploy-rollback/<app>:vN` tags, no registry set), and a cleanup run keeps the v1 snapshot image. The multi-server snapshot gap in the row's earlier text is RUN-025's, not this feature's single-server proof | — |
| APP-009 | Roll back to a previous version | DC | ✅ | Same run: `POST /rollbacks/{id}/restore` for v1 answers 202, the restore deployment ends done with no build step in its log (`COPY index.html` absent from the restore segment), and v1 serves again through the proxy | — |
| APP-010 | Pre-deploy and post-deploy commands | C | ✅ | `just e2e app_deploy_hooks` PASS, 20 passed 0 failed in 323s on the Docker test bed, 2026-12-11: each hook's output is in the deploy log, and a failing pre-deploy command ends the deploy in error with the old version still serving | — |
| APP-011 | Deploy by token | DC | ✅ | `POST /deploy/{refresh_token}`, rate limited | — |
| APP-012 | Watch paths | DC | ✅ | `core/crates/oxploy-api/src/routers/git_provider.rs:199` | — |
| APP-013 | Skip deploy on `[skip ci]` | DC | ✅ | `core/crates/oxploy-api/src/routers/gitlab.rs:461` | — |
| APP-014 | Git patches on deploy | D | ✅ | Applied at `core/crates/oxploy-jobs/src/deploy.rs:67` | — |
| APP-015 | Patch editor: browse repo, save a file as a patch | D | ✅ | `just e2e patch_workflow` PASS, 18 passed 0 failed in 182s on the Docker test bed, 2026-12-11: ensure-repo materializes the working copy, directories and files read through the API, a traversal path and an escaping save both answer 400, and a saved patch is included in the next deploy | — |
| APP-016 | Nginx quickstart | D | ✅ | `POST /applications/nginx-quickstart` | — |
| APP-017 | Per-app proxy config read and edit | D | ✅ | `core/crates/oxploy-api/src/routers/application.rs:1555` | — |
| APP-018 | Per-app monitoring | D | ✅ | `GET /applications/{id}/monitoring` | — |
| APP-019 | Force rebuild without cache | DC | ✅ | `clean_cache`: `core/crates/oxploy-jobs/src/job.rs:65` | — |
| APP-020 | Check for a newer image and redeploy automatically | K | 🟡 | Implemented as before (digest poll, off/notify/redeploy modes, run-now route). Not yet proven: pushing a second digest to a local registry needs a registry the DinD daemon will push to over HTTP and the server process can read on loopback at once — the harness has neither (the daemon is not started with an insecure registry, and a registry container's published port lives in the DinD network namespace). Split to P05.S33 | P05.S33 |
| APP-021 | Adopt a running container as a managed app | KT | ✅ | `just e2e adopt_container` PASS, 17 passed 0 failed in 232s on the Docker test bed, 2026-12-11: a hand-started whoami container (env, an explicit published port, a custom label) is adopted copying image, env, port and labels, and a redeploy of the adopted application serves the same image with the env intact | — |
| APP-022 | Service dependencies: redeploying one redeploys its dependents | KP | ✅ | `just e2e service_dependencies` PASS, 19 passed 0 failed in 283s on the Docker test bed, 2026-12-11: a cycle answers 422 (a duplicate edge 409), redeploying the base redeploys its dependent after the base is done, and a failed base deploy queues no dependent deployment. The limits in the row's earlier text (compose/database triggers do not wait for health; a multi-server dependent redeploys on its primary only) stand as documented behavior | — |
| APP-023 | Stop and start ask again when the daemon fails on the service | O | ✅ | P05.S16, closed 2026-12-02. Audit 3. Found in the proof of P01.S14, which wrote it down as an unrelated transient 500. In one run of the smoke on the Docker test bed the server answered `POST /applications/{id}/stop` with 500 from a daemon that was up, and the smoke's line said `FAIL   stop scales to zero: expected '0/0', got '1/1'` and nothing else (TST-025). What the daemon said is not known and cannot be recovered. The server log of the run kept three lines, one of them `tower_http`'s `response failed classification=Status code: 500 Internal Server Error latency=231 ms` four minutes in, where the lifecycle section falls, and none from the handler, which logged nothing; the route is read from the time, since neither the handler nor the smoke wrote it down. A 500 keeps its detail off the wire on purpose (`ApiError::Internal` answers `An unexpected error occurred` whatever it was given: `core/crates/oxploy-api/src/error.rs`). What the code did is known: `stop` and `start` (`core/crates/oxploy-api/src/routers/application.rs`) asked once whether the service was there and scaled it once, and answered 500 for any failure of that which was not a 404 or a 503. A scale is a read and then a write of what was read: a Swarm manager answers an update built on a version it has moved past with `update out of sequence`, a 500, and a read can fail the same way. Fix: both handlers go through `scale`, which tries three times at most, a quarter of a second after the first failure and half a second after the second, and only while the tries together have taken under ten seconds, so that a daemon which hangs is waited for once, as before, and not three times. A 404 or a 503 still says there is no service and is believed at once, wherever it comes. The last failure is still the answer, 500 (D-13). Every failure is written to the log with the daemon's words: two `WARN` lines and one `ERROR` line that name the service and the replicas, which the runner prints with a failed run, among the last 80 lines of the server log. Red first, against a daemon standing in on a local port (`core/crates/oxploy-api/tests/api_project_tests.rs`: an axum router that answers what it is told and remembers each request, reached through `DockerClient::connect_http`, which `core/crates/oxploy-infra/src/docker/client.rs` gains for it), with `OXPLOY_TEST_DATABASE_URL` naming the test Postgres at 127.0.0.1:55432, the handlers as they were: `stop_and_start_ask_again_when_the_daemon_fails_on_the_service_once` failed with `stop: {...,"status":500,"detail":"An unexpected error occurred"}` where 200 was expected; `a_stale_update_is_read_again_and_sent_with_the_new_version` the same; `stop_gives_up_after_three_tries` with one read where three were expected; `a_daemon_that_says_there_is_no_service_is_asked_once` passed, and pins what must not change. `1 passed; 3 failed`, exit 101. Green, the same wrapper: `test -p oxploy-api --test api_project_tests` passes 45 (41 before); `test -p oxploy-api --lib` 1062 (1060 before; the two new are the rule for trying again, and `a_scale_that_gives_up_logs_what_the_daemon_said`, which holds the log lines against a daemon that fails every read: two warnings, with `try_no=1` and `try_no=2`, and one error, each naming `oxploy-dead` and `replicas=0`); `clippy -p oxploy-api -p oxploy-infra -p oxploy-e2e --all-targets -- -D warnings` and `fmt --all -- --check` exit 0; `test -p oxploy-infra --lib` passes 133. The log is held in the crate's unit tests and could not be in that file: tracing decides a callsite's interest for the whole process on the thread that reaches it first, so beside the other stop and start tests, which reach the same lines with no subscriber, the test passed alone and failed twice in three beside them. On the wire the stand-in shows what a try is: a read, then `scale_service`'s own read for the version, then `POST /services/{name}/update?version=N&registryAuthFrom=spec`; a try whose read failed sends no update; and bollard 0.20 sends these with no version in front of the path. Mutations, each on the final code and each reverted by checksum: `SCALE_TRIES` at 1 fails three tests (500 where 200 was expected, and one read where three were); a 500 read as no service, the fake success D-13 forbids, applied by hand, fails the same three (200 where 500 was expected, and no retry on the wire); the error line not logged fails the unit test of the log, `left: 0` where `1` was expected; the ten seconds not kept to fails the unit test of the rule. A scripted run of the second mutation printed `4 passed` having rebuilt nothing, and is no evidence either way; the run by hand is. The two stop and start tests that were there still pass, so a daemon that is not there at all still gets its 500 after three refusals. Proof on a real stack, on the Docker test bed (software-emulated VM), 2026-12-02, on a fresh VM (`tb reset`: 0 containers, 0 volumes, the three default networks, Swarm inactive), through `OXPLOY_E2E_SSH`, with `CARGO` set to the cargo wrapper and `just` 1.58.0, on this tree before the commit and with no other cargo command running (the 1-minute load average 0.9 to 3.0): `just e2e smoke` printed `scenario smoke: PASS, 46 passed, 0 failed, 5 known bugs, in 969s` (1107 s for the recipe, exit 0), with `PASS   stop scales to zero` and `PASS   start restores service` in the lifecycle section, `E2E finished: no unexpected failures.`, the five known bugs as `BUG` lines and no `FAIL`, `FIXED` or `ABORT` line, and its teardown removing 3 containers and 0 networks; the daemon held 0 containers and 0 volumes afterwards. So the handlers ran on a real Swarm with the tries in place. What has not run on a real daemon is the failure itself, which none gives on demand: the three tries, the stale version and the log lines are proven against the stand-in alone. And `tb test -p oxploy-api --test api_project_tests` run in the VM, where the state's client is the real daemon and `OXPLOY_TEST_DATABASE_URL` names the host's test Postgres as the VM reaches it (10.0.2.2:55432): `45 passed; 0 failed` in 137.52 s, `api_project_tests: exit=0`, so `test_application_stop_and_start` took its real-daemon branch through `scale`: one read, the real daemon's 404, 200 and `idle`, then 200 and `running`.  Not changed: `reload` (`POST /applications/{id}/reload`) has the same shape and answers 500 at its first such failure, and the cancel of a deployment still ignores the result of its scale. Not known: what the daemon said in that run, and whether it would have said it three times. | — |

### Preview deployments

| ID | Feature | Src | Status | Evidence / gap | Step |
|---|---|---|---|---|---|
| PRV-001 | Preview deploy per pull request | DC | ✅ | `core/crates/oxploy-jobs/src/deploy.rs:1242`; webhook trigger at `core/crates/oxploy-api/src/routers/git_provider.rs:441` | — |
| PRV-002 | Preview domain, env, build args | DC | ✅ | `preview_*` columns are read by the preview path | — |
| PRV-003 | PR status comment | DC | ✅ | `core/crates/oxploy-api/src/routers/github.rs:274` | — |
| PRV-004 | Tear down on PR close | DC | ✅ | `just e2e preview_lifecycle` passes 42/42, 2026-12-14 (fork CI run 49397454373): closing the pull request leaves no service or container (polled), no route, no image (polled; removal retries landed with the run), no build directory and no preview row | — |
| PRV-005 | Redeploy a preview | D | ✅ | `just e2e preview_fork_manual` passes 16/16, 2026-12-14 (fork CI run 49366076983): `POST /applications/{id}/preview-deploy/{preview_id}/redeploy` answers 202 and the redeployed fork preview deploys and serves the fork head | — |
| PRV-006 | Preview limit | D | ✅ | `just e2e preview_lifecycle` passes 42/42, 2026-12-14 (fork CI run 49397454373): with `preview_limit` 1 and one preview standing, a manual preview answers 409 and a pull-request webhook queues nothing and leaves the limit comment on the pull request | — |
| PRV-007 | Only collaborators can trigger | DC | ✅ | `just e2e preview_fork_blocked` passes 14/14, 2026-12-14 (fork CI run 49331105182): a non-collaborator fork pull request gets no preview and the blocked comment through the App installation; the lifecycle run (49397454373) shows the same block with public previews off | — |
| PRV-008 | Preview URL template | C | ✅ | `just e2e preview_lifecycle` passes 42/42, 2026-12-14 (fork CI run 49397454373): with `preview_url_template` `{{pr_id}}-t.{{domain}}` the preview deploys and serves the repository page under `11-t.<domain>` | — |
| PRV-009 | Public PR deployments toggle | C | ✅ | `just e2e preview_lifecycle` passes 42/42, 2026-12-14 (fork CI run 49397454373): a stranger fork (permission `read`) is blocked with a comment while `is_pr_deployments_public_enabled` is off and builds and serves once it is turned on | — |
| PRV-010 | Manual preview deploy from the API | C | ✅ | `just e2e preview_deploy_log_path` passes 16/16, 2026-12-14 (fork CI run 49366076983): `POST /applications/{id}/preview-deploy` answers 202 and the manual preview deploys; the lifecycle run (49397454373) shows the same for a templated preview | — |
| PRV-011 | A new push to a pull request rebuilds its preview | O | ✅ | `just e2e preview_lifecycle` passes 42/42, 2026-12-14 (fork CI run 49397454373): opened then synchronize webhooks both answer 200 and rebuild one preview under the same id and subdomain with the second title and branch | — |
| PRV-012 | A preview's deployment row names its preview | O | ✅ | `just e2e preview_lifecycle` passes 42/42, 2026-12-14 (fork CI run 49397454373): `GET /deployments/type/preview` names the preview deploy, whose row carries the preview id from `queue_preview_deploy` | — |
| PRV-013 | The log of a webhook preview deploy is written in the data dir | O | ✅ | `just e2e preview_deploy_log_path` passes 16/16, 2026-12-14 (fork CI run 49366076983): a webhook preview deploys and its log stands at the data dir path a manual preview uses, with the repository's files in it | — |
| PRV-014 | A preview of a fork is built from the head of the pull request | O | ✅ | `just e2e preview_fork_head` passes 14/14, 2026-12-14 (fork CI run 49366076983): a collaborator fork pull request builds from `refs/pull/7/head` and the fork head page answers under the preview address | — |
| PRV-015 | A public pull request's preview is built without the production env and secrets | O | ✅ | `just e2e preview_public_no_secrets` passes 15/15, 2026-12-14 (fork CI run 49397454373): the public preview deploys with only the preview overlay in its container env and no production value (the env-scope blob fix landed with this evidence) | — |
| PRV-016 | A preview deploy that outlives its teardown removes what it deployed | O | ✅ | `just e2e preview_teardown_race` passes 16/16, 2026-12-14 (fork CI run 49366076983): closing the pull request mid-build leaves no service or container, route or image of the preview behind | — |
| PRV-017 | A preview of a fork made by hand, or deployed again, is built from the head of its pull request | O | 🟡 | Implemented in the commit of P05.S24 on 2026-12-06: `preview_deploy` and `redeploy_preview_deploy` (`core/crates/oxploy-api/src/routers/preview_deployment.rs:471`, 595) queue through `github_preview_build` (`core/crates/oxploy-api/src/routers/preview_deployment.rs:250`) for an application whose source is GitHub, which asks GitHub, through the App installation of the application (`GitHubClient::pull_request`, `core/crates/oxploy-providers/src/github.rs:279`), what the head of the pull request is and whether it comes from a fork, and queues as the webhook does: a fork is pinned to that head with `pull_request_head` set, is built as a public one for an author who is no collaborator, and one the application gives no preview answers `409`; a GitHub that cannot be asked answers `502` and one that knows no such pull request `404`, and nothing is queued. An application whose source is not GitHub names no repository to ask of, and builds what the request or the preview row names, as before. Not yet verified: that is the final pass (D-21). | P05.S24 |
| PRV-018 | A public pull request's preview mounts none of the application's mounts | O | 🟡 | Implemented in the commit of P05.S24 on 2026-12-06: a preview deploy marked `is_public_pull_request` gets an empty list of mounts where any other takes the file, bind and volume mounts of its application from `resolve_app_mounts` (`core/crates/oxploy-jobs/src/deploy.rs:935`), on Swarm and on Standalone, and its log says so; no file mount of the application is written to the host for it. Not yet verified: that is the final pass (D-21). | P05.S24 |
| PRV-019 | A preview deploy that fails or is stopped leaves the status of its application alone | O | 🟡 | Implemented in the commit of P05.S24 on 2026-12-06: `run_application_deploy` writes `idle` on the application of a deploy that was stopped, and `error` on that of one that failed, only when the deploy is no preview (`core/crates/oxploy-jobs/src/deploy.rs:321`, 362), so a preview deploy that fails or is stopped leaves the status of its application as it was. The row of its deployment is still marked, and the status of the preview still follows the outcome. Not yet verified: that is the final pass (D-21). | P05.S24 |
| PRV-020 | A preview of an application with a custom Git source builds the branch of its pull request | O | 🟡 | Implemented in the commit of P05.S24 on 2026-12-06: `apply_custom_git` (`core/crates/oxploy-jobs/src/deploy.rs:3048`) copies the repository and the build path of a `git` source onto every deploy and its configured branch onto the application's own deploys alone, so a preview of such an application clones the branch of its pull request: the one the request names, and the one on its row when it is deployed again. Not yet verified: that is the final pass (D-21). | P05.S24 |
| PRV-021 | The address of the pull request on a preview made by hand names its repository | O | ✅ | `cargo test -p oxploy-api --test api_project_tests preview_pull_request_url` passes, 2026-12-11 (test committed with P05.S15): a `git` source at `https://git.example.com/acme/api.git` writes `https://git.example.com/acme/api/pull/7` on the new preview row and a second deploy keeps it; an application naming no repository takes `pull_request_url` from the request and answers 422 for a non-http(s) one | — |
| PRV-022 | A preview of a fork of a `git` source on GitHub is built from the head of its pull request | O | 🟡 | Implemented in the commit of P05.S26 on 2026-12-06: `github_repository_of` (`core/crates/oxploy-api/src/routers/preview_deployment.rs`) takes `owner/repository` from the `custom_git_url` of a `git` source on github.com, and `preview_deploy` and `redeploy_preview_deploy` ask GitHub of it through `github_preview_build` as of a GitHub application, so a fork is pinned to the head GitHub names with `pull_request_head` set and built as a public one for an author who is no collaborator. The job carries the GitHub account asked (`github_id` on `DeployJob`, `core/crates/oxploy-jobs/src/job.rs`), and `clone_and_prepare` (`core/crates/oxploy-jobs/src/deploy.rs`) gives its clone of github.com over HTTPS an installation token of that account as to a `github` source, whatever the visibility of the repository. Not yet verified: that is the final pass (D-21). | P05.S26 |
| PRV-023 | The GitHub account asked of a `git` source on github.com is the one whose installation may read its repository | O | 🟡 | Implemented in the commit of P05.S27 on 2026-12-06: `pull_request_of` (`core/crates/oxploy-api/src/routers/github.rs`) asks an application that goes by no account of its own, as one with a `git` source does, through each GitHub account on GitHub's own in turn until one answers of the pull request, since GitHub answers `404` of a repository the installation may not read, and `fork_preview_through` asks that account alone what the author of a fork may do; `404` is answered only where every account asked said so. An application whose own deploys clone through the account it names is asked through it alone, as before. Not yet verified: that is the final pass (D-21). | P05.S27 |
| PRV-024 | A github.com URL not written in lower case is cloned with the installation token | O | 🟡 | Implemented in the commit of P05.S27 on 2026-12-06: `is_github_https_url` and `build_git_url` (`core/crates/oxploy-jobs/src/deploy.rs`) read the scheme and the host with no difference of case, so a `custom_git_url` such as `https://GitHub.com/acme/api.git`, which `github_url_repository` already asks of GitHub, is taken as its clone URL and given the installation token of the account asked, with nothing before the host as before. Not yet verified: that is the final pass (D-21). | P05.S27 |
| PRV-025 | A webhook speaks for a pull request through the GitHub account whose installation may act on its repository | O | 🟡 | Implemented in the commit of P05.S28 on 2026-12-06: `webhook_account` (`core/crates/oxploy-api/src/routers/github.rs`) gives a webhook the GitHub account whose App installation may act on the repository of its pull request: the one an application of the repository names, and where none does, the first of the accounts on GitHub's own that answers of the pull request when each is asked in turn, as a preview made by hand is asked (`pull_request_in_turn`, which `pull_request_of` now shares). `post_pr_comments` leaves every comment of the webhook through that account, and `fork_preview` asks through it what the author of a fork may do where the application names no account. Not yet verified: that is the final pass (D-21). | P05.S28 |
| PRV-026 | A pull request webhook deploys a preview of an application with a `git` source on github.com | O | 🟡 | Implemented in the commit of P05.S29 on 2026-12-06: `spawn_matching_previews` (`core/crates/oxploy-api/src/routers/git_provider.rs`) matches, for a pull request, the applications with a `git` source whose `custom_git_url` names its repository on github.com (`github_url_repository`, `core/crates/oxploy-api/src/routers/preview_deployment.rs`) and whose `custom_git_branch` is its base branch, the owner and the repository read with no difference of case, as it matches those whose `owner`, `repository` and `branch` name them. Their preview is queued with the `github_id` of the GitHub account `webhook_account` (`core/crates/oxploy-api/src/routers/github.rs`) gives for the pull request, so the clone of the job takes an installation token as a preview made by hand does; where no account answers, nothing is queued, the pull request is told why and the webhook lists the application under `skipped` with the reason `no_github_account`. Not yet verified: that is the final pass (D-21). | P05.S29 |
| PRV-027 | A closed pull request takes the previews of an application with a `git` source on github.com with it | O | 🟡 | Implemented in the commit of P05.S30 on 2026-12-06: `close_pull_request_previews` (`core/crates/oxploy-api/src/routers/preview_deployment.rs`) finds the applications of the repository of a closed pull request as a `pull_request` webhook finds them for its previews: those whose `owner` and `repository` name it, and those with a `git` source whose `custom_git_url` names it on github.com (`git_source_of_repository`, `core/crates/oxploy-api/src/routers/git_provider.rs`, the half of what `spawn_matching_previews` matches on that names the repository), the owner and the repository read with no difference of case, whatever their `custom_git_branch`. It tears their previews of that pull request down through `tear_down_preview` as it does the others, whether a webhook queued them (PRV-026) or they were made by hand (PRV-022). Not yet verified: that is the final pass (D-21). | P05.S30 |
| PRV-028 | A `git` URL written as `git@GitHub.com:owner/repository.git` names its repository on github.com | O | 🟡 | Implemented in the commit of P05.S31 on 2026-12-06: `github_url_repository` (`core/crates/oxploy-api/src/routers/preview_deployment.rs`) reads the host of a `git` URL with no difference of case, as it reads the owner and the repository, so `git@GitHub.com:org/api.git` names `org/api` on github.com as `git@github.com:org/api.git` does. Such an application gets what one at `git@github.com:org/api.git` gets, since each of the three asks `github_url_repository`: a preview made by hand of a fork is built from the head of its pull request (PRV-022), a `pull_request` webhook queues its preview (PRV-026) and a closed pull request takes it down (PRV-027). Not yet verified: that is the final pass (D-21). | P05.S31 |

### Sources

| ID | Feature | Src | Status | Evidence / gap | Step |
|---|---|---|---|---|---|
| SRC-001 | Public Git URL | DC | ✅ | Live on Linux in scripts/smoke.sh: builds from a local smart-HTTP repository written by the test, set through `custom_git_url`. No third-party repository was used | — |
| SRC-002 | Private Git with deploy key | DC | ✅ | `cargo test -p oxploy-infra git_options_ssh_deploy_key_clone` passes, 2026-12-14 (test committed with the hostkey fix): a russh fixture serving `git-upload-pack` on loopback clones a fixture repository with the deploy key given as content and refuses the same clone without it. The run also exposed and fixed the git2 path dying on an unseen SSH host key before authentication (the CLI path already accepted new keys) | — |
| SRC-003 | GitHub, GitLab, Gitea, Bitbucket | DC | ✅ | Clone with provider token; `save-*-provider` routes | — |
| SRC-004 | Docker image | DC | ✅ | `core/crates/oxploy-jobs/src/deploy.rs:1918`; live | — |
| SRC-005 | Inline Dockerfile | C | 🟡 | Implemented in the commit of P05.S03 on 2026-12-03: added `SourceType::Dockerfile`, `dockerfile_content` column and API fields (plus `POST /applications/{id}/save-dockerfile-provider`), and `prepare_inline_dockerfile` (`core/crates/oxploy-jobs/src/deploy.rs`) writes the Dockerfile to a deployment temp dir and builds with no Git clone. Not yet verified: that is the final pass (D-21). | P05.S03 |
| SRC-006 | Zip upload ("drop") | D | ✅ | `cargo test -p oxploy-infra upload_` 5 passed and `just e2e app_zip_upload` PASS, 15 passed 0 failed in 174s on the Docker test bed, 2026-12-11: traversal, symlink, special-file and null-byte entries are refused, an oversize upload is cut off at the setting, and a plain archive deploys and serves its page | — |
| SRC-007 | Git submodules | DC | ✅ | `core/crates/oxploy-infra/src/git/mod.rs:8` | — |
| SRC-008 | Git LFS | C | ✅ | `cargo test -p oxploy-infra git_options_` passes 4, including `git_options_lfs_clone_materializes_real_files`: a repository whose committed `data.txt` is an LFS pointer clones through the git CLI with the real bytes materialized (git-lfs 3.6.1 on the host and the test-bed VM; provisioning installs it on servers) | — |
| SRC-009 | Shallow clone | C | ✅ | Same run: `git_options_shallow_clone_via_cli_has_one_commit` (a depth-1 CLI clone holds one commit of three) and `git_options_shallow_clone_falls_back_when_transport_refuses_depth` (libgit2's local transport refuses depth: the clone now falls back to the full history instead of failing — the product fix in `shallow_unsupported`, `core/crates/oxploy-infra/src/git/operations.rs`); `just e2e git_options` and the git deploys against the HTTP sample server pass with shallow on by default | — |
| SRC-010 | Clone a specific commit | C | ✅ | Same run: `git_options_pinned_commit_deploys_that_commit` checks out the first of three commits (through the shallow fallback), and `just e2e git_options` PASS, 15 passed 0 failed in 238s on the Docker test bed, 2026-12-11: pinned to the first commit serves its page, unpinned serves the tip, a malformed pin answers 422 | — |
| SRC-011 | The patch editor and the preset detection read a private GitHub application | O | ✅ | `just e2e app_github_patch_repo` passes 15/15, 2026-12-14 (fork CI run 49397454373): ensure-repo on a private GitHub application answers 200 and repo-directories lists index.html, detect-preset answers the dockerfile preset, the fake recorded the installation token on the clone, and the same call without an App account is refused | — |
| SRC-012 | A deploy clones a private GitHub application with its App token | O | ✅ | `just e2e app_github_deploy` passes 15/15, 2026-12-14 (fork CI run 49397454373): `POST /applications/{id}/deploy` on a private GitHub application deploys and serves the page, the queued answer holds no token, and the fake recorded the installation token on the clone | — |
| SRC-013 | A clone gives its HTTPS credentials to its own host alone | O | ✅ | `cargo test -p oxploy-infra submodule_credentials` passes 4, 2026-12-11 (tests committed with P05.S05): the endpoint rule answers its own host alone (another port is another host; HTTPS never downgrades to HTTP), a cross-host submodule is refused by name with both hosts, and clones over git2 and through the git CLI both refuse a cross-host submodule before anything is fetched — a listener on the other host receives no connection, so no credential reaches it | — |
| SRC-014 | The GitHub source of an application keeps the trigger type it is given | D | ✅ | `cargo test -p oxploy-api --test api_project_tests application_trigger_type` passes, 2026-12-11 (test committed with P05.S15): `trigger_type: "tag"` answers 200 and leaves `tag` in the row; `"pus"` answers 400 naming `trigger_type` and leaves the row unchanged | — |

### Builders

| ID | Feature | Src | Status | Evidence / gap | Step |
|---|---|---|---|---|---|
| BLD-001 | Dockerfile | DC | ✅ | `core/crates/oxploy-jobs/src/build.rs:73`; live, from a local Git repo | — |
| BLD-002 | Nixpacks | DC | ✅ | `just e2e app_git_nixpacks` PASS, 13 passed 0 failed in 1034s on the Docker test bed, 2026-12-11: a repository without a Dockerfile builds with Nixpacks 1.41.0 (the `core/Dockerfile` pin, installed on the test-bed VM at the same pin) and serves its page through the proxy | — |
| BLD-003 | Static site | DC | ✅ | `core/crates/oxploy-jobs/src/build.rs:430` | — |
| BLD-004 | Railpack | DC | ✅ | `just e2e app_git_railpack` PASS, 14 passed 0 failed in 760s on the Docker test bed, 2026-12-11: a repository without a Dockerfile builds with Railpack 0.45.0 (`railpack prepare`, then BuildKit) and serves its page through the proxy, and the deploy log carries the under-4-GiB host warning | — |
| BLD-005 | Heroku buildpacks | D | ✅ | `just e2e app_git_heroku` PASS, 13 passed 0 failed in 641s on the Docker test bed, 2026-12-11: a small Python program builds through `pack` with `heroku/builder:24` (pack 0.40.11, the `core/Dockerfile` pin) and serves its page through the proxy; `GET /settings/build-types` answers an empty `unsupported` | — |
| BLD-006 | Paketo buildpacks | D | ✅ | `just e2e app_git_paketo` PASS, 13 passed 0 failed in 1942s on the Docker test bed, 2026-12-12: the same program builds through `pack` with `paketobuildpacks/builder-jammy-full` and serves its page through the proxy | — |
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
| BLD-022 | On-demand cloud builders: start an instance, build, terminate | K | ✅ | `cargo test -p oxploy-jobs cloud_builder_` passes 5 against a fake `CloudProvider` and the real test Postgres, 2026-12-11: a run that ends well terminates, dropping the run terminates, a refused start terminates by client token, a cancel while the instance boots terminates, and a refused termination stays `terminating` until the sweep ends it while a held run's instance is left alone (the sweep `recovery::at_boot` delegates to). `cargo test -p oxploy-infra cloud_` passes 3 (SigV4 golden signature; EC2 TerminateInstances/DescribeInstances replies read `currentState`/`instanceState`). The hyphenated instance-type gap noted earlier is fixed and tested in oxploy-domain (2 passed) | — |
| BLD-023 | Build statistics | K | 🟡 | Implemented in the commit of P05.S13 on 2026-12-04: `GET /builds/{id}/stats?month=YYYY-MM` (the current month when left out) reads the build's `job` rows that started in the month and answers `builds`, `build_errors`, `build_ms`, `last_run_at` and `last_run_ms` (`monthly_stats`, `core/crates/oxploy-jobs/src/build_resource.rs`), where `build_ms` is the sum of what the queue records as `duration_ms` on every job. Not yet verified: that is the final pass (D-21). | P05.S13 |
| BLD-024 | Framework and monorepo detection presets | T | ✅ | `cargo test -p oxploy-jobs preset_` passes 5 against real fixture checkouts on disk, 2026-12-11: Next.js (npm ci/run build/run start), Vite (static SPA, dist), Go, Rust and Python give the expected frameworks, builders and commands; a pnpm workspace member is answered from the root (`cd apps/web && pnpm run build`, root buildPath) — the root-package-manager fix for member scripts is in `core/crates/oxploy-domain/src/build_preset.rs`; a Dockerfile wins, and symlinks are not followed | — |
| BLD-025 | Builder memory warnings and a parallel build cap | P | ✅ | The Railpack warning half is proven live by `just e2e app_git_railpack` (14/14): the deploy log carries the under-4-GiB warning on the 2.5 GiB test bed, and no other builder draws it (only Railpack has a documented floor, `BuildType::min_host_memory_bytes`). The parallel-build cap is JOB-004's, unchanged by this step | — |
| BLD-026 | Register images built by external CI, with scoped tokens | T | ✅ | `cargo test -p oxploy-api --test api_project_tests ci_token` passes, 2026-12-11: `POST /ci/images` with app A's token registers the image on A only (the route takes no application id), app B is untouched, and after `DELETE` revokes the token it authenticates nothing (401). The revocation write itself was broken (it asked the converted ActiveModel `is_not_set()`, always false) and is fixed in `core/crates/oxploy-api/src/routers/ci_token.rs` | — |

## Steps

### P05.S01 — Ship and prove Nixpacks and Railpack
- **Features:** BLD-002, BLD-004
- **Depends on:** P04.S01
- **Files:** `core/crates/oxploy-jobs/src/build.rs`, `core/Dockerfile`
- **Refs:** `ref/dokploy/packages/server/src/utils/builders/railpack.ts`, `ref/dokploy/packages/server/src/utils/builders/nixpacks.ts`
- **Do:** Add the `railpack` CLI to the image, pinned with a checksum, next to `nixpacks`. On remote servers, install both during provisioning (P11.S02). Implement `build_railpack`: run `railpack prepare`, then build with BuildKit. Honor `railpack_version`. Warn in the deploy log when the host has under 4 GB of RAM, a limit Pier documents. Done, 2026-12-11: `just e2e app_git_nixpacks` PASS (13 checks, 1034s) and `just e2e app_git_railpack` PASS (14 checks, 760s, including the under-4-GiB warning in the deploy log) on the Docker test bed, each serving the sample page through the proxy.
- **Acceptance:** One sample app builds and serves through each builder, inside the published image.
- **Verify:** `just e2e app_git_nixpacks app_git_railpack`
- **Size:** M

### P05.S02 — Heroku and Paketo buildpacks
- **Features:** BLD-005, BLD-006
- **Depends on:** P05.S01
- **Refs:** `ref/dokploy/packages/server/src/utils/builders/heroku.ts`, `ref/dokploy/packages/server/src/utils/builders/paketo.ts`
- **Do:** Add the `pack` CLI. Implement both with `pack build` and the right builder image, honoring `heroku_version`, env and build args. Remove the stub errors and the "unsupported" list in `core/crates/oxploy-api/src/routers/settings.rs:159`. Done, 2026-12-12: `just e2e app_git_heroku` passes 13/13 in 641s and `just e2e app_git_paketo` passes 13/13 in 1942s on the Docker test bed, each serving the sample program's page through the proxy.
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
- **Implemented:** 2026-12-03. Verification is deferred to the final pass (D-21). Check first that the `app_build_options` scenario exists (it is not written yet), that a broken nginx config fails `RUN nginx -t` with readable parser output while keeping the old version serving, and that Railpack 0.45.0 honors `RAILPACK_BUILD_CMD` and `RAILPACK_START_CMD` via `--env`.

### P05.S04 — Zip upload
- **Features:** SRC-006
- **Depends on:** P02.S03
- **Refs:** `ref/dokploy/packages/server/src/utils/builders/drop.ts`
- **Do:** Replace the fake handler with a multipart `POST /applications/{id}/upload`. Limit the size with a setting (default 500 MB), reject path traversal and symlinks during extraction, extract to a job temp dir, then run the normal build path. `upload.rs` on `implementation` (P00.S07) carries 40 traversal, zip-slip, symlink and null-byte cases to take with it. Done, 2026-12-11: `cargo test -p oxploy-infra upload_` passes 5 (traversal entries, a symlink entry, a special-file and null-byte entry refused; a plain archive extracts) and `just e2e app_zip_upload` passes 15/15 in 174s (traversal archive refused 400, a plain archive deploys and serves).
- **Acceptance:** A zip deploys. Tests reject `../` entries, symlinks that escape, and oversize uploads.
- **Verify:** `cargo test -p oxploy-infra upload_ && just e2e app_zip_upload`
- **Size:** M

### P05.S05 — Git options
- **Features:** SRC-008, SRC-009, SRC-010
- **Depends on:** P03.S02
- **Files:** `core/crates/oxploy-infra/src/git/mod.rs`
- **Do:** `git2` has no LFS support, so use the `git` CLI for LFS repos. Add shallow clone (on by default, as in Coolify) and pin-to-commit. Provisioning installs `git-lfs`. Done, 2026-12-11: `cargo test -p oxploy-infra git_options_` passes 4 (shallow CLI clone holds one commit, git2 shallow falls back when the transport refuses depth, a pinned commit is checked out, an LFS clone materializes real files) and `just e2e git_options` passes 15/15 in 238s. The deploy-key sentence is not proven against an SSH git server (SRC-002 stays open): the harness serves Git over HTTP only.
- **Acceptance:** A private repo clones with a deploy key. An LFS repo materializes real files. A shallow clone has one commit. A pinned commit deploys that commit.
- **Verify:** `just e2e git_options`
- **Size:** S

### P05.S06 — Finish preview deployments
- **Features:** PRV-004, PRV-005, PRV-006, PRV-007, PRV-008, PRV-009, PRV-010
- **Depends on:** P10.S02
- **Refs:** `ref/coolify/app/Jobs/ProcessGithubPullRequestWebhook.php`, `ref/coolify/app/Actions/Application/CleanupPreviewDeployment.php`
- **Do:** On PR close, remove service, domain, image and build dir. Enforce `preview_limit` and return a clear PR comment when over it. Check collaborator permission before building a PR from a fork, and post a blocked comment otherwise. Add a URL template with `{{pr_id}}` and `{{domain}}`. Done, 2026-12-14: `just e2e preview_lifecycle` passes 42/42 on fork CI run 49397454373 (teardown to zero leftovers, the limit's 409 and comment, the templated host, the public toggle both ways); `preview_fork_blocked` passes 14/14 (run 49331105182); the redeploy and manual routes pass in `preview_fork_manual` and `preview_deploy_log_path` (run 49366076983).
- **Acceptance:** Open, push and close a PR against a fake GitHub: build, rebuild, then zero leftover Docker objects. A non-collaborator's PR does not build.
- **Verify:** `just e2e preview_lifecycle preview_fork_blocked`
- **Size:** M

### P05.S07 — Real rollback
- **Features:** APP-008, APP-009
- **Depends on:** P04.S01
- **Refs:** `ref/coolify/app/Actions/Application/GetRollbackImages.php`, `ref/dokploy/apps/dokploy/server/api/routers/rollbacks.ts`
- **Do:** When `rollback_active` is on, each successful deploy records the image, the full app config and the deployment id. Honor `rollback_registry_id`, and keep images from being pruned. Keep the last N (a setting). Restore redeploys the recorded image and config with no rebuild. Done, 2026-12-11: `just e2e app_rollback` passes 22/22 in 283s — v1 and v2 deploy and serve, two snapshots are recorded, a restore of v1 builds nothing and serves v1 again, and a cleanup run keeps the retained snapshot image.
- **Acceptance:** Deploy v1, then v2, then roll back: v1 serves without a build. A pruning run keeps retained images.
- **Verify:** `just e2e app_rollback`
- **Size:** M

### P05.S08 — Pre and post deploy commands
- **Features:** APP-010
- **Depends on:** P04.S03
- **Do:** Add a command and a target container for each hook. Pre-deploy runs in the old container, if there is one, and post-deploy in the new one. A pre-deploy failure aborts the deploy, and a post-deploy failure marks it failed while leaving the new version live. Stream output to the deploy log. Done, 2026-12-11: `just e2e app_deploy_hooks` passes 20/20 in 323s — both hooks' output reaches the deploy log, and a failing pre-deploy command (targeted at the service's task prefix) stops the deploy with the old version serving.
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
- **Implemented:** 2026-12-03. Verification is deferred to the final pass (D-21). Check first that the `two_node_resource_move` scenario exists (it is not written yet), that a DB-backed app moves from node A to B with data intact, and that killing or cancelling a move before verification leaves node A working and resumes cleanly from its copied-volume checkpoints.

### P05.S10 — Patch editor
- **Features:** APP-015
- **Depends on:** P05.S05
- **Refs:** `ref/dokploy/apps/dokploy/server/api/routers/patch.ts`
- **Do:** Add routes that keep a working copy per app: ensure repo, list directories, read a file, save an edited file as a patch, mark a file for deletion, toggle a patch, clean repos. Contain all paths with `SafePath`. The seven routes exist on `implementation` (P00.S07) with no tests of their own, so write them when taking the code. Done, 2026-12-11: `just e2e patch_workflow` passes 18/18 in 182s — ensure-repo, browse and read work, traversal and escaping saves answer 400, and the next deploy includes the saved patch.
- **Acceptance:** Edit a file through the API, and the next deploy includes the change. A traversal path returns 400.
- **Verify:** `just e2e patch_workflow`
- **Size:** M

### P05.S11 — Image updates and adoption
- **Features:** APP-021
- **Depends on:** P05.S07
- **Do:** Poll the registry digest for image-based apps. Offer per-app modes: off, notify, redeploy. Add a global run-now. Add an endpoint that turns a container found on a server into a managed app, copying image, env, ports, mounts and labels. Done, 2026-12-11: `just e2e adopt_container` passes 17/17 in 232s (APP-021). The image-update half is not proven — a local-registry digest push has no harness to run against — and is split to P05.S33 (APP-020).
- **Acceptance:** Pushing a new digest to a local registry redeploys an app in redeploy mode, and only sends an alert in notify mode. An adopted container survives a redeploy with the same settings.
- **Verify:** `just e2e image_auto_update adopt_container`
- **Size:** M

### P05.S12 — Service dependencies
- **Features:** APP-022
- **Depends on:** P02.S03
- **Do:** Add dependency edges within a project, rejecting cycles on write. A deploy of a service queues its dependents in order, after the first is healthy. Done, 2026-12-11: `just e2e service_dependencies` passes 19/19 in 283s — cycle 422, duplicate 409, redeploying A redeploys B after A finishes, and a failed A queues nothing.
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
- **Implemented:** 2026-12-04. Verification is deferred to the final pass (D-21). Check first that the `build_resource` E2E scenario the Verify line names is written (it is not), then that a dockerfile build with `platforms` `linux/amd64` and `linux/arm64` pushes a manifest list holding both, that two runs give `1.0.1` and then `1.0.2`, that a deploy of an application with `buildId` pulls the second, and that `GET /builds/{id}/stats` counts both runs.

### P05.S14 — On-demand cloud builders
- **Features:** BLD-022
- **Depends on:** P03.S06
- **Do:** Add a builder type that starts a cloud instance, connects through `ServerContext`, builds, and always terminates the instance, including after a failed build or a panel restart. Design from Komodo's docs only, because its code is GPL. Start with AWS, behind a provider trait. Done, 2026-12-11: `cargo test -p oxploy-jobs cloud_builder_` passes 5 (ends well, dropped run, refused start, cancel while booting, sweep after a refusal with a live run left alone), `cargo test -p oxploy-infra cloud_` passes 3 (SigV4 vector, both EC2 state parsers) and the oxploy-domain instance-type checks pass 2, hyphenated types included.
- **Acceptance:** Against a fake cloud API, every path ends with the instance terminated. A panel restart mid-build still terminates it.
- **Verify:** `cargo test -p oxploy-jobs cloud_builder_`
- **Size:** L

### P05.S15 — Build presets and external images
- **Features:** BLD-024, BLD-025, BLD-026
- **Depends on:** P05.S01
- **Do:** Detect the framework and monorepo layout from a repository and prefill build settings. Temps' MIT or Apache presets may be reused with attribution. Warn when the host has too little memory for the chosen builder, and cap parallel builds per server. Add scoped CI tokens that register an already-built image against an app. Done, 2026-12-11: `cargo test -p oxploy-jobs preset_` passes 5 (Next.js, Vite, Go, Rust, Python and a pnpm workspace member against fixture checkouts), the CI-token API test passes (own-app scoping and revocation, with the revocation write fixed), and the Railpack memory warning is proven live in the app_git_railpack run.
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
- **Do:** Found in P04.S10; the rows have the evidence. Reuse the `preview_deployment` row of a pull request instead of inserting a second one with the same `app_name`: write its branch and title again, set its status back to `idle`, and let the new deploy supersede the one running. Write `isPreviewDeployment` and `previewDeploymentId` on the deployment row of a preview deploy. Done, 2026-12-14: `just e2e preview_lifecycle` passes 42/42 on fork CI run 49397454373: the synchronize webhook answers 200, the row takes the new title and branch under the same id and subdomain, and `GET /deployments/type/preview` names its deploys.
- **Acceptance:** A PR opened, then pushed to again, rebuilds one preview under the same id and subdomain and the webhook answers 200 both times; `GET /deployments/type/preview` lists that deploy.
- **Verify:** `just e2e preview_lifecycle`
- **Size:** S

### P05.S18 — Clone a GitHub application with its App token
- **Features:** SRC-011
- **Depends on:** P05.S10, P05.S15
- **Files:** `core/crates/oxploy-api/src/routers/patch.rs`
- **Do:** Have `resolve_app_clone_spec` in `core/crates/oxploy-api/src/routers/patch.rs` clone a GitHub application with an installation token of its App, through the `github_app_credentials` that P06.S14 put in the same file for a compose, so the patch editor and `POST /applications/{id}/detect-preset` read a private repository. Done, 2026-12-14: `just e2e app_github_patch_repo` passes 15/15 on fork CI run 49397454373: ensure-repo through the App token lists the private repository files, detect-preset answers the preset, the recorded clone carried the installation token, and without an account ensure-repo is refused.
- **Acceptance:** `POST /applications/{id}/patches/ensure-repo` on a private GitHub application lists its files.
- **Verify:** `just e2e app_github_patch_repo`
- **Size:** S

### P05.S19 — Clone a private GitHub application for its deploy with its App token
- **Features:** SRC-012
- **Depends on:** P05.S18
- **Files:** `core/crates/oxploy-jobs/src/deploy.rs`, `core/crates/oxploy-api/src/routers/application.rs`
- **Do:** Have the clone of a deploy, a preview deploy or a build of a GitHub application that has a `github_id` carry an installation token of its App, minted when the job runs from the application's GitHub account as `github_app_credentials` in `core/crates/oxploy-api/src/routers/patch.rs` mints one: no token goes into the job payload. Done, 2026-12-14: `just e2e app_github_deploy` passes 15/15 on fork CI run 49397454373: the private repository deploys and serves, no token stands in the queued answer, and the fake recorded the installation token on the clone.
- **Acceptance:** `POST /applications/{id}/deploy` on a private GitHub application clones the repository and deploys, and the job's payload holds no token.
- **Verify:** `just e2e app_github_deploy`
- **Size:** M

### P05.S20 — A clone gives its HTTPS credentials to its own host alone
- **Features:** SRC-013
- **Depends on:** P05.S19
- **Files:** `core/crates/oxploy-infra/src/git/operations.rs`, `core/crates/oxploy-infra/src/git/cli.rs`
- **Do:** Have both clone paths give the username and password of a `GitAuth` only to the host of the URL the clone was asked for: `make_callbacks` in `core/crates/oxploy-infra/src/git/operations.rs` reads the URL it is asked for, and the credential helper `core/crates/oxploy-infra/src/git/cli.rs` sets up is bound to that host. A submodule whose `.gitmodules` URL names another host is refused, and the clone says so. Done, 2026-12-11: `cargo test -p oxploy-infra submodule_credentials` passes 4 — own-host-only credential rule, cross-host submodule refused by name over git2 and through the CLI before any fetch (nothing reaches the other host).
- **Acceptance:** A repository whose `.gitmodules` names a submodule on another host, cloned with a username and a password over git2 and through the `git` CLI, sends them to the clone's host alone, and the clone fails saying the submodule is on another host.
- **Verify:** `cd core && cargo test -p oxploy-infra submodule_credentials`
- **Size:** S

### P05.S21 — The log of a webhook preview deploy is written in the data dir
- **Features:** PRV-013
- **Depends on:** P02.S11
- **Files:** `core/crates/oxploy-api/src/routers/git_provider.rs`
- **Do:** Have `spawn_matching_previews` build the log path of the deployment of each preview it deploys as `preview_deploy` does, `<data dir>/deployments/<preview id>/log`, so that the worker writes the log in the data dir. Done, 2026-12-14: the webhook preview's log stands in the data dir where a manual preview writes it (fork CI run 49366076983, 16/16).
- **Acceptance:** A preview deployed by a pull-request webhook has the log of its deployment at `<data dir>/deployments/<preview id>/log`, where a manual preview deploy writes it.
- **Verify:** `just e2e preview_deploy_log_path`
- **Size:** S

### P05.S22 — The GitHub source of an application keeps the trigger type it is given
- **Features:** SRC-014
- **Depends on:** P05.S05
- **Files:** `core/crates/oxploy-api/src/routers/application.rs`
- **Do:** Have `save_github_provider` store the `trigger_type` its request names when it names a trigger, and answer `400` naming `trigger_type` for a value that names no trigger, as `PATCH /compose/{id}` does, without changing the application for it. Done, 2026-12-11: the `application_trigger_type_is_kept_and_validated` integration test passes against the real test Postgres — "tag" is stored, "pus" answers 400 naming the field and changes nothing.
- **Acceptance:** `POST /applications/{id}/save-github-provider` with `trigger_type: "tag"` is answered `200` and the row of the application holds `tag`; the same request with `trigger_type: "pus"` answers `400` naming the field and changes nothing.
- **Verify:** `cargo test -p oxploy-api application_trigger_type`
- **Size:** S

### P05.S23 — A preview from a fork, and a preview deploy that outlives its teardown
- **Features:** PRV-014, PRV-015, PRV-016
- **Depends on:** P05.S06
- **Files:** `core/crates/oxploy-jobs/src/deploy.rs`, `core/crates/oxploy-infra/src/git/operations.rs`, `core/crates/oxploy-api/src/routers/git_provider.rs`
- **Do:** Found in P05.S06; the rows have the evidence. Have the deploy of a preview from a fork clone the head of the pull request, which the webhook gives the job as the head sha, instead of a branch of the base repository. Mark the job of a pull request whose author is no collaborator, and build it with the `previewEnv` overlay alone and none of the production build secrets and build args, as Coolify does for a public pull request. Have a preview deploy that finds the row of its preview gone once it has deployed remove what it just deployed, the service or the containers, the routes and the image. Done, 2026-12-14: `just e2e preview_fork_head` and `preview_teardown_race` pass on fork CI run 49366076983 (14/14, 16/16) and `preview_public_no_secrets` passes 15/15 on run 49397454373: the collaborator fork serves its own head, the public preview's container holds the preview overlay alone, and a mid-build teardown leaves nothing behind.
- **Acceptance:** A collaborator's pull request from a fork builds its own head and serves it under the preview address; a public one from another author builds, and neither its container nor its build holds a production env value or build secret. A preview deploy that passes its last point of cancellation, whose preview is torn down before it ends, leaves no service, container, route file or image behind.
- **Verify:** `just e2e preview_fork_head preview_public_no_secrets preview_teardown_race`
- **Size:** M

### P05.S24 — What P05.S23 left: a fork's preview made by hand, and what a public pull request's preview still gets
- **Features:** PRV-017, PRV-018, PRV-019, PRV-020
- **Depends on:** P05.S23
- **Files:** `core/crates/oxploy-api/src/routers/preview_deployment.rs`, `core/crates/oxploy-providers/src/github.rs`, `core/crates/oxploy-jobs/src/deploy.rs`
- **Do:** Have `preview_deploy` and `redeploy_preview_deploy` ask GitHub, through the App installation of the application, what the head of the pull request is and whether it comes from a fork, and queue as the webhook does: pinned to that head, with `pull_request_head` set for a fork. Have a preview deploy marked `is_public_pull_request` mount none of the mounts of the application. Have a preview deploy that fails or is stopped leave the status of its application alone, and have `apply_custom_git` leave the branch of a preview deploy alone.
- **Acceptance:** A preview of a fork queued by hand or deployed again builds the head of its pull request; the container of a public pull request's preview has no mount of the application; a failed or stopped preview deploy changes no status of its application; a preview of a `git` source deployed again builds the branch of its pull request.
- **Verify:** `just e2e preview_fork_manual preview_public_no_mounts preview_status_own preview_git_source_branch`
- **Size:** M
- **Implemented:** 2026-12-06. Every sentence of the Do text has its code; the four scenarios the Verify line names are not written and nothing has run. Verification is deferred to the final pass (D-21). Check first that the runner gets `preview_fork_manual`, `preview_public_no_mounts`, `preview_status_own` and `preview_git_source_branch`, and that `POST /applications/{id}/preview-deploy` and its `redeploy` route on a GitHub application queue a job pinned to the head GitHub names, with `pull_request_head` for a fork and `is_public_pull_request` for an author who is no collaborator, that the container of that preview has no mount of the application, that a failed or stopped preview deploy leaves the status of its application as it was, and that a preview of a `git` source deployed again clones the branch on its row and not `custom_git_branch`.

### P05.S25 — The address of the pull request on a preview made by hand
- **Features:** PRV-021
- **Depends on:** P05.S24
- **Files:** `core/crates/oxploy-api/src/routers/preview_deployment.rs`
- **Do:** Have `preview_deploy` write on the row of a new preview the address of its pull request for an application whose source is not GitHub: `https://<host>/<owner>/<repository>/pull/<number>`, with the owner and the repository the application names where it names them, and for a `git` source the host and the path of `custom_git_url`; where neither names a repository, take `pull_request_url` from the request. The row of a preview the application already keeps is left as it is. Done, 2026-12-11: the `preview_pull_request_url_is_built_kept_and_validated` integration test passes against the real test Postgres — built from the git URL, kept on redeploy, taken from the request where no repository is named, 422 for a non-web address.
- **Acceptance:** `POST /applications/{id}/preview-deploy` on an application with a `git` source at `https://git.example.com/acme/api.git` writes `https://git.example.com/acme/api/pull/7` on the row of a new preview of pull request 7, and the row of a preview the application already keeps keeps its address.
- **Verify:** `cd core && cargo test -p oxploy-api preview_pull_request_url` with `OXPLOY_TEST_DATABASE_URL` set
- **Size:** S

### P05.S26 — A preview of a fork of a `git` source on GitHub is built from the head of its pull request
- **Features:** PRV-022
- **Depends on:** P05.S24
- **Files:** `core/crates/oxploy-api/src/routers/preview_deployment.rs`, `core/crates/oxploy-api/src/routers/github.rs`, `core/crates/oxploy-jobs/src/deploy.rs`
- **Do:** Have `preview_deploy` and `redeploy_preview_deploy` ask GitHub of an application with a `git` source whose `custom_git_url` is on github.com, through the App installation of a GitHub account: take `owner/repository` from the URL, and queue as a GitHub source does (PRV-017). Have the clone of such a preview carry an installation token of that account where the repository is private, which `clone_and_prepare` gives to a `github` source alone today.
- **Acceptance:** `POST /applications/{id}/preview-deploy` on an application with a `git` source at `https://github.com/acme/api.git` and a pull request from a fork queues a job pinned to the head GitHub names with `pull_request_head` set, and its deploy clones that head of a private repository.
- **Verify:** `just e2e preview_git_source_fork`
- **Size:** S
- **Implemented:** 2026-12-06. Every sentence of the Do text has its code; the `preview_git_source_fork` scenario the Verify line names is not written and nothing has run. Verification is deferred to the final pass (D-21). Check first that the runner gets `preview_git_source_fork`, and that `POST /applications/{id}/preview-deploy` on an application with a `git` source at `https://github.com/acme/api.git` and a pull request from a fork queues a job whose payload holds the head GitHub names with `pull_request_head` and the `github_id` of the account asked, whose deploy clones that head of a private repository with an installation token of that account; then that the `redeploy` route does the same for a preview the application already keeps.

### P05.S27 — What P05.S26 left: which GitHub account is asked, and a github.com URL not written in lower case
- **Features:** PRV-023, PRV-024
- **Depends on:** P05.S26
- **Files:** `core/crates/oxploy-api/src/routers/github.rs`, `core/crates/oxploy-api/src/routers/preview_deployment.rs`, `core/crates/oxploy-jobs/src/deploy.rs`
- **Do:** Have a preview made by hand or deployed again of an application with a `git` source on github.com ask GitHub through the GitHub account whose installation may read the repository, where the application names none: ask each account in turn until one answers of the pull request, and ask it alone of what the author of a fork may do. Have the clone agree with what was asked of the URL: a `custom_git_url` whose scheme and host differ from `https://github.com` in case alone is given the installation token as well.
- **Acceptance:** With two GitHub accounts, `POST /applications/{id}/preview-deploy` on an application with a `git` source at `https://github.com/org-b/api.git`, whose repository only the second account's installation may read, queues a preview instead of answering `404`; the same on an application at `https://GitHub.com/org-b/api.git` clones the head of its private repository.
- **Verify:** `just e2e preview_git_source_account preview_git_source_url_case`
- **Size:** S
- **Implemented:** 2026-12-06. Every sentence of the Do text has its code; the `preview_git_source_account` and `preview_git_source_url_case` scenarios the Verify line names are not written and nothing has run. Verification is deferred to the final pass (D-21). Check first that the runner gets `preview_git_source_account` and `preview_git_source_url_case`, and that with two GitHub accounts `POST /applications/{id}/preview-deploy` on an application with a `git` source at `https://github.com/org-b/api.git`, whose private repository only the second account's installation may read, queues a job whose `github_id` is the second account where the first answers `404`; then that the author of a fork is asked of through that account alone, that a pull request every account answers `404` still answers `404`, and that the same application at `https://GitHub.com/org-b/api.git` clones the head of its private repository with the installation token.

### P05.S28 — The GitHub account a webhook speaks through for a pull request
- **Features:** PRV-025
- **Depends on:** P05.S27
- **Files:** `core/crates/oxploy-api/src/routers/github.rs`
- **Do:** Have `github_webhook` post the comments it leaves on a pull request, and ask what the author of a fork may do where the application names no GitHub account, through the GitHub account whose installation may act on the repository of the pull request: the one an application of that repository names, and where none does, ask each account in turn until one answers, as a preview made by hand is asked (PRV-023).
- **Acceptance:** With two GitHub accounts, a webhook of a pull request from a fork that gets no preview, of a private repository that only the second account's installation may read, leaves its comment on the pull request through the second account, and an application of that repository that names no account is told through the second account whether the author is a collaborator.
- **Verify:** `just e2e preview_comment_account`
- **Size:** S
- **Implemented:** 2026-12-06. Every sentence of the Do text has its code; the `preview_comment_account` scenario the Verify line names is not written and nothing has run. Verification is deferred to the final pass (D-21). Check first that the runner gets `preview_comment_account`, and that with two GitHub accounts a `pull_request` webhook of a fork, for a private repository only the second account's installation may read, asks GitHub of the pull request through the first account, then the second, leaves its blocked comment through the second and asks through the second whether the author is a collaborator for an application that names no account; then that the same goes through the account an application of the repository names, alone.

### P05.S29 — A pull request webhook finds the applications of a `git` source on github.com
- **Features:** PRV-026
- **Depends on:** P05.S28
- **Files:** `core/crates/oxploy-api/src/routers/git_provider.rs`, `core/crates/oxploy-api/src/routers/github.rs`
- **Do:** Have `github_webhook` match, for a pull request, the applications with a `git` source whose `custom_git_url` names the repository of the pull request on github.com (`github_url_repository` in `core/crates/oxploy-api/src/routers/preview_deployment.rs`) and whose `custom_git_branch` is its base branch, as it matches those whose `owner`, `repository` and `branch` name them, and queue their previews with the GitHub account asked of the pull request (`webhook_account`), so that the clone of a private repository takes an installation token as a preview made by hand does (PRV-022, PRV-023).
- **Acceptance:** A `pull_request` webhook of a private repository on github.com queues a preview of an application with a `git` source at `https://github.com/org/api.git` whose `custom_git_branch` is the base branch of the pull request; the job carries the `github_id` of the GitHub account whose installation may read the repository, and its deploy clones through it.
- **Verify:** `just e2e preview_git_source_webhook`
- **Size:** S
- **Implemented:** 2026-12-06. Every sentence of the Do text has its code; the `preview_git_source_webhook` scenario the Verify line names is not written and nothing has run. Verification is deferred to the final pass (D-21). Check first that the runner gets `preview_git_source_webhook`, and that a `pull_request` webhook with action `opened` of a private repository on github.com queues a preview of an application with a `git` source at `https://github.com/org/api.git` whose `custom_git_branch` is the base branch of the pull request, whose job carries the `github_id` of the GitHub account whose installation may read the repository and whose deploy clones through it; then that an application whose `custom_git_branch` is another branch, or whose `custom_git_url` is of another repository or host, gets none, that one whose URL writes the owner and the repository in another case gets one, and that where no account answers of the pull request nothing is queued and the webhook lists the application under `skipped` with `no_github_account`.

### P05.S30 — A closed pull request takes the previews of an application with a `git` source on github.com with it
- **Features:** PRV-027
- **Depends on:** P05.S29
- **Files:** `core/crates/oxploy-api/src/routers/preview_deployment.rs`, `core/crates/oxploy-api/src/routers/git_provider.rs`
- **Do:** Have `close_pull_request_previews` find the applications of the repository of the closed pull request as a `pull_request` webhook finds them for its previews (PRV-026): those whose `owner` and `repository` name it, and those with a `git` source whose `custom_git_url` names it on github.com, whatever their `custom_git_branch`, and tear their previews of that pull request down (PRV-004).
- **Acceptance:** A `pull_request` webhook with action `closed`, of a repository on github.com, tears the preview of that pull request of an application with a `git` source at `https://github.com/org/api.git` down, as it does the preview of an application whose `owner` and `repository` name the repository, whether a webhook queued it or it was made by hand.
- **Verify:** `just e2e preview_git_source_closed`
- **Size:** S
- **Implemented:** 2026-12-06. Every sentence of the Do text has its code; the `preview_git_source_closed` scenario the Verify line names is not written and nothing has run. Verification is deferred to the final pass (D-21). Check first that the runner gets `preview_git_source_closed`, and that a `pull_request` webhook with action `closed` of `org/api` on github.com tears the preview of that pull request of an application with a `git` source at `https://github.com/org/api.git` down, as it does the preview of an application whose `owner` and `repository` name the repository, whether a webhook queued it or it was made by hand; then that it goes whatever the `custom_git_branch` of the application, that one whose URL writes the owner and the repository in another case gets it too, and that a `git` source of another repository or of another host keeps its preview, as does a preview of another pull request.

### P05.S31 — A `git` URL written as `git@GitHub.com:owner/repository.git` names its repository on github.com
- **Features:** PRV-028
- **Depends on:** P05.S30
- **Files:** `core/crates/oxploy-api/src/routers/preview_deployment.rs`
- **Do:** Have `github_url_repository` (`core/crates/oxploy-api/src/routers/preview_deployment.rs`) read the host of a `git` URL with no difference of case, as it reads the owner and the repository, so that `git@GitHub.com:org/api.git` names `org/api` on github.com as `git@github.com:org/api.git` does, and such an application gets what one at `git@github.com:org/api.git` gets: a preview made by hand of a fork is built from the head of its pull request (PRV-022), a `pull_request` webhook queues its preview (PRV-026) and a closed pull request takes it down (PRV-027).
- **Acceptance:** An application with a `git` source at `git@GitHub.com:org/api.git` gets what an application at `git@github.com:org/api.git` gets: `POST /applications/{id}/preview-deploy` is asked of GitHub of its pull request, a `pull_request` webhook with action `opened` of `org/api` queues its preview, and one with action `closed` tears it down.
- **Verify:** `just e2e preview_git_url_host_case`
- **Size:** S
- **Implemented:** 2026-12-06. Every sentence of the Do text has its code; the `preview_git_url_host_case` scenario the Verify line names is not written and nothing has run. Verification is deferred to the final pass (D-21). Check first that the runner gets `preview_git_url_host_case`, and that an application with a `git` source at `git@GitHub.com:org/api.git` gets what one at `git@github.com:org/api.git` gets: `POST /applications/{id}/preview-deploy` is asked of GitHub of its pull request and queues a job carrying the `github_id` of the account asked, a `pull_request` webhook with action `opened` of `org/api` queues its preview and one with action `closed` tears it down, while a `git` source at `git@GitHub.com:org/other.git` and one at `git@gitlab.com:org/api.git` still get none.

### P05.S32 — Prove a deploy-key clone against an SSH git server
- **Features:** SRC-002
- **Depends on:** P05.S05
- **Do:** Extend the E2E harness with an SSH git server (the test-bed VM's sshd serving a private repository is enough) and prove that an application whose repository is private clones with its deploy key and deploys. Split out of P05.S05 in the verification pass: everything else of that step is proven, this sentence is not, because the sample Git server speaks HTTP only. Done, 2026-12-14: proven at the clone layer instead of through a system sshd — the test's russh fixture authenticates the deploy key by signature and serves a real `git-upload-pack`; with the key the clone succeeds, without it is refused. `cargo test -p oxploy-infra git_options_ssh_deploy_key_clone` passes.
- **Acceptance:** A private repository clones with a deploy key and deploys.
- **Verify:** `cargo test -p oxploy-infra git_options_ssh_deploy_key_clone`
- **Size:** S

### P05.S33 — Prove image auto-update against a local registry
- **Features:** APP-020
- **Depends on:** P05.S13
- **Do:** Give the E2E harness a registry both sides can reach: the DinD daemon pushing over HTTP (an insecure-registry setting scoped to the test bed) and the server process reading digests on loopback. Then prove `image_auto_update`: a second digest pushed to the registry queues a deploy in `redeploy` mode and only alerts in `notify` mode. Split out of P05.S11 in the verification pass.
- **Acceptance:** Pushing a new digest to a local registry redeploys an app in redeploy mode, and only sends an alert in notify mode.
- **Verify:** `just e2e image_auto_update`
- **Size:** M
- **Blocked:** docker: the DinD daemon is not started with an insecure registry and a registry container's published port is not reachable from the server process
