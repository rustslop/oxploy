# oxploy-e2e

End-to-end scenarios for Oxploy on a throwaway Docker-in-Docker host
(P01.S02, feature TST-005). Its scenarios are the core suite of P01.S03
(TST-006), and the plans after it add theirs.

## What the runner does

For every scenario, the runner:

1. starts three containers on the Docker daemon it can reach, labelled
   `oxploy-e2e.run=<run id>`: `docker:dind`, Postgres and an S3 server;
2. writes two Git repositories and serves them, and starts a webhook sink,
   both on loopback;
3. installs the real `oxploy` binary into the Docker-in-Docker host
   (`migrate`, `setup`, `serve`) and creates the admin account;
4. hands the scenario a typed API client, the proxy's address, and the
   daemon inside the Docker-in-Docker host;
5. removes everything again, whether the scenario passed, failed, panicked
   or was interrupted.

Swarm, the shared network and every service the product deploys live inside
the `docker:dind` container. The host's own daemon is only asked for the
three throwaway containers, and they are gone when the run ends.

## Run it

```bash
just e2e            # every scenario
just e2e smoke      # only the named ones
just e2e --list     # what there is  (same as `cargo run -p oxploy-e2e -- --list`)
```

`just e2e` builds the `oxploy` binary and the runner, then runs the runner.
It needs nothing from the machine but Docker:

- A Docker daemon, at `DOCKER_HOST` or the default socket. The runner talks
  to it through the API.
- The Docker CLI with its Compose plugin, on the machine the runner runs on.
  The product under test shells out to `docker compose`, so this is a
  requirement of the product, not of the runner.

There is no other prerequisite. The Git repository a build clones is written
and served by the runner itself (libgit2 over smart HTTP), and the webhook
sink is a task in the runner process: no `git`, `python`, `openssl` or
`lsof`, and nothing pulled from a third party for the Git build.

The host daemon pulls `docker:29-dind`, `postgres:16-alpine` and
`chrislusf/seaweedfs:latest` when it lacks them (`minio/minio` no longer
pulls from Docker Hub). Inside the Docker-in-Docker host the product pulls
what it deploys.

## Scenarios

| Scenario | Proves | Status |
|---|---|---|
| `doctor` | The harness works on this machine: a clean environment comes up, the product installs in it, the admin can log in, and it is all removed again. 10 checks in 95 seconds on the Docker test bed (software-emulated VM). | Passes |
| `smoke` | Every check of `scripts/smoke.sh`, in one clean environment: install, auth, an image app with a domain, zero-downtime redeploy, lifecycle, env vars, a crash-looping container, a Git build, compose, Postgres persistence, backup and restore, notifications, access control, database credentials, a remote server assignment, the API document and delete. 14 minutes 53 seconds on the Docker test bed (software-emulated VM). | Passes, with 5 known bugs |
| `app_image_deploy` | Docker image app deploys, gets a domain, and answers through the proxy | Passes |
| `app_git_dockerfile` | Public Git repo with a Dockerfile builds and serves | Passes |
| `app_git_nixpacks` | Same repo without a Dockerfile, using Nixpacks | Waits for P05.S01 |
| `app_redeploy_zero_downtime` | A request loop sees no failures during a redeploy | Passes |
| `app_limits_applied` | CPU and memory limits appear on the running task | Waits for P04.S01 |
| `app_stop_start_delete` | Lifecycle works and delete leaves no Docker objects | Passes |
| `compose_raw_with_domain` | Raw compose deploys and routes | Passes |
| `db_postgres_persistence` | Data survives a redeploy | Passes |
| `backup_restore_postgres` | Backup to MinIO, drop data, restore, data is back | Passes |
| `notification_on_deploy` | A deploy reaches the webhook sink | Passes |
| `crash_recovery` | Killing the server mid-deploy leaves no stuck state and the queue resumes | Waits for P02.S06 |
| `rbac_denied` | A restricted member gets 403 on another project | Waits for P14.S01 |

The twelve scenarios after `smoke` are the table of P01.S03, in its order,
one file each. What each "Passes" rests on is in that plan's TST-006 row:
the last three runs of `just e2e` on the Docker test bed (software-emulated
VM), 32 to 35 minutes in all, all green; in the last `doctor` passed its 10
checks in 89 seconds and `smoke` its 46 in 831.
The S3 server of the harness is SeaweedFS, so `backup_restore_postgres`
backs up to S3 and not to MinIO itself.

Five product bugs are reported on purpose in `smoke` and do not fail the
run. Each `BUG` line names the plan step that fixes it. When one of them is
gone the line says `FIXED`: make it a real check then.

