# Upstream batch, December 2026

The six reference projects were updated to their versions of December 2026 and compared with Oxploy. This batch builds the 26 features chosen from that comparison, maps every new upstream unit, and fixes the bugs found on the way. The features are in the [plans](../README.md#by-sub-plan) as 🟡 rows with their commit and tests. They become ✅ only after the runs under [not proven](#not-proven).

Written on 2026-12-26 against `14e7896e0`.

## What was run

| Check | Result |
|---|---|
| Workspace build | Passes on `14e7896e0` |
| `cargo clippy` with warnings as errors | Passes on `14e7896e0` |
| `cargo test --workspace` | 3,748 passed, 2 failed, 9 ignored, on an earlier commit. The two need Docker and pass on the test VM |
| `cargo test -p oxploy-jobs --lib` | 314 passed, 3 ignored, on `14e7896e0` |
| Proxy switch and server suites on a real Docker | 3 of 3 and 31 of 31, on an earlier commit |
| Admin check, tests and build | 0 errors, 212 of 212, builds, on an earlier commit |
| `cargo deny`, `cargo audit` | Pass; the audit lists 17 allowed warnings |

End-to-end scenarios ran on the test VM. It emulates its processor and has 2.4 GB of memory, so the runner waited longer than usual. The builds differ: no single commit has run them all.

- **Passed in the last round (37):** `forward_auth`, `transactional_email`, `queue_concurrency`, `proxy_switch_routes`, `backup_rotation`, `webserver_restore_logs`, `saml_keycloak`, `proxy_ops`, `proxy_watchdog`, `image_auto_update`, `server_health_jobs`, `federation`, `two_node_db`, `two_node_streams`, `postgres_pitr`, `backup_options`, `backup_safety_net`, `volume_backup_schedule`, `app_zip_upload`, `app_container_options`, `compose_options`, `compose_adopt`, `domain_basic`, `domain_options`, `panel_routes`, `general_webhooks`, `automation_schedules`, `log_drains`, `db_import`, `db_major_upgrade`, `preview_teardown_race`, `preview_status_own`, `preview_fork_blocked`, `preview_git_source_branch`, `app_git_railpack`, `registry_cleanup`, `task_history`.
- **Passed on a GitHub runner, 2026-12-27 (4):** `db_lifecycle` 191 checks, `backup_engines` 63, `smoke` 51, `edge_rules` 34.
- **Passed in earlier rounds (40):** `doctor`, `app_image_deploy`, `app_git_dockerfile`, `compose_raw_with_domain`, `access_gate`, `rbac_denied`, `backup_restore_postgres`, `volume_backup_restore`, `preview_lifecycle`, `smoke`, `app_redeploy_zero_downtime`, `app_rollback`, `app_stop_start_delete`, `compose_workflow`, `compose_policy`, `compose_service_ops`, `compose_cascade_magic`, `template_bundled_deploy`, `db_config`, `db_tls`, `password_health`, `restore_plan`, `preview_public_no_mounts`, `terminal_controls`, `terminal_sessions`, `terminal_execute_bounds`, `step_up`, `setup_token`, `cli_login`, `ai_gateway`, `ai_workflow`, `sentry_ingest`, `uptime_status_page`, `notification_on_deploy`, `crash_recovery`, `deploy_cancel`, `two_node_smoke`, `two_node_app_deploy`, `proxy_switch_traffic`, `traefik_discovery`.

## Not proven

- **`app_git_nixpacks`:** not proven. It needs the `nixpacks` program, which the Docker image of the panel has and the test VM and the CI runner do not.
- **`db_engines_extra`:** 56 checks passed for Valkey, PostGIS, TimescaleDB and RustFS. Cassandra did not fit in the memory of the test VM, so the run was stopped there.
- **`db_new_engines_everywhere`:** 40 passed and 2 failed, on the clone of a live ClickHouse (DBS-059).
- **`cargo test --workspace`:** not repeated since the last fixes.
- **Browser suite (`admin/e2e`):** passes on the pull request. Several new forms have no browser test and are checked by types only; their rows say so.
- **Idle memory:** 186.7 MiB in CI against a budget of 175.7 MiB. The branch before this batch measured 173.4 MiB. About 8 MiB of the growth is data and 4 MiB is the larger program.
- **Docker image of the panel:** not built.
- **Real outside services:** Azure DevOps, SES, AI providers and GitHub pull requests were tested against fakes. LXC guests, a server with its own certificate authority and an `apt` lock on a live server were not tried.

## Open work

| Feature | What is missing |
|---|---|
| TST-030 | The runs listed above |
| IAM-052 | A single sign-on button, and a callback that opens the panel |
| GIT-080 | Write permission for the GitHub App |
| JOB-036 | A cancel for running backups, restores and database deploys |
| DBS-059 | A clone of a busy database |
| BAK-037 | A free-space check before a dump is staged |
| AIX-013 | Agent runs in the job queue |

Smaller gaps with no row of their own:

- Host registry logins that use `credsStore` or `credHelpers` do not reach builds that run with a temporary Docker configuration.
- ClickHouse on an image with no shell cannot change its password or restore.
- A restore as root of files owned by unknown user ids has no test.
- PostgreSQL 18 databases made before this batch may start empty after a redeploy. This was not tested: back them up first.
- The threshold alert counts by server name, so two servers with one name share a limit.
- Raw Traefik labels in a compose file are not checked against the hosts of other organizations.
- A stack started by hand under the name of a compose record can be taken for that record.
- The price table of the AI gateway is fixed in the code and ages.
- Pull request previews exist for GitHub only.

## Decisions for the owner

1. Should every GitHub App ask for write access, or only one made for AI workflows (GIT-080)?
2. Should a clone be able to stop its source for the time of the copy (DBS-059)?

These stay out by earlier decision: billing and licensing, canvas and traffic charts, GitHub Actions runners, translations, limits for the cloud version, and Kubernetes.
