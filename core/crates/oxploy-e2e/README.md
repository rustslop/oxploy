# oxploy-e2e

End-to-end scenarios for Oxploy on a throwaway Docker-in-Docker host
(P01.S02, feature TST-005).

## What the runner does

For every scenario, the runner:

1. starts three containers on the Docker daemon it can reach, labelled
   `oxploy-e2e.run=<run id>`: `docker:dind`, Postgres and an S3 server;
2. installs the real `oxploy` binary into the Docker-in-Docker host
   (`migrate`, `setup`, `serve`) and creates the admin account;
3. hands the scenario a typed API client, the proxy's address, and the
   daemon inside the Docker-in-Docker host;
4. removes everything again, whether the scenario passed, failed, panicked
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

| Scenario | Proves |
|---|---|
| `doctor` | The harness works on this machine: a clean environment comes up, the product installs in it, the admin can log in, and it is all removed again. 10 checks in 95 seconds on the Docker test bed (software-emulated VM). |
| `smoke` | Every check of `scripts/smoke.sh`, in one clean environment: install, auth, an image app with a domain, zero-downtime redeploy, lifecycle, env vars, a crash-looping container, a Git build, compose, Postgres persistence, backup and restore, notifications, access control, database credentials, a remote server assignment, the API document and delete. 14 minutes 53 seconds on the Docker test bed (software-emulated VM). |

Five product bugs are reported on purpose in `smoke` and do not fail the
run. Each `BUG` line names the plan step that fixes it. When one of them is
gone the line says `FIXED`: make it a real check then.

A scenario for a feature that is not built yet is registered with
`Scenario::waiting`: it is printed as `IGNORED, waits for <step>` and not
run, unless `just e2e --ignored` asks for it. That is how the scenarios of
P01.S03 that depend on unbuilt features are kept.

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
| `src/git.rs` | The sample repository and its smart-HTTP server. |
| `src/sink.rs` | The webhook sink. |
| `src/checks.rs` | The check log. |
| `src/runner.rs` | Which scenarios run, and what came out. |
| `src/scenarios/` | The scenarios. Register a new one in `scenarios/mod.rs`. |

## Tests

```bash
cd core && cargo test -p oxploy-e2e
```

45 tests need no Docker: the check log, the runner's selection and outcome
handling, the API client against a stand-in server on loopback (including the
backup file list in the shape the server answers it), the Git server against a
real libgit2 client, and the sink.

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
with `Scenario::waiting(name, about, "P04.S01", run)`.