A scenario for a feature that is not built yet is registered with
`Scenario::waiting`: it is printed as `IGNORED, waits for <step>` and not
run, unless `just e2e --ignored` asks for it. It exists, with every check
written, and fails until that step is done:

- `app_limits_applied`: the deploy builds an empty `Limit`
  (`core/crates/oxploy-jobs/src/deploy.rs:2036`), so the columns are stored
  and never read. P04.S01.
- `app_git_nixpacks`: Nixpacks is the `nixpacks` binary on the host the
  server runs on, and only the published image carries it. P05.S01.
- `crash_recovery`: a stale deployment is marked `cancelled` at boot and
  nothing is resumed. P02.S06.
- `rbac_denied`: every member reads every project by its id. P14.S01.

A test holds this to the plan: each waiting scenario names a step whose
section in `docs/plans` names the scenario back, and no other scenario may
wait.

## The repositories

The runner writes two repositories for every environment and serves them
over smart HTTP on a loopback port, as `http://127.0.0.1:<port>/<name>`:

| Repository | Files | Used by |
|---|---|---|
| `dockerfile` | `Dockerfile`, `index.html` | `app_git_dockerfile`, `crash_recovery`, the Git build of `smoke` |
| `nixpacks` | `index.html` | `app_git_nixpacks` |

Both hold the same page. The Dockerfile is a page server on the BusyBox
image (`busybox:1.37`): Alpine's BusyBox has no `httpd`, and a server is
what the scenarios need. A scenario reads the page back through the proxy,
which proves that the image which answered was built from the repository:
the base image has no page to serve.

`Env::git_repo(name).commit(files, message)` adds a commit and moves the
branch, so the next clone builds the new version. The server then packs
the whole history, not the new commit alone, or a clone could not see what
came before it.

## What a scenario has

Besides the API client and the proxy's address:

- `Env::route(host)` is the status the proxy answers a host with;
  `Env::fetch(host)` adds the body, and `Env::wait_route` asks until a host
  answers a given status.
- `Env::objects_named(needle)` lists every service, container, volume and
  network on the daemon whose name contains `needle`, for a check that
  something left nothing behind.
- `Env::deployment_log(application)` is what the server wrote to a
  deployment's log file, to see how far a deploy got.
- `Env::kill_server()` kills the server at once, as `kill -9` does, and
  `Env::restart_server()` starts it again on the same port, database and
  data directory. The server log holds every life of the server.
- `Env::sink_json()` is what the webhook sink received, parsed.
- `scenarios/steps.rs` holds the steps more than one scenario takes:
  creating a project or an application, giving it a domain, deploying it,
  `psql` in a managed Postgres, and the request loop of
  `app_redeploy_zero_downtime`.

A Postgres container is probed over TCP, never on its Unix socket: a
managed one with `psql -h 127.0.0.1 ... select 1`, the harness's own with
`pg_isready -h 127.0.0.1`. The image's entrypoint runs a temporary server
on the socket alone while it sets the database up, and `pg_isready` on the
socket answers yes during that phase, before the server that stays is
there. On the Docker test bed that is about a second. In it, a write to a
managed database failed with `database "app" does not exist`, and once in
thirteen environments `oxploy migrate` could not connect and no scenario
started.

## Output

One line per check, as the smoke script printed them:

```
PASS   image app deploys on a clean install
FAIL   service reaches 1 replica: expected '1/1', got '0/1'
BUG    CPU and memory limits are never applied -> P04.S01
ABORT  project id is empty.
```

A failed check does not stop the scenario: one failure must not hide the
others. A missing prerequisite does (`ABORT`), because carrying on would
report false results. When a scenario fails the runner prints the last 80
lines of the server log and `docker service ps` for every service on the
throwaway host, then tears down. The exit code is 0 when everything passed,
1 when a scenario failed, 2 for an unknown scenario, 130 after an interrupt.

## Cleanup

Every container of a run carries the label `oxploy-e2e.run=<run id>`. Teardown
removes them by that label, with their volumes, looks again to make sure
none is left, and fails the scenario if one is. It also stops the server,
the Git server and the sink, and removes the run's work directory.

Ctrl-C stops the scenario that runs and tears its environment down; a second
Ctrl-C ends the runner at once. A runner killed with `SIGKILL` cannot clean
up, so anything it left can be removed by hand:

```bash
docker rm -f $(docker ps -aq --filter label=oxploy-e2e.run)
```

The work directory is not under `/tmp`: the `docker:dind` image mounts its
own empty `/tmp` over it, which hides the proxy's config files from the
proxy and makes every domain answer 404.

