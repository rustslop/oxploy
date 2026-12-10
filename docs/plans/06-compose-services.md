# P06 — Compose and one-click services

**Depends on:** P00, P01, P02, P03, P04, P08

**Goal:** deploy any compose file, and offer both projects' template catalogs through one engine.

**Done means:** a sample from each catalog deploys and answers through the proxy, and the whole Coolify catalog passes a parse test.

## Feature status

### Compose

| ID | Feature | Src | Status | Evidence / gap | Step |
|---|---|---|---|---|---|
| CMP-001 | Compose create, read, update, delete | DC | ✅ | `core/crates/oxploy-api/src/routers/compose.rs:488` removes containers and files | — |
| CMP-002 | Deploy from raw YAML | DC | ✅ | `core/crates/oxploy-jobs/src/deploy.rs:553`; live | — |
| CMP-003 | Deploy from Git | DC | ✅ | `core/crates/oxploy-jobs/src/deploy.rs:866` | — |
| CMP-004 | Compose and Swarm stack modes | D | ✅ | `core/crates/oxploy-jobs/src/deploy.rs:642` | — |
| CMP-005 | Domain labels injected per service | DC | ✅ | `core/crates/oxploy-jobs/src/deploy.rs:674`; live, routes through labels | — |
| CMP-006 | Name randomization | D | ✅ | `core/crates/oxploy-jobs/src/job.rs:92` | — |
| CMP-007 | Isolated deployment network | D | ✅ | `core/crates/oxploy-jobs/src/job.rs:110` | — |
| CMP-008 | Custom command, sanitized | DC | ✅ | `core/crates/oxploy-jobs/src/compose_builder.rs:128` | — |
| CMP-009 | Load services, mounts, converted file | D | ✅ | `GET /compose/{id}/load-services`, `/load-mounts`, `/converted-compose` | — |
| CMP-010 | Stop and start without destroying | DC | ✅ | `core/crates/oxploy-api/src/routers/compose.rs:786` | — |
| CMP-011 | Fresh-volumes deploy | D | 🟡 | Implemented in the commit of P06.S01 on 2026-12-04: `POST /compose/{id}/deploy` and `/redeploy` take `fresh_volumes` only together with `confirm_fresh_volumes: true`; without it, or on a Swarm stack, the answer is 422 and nothing is queued. The job carries the confirmation, and the worker runs `docker compose -p <app> -f <compose path> down --volumes --remove-orphans` on the deployed file only when both are set; a failed teardown now fails the deploy instead of being skipped. Not yet verified: that is the final pass (D-21). | P06.S01 |
| CMP-012 | Separate custom build command | C | 🟡 | Implemented in the commit of P06.S01 on 2026-12-04: `compose.build_command` (forward migration `m20261204_000006`) is set on create and update, goes through the start command's `sanitize_command` (422 at save time, and again in the pipeline), and runs in the compose directory before the teardown and the start. After it the default start drops `--build`, so a second build from the compose file alone cannot replace what the custom command built. Not yet verified: that is the final pass (D-21). | P06.S01 |
| CMP-013 | Raw mode with no injected changes | C | 🟡 | Implemented in the commit of P06.S01 on 2026-12-04: `compose.raw_mode` (same migration) makes the pipeline write the resolved source bytes as they came — no parse, suffix, domain labels, network attachments or network creation — and the converted-compose endpoint returns that file unchanged. Raw mode together with `randomize`, `isolated_deployment` or `network_id` is a 422 at save time and a failed deploy in the worker, never silently ignored. Not yet verified: that is the final pass (D-21). | P06.S01 |
| CMP-014 | Start, stop, restart one service | C | 🟡 | Implemented in the commit of P06.S02 on 2026-12-04: `POST /compose/{id}/services/{service}/start`, `/stop` and `/restart` (`core/crates/oxploy-api/src/routers/compose.rs`) act through the compose's own `ServerContext`, on the containers that carry the `com.docker.compose.project` and `com.docker.compose.service` labels for a compose project, and on the Swarm service `<stack>_<service>` for a Swarm stack, where stop scales to zero and keeps the replica count in a label, start scales it back and restart is a forced update that rolls that service alone. A service Docker holds nothing of is a `404` naming the stack's services, and the stack's own status is left as it is. Not yet verified: that is the final pass (D-21). | P06.S02 |
| CMP-015 | Per-service logs | DC | 🟡 | Implemented in the commit of P06.S02 on 2026-12-04: `GET /compose/{id}/logs?service=<name>` reads one service instead of the stack's first container, from the first container carrying that service's compose labels for a compose project and from the Swarm service `<stack>_<service>`, gathered from every node, for a Swarm stack. `GET /ws/compose-service-logs/{id}?service=<name>` (`core/crates/oxploy-api/src/ws.rs`) follows the same source from the compose's own server over one tunnel. A `404` names the stack's services. Not yet verified: that is the final pass (D-21). | P06.S02 |
| CMP-016 | Compose patches | D | ✅ | Clone path applies patches: `core/crates/oxploy-jobs/src/deploy.rs:67` | — |
| CMP-017 | Combine several compose files | K | 🟡 | Implemented in the commit of P06.S06 on 2026-12-04: `compose.compose_files` (forward migration `m20261204_000007`) is an ordered list of paths relative to the compose code directory, set on create and update and each checked like `composePath`; the deploy reads every one after the compose file, from the clone or from a file mount, and merges them as `docker compose -f a -f b` reads them (`merge_compose_files` in `core/crates/oxploy-jobs/src/compose_builder.rs`) before the suffix, labels and networks, while raw mode hands Docker every file with its own `-f` and changes no byte. Not yet verified: that is the final pass (D-21). | P06.S06 |
| CMP-018 | Deploy only if changed, and restart only changed services | K | 🟡 | Implemented in the commit of P06.S06 on 2026-12-04: `compose.only_if_changed` (same migration) makes a deploy hash every service of the resolved file, after the merge, suffix, labels and networks and with the `.env` content mixed into a service that refers to a variable, and store the hashes in `compose.service_hashes`; a deploy whose hashes all match starts nothing, and one where some differ runs `docker compose up -d --no-deps` on those services alone, while a Swarm stack and a custom start command deploy in full. No stored hashes, a change outside `services`, a stop, a clone or turning the option on makes the next deploy a full one. Not yet verified: that is the final pass (D-21). | P06.S06 |
| CMP-019 | Run a one-off command from a stack service | K | 🟡 | Implemented in the commit of P06.S06 on 2026-12-04: `POST /compose/{id}/services/{service}/run` with `{"command": ["...words..."]}` runs `docker compose run --rm -T` in the compose's code directory on its own server, from the files the stack was deployed from, and answers with the exit code and the output; a non-zero exit is a failure that repeats what the command printed. A Swarm stack answers `422` and a stack with no deployed file `404`. Not yet verified: that is the final pass (D-21). | P06.S06 |
| CMP-020 | Edit a Git-backed compose file in the UI and commit it back | K | 🟡 | Implemented in the commit of P06.S06 on 2026-12-04: `POST /compose/{id}/commit` with `{path, content, message}` clones a Git-backed compose's repository on its branch into a temporary directory, writes the file, commits it as `oxploy` and pushes it with the compose's credentials: the token of its GitLab, Gitea or Bitbucket provider, an installation token of its GitHub App (`installation_access_token` in `core/crates/oxploy-providers/src/github.rs`), or the SSH key of a plain Git URL. A `raw` compose answers `422`, and a refused push is a failure. Not yet verified: that is the final pass (D-21). | P06.S06 |
| CMP-021 | Compose validation and a security policy | T | 🟡 | Implemented in cd8e7f3 on 2026-12-04: a deploy that is not raw mode validates the merged file before the stack is touched (`compose_file_problems` in `core/crates/oxploy-jobs/src/compose_builder.rs`, the domain's `validate_compose` called from `run_compose_deploy`), and a raw-mode deploy is not validated, since Docker gets that file as written; `POST /compose/{id}/deploy`, `/redeploy` and `/compose-deploy/{token}` answer `422` and queue nothing for an invalid file held in Oxploy that is the whole stack, and the worker validates the merge of a compose with `compose_files`. A project's policy (`GET` and `PUT /projects/{id}/compose-policy`, forward migration `m20261204_000008`) turns on refusals of privileged mode, host networking and host mounts; the worker checks every compose file a deploy reads, each file of a raw-mode deploy and a Git clone included, and refuses what it cannot see into (a variable in a guarded field, `extends` with a `file`, `include`). Not yet verified: that is the final pass (D-21). | P06.S07 |
| CMP-022 | Adopt a compose project already on a server | K | 🟡 | Implemented in cd8e7f3 on 2026-12-04: `GET /compose/discover?server_id=` lists the compose projects and Swarm stacks of a server from Docker's labels, and `POST /compose/adopt` (`core/crates/oxploy-api/src/routers/compose_discovery.rs`) copies the compose file Docker recorded, the `.env` of its directory (each value encrypted under a data key) and the `env_file`, config and secret files it reads from its directory into a new `raw` compose with the same project name and server, `idle` until a deploy. A Swarm stack answers `501`, a project Docker holds nothing of `404`, one Oxploy has already `409`; the build files of a service that builds its image stay on the server and are named in `skipped`, as is a relative bind mount, which a deploy resolves in the code directory instead of the project's own (CMP-031). Not yet verified: that is the final pass (D-21). | P06.S07 |
| CMP-023 | Move a stateless stack to another server | P | 🟡 | Implemented in cd8e7f3 on 2026-12-04: `POST /compose/{id}/move-stateless` (`core/crates/oxploy-api/src/routers/transfer.rs`) queues the `resource_transfer` move job with the volume copy and the source-data removal both off, and answers `422` naming the volumes, queuing nothing, when the stack has any: one declared in a file Oxploy holds (`named_volumes` in `core/crates/oxploy-jobs/src/compose_builder.rs`) or one labeled with the project on its server. Not yet verified: that is the final pass (D-21). | P06.S07 |
| CMP-024 | Confirm field for deleting a compose with its volumes | O | 🟡 | Implemented in the commit of P06.S09 on 2026-12-04: `DELETE /compose/{id}` takes `delete_volumes=true` only together with `confirm_delete_volumes=true` (`requested_delete_volumes` in `core/crates/oxploy-api/src/routers/compose.rs`), and without it the answer is `422` on `confirm_delete_volumes` before the teardown, so no container, no code directory and no row is removed. On a Swarm stack the confirmed flag is refused with `422` before the teardown, because `docker stack rm` removes no volume (CMP-032). Not yet verified: that is the final pass (D-21). | P06.S09 |
| CMP-025 | Whole-stack stop, start and delete honor the compose's server | O | 🟡 | Implemented in the commit of P06.S10 on 2026-12-04: `POST /compose/{id}/stop`, `/start` and the teardown of `DELETE /compose/{id}` (`stop_stack`, `start_stack` and `remove_compose_artifacts` in `core/crates/oxploy-api/src/routers/compose.rs`) resolve the compose's own `ServerContext` and act there: a compose project is stopped and started through its containers on that daemon, a Swarm stack is stopped with `docker stack rm` through the server's executor, and a delete runs `docker compose down` or `docker stack rm` there and removes the code directory on the server and the copy the Oxploy host holds. A `start` of a Swarm stack, or of a project Docker holds no container of on its server, queues a full deploy instead, and the answers and statuses of the routes are as before, a failure still answering `stopped: false` or `started: false` with the reason in the log. Not yet verified: that is the final pass (D-21). | P06.S10 |
| CMP-026 | Named volumes a Coolify compose leaves implicit | C | 🟡 | Implemented in the commit of P06.S11 on 2026-12-04: a deploy that is not raw mode declares at the top level, right after the file is parsed and before the suffix, every named volume a service mounts that the file does not declare (`declare_implicit_volumes` in `core/crates/oxploy-jobs/src/compose_builder.rs`, called from `run_compose_deploy`), so `uptime-kuma.yaml` is deployed with `uptime-kuma-data` declared and a randomized or isolated deploy suffixes it with the declared ones; a bind path, an anonymous volume and a source a variable fills in are left alone, and the deploy log names what was declared. Not yet verified: that is the final pass (D-21). | P06.S11 |
| CMP-027 | Magic variables and `load-services` read what a deploy deploys | O | 🟡 | Implemented in the commit of P06.S13 on 2026-12-04: `deployable_compose` (`core/crates/oxploy-api/src/routers/compose.rs`) is the one reader of the file a deploy would deploy — the stored file of a `raw` compose, or the file at `composePath` of a clone of a Git-backed compose's repository, on its branch and with its patches applied — with `compose_files` merged as the deploy merges them, each file the content of the file mount naming it or else the file of the clone or of the code directory; `start_compose_deploy` reads it before its transaction opens and hands it to the magic-variable scan, `load-services` reads it, and `converted-compose` falls back to it when no deployed file can be read. A repository that cannot be cloned or a listed file that is nowhere to be read is an error that queues nothing, and raw mode merges nothing because its deploy merges nothing; a private GitHub repository is cloned with the installation token of its App, as the patch editor is (CMP-028). Not yet verified: that is the final pass (D-21). | P06.S13 |
| CMP-028 | Patch editor reads a private GitHub compose | O | 🟡 | Implemented in the commit of P06.S14 on 2026-12-04: `resolve_compose_clone_spec` (`core/crates/oxploy-api/src/routers/patch.rs`) gives a GitHub compose that has a `github_id` the credentials `POST /compose/{id}/commit` pushes with, which moved beside it into `github_app_credentials`: `x-access-token` and an installation token of its App (`installation_access_token` in `core/crates/oxploy-providers/src/github.rs`). So `POST /compose/{id}/patches/ensure-repo` and every other clone through that spec (`commit`, and the read of the file a deploy deploys, CMP-027) read a private repository; without an App account the clone goes unauthenticated, and a token GitHub does not give fails the request. Not yet verified: that is the final pass (D-21). | P06.S14 |
| CMP-029 | YAML merge keys in a compose file | O | 🟡 | Implemented in the commit of P06.S15 on 2026-12-04: `parse_compose` (`core/crates/oxploy-domain/src/compose/mod.rs`) resolves every `<<: *anchor` of a file before it is read, an anchor that takes from an anchor included, the keys of the service winning over the merged ones, and refuses a merge key that is neither a mapping nor a list of mappings; a service that takes its `image` from an anchor keeps it, so the validation of CMP-021 accepts the file, the suffix, labels and networks reach what was merged, and the deployed file and `converted-compose` carry the image. `check_policy_yaml` resolves merge keys the same way, so the policy reads the file a deploy writes, and raw mode still hands Docker its file as written. Not yet verified: that is the final pass (D-21). | P06.S15 |
| CMP-030 | A template or imported compose deploys the file Oxploy holds | O | 🟡 | Implemented in the commit of P06.S16 on 2026-12-04: `create_compose` (`core/crates/oxploy-infra/src/db/services/core.rs`) takes the source type and stores it as the row is made, and `POST /compose/templates/deploy` (`deploy_template`, which `POST /compose/ai/deploy` calls), `POST /compose/import` and `POST /templates/{name}/deploy` (`core/crates/oxploy-api/src/routers/templates.rs`) create their compose as `raw`, so `resolve_compose_source` (`core/crates/oxploy-jobs/src/deploy.rs`) returns the stored file and nothing is cloned; `POST /compose` stores the `compose_source_type` it is given the same way, with its default unchanged (CMP-037). Not yet verified: that is the final pass (D-21). | P06.S16 |
| CMP-031 | An adopted compose keeps its relative bind mounts | O | 🟡 | Implemented in the commit of P06.S17 on 2026-12-05: `POST /compose/adopt` (`core/crates/oxploy-api/src/routers/compose_discovery.rs`) names every bind mount a service reads relative to the compose file, short or long syntax, in `skipped`, as it names a service that builds: the line gives the directory the project resolves it to and the path a deploy of the compose resolves it to inside the code directory, and the project is still adopted with its file copied as it is. A deploy still mounts a directory of the code directory that holds nothing of the project: the step says so, it does not copy the directory. Not yet verified: that is the final pass (D-21). | P06.S17 |
| CMP-032 | Delete a Swarm stack that asks for its volumes | O | 🟡 | Implemented in the commit of P06.S18 on 2026-12-05: `DELETE /compose/{id}` with `delete_volumes=true` on a Swarm stack answers `422` on `delete_volumes` before the teardown (`requested_delete_volumes` in `core/crates/oxploy-api/src/routers/compose.rs`), with the reason a fresh-volumes deploy gives (CMP-011), so the stack, its volumes, the code directory and the row stay. The same delete without the flag still runs `docker stack rm` and leaves the volumes. Not yet verified: that is the final pass (D-21). | P06.S18 |
| CMP-033 | A compose delete says when the teardown on its server failed | O | 🟡 | Implemented in the commit of P06.S19 on 2026-12-05: `DELETE /compose/{id}` (`remove_compose_artifacts` in `core/crates/oxploy-api/src/routers/compose.rs`) answers `502` naming the server when the compose's server cannot be reached, its `docker` cannot be run, or `docker compose down` or `docker stack rm` exits badly there with what it printed, and keeps the row, the code directory and what the server holds, so that the same request can be made again. A `docker` that exits `0` is no failure, whether it took the stack down or the server held nothing of it. Not yet verified: that is the final pass (D-21). | P06.S19 |
| CMP-034 | A deploy by token gives a compose its magic variables | O | 🟡 | Implemented in the commit of P06.S20 on 2026-12-05: `deploy_by_token` (`core/crates/oxploy-api/src/routers/compose.rs`) reads the file a deploy would deploy with `deployable_compose`, clone included, once the changed files of the request pass its watch paths and before its transaction opens, and runs `materialize_magic_variables` inside it, as `start_compose_deploy` does, so a compose first deployed through `POST /compose-deploy/{refreshToken}` gets a value for each `SERVICE_*` name its file declares and the next deploy keeps it. A repository that cannot be cloned, a listed compose file that is nowhere to be read, or a compose that names magic variables with `create_env_file` off is refused and queues nothing, as a manual deploy is. Not yet verified: that is the final pass (D-21). | P06.S20 |
| CMP-035 | `converted-compose` finds the deployed file of a raw compose with a `composePath` | O | 🟡 | Implemented in the commit of P06.S21 on 2026-12-05: `get_converted_compose` (`core/crates/oxploy-api/src/routers/compose.rs`) looks for the deployed file where a deploy wrote it, through the `deployed_compose_file` that `deployed_compose_files` shares: always `docker-compose.yml` for a `raw` compose, whatever its `composePath` says, and `composePath` for a Git-backed one. A `raw` compose with a `composePath` of its own therefore answers the file its deploy wrote, suffix and all, and no longer the file a deploy would deploy, which still stands in for a stack that was never deployed (CMP-027); a suffix stored on the compose is still applied a second time (CMP-040). Not yet verified: that is the final pass (D-21). | P06.S21 |
| CMP-036 | A deploy clones a private GitHub compose with its App token | O | 🟡 | Implemented in the commit of P06.S22 on 2026-12-05: the clone of a compose's deploy (`resolve_compose_source`, `core/crates/oxploy-jobs/src/deploy.rs`) is given the `x-access-token` and installation token of its App that `github_app_credentials` in the same file mints from the `github` account the compose's `github_id` names, as the job runs, so `POST /compose/{id}/deploy` of a private repository clones and deploys. The job payload carries no token and the token goes to github.com over HTTPS alone; without an App account the clone goes unauthenticated as before, and a token GitHub does not give fails the deploy. Not yet verified: that is the final pass (D-21). | P06.S22 |
| CMP-037 | A compose written in `POST /compose` with no source type deploys its own file | O | 🟡 | Implemented in the commit of P06.S23 on 2026-12-05: `create_compose` (`core/crates/oxploy-api/src/routers/compose.rs:399`) stores `raw` for a request that gives `compose_content` and no `compose_source_type`, so `resolve_compose_source` (`core/crates/oxploy-jobs/src/deploy.rs:1833`) hands the worker the stored file and clones nothing, as it does for a template or imported compose (CMP-030). A request that names a Git source type keeps it and goes on cloning its repository; one that gives neither `compose_content` nor a source type still gets `github` (CMP-042), and a value that names no source falls to the same default instead of being refused (CMP-041). Not yet verified: that is the final pass (D-21). | P06.S23 |
| CMP-038 | The log of a token, template or import deploy of a compose is written in the data dir | O | 🟡 | Implemented in the commit of P06.S24 on 2026-12-05: `deploy_by_token`, `deploy_template` and `import_compose` (`core/crates/oxploy-api/src/routers/compose.rs:1647`, 4040 and 4201) build the log path of their deployment with the data dir where `start_compose_deploy` puts it, `<data dir>/deployments/compose-<id>/log`, so the worker writes the log of each in the data dir, where `read_logs` (`core/crates/oxploy-api/src/routers/deployment.rs:619`) reads the stored path; the deploy of `POST /compose/ai/deploy` calls `deploy_template` and is corrected with it. The preview a pull-request webhook deploys has the same fault in its own file (PRV-013). Not yet verified: that is the final pass (D-21). | P06.S24 |
| CMP-039 | A cascade and a manually run schedule give a compose its magic variables | O | 🟡 | Implemented in the commit of P06.S25 on 2026-12-05: `queue_compose` (`core/crates/oxploy-jobs/src/dependencies.rs:269`) reads the file a deploy would deploy with `deployable_compose` and runs `materialize_magic_variables` inside its transaction, both new in `core/crates/oxploy-jobs/src/compose_magic.rs` and built as the two of `start_compose_deploy` are, and the compose branch of `run_schedule_manually` (`core/crates/oxploy-api/src/routers/schedule.rs:392`) calls those two of `compose.rs` the same way, so a compose first deployed by a cascade or by `POST /schedules/{id}/run` gets a value for each `SERVICE_*` name its file declares and the next deploy keeps it. A cascade now stops at a dependent whose file cannot be read or whose magic variables cannot reach their containers, with the reason written in the log of the deploy that led to it, where it queued the deploy whatever its file said. Not yet verified: that is the final pass (D-21). | P06.S25 |
| CMP-040 | `converted-compose` of a deployed compose does not suffix its services twice | O | 🟡 | Implemented in the commit of P06.S26 on 2026-12-05: `get_converted_compose` (`core/crates/oxploy-api/src/routers/compose.rs`) hands back the deployed file as the deploy wrote it, without parsing it again or applying the stored `suffix`, since the deploy wrote that file with its suffix, its domain labels and its networks already, so after a deploy of a randomized compose with a stored suffix each service is named once with the suffix. The stored suffix is still applied to the file a deploy would deploy (`deployable_compose`), which stands in while the stack was never deployed. Not yet verified: that is the final pass (D-21). | P06.S26 |
| CMP-041 | `POST /compose` refuses a `compose_source_type` that names no source | O | 🟡 | Implemented in the commit of P06.S27 on 2026-12-05: `create_compose` (`core/crates/oxploy-api/src/routers/compose.rs:398`) asks `created_source_type` (`compose.rs:585`) before its insert, which answers `400` naming `compose_source_type` and listing the six sources a request may name for a value `parse_source_type` does not know, with the `unknown_source_type` (`compose.rs:578`) that `PATCH /compose/{id}` answers as well, so no compose is made for a misspelled source type. A request that names a source keeps it, and one that names none still gets `raw` with a `compose_content` and `github` without (CMP-042). Not yet verified: that is the final pass (D-21). | P06.S27 |
| CMP-042 | A compose created empty deploys the file its editor writes | O | 🟡 | Implemented in the commit of P06.S28 on 2026-12-05: `created_source_type` (`core/crates/oxploy-api/src/routers/compose.rs:584`), which `create_compose` (`compose.rs:397`) asks before its insert, answers `raw` for a request that names no `compose_source_type`, with or without a `compose_content`, so the compose the admin's create dialog makes with a name alone is `raw` from its first row and stays so when its editor saves its file through `PATCH /compose/{id}`, while a request that names a Git source type keeps it and goes on cloning its repository. Its `POST /compose/{id}/deploy` then deploys the stored file, read by `deployable_compose` (`compose.rs:1280`) and by `resolve_compose_source` (`core/crates/oxploy-jobs/src/deploy.rs:1833`), and clones nothing; a deploy asked before the editor saved a file is refused by `ensure_deployable` (`compose.rs:323`) and queues nothing. Not yet verified: that is the final pass (D-21). | P06.S28 |
| CMP-043 | `POST /compose` refuses a `trigger_type` that names no trigger | O | 🟡 | Implemented in the commit of P06.S29 on 2026-12-05: `create_compose` (`core/crates/oxploy-api/src/routers/compose.rs:398`) asks `created_trigger_type` (`compose.rs:609`) before its insert, which answers `400` naming `trigger_type` and listing `push` and `tag` for a value `parse_trigger_type` does not know, with the `unknown_trigger_type` (`compose.rs:603`) that `PATCH /compose/{id}` answers as well, so no compose is made for a misspelled trigger type. A request that names `push` or `tag` keeps it, and one that names none still makes a compose with no trigger type. Not yet verified: that is the final pass (D-21). | P06.S29 |

### Service templates

| ID | Feature | Src | Status | Evidence / gap | Step |
|---|---|---|---|---|---|
| TPL-001 | Template engine with variables and helpers | D | ✅ | `core/crates/oxploy-templates/src/processors.rs`; 127 tests | — |
| TPL-002 | Dokploy registry fetch | D | ✅ | `core/crates/oxploy-templates/src/registry.rs` (meta.json + blueprints fetch, id validation, logo data-URLs; 145 lib tests). The shipped default host is not deployed — the URL is configurable and unavailability is honest since TPL-012 | — |
| TPL-003 | List, preview, deploy, import | D | ✅ | `GET /templates`, `POST /compose/templates/deploy`, `POST /compose/import` | — |
| TPL-004 | Template bookmarks | D | ✅ | `POST /users/me/bookmarks/{template_id}` | — |
| TPL-005 | Coolify magic variables | C | 🟡 | Implemented in the commit of P06.S03 on 2026-12-04: `core/crates/oxploy-templates/src/magic.rs` reads a compose for every `SERVICE_*` form — the password, user, base64, real-base64, hex and Supabase commands, each with an optional size, and `FQDN` and `URL` with a name that may hold underscores and a port suffix — as a bare entry, as a declared path and as a `$NAME` or `${NAME` reference in a value or a build argument. Every deploy start runs it inside the deploy transaction under a row lock and makes only what `compose.env` does not hold yet. Not yet verified: that is the final pass (D-21). | P06.S03 |
| TPL-006 | Coolify catalog of 353 services | C | 🟡 | Implemented in the commit of P06.S04 on 2026-12-04: `core/crates/oxploy-templates/catalog/coolify-service-templates.json` is Coolify's `templates/service-templates.json` at commit `8cbc55b` (Apache-2.0, attributed in `NOTICE`, checksum in the `README.md` beside it), vendored unmodified and embedded by `core/crates/oxploy-templates/src/catalog.rs`, which decodes it once; the file holds 353 templates. `POST /compose/templates/deploy` and `/preview` take one by `template_id` with `format: "magic-compose"`, and by a bare id when the registry gives none. Not yet verified: that is the final pass (D-21). | P06.S04 |
| TPL-007 | Generated credentials stored and shown | C | 🟡 | Implemented in the commit of P06.S03 on 2026-12-04: new values are stored as `compose.env` rows, credentials as `KEY=enc:...` under `OXPLOY_DATA_KEY` and in plain text without one, as every encrypted column is; the worker decrypts them before it writes `.env` and fails the deploy rather than write a ciphertext, `GET /compose/{id}/environment` shows them in the clear and `POST /compose/{id}/save-environment` keeps them encrypted. Each `FQDN` or `URL` name also gets a domain row on the service that declares it, at `sslip.io` of the compose's server, with the port of the key, else of the `# port:` header, else the first one the service publishes. Not yet verified: that is the final pass (D-21). | P06.S03 |
| TPL-008 | Detect databases inside a service, for backups | C | 🟡 | Implemented in the commit of P06.S05 on 2026-12-05: `detect_service_databases` (`core/crates/oxploy-domain/src/compose/service_database.rs`) reads the file a deploy would deploy and names a service a database by its image alone, without its registry and its tag — `postgres` with PostGIS, pgvector and TimescaleDB, `mysql`, `mariadb` and `mongo` — with the user, the password and the database its environment names, read through the stored `env` of the compose, where a template deploy keeps the credentials it generated; `GET /compose/{id}/databases` records them in `compose_service_database` (forward migration `m20261205_000007`, the password encrypted) and lists each with its scheduled backup, and `POST /compose/{id}/databases/{service}/backup` with a `destination_id` makes that backup, a `backup` row of the engine linked to the compose and to the recorded database, enabled and daily at midnight unless given a cron. Its schedule and `POST /backups/{id}/manual/service-database` run it on the compose's server, finding the container by the compose labels, and `POST /backups/{id}/restore` restores it; a service whose file names no database, a MySQL image without `MYSQL_DATABASE` or a MongoDB one without `MONGO_INITDB_DATABASE`, takes it in `database` or answers `422`. Not yet verified: that is the final pass (D-21). | P06.S05 |
| TPL-009 | Catalog refresh | C | 🟡 | Implemented in the commit of P06.S04 on 2026-12-04: the remote list is cached at `{data_dir}/templates/.registry/meta.json` with the registry it came from and the time it was fetched, a listing serves that cache without asking the registry for an hour, and `POST /compose/templates/refresh` (`refresh_templates` in `core/crates/oxploy-api/src/routers/compose.rs`) asks the registry whatever the cache holds and replaces only that file. A failed refresh is a `502` and leaves the cache as it was; the bundled templates and the local `{data_dir}/templates/*.json` files are never written. Not yet verified: that is the final pass (D-21). | P06.S04 |
| TPL-010 | Template search and categories | DC | 🟡 | Implemented in the commit of P06.S04 on 2026-12-04: `GET /compose/templates?search=&category=&tag=&format=` filters the one listing (`filter` in `core/crates/oxploy-templates/src/catalog.rs`): every word of `search` must match the id, the name, the description or the tags, and category and tag match without regard to case. Every entry carries `format` (`blueprint` or `magic-compose`) and, where it has one, `category`. Not yet verified: that is the final pass (D-21). | P06.S04 |
| TPL-011 | Offline catalog | O | 🟡 | Implemented in the commit of P06.S04 on 2026-12-04: the 353 bundled templates are in the binary, so `GET /compose/templates` lists them with no network, with the cached remote list where there is one, and `remote.status` in the answer says `fetched`, `cached` or `unavailable` with the error. The registry half is not vendored: its templates come from `Dokploy/templates`, which is not under `ref/` and whose license is not confirmed, so none of them ships in a release until it is. Not yet verified: that is the final pass (D-21). | P06.S04 |
| TPL-012 | Template registry URL is configurable; unavailability is honest | O | ✅ | `OXPLOY_TEMPLATES_REGISTRY` / `--templates-registry` (clap, default `DEFAULT_REGISTRY_URL`; `AppConfig::templates_registry_url` in `core/crates/oxploy-api/src/state.rs`) now sets the registry base URL for every registry-backed compose endpoint — list, tags, preview, deploy (+logo) and `POST /compose/ai/suggest`. The shipped default host `templates.oxploy.com` is not deployed (`getent hosts templates.oxploy.com` exits 2 while `oxploy.com` resolves in the same sandbox), so the rebrand had left every install fetching a dead host and answering the failure with fake success: `GET /compose/templates` returned `200 {"templates": []}` from the typically absent local catalog and `get_tags` returned `{"tags": []}` (final audit, reddened first on exactly those bodies). Now an unreachable registry with nothing local to serve answers `502` problem+json naming the registry URL and the override (`ApiError::Upstream`); a present `{data_dir}/templates` catalog still serves the list (pre-existing fallback, kept and pinned); the deploy path already errored properly and still does. Proven on real Postgres (shared 127.0.0.1:55432 via `OXPLOY_TEST_DATABASE_URL`, `KACHE_BLAZE=false`): `cargo test -p oxploy-api --test templates_registry_tests` 4/4 — unreachable registry answers 502 on list and tags, the local-catalog fallback still answers 200 with its entries, and an in-test fake registry proves list, tags and preview fetch the *configured* URL (its `/meta.json` and `/blueprints/wordpress/docker-compose.yml` are hit and its compose comes back); `cargo test -p oxploy-cli` 107/107 including the flag default and `--templates-registry` parse plus the `config_reference` guard over the regenerated `docs/configuration.md`; `cargo test -p oxploy-templates` 145/145; guards re-run: `dokploy_name_tests` 3/3, `no_fake_success_tests` 11/11, `ai_api_tests` 8/8, `toolchain_tests` 6/6, `plan_evidence_tests` 2/2; `cargo clippy -p oxploy-templates -p oxploy-api -p oxploy-cli --all-targets -- -D warnings` and `cargo fmt --all -- --check` clean. Not fixed here: the default host itself — deploying `templates.oxploy.com` is outside the repo, so until it exists a remote catalog requires the override, and a bundled offline catalog remains TPL-011's gap under P06.S04. Round-2 honesty re-audit (2026-11-19): every cited command re-ran green on the shared Postgres (`KACHE_BLAZE=false`) — `templates_registry_tests` 4/4, `-p oxploy-cli` 107/107, `-p oxploy-templates` 145/145, guards `dokploy_name_tests` 3/3, `no_fake_success_tests` 11/11, `ai_api_tests` 8/8, `toolchain_tests` 6/6, `plan_evidence_tests` 2/2, the same clippy triple and `cargo fmt --all -- --check` clean; `getent hosts templates.oxploy.com` still exits 2 while `oxploy.com` resolves, and the wiring was re-read in code (clap `env`/`default_value` at `core/crates/oxploy-cli/src/serve.rs:37-42`, `AppConfig::templates_registry_url` at `state.rs:27`, `ApiError::Upstream` → 502 at `error.rs:91-92`, the list-endpoint fallback-to-502 at `routers/compose.rs:1543-1567`). P06.S04 (2026-12-04) changed the list endpoint: the bundled catalog is always something to serve, so `GET /compose/templates` now answers 200 with it and `remote.status: "unavailable"` instead of 502, while `GET /compose/templates/tags` keeps the 502 for an id only the registry could provide, and `templates_registry_tests` still pins the old 502 and list counts in three of its four tests, to be rewritten in the verification pass  Behavioural regression fix (2026-12-10, branch `fix/behaviour-1210`): the P06.S04 always-200 listing broke this pin — `GET /compose/templates` answered 200 with `remote.status: unavailable` and an empty list when the registry was unreachable and no local catalog existed. Restored: the list handler answers 502 (`registry_unreachable`, naming the registry URL and the `OXPLOY_TEMPLATES_REGISTRY` override) when the remote status is unavailable and the listing found no local `{data_dir}/templates` entries; with a local catalog present it still answers 200 with the local entries and the `remote` block. Proven on real Postgres: `cargo test -p oxploy-api --test templates_registry_tests` 4/4 (list 502, tags 502, local fallback 200, configured-registry fetch for list/tags/preview). | — |
| TPL-013 | AI suggestions over the one catalog | O | 🟡 | Implemented in 756f4f7 on 2026-12-04: `POST /compose/ai/suggest` (`ai_suggest` in `core/crates/oxploy-api/src/routers/compose.rs`) matches the prompt over the listing `GET /compose/templates` gives — the remote registry's list, fresh or cached, the local catalog and the 353 bundled templates — through `suggest` in `core/crates/oxploy-templates/src/catalog.rs`, so it needs no network and no longer answers `502` for an unreachable registry, which `remote` in the answer names instead. Every suggestion carries its `format`, and `POST /compose/ai/deploy` takes the same `format` and hands it to the template deploy, so a `magic-compose` suggestion deploys the bundled file and a `blueprint` one the registry's, never the other. Not yet verified: that is the final pass (D-21). | P06.S12 |

## Steps

### P06.S01 — Remaining compose options
- **Features:** CMP-011, CMP-012, CMP-013
- **Depends on:** P03.S02
- **Files:** `core/crates/oxploy-jobs/src/compose_builder.rs`
- **Refs:** `ref/dokploy/packages/server/src/utils/builders/compose.ts`, `ref/coolify/bootstrap/helpers/parsers.php`
- **Do:** Add a fresh-volumes flag, which requires an explicit confirm field because it destroys data. Add a separate build command, sanitized like the start command. Add raw mode: no label or network changes, and the proxy is the user's job.
- **Acceptance:** Fresh-volumes wipes data only when confirmed. Raw mode's deployed file is byte-identical to the input.
- **Verify:** `just e2e compose_options`
- **Size:** S
- **Implemented:** 2026-12-04. Verification is deferred to the final pass (D-21). Check first that a raw-mode deploy leaves the file in the compose code dir byte-identical to the stored compose, and that `fresh_volumes` without `confirm_fresh_volumes` queues nothing and leaves the volumes alone.

### P06.S02 — Per-service operations
- **Features:** CMP-014, CMP-015
- **Depends on:** P03.S04
- **Refs:** `ref/coolify/app/Actions/Service/RestartServiceApplication.php`, `ref/coolify/app/Actions/Service/StopServiceApplication.php`
- **Do:** Add start, stop and restart for one service in a stack, on compose and on Swarm stack modes. Add a `service` filter to logs and WS streams.
- **Acceptance:** Restarting one service leaves the others' container IDs unchanged.
- **Verify:** `just e2e compose_service_ops`
- **Size:** S
- **Implemented:** 2026-12-04. Verification is deferred to the final pass (D-21). Check first that the runner gets a `compose_service_ops` scenario, which it does not have yet, and that `POST /compose/{id}/services/{service}/restart` leaves the other services' container IDs unchanged, that stop then start brings back the same container ID on a compose project and the same replica count on a Swarm stack, and that both act on a remote server's daemon.

### P06.S03 — Magic variables
- **Features:** TPL-005, TPL-007
- **Depends on:** P06.S01
- **Refs:** `ref/coolify/bootstrap/helpers/parsers.php`, `ref/coolify/bootstrap/helpers/services.php`, `ref/coolify/templates/compose/uptime-kuma.yaml`
- **Do:** Port the behaviour to `oxploy-templates`, not the code. Parse every magic-variable form, including the port suffix on `SERVICE_FQDN_APP_3000`. Generate values once and store them as encrypted env rows, so a redeploy never rotates a password. Create domain rows for FQDN and URL variables. Parsing is pure, so it gets table tests with the forms found across the catalog.
- **Acceptance:** Redeploying keeps generated passwords. `uptime-kuma.yaml` deploys with a working domain, with no manual config.
- **Verify:** `cargo test -p oxploy-templates magic_ && just e2e template_coolify_uptime_kuma`
- **Size:** L
- **Implemented:** 2026-12-04. Verification is deferred to the final pass (D-21). The table tests and the `template_coolify_uptime_kuma` scenario were not written in this phase, and the scenario needs CMP-026 first: `uptime-kuma.yaml` mounts a volume it never declares. Check first that `POST /compose/templates/deploy` with `uptime-kuma.yaml` as `compose_content` gives the container its `SERVICE_URL_UPTIMEKUMA_3001`, a domain row on port 3001 that answers, and the same rows after `POST /compose/{id}/redeploy`.

### P06.S04 — One catalog
- **Features:** TPL-006, TPL-009, TPL-010, TPL-011
- **Depends on:** P06.S03
- **Refs:** `ref/coolify/templates/service-templates.json`, `ref/coolify/templates/compose`, `ref/coolify/app/Jobs/PullTemplatesFromCDN.php`
- **Do:** Vendor the Apache-2.0 Coolify templates under `core/crates/oxploy-templates/catalog/`, with attribution in `NOTICE`, and embed them in the binary. Pier's catalog is AGPL, and is not used. Merge with the Dokploy registry into one listing tagged by format, and cache the remote list on disk. A refresh updates the remote part only. A failed fetch still shows the bundled list. Before adding the Dokploy registry to a release, confirm the license of `Dokploy/templates`.
- **Acceptance:** A test parses all 353 templates. The catalog lists them with no network. Search filters by category and tag.
- **Verify:** `cargo test -p oxploy-templates catalog_parses_all`
- **Size:** M
- **Implemented:** 2026-12-04. Verification is deferred to the final pass (D-21). Check first that `cargo test -p oxploy-templates catalog_parses_all` (not written in this phase) decodes all 353 bundled composes as YAML, that `GET /compose/templates` lists them with no network, and that a bundled template deploys through `POST /compose/templates/deploy` with its `SERVICE_*` variables filled.

### P06.S05 — Database detection in services
- **Features:** TPL-008
- **Depends on:** P06.S03, P08.S01
- **Refs:** `ref/coolify/app/Models/ServiceDatabase.php`, `ref/coolify/templates/test-database-detection.yaml`
- **Do:** Detect common DB images in a compose file, record them, and offer one-click scheduled backups using the generated credentials.
- **Acceptance:** A service with a Postgres container offers backup, and the backup restores.
- **Verify:** `just e2e service_db_backup`
- **Size:** M
- **Implemented:** 2026-12-05. Verification is deferred to the final pass (D-21). Check first that the runner gets a `service_db_backup` scenario, which it does not have yet, and that after `POST /compose/templates/deploy` of a compose with a `postgres` service whose `POSTGRES_PASSWORD` is `$SERVICE_PASSWORD_POSTGRES`, `GET /compose/{id}/databases` lists it with `password_known: true`, and that `POST /compose/{id}/databases/postgres/backup` followed by `POST /backups/{id}/manual/service-database` leaves a dump that `POST /backups/{id}/restore` brings back into the service's container, on a randomized compose as well.

### P06.S06 — Compose workflow options
- **Features:** CMP-017, CMP-018, CMP-019, CMP-020
- **Depends on:** P06.S02
- **Do:** Accept an ordered list of compose files. Hash the resolved config per service, so a deploy can skip when nothing changed or restart only what changed. Add a one-off run. For Git-backed stacks, save an edit from the UI as a commit, using the configured provider token.
- **Acceptance:** A no-change deploy starts nothing. Changing one service restarts only it. An edit appears as a commit in a local Git repo.
- **Verify:** `just e2e compose_workflow`
- **Size:** M
- **Implemented:** 2026-12-04. Verification is deferred to the final pass (D-21). Check first that two `POST /compose/{id}/deploy` with `only_if_changed` start nothing the second time and that changing one service restarts only it, and that `POST /compose/{id}/commit` on a compose whose `custom_git_url` is a local bare repository leaves a new commit there; the runner has no `compose_workflow` scenario yet, and neither the merge of several files nor the one-off run's argument passing has run against Docker.

### P06.S07 — Compose safety and adoption
- **Features:** CMP-021, CMP-022, CMP-023
- **Depends on:** P06.S01, P03.S02
- **Do:** Validate compose before deploy. Add a per-project policy that can refuse privileged mode, host networking and host mounts. List compose projects found on a server, and adopt one. Move a stack with no named volumes to another server; refuse and explain if it has any.
- **Acceptance:** A privileged service is refused under the policy with a clear reason. An adopted project can be redeployed. A stack with a named volume gets `422` on move.
- **Verify:** `just e2e compose_policy compose_adopt compose_move`
- **Size:** M
- **Implemented:** 2026-12-04. Verification is deferred to the final pass (D-21). Every sentence of the Do text is implemented and compiles; what does not exist is the proof on Docker, and an adopted compose with a relative bind mounts an empty directory of the code directory after its first deploy (CMP-031). Check first that the runner gets `compose_policy`, `compose_adopt` and `compose_move` scenarios, which it does not have yet, and that `PUT /projects/{id}/compose-policy` with `refuse_privileged` makes `POST /compose/{id}/deploy` of a privileged service answer `422` naming the service, that `POST /compose/adopt` followed by `POST /compose/{id}/deploy` replaces the adopted containers under the same project name, and that `POST /compose/{id}/move-stateless` of a stack with a named volume is a `422`.

### P06.S08 — Honest template registry unavailability
- **Features:** TPL-012
- **Depends on:** nothing
- **Files:** `core/crates/oxploy-api/src/routers/compose.rs`, `core/crates/oxploy-api/src/state.rs`, `core/crates/oxploy-cli/src/serve.rs`
- **Do:** Make the remote template registry base URL configurable (`--templates-registry` / `OXPLOY_TEMPLATES_REGISTRY`, clap default `DEFAULT_REGISTRY_URL` — the Oxploy host is not deployed yet, see REP-004) and read it from `AppConfig` in every registry-backed compose endpoint. Stop faking success when it cannot be reached: the list endpoint answers 502 unless a local `{data_dir}/templates` catalog can serve the request, and tags answer 502 instead of an empty array. Regenerate `docs/configuration.md`.
- **Acceptance:** With an unreachable registry and no local catalog, list and tags return an upstream error naming the registry URL and the override; with a local catalog present, the list still serves it; list, tags and preview all fetch the configured URL, and the flag/env default matches `DEFAULT_REGISTRY_URL`.
- **Verify:** `cargo test -p oxploy-api --test templates_registry_tests && cargo test -p oxploy-cli`
- **Size:** S

### P06.S09 — Confirm before a compose delete removes volumes
- **Features:** CMP-024
- **Depends on:** nothing
- **Files:** `core/crates/oxploy-api/src/routers/compose.rs`
- **Do:** Add `confirm_delete_volumes` to `DELETE /compose/{id}`. `delete_volumes=true` without `confirm_delete_volumes=true` answers 422 and removes nothing: not the containers, not the code directory, not the row.
- **Acceptance:** `delete_volumes=true` without the confirm answers 422 and the stack still runs with its volumes; with it, the volumes are gone.
- **Verify:** `just e2e compose_delete_confirm`
- **Size:** S
- **Implemented:** 2026-12-04. Verification is deferred to the final pass (D-21). Check first that the runner gets a `compose_delete_confirm` scenario, which it does not have yet, and that `DELETE /compose/{id}?delete_volumes=true` answers `422` while the stack still runs with its volumes, and that the same request with `confirm_delete_volumes=true` removes them.

### P06.S10 — Whole-stack stop, start and delete on the compose's server
- **Features:** CMP-025
- **Depends on:** P06.S02
- **Files:** `core/crates/oxploy-api/src/routers/compose.rs`
- **Do:** Make `POST /compose/{id}/stop`, `POST /compose/{id}/start` and the teardown of `DELETE /compose/{id}` resolve the compose's `ServerContext`, as the per-service routes of P06.S02 do, and act on that server's daemon: stop and start the stack's containers through Docker for a compose project, and run `docker stack rm` through the server's executor for a Swarm stack.
- **Acceptance:** A compose on server B stops, starts and is removed on B, and nothing changes on server A or on the Oxploy host.
- **Verify:** `just e2e compose_remote_stop_start`
- **Size:** S
- **Implemented:** 2026-12-04. Verification is deferred to the final pass (D-21). Check first that the runner gets a `compose_remote_stop_start` scenario, which it does not have yet, and that a compose on a second server keeps its container IDs across `stop` then `start`, is removed there by `DELETE`, and leaves the Oxploy host's daemon untouched.

### P06.S11 — Declare the volumes a Coolify compose leaves implicit
- **Features:** CMP-026
- **Depends on:** P03.S02
- **Files:** `core/crates/oxploy-jobs/src/deploy.rs`
- **Refs:** `ref/coolify/bootstrap/helpers/parsers.php`, `ref/coolify/templates/compose/uptime-kuma.yaml`
- **Do:** After the compose file is parsed, declare at the top level every named volume a service mounts that the file does not declare, before the suffix is applied, so a Coolify catalog file deploys as written. A bind path is not a named volume and is left alone.
- **Acceptance:** `uptime-kuma.yaml` mounts `uptime-kuma-data` with no top-level `volumes:`, and `docker compose up` creates the volume instead of refusing the project.
- **Verify:** `just e2e compose_implicit_volumes`
- **Size:** S
- **Implemented:** 2026-12-04. Verification is deferred to the final pass (D-21). Check first that the runner gets a `compose_implicit_volumes` scenario, which it does not have yet, and that a deploy of `uptime-kuma.yaml` as `compose_content` (which needs CMP-030, P06.S16, to deploy the file Oxploy holds) writes a top-level `volumes:` naming `uptime-kuma-data` into the compose code directory and makes `docker compose up` create the volume instead of refusing the project.

### P06.S12 — AI suggestions over the one catalog
- **Features:** TPL-013
- **Depends on:** P06.S04
- **Do:** Match the prompt of `POST /compose/ai/suggest` against the one catalog, bundled and remote, so it works with no network. Return each suggestion's `format` and have `POST /compose/ai/deploy` pass it through, so the template that was suggested is the one deployed.
- **Acceptance:** With no network, a prompt names a bundled template and `/compose/ai/deploy` deploys that template.
- **Verify:** `just e2e ai_suggest_bundled`
- **Size:** S
- **Implemented:** 2026-12-04. Verification is deferred to the final pass (D-21). Check first that the runner gets an `ai_suggest_bundled` scenario, which it does not have yet, and that with no network `POST /compose/ai/suggest` names a bundled template with `format: "magic-compose"` and `POST /compose/ai/deploy` with that id and format deploys it, which needs CMP-030 (P06.S16) to deploy the stored file.

### P06.S13 — Read what a deploy deploys
- **Features:** CMP-027
- **Depends on:** P06.S06
- **Do:** Have the magic-variable scan at deploy start and `GET /compose/{id}/load-services` read the file a deploy would deploy: the clone for a Git-backed compose, with `compose_files` merged. Make `GET /compose/{id}/converted-compose` merge `compose_files` too when the stack was never deployed.
- **Acceptance:** A Git-backed compose with a `SERVICE_PASSWORD_*` variable gets its value on the first deploy.
- **Verify:** `just e2e compose_git_magic`
- **Size:** S
- **Implemented:** 2026-12-04. Verification is deferred to the final pass (D-21). Check first that the runner gets a `compose_git_magic` scenario, which it does not have yet, and that a compose whose `custom_git_url` is a local bare repository holding a compose with `- SERVICE_PASSWORD_DB` gets an encrypted `SERVICE_PASSWORD_DB` row in its `env` from its first `POST /compose/{id}/deploy`, and that `GET /compose/{id}/load-services` lists that repository's services and not those of the stored `compose_file`.

### P06.S14 — Clone a GitHub compose with its App token
- **Features:** CMP-028
- **Depends on:** P06.S06
- **Do:** Have `resolve_compose_clone_spec` in `core/crates/oxploy-api/src/routers/patch.rs` clone a GitHub compose with an installation token of its App, as `POST /compose/{id}/commit` pushes with, so the patch editor reads a private repository.
- **Acceptance:** `POST /compose/{id}/patches/ensure-repo` on a private GitHub compose lists its files.
- **Verify:** `just e2e compose_github_patch_repo`
- **Size:** S
- **Implemented:** 2026-12-04. Verification is deferred to the final pass (D-21). Check first that the runner gets a `compose_github_patch_repo` scenario, which it does not have yet, and that `POST /compose/{id}/patches/ensure-repo` on a compose whose `github_id` names a GitHub App installed on a private repository answers `200` and that its directory listing then shows the repository's files, while the same compose without an App account cannot be cloned.

### P06.S15 — Resolve YAML merge keys when a compose file is parsed
- **Features:** CMP-029
- **Depends on:** P06.S07
- **Files:** `core/crates/oxploy-domain/src/compose/mod.rs`
- **Do:** Have `parse_compose` resolve merge keys (`<<:`) before it reads a file, so a service that takes fields from an anchor keeps them and the validation reads the merged service.
- **Acceptance:** A compose whose service is `<<: *base` deploys with the base image, and the deployed file still carries it.
- **Verify:** `cargo test -p oxploy-domain merge_`
- **Size:** S
- **Implemented:** 2026-12-04. Verification is deferred to the final pass (D-21). Check first that the `merge_` tests the Verify line names get written, since none exist yet, and that a service that is `<<: *base` keeps the base `image` through `parse_compose` and `serialize_compose` and passes `validate_compose`, also when the anchor itself takes from an anchor and when the file says `version: 3.8` unquoted.

### P06.S16 — Deploy a template or imported compose from the file Oxploy holds
- **Features:** CMP-030
- **Depends on:** nothing
- **Files:** `core/crates/oxploy-api/src/routers/compose.rs`, `core/crates/oxploy-infra/src/db/services/core.rs`
- **Do:** Give `create_compose` a source type, and have `POST /compose/templates/deploy`, `POST /compose/ai/deploy` and `POST /compose/import` create their compose as `raw`, so that its deploy reads the stored file.
- **Acceptance:** A compose deployed from a bundled template runs from the stored file, and no clone is attempted.
- **Verify:** `just e2e template_bundled_deploy`
- **Size:** S
- **Implemented:** 2026-12-04. Verification is deferred to the final pass (D-21). Check first that the runner gets a `template_bundled_deploy` scenario, which it does not have yet, and that `POST /compose/templates/deploy` with a bundled `template_id` and `format: "magic-compose"` gives a compose that `GET /compose/{id}` reports with `compose_source_type: "raw"`, whose deploy log names no clone and whose containers run from the stored file.

### P06.S17 — An adopted compose names its relative bind mounts
- **Features:** CMP-031
- **Depends on:** P06.S07
- **Files:** `core/crates/oxploy-api/src/routers/compose_discovery.rs`
- **Do:** When a project is adopted, treat a relative bind mount as the build of a service is treated: name each one in `skipped`, with the directory it resolves to in the project and the code directory a deploy of the compose resolves it to. Adoption stays allowed, and the compose file is still copied as it is.
- **Acceptance:** An adopted compose with `./html:/var/www/html` is adopted, and the answer's `skipped` names `./html` with both directories.
- **Verify:** `cargo test -p oxploy-api adopted_relative_bind`
- **Size:** S
- **Implemented:** 2026-12-05. Verification is deferred to the final pass (D-21). Check first that the `adopted_relative_bind` tests the Verify line names get written, since none exist yet, and that a project whose compose mounts `./html:/var/www/html` is adopted with `skipped` naming `./html`, the project's `html` directory and the path inside the compose's code directory, in the long mount syntax too.

### P06.S18 — Refuse a Swarm stack delete that asks for its volumes
- **Features:** CMP-032
- **Depends on:** P06.S09
- **Files:** `core/crates/oxploy-api/src/routers/compose.rs`
- **Do:** Make `DELETE /compose/{id}` with `delete_volumes=true` on a Swarm stack answer `422` and remove nothing, naming the reason as a fresh-volumes deploy does (CMP-011), instead of answering `ok` and leaving the volumes.
- **Acceptance:** A Swarm stack's delete with `delete_volumes=true` and its confirm answers `422` and the stack still runs with its volumes; the same delete without the flag removes the stack and leaves the volumes.
- **Verify:** `just e2e compose_delete_stack_volumes`
- **Size:** S
- **Implemented:** 2026-12-05. Verification is deferred to the final pass (D-21). Check first that the runner gets a `compose_delete_stack_volumes` scenario, which it does not have yet, and that a Swarm stack's delete with `delete_volumes=true&confirm_delete_volumes=true` answers `422` while the stack still runs with its volumes, and that the same delete without the flag removes the stack and leaves the volumes.

### P06.S19 — A compose delete says when the teardown on its server failed
- **Features:** CMP-033
- **Depends on:** P06.S10
- **Files:** `core/crates/oxploy-api/src/routers/compose.rs`
- **Do:** Make `DELETE /compose/{id}` answer a failure naming the server when the stack cannot be torn down there, and keep the row so the request can be made again. A server that holds nothing of the stack is no failure.
- **Acceptance:** With its server unreachable, a delete answers an error and the row stays; once the server is back, the same delete removes the stack.
- **Verify:** `just e2e compose_delete_unreachable`
- **Size:** S
- **Implemented:** 2026-12-05. Verification is deferred to the final pass (D-21). Check first that the runner gets a `compose_delete_unreachable` scenario, which it does not have yet, and that a delete of a compose whose server cannot be reached answers `502` naming that server while the row, its code directory and the stack stay, that the same delete removes the stack once the server is back, and that a compose its server holds nothing of, never deployed or stopped as a Swarm stack, is still deleted.

### P06.S20 — A deploy by token gives a compose its magic variables
- **Features:** CMP-034
- **Depends on:** P06.S13
- **Files:** `core/crates/oxploy-api/src/routers/compose.rs`
- **Do:** Have `POST /compose-deploy/{refreshToken}` read the file a deploy would deploy before its transaction opens and run the magic-variable scan inside it, as `start_compose_deploy` does, so that a compose first deployed by its token gets its `SERVICE_*` values.
- **Acceptance:** A compose with a `SERVICE_PASSWORD_*` variable first deployed through its token gets the value, and the next deploy keeps it.
- **Verify:** `just e2e compose_token_magic`
- **Size:** S
- **Implemented:** 2026-12-05. Verification is deferred to the final pass (D-21). Check first that the runner gets a `compose_token_magic` scenario, which it does not have yet, and that a compose whose file names `- SERVICE_PASSWORD_DB`, with `create_env_file` on, gets an encrypted `SERVICE_PASSWORD_DB` row in its `env` from its first `POST /compose-deploy/{refreshToken}`, that the value reaches its container, and that a second deploy by token and a `POST /compose/{id}/deploy` keep the same value.

### P06.S21 — `converted-compose` finds the deployed file of a raw compose with a `composePath`
- **Features:** CMP-035
- **Depends on:** P06.S13
- **Files:** `core/crates/oxploy-api/src/routers/compose.rs`
- **Do:** Have `GET /compose/{id}/converted-compose` look for the deployed file where a deploy wrote it: `docker-compose.yml` for a `raw` compose, as `deployed_compose_files` does, and `composePath` for a Git-backed one.
- **Acceptance:** A raw compose with a `composePath` of its own answers its deployed file, with the suffix, after a deploy.
- **Verify:** `just e2e compose_converted_raw_path`
- **Size:** S
- **Implemented:** 2026-12-05. Verification is deferred to the final pass (D-21). Check first that the runner gets a `compose_converted_raw_path` scenario, which it does not have yet, and that a `raw` compose with a `composePath` of its own and `randomize` on, once deployed, gets from `GET /compose/{id}/converted-compose` the `docker-compose.yml` its deploy wrote, with its suffixed service names, and not the stored file; the scenario should leave `suffix` empty, since a stored one is applied a second time (CMP-040).

### P06.S22 — Clone a private GitHub compose for its deploy with its App token
- **Features:** CMP-036
- **Depends on:** P06.S14
- **Files:** `core/crates/oxploy-jobs/src/deploy.rs`
- **Do:** Have the clone `resolve_compose_source` makes for a deploy carry an installation token of the GitHub App that a compose's `github_id` names, as its patch editor clones with (CMP-028) and as a deploy of an application is to (SRC-012): minted when the job runs, with no token in the job payload.
- **Acceptance:** `POST /compose/{id}/deploy` on a private GitHub compose clones the repository and deploys.
- **Verify:** `just e2e compose_github_deploy`
- **Size:** S
- **Implemented:** 2026-12-05. Verification is deferred to the final pass (D-21). Check first that the runner gets a `compose_github_deploy` scenario, which it does not have yet, and that a `github` compose bound to a GitHub App account whose repository is private clones and deploys from `POST /compose/{id}/deploy`, with the saved job payload holding no token.

### P06.S23 — A compose written in `POST /compose` with no source type deploys its own file
- **Features:** CMP-037
- **Depends on:** P06.S16
- **Files:** `core/crates/oxploy-api/src/routers/compose.rs`
- **Do:** Have `POST /compose` that gives `compose_content` and no `compose_source_type` create its compose as `raw`, so that a file written in Oxploy is deployed from what is stored. A request that names a Git source type goes on cloning its repository.
- **Acceptance:** A compose created with `compose_content` and no `compose_source_type` deploys from the stored file, and no clone is attempted.
- **Verify:** `just e2e compose_content_default_raw`
- **Size:** S
- **Implemented:** 2026-12-05. Verification is deferred to the final pass (D-21). Check first that the runner gets a `compose_content_default_raw` scenario, which it does not have yet, and that `POST /compose` with `compose_content` and no `compose_source_type` gives a compose that `GET /compose/{id}` reports with `compose_source_type: "raw"`, whose `POST /compose/{id}/deploy` runs the stored file with a log that names no clone, while the same request with `compose_source_type: "github"`, an owner and a repository keeps that source and clones it.

### P06.S24 — The log of a token, template or import deploy of a compose is written in the data dir
- **Features:** CMP-038
- **Depends on:** P06.S20
- **Files:** `core/crates/oxploy-api/src/routers/compose.rs`
- **Do:** Have `deploy_by_token`, `deploy_template` and the import deploy build the log path of their deployment as `start_compose_deploy` does, `<data dir>/deployments/compose-<id>/log`, so that the worker writes the log of each in the data dir.
- **Acceptance:** A compose deployed through its token, from a template and by import has the log of each deployment at `<data dir>/deployments/compose-<id>/log`, where a manual deploy writes it.
- **Verify:** `just e2e compose_deploy_log_path`
- **Size:** S
- **Implemented:** 2026-12-05. Verification is deferred to the final pass (D-21). Check first that the runner gets a `compose_deploy_log_path` scenario, which it does not have yet, and that the deployment of `POST /compose-deploy/{refresh_token}`, `POST /compose/templates/deploy` and `POST /compose/import` has its log at `<data dir>/deployments/compose-<id>/log`, where `POST /compose/{id}/deploy` writes it, which `GET /deployments/{id}/logs` then answers, and that no file is left under the working directory of the server.

### P06.S25 — A cascade and a manually run schedule give a compose its magic variables
- **Features:** CMP-039
- **Depends on:** P06.S20
- **Files:** `core/crates/oxploy-jobs/src/dependencies.rs`, `core/crates/oxploy-api/src/routers/schedule.rs`
- **Do:** Have the compose deploy that `queue_compose` queues for a cascade and the one `POST /schedules/{id}/run` queues read the file a deploy would deploy before their transaction opens and run the magic-variable scan inside it, as `start_compose_deploy` does, so that a compose first deployed by either gets its `SERVICE_*` values.
- **Acceptance:** A compose with a `SERVICE_PASSWORD_*` variable first deployed because what it depends on was deployed, and one first deployed by running its schedule by hand, each get the value.
- **Verify:** `just e2e compose_cascade_magic`
- **Size:** S
- **Implemented:** 2026-12-05. Verification is deferred to the final pass (D-21). Check first that the runner gets a `compose_cascade_magic` scenario, which it does not have yet, and that a compose with a `SERVICE_PASSWORD_*` variable and `create_env_file` on, never deployed, gets its value in `env` once the service it depends on is deployed and once `POST /schedules/{id}/run` runs its schedule, and that the next deploy keeps that value.

### P06.S26 — `converted-compose` of a deployed compose does not suffix its services twice
- **Features:** CMP-040
- **Depends on:** P06.S21
- **Files:** `core/crates/oxploy-api/src/routers/compose.rs`
- **Do:** Have `GET /compose/{id}/converted-compose` apply the stored suffix to the file a deploy would deploy only, which stands in while the stack was never deployed, and hand back the deployed file as a deploy wrote it, since the deploy suffixed it already.
- **Acceptance:** A randomized compose with a stored suffix answers its deployed file after a deploy, with each service named once with the suffix, and before a deploy the file a deploy would deploy with the suffix.
- **Verify:** `just e2e compose_converted_stored_suffix`
- **Size:** S
- **Implemented:** 2026-12-05. Verification is deferred to the final pass (D-21). Check first that the runner gets a `compose_converted_stored_suffix` scenario, which it does not have yet, and that a compose with `randomize` on and a stored `suffix` answers from `GET /compose/{id}/converted-compose`, before any deploy, the file a deploy would deploy with each service, volume and network named once with the suffix, and after `POST /compose/{id}/deploy` the `docker-compose.yml` its deploy wrote, byte for byte, with no name carrying the suffix twice.

### P06.S27 — `POST /compose` refuses a `compose_source_type` that names no source
- **Features:** CMP-041
- **Depends on:** P06.S23
- **Files:** `core/crates/oxploy-api/src/routers/compose.rs`
- **Do:** Have `POST /compose` answer `400` naming `compose_source_type` for a value that names no source, as `PATCH /compose/{id}` does, and create no compose for it.
- **Acceptance:** `POST /compose` with `compose_source_type: "docker"` answers `400` naming the field and creates no compose.
- **Verify:** `cargo test -p oxploy-api compose_source_type_unknown`
- **Size:** S
- **Implemented:** 2026-12-05. Verification is deferred to the final pass (D-21). Check first that a unit test whose name holds `compose_source_type_unknown` exists, which it does not yet, and that it proves a `400` whose detail names `compose_source_type` for `"docker"` and no compose row made by `POST /compose` for it, while each of the six named sources and the two defaults of P06.S23 are unchanged.

### P06.S28 — A compose created empty deploys the file its editor writes
- **Features:** CMP-042
- **Depends on:** P06.S23
- **Files:** `core/crates/oxploy-api/src/routers/compose.rs`
- **Do:** Have `POST /compose` that gives neither `compose_content` nor `compose_source_type` create its compose as `raw` as well, so that a compose created empty and written in its editor is deployed from what is stored. A request that names a Git source type goes on cloning its repository.
- **Acceptance:** A compose created with a name alone, whose file is then saved through `PATCH /compose/{id}`, deploys from the stored file, and no clone is attempted.
- **Verify:** `just e2e compose_empty_create_raw`
- **Size:** S
- **Implemented:** 2026-12-05. Verification is deferred to the final pass (D-21). Check first that the runner gets a `compose_empty_create_raw` scenario, which it does not have yet, and that `POST /compose` with a name alone gives a compose that `GET /compose/{id}` reports with `compose_source_type: "raw"`, whose `POST /compose/{id}/deploy`, once `PATCH /compose/{id}` saved a `compose_content`, runs the stored file with a log that names no clone, while the same create request with `compose_source_type: "github"`, an owner and a repository keeps that source and clones it; the request with neither field has this one default now, where the Implemented lines of P06.S23 and P06.S27 still name two.

### P06.S29 — `POST /compose` refuses a `trigger_type` that names no trigger
- **Features:** CMP-043
- **Depends on:** P06.S27
- **Files:** `core/crates/oxploy-api/src/routers/compose.rs`
- **Do:** Have `POST /compose` answer `400` naming `trigger_type` for a value that names no trigger, as it answers `compose_source_type`, and create no compose for it.
- **Acceptance:** `POST /compose` with `trigger_type: "pus"` answers `400` naming the field and creates no compose.
- **Verify:** `cargo test -p oxploy-api trigger_type_unknown`
- **Size:** S
- **Implemented:** 2026-12-05. Verification is deferred to the final pass (D-21). Check first that a unit test whose name holds `trigger_type_unknown` exists, which it does not yet, and that it proves a `400` whose detail names `trigger_type` for `"pus"` and no compose row made by `POST /compose` for it, while `push`, `tag` and a request without `trigger_type` are unchanged; `create_compose` takes an `AppState` and the workspace has no mock database, so proving that no row is made needs the test database of the integration tests.