## Environment

| Variable | Default | Meaning |
|---|---|---|
| `OXPLOY_BIN` | the `oxploy` next to the runner | The binary under test. |
| `DOCKER_HOST` | `unix:///var/run/docker.sock` | The daemon that runs the throwaway containers. |
| `OXPLOY_E2E_WORK_ROOT` | `~/.cache/oxploy-e2e` | Where each run keeps its files. |
| `OXPLOY_E2E_KEEP_WORK_DIR` | unset | Keep the work directory when the run ends. |
| `OXPLOY_E2E_IMAGE_DIND` | `docker:29-dind` | The Docker-in-Docker image. |
| `OXPLOY_E2E_IMAGE_POSTGRES` | `postgres:16-alpine` | The Postgres image. |
| `OXPLOY_E2E_IMAGE_S3` | `chrislusf/seaweedfs:latest` | The S3 server image. |

Two more belong to `just e2e`:

| Variable | Meaning |
|---|---|
| `CARGO` | The cargo the recipe builds with, when `cargo` is not the right one: a wrapper, or `cargo +nightly`. |
| `OXPLOY_E2E_SSH` | A command prefix that runs what follows on another machine over SSH. The recipe copies both binaries to the same paths over there, passes the runner's `OXPLOY_E2E_*` settings on, and runs the scenarios on that machine. Use it when the Docker host to test is not this one, for example a disposable VM. |

```bash
OXPLOY_E2E_SSH="ssh -i ~/.ssh/vm -p 2222 user@127.0.0.1" just e2e smoke
```

Nothing else is installed there. The recipe brings the two binaries, and the
machine needs only what the runner needs anywhere: a Docker daemon, and the
Docker CLI with Compose. Two things stay on it after a run: the two
binaries at their paths, and the images the run pulled into its daemon. The
containers, their volumes and the work directory are removed.

A work root under `/tmp` is not used: the run moves to `~/.cache/oxploy-e2e`.

## Layout

| File | What it holds |
|---|---|
| `src/env.rs` | The environment: bring up, install, teardown, the checks a scenario records, and the waits. |
| `src/api.rs` | The typed API client. Its request structs send only the fields a scenario sets. |
| `src/docker.rs` | The Docker API calls for both daemons: throwaway containers, `exec`, `run --rm`, services and tasks. |
| `src/git.rs` | The sample repositories and their smart-HTTP server. |
| `src/sink.rs` | The webhook sink. |
| `src/checks.rs` | The check log. |
| `src/runner.rs` | Which scenarios run, and what came out. |
| `src/scenarios/` | The scenarios, one file each, and `steps.rs` with what they share. Register a new one in `scenarios/mod.rs`. |

## Tests

```bash
cd core && cargo test -p oxploy-e2e
```

70 tests need no Docker: the check log, the runner's selection and outcome
handling, the scenario registry against the plan, the API client against a
stand-in server on loopback (including the backup file list in the shape
the server answers it), the Git server against a real libgit2 client (two
repositories by name, a commit that moves the branch, the history in every
pack), the sink, the request loop, what a request through the proxy brings
back, what a failed `oxploy` command repeats of its error, and the units
of the resource limits.

One test needs a Docker daemon and pulls three images, so it is ignored by
default. It is the acceptance line "containers are removed afterwards, even
on failure", through the real runner:

```bash
cd core && cargo test -p oxploy-e2e --test teardown -- --ignored --nocapture
```

## Adding a scenario

```rust
pub async fn run(env: &mut Env) -> BoxFuture<'_, Result<(), Failure>> {
    Box::pin(async move {
        let api = env.api()?; // logged in as the admin
        // A prerequisite: stops the scenario when it is missing, and says why.
        let id = env.need_id("project id", api.create_project("demo").await.map(|project| project.id))?;
        env.section("My feature");
        env.eq("it works", status.as_str(), "done");
        Ok(())
    })
}
```

Return `Ok(())` and let the failed checks speak, or `Err` when the scenario
cannot go on. A scenario that must wait for another plan step is registered
with `Scenario::waiting(name, about, "P04.S01", run)`, and the test
`a_scenario_that_waits_names_the_step_whose_verify_runs_it` has to name it
too. The `about` is what the plan's table says the scenario proves, word
for word: `the_runner_has_exactly_the_scenarios_of_the_step_table` compares
the two, so a new scenario is added to `docs/plans` first.

Put what a failure saw into the line. A count belongs in a `PASS` line that
would otherwise only say "none failed": `app_redeploy_zero_downtime` prints
`no request failed during a redeploy: 411 of 411 requests answered 200`.
