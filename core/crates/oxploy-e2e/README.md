# oxploy-e2e

End-to-end scenarios for Oxploy on a throwaway Docker-in-Docker host
(P01.S02, feature TST-005). Its scenarios are the core suite of P01.S03
(TST-006), and the plans after it add theirs. A scenario can also ask for a
second node, a remote server reached over SSH (P01.S04, TST-007): see "Two
nodes" below. With `--stack` it keeps one environment up for the admin's
browser suite instead of running a scenario (P01.S05, TST-010): see "A stack
for the browser suite".

It replaced the smoke script of P00.S09, whose checks the `smoke` scenario
runs; P01.S07 deleted the script, so `just e2e smoke` is the end-to-end
check to run for anything that touches a deploy.

## What the runner does

For every scenario, the runner:

1. starts three containers on the Docker daemon it can reach, labelled
   `oxploy-e2e.run=<run id>`: `docker:dind`, Postgres and an S3 server. A
   scenario that asks for two nodes gets a fourth, node B, on a network of
   the run's own;
2. writes two Git repositories and serves them, and starts a webhook sink,
   both on loopback;
3. installs the real `oxploy` binary into the Docker-in-Docker host
   (`migrate`, `setup`, `serve`) and creates the admin account, with a
   password it makes up for the run;
4. hands the scenario a typed API client, the proxy's address, and the
   daemon inside the Docker-in-Docker host;
5. removes everything again, whether the scenario passed, failed, panicked
   or was interrupted.

Swarm, the shared network and every service the product deploys live inside
the `docker:dind` container. The host's own daemon is only asked for the
three throwaway containers, and for node B and its network when a scenario
asks for them. All of it is gone when the run ends.

## Run it

```bash
just e2e            # every scenario
just e2e smoke      # only the named ones
just e2e --list     # what there is  (same as `cargo run -p oxploy-e2e -- --list`)
just e2e --stack    # one clean environment, kept up for the browser suite
```

`just e2e` builds the `oxploy` binary and the runner, then runs the runner.
It needs nothing from the machine but Docker:

- A Docker daemon, at `DOCKER_HOST` or the default socket. The runner talks
  to it through the API.
- The Docker CLI with its Compose plugin, on the machine the runner runs on.
  The product under test shells out to `docker compose`, so this is a
  requirement of the product, not of the runner.

Two more belong to the scenarios with two nodes only:

- `ssh-keygen`, on the machine the product runs on. The product generates a
  server's key with it, so this too is a requirement of the product.
- Docker on Linux, on that same machine. Node B publishes no port and is
  reached at its address on a bridge network, which the daemon's own host
  can route to.

One belongs to `--stack` only: `bun`, to build the admin SPA that the
stack's server serves. The browser itself is Playwright's, and the suite
installs it (`cd admin && bunx playwright install`), as on any machine that
runs the suite.

There is no other prerequisite. The Git repository a build clones is written
and served by the runner itself (libgit2 over smart HTTP), and the webhook
sink is a task in the runner process: no `git`, `python`, `openssl` or
`lsof`, and nothing pulled from a third party for the Git build.

The host daemon pulls `docker:29-dind`, `postgres:16-alpine` and
`chrislusf/seaweedfs:latest` when it lacks them (`minio/minio` no longer
pulls from Docker Hub). For a scenario with two nodes it also builds
`oxploy-e2e/dind-sshd:29-dind` when it lacks that: the Docker-in-Docker image
with OpenSSH's server added, in a `Dockerfile` of two lines. The build needs
the Alpine package mirror, once per daemon; starting node B needs nothing
from outside. Inside the Docker-in-Docker hosts the product pulls what it
deploys.

## Scenarios

| Scenario | Proves | Status |
|---|---|---|
| `doctor` | The harness works on this machine: a clean environment comes up, the product installs in it, the admin can log in, and it is all removed again. 10 checks in 95 seconds on the Docker test bed (software-emulated VM). | Passes |
| `smoke` | Every check of the old smoke script, in one clean environment: install, auth, an image app with a domain, zero-downtime redeploy, lifecycle, env vars, a crash-looping container, a Git build, compose, Postgres persistence, backup and restore, notifications, access control, database credentials, a remote server assignment, the API document and delete. 16 to 17 minutes on the Docker test bed (software-emulated VM), the first run on a fresh VM included. | Passes, with 5 known bugs |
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
| `two_node_smoke` | The two-node topology: a remote node on the test network, registered over the API, and which node holds a service | Passes, with 4 known bugs. 25 checks in 138 to 151 seconds on the Docker test bed (software-emulated VM). |
| `db_lifecycle` | Every engine the product manages today, one after the other: create, deploy, write, redeploy, confirm the data, change the password, delete; `done` only once the engine answers; Redis refuses a client with no password; a LibSQL primary publishes its gRPC and admin ports and a replica serves the primary's data | The scenario of P07.S01 and P07.S02 (ten engines) |
| `db_config` | A stored argument and config reach the running server, an init script runs once, a flush needs its confirm, a refused config ends the deploy in error | P07.S04 |
| `db_tls` | `verify-full` connects with the CA of the database, `require` fails with TLS off, and Dragonfly, ClickHouse, RustFS and LibSQL speak TLS with their probes healthy | P07.S03, P07.S21, P07.S22 |
| `db_import` | A dump imports into a new database with its row counts, overwrite replaces, a cancelled import leaves nothing staged, and a stale staged dump goes at the sweep | P07.S05, P07.S09, P07.S12 |
| `db_admin` | A made user reaches only its own database, a per-database import lands there alone, and `pg_stat_statements` lists a test query once on | P07.S07 (DBS-030, DBS-034; the major upgrade DBS-031 is not built) |
| `db_engines_extra` | Valkey, PostGIS, TimescaleDB and RustFS start with credentials enforced and keep their data across a rebuild; a PostGIS dump imports back | P07.S06 (DBS-028 Cassandra/ScyllaDB is not built) |
| `db_new_engines_everywhere` | A ClickHouse and a Valkey database clone with their volume data, a ClickHouse deploy mounts its file, and a dependent application follows its Valkey | P07.S08, P07.S11 |
| `password_health` | A ClickHouse `my_user` and a backslash password change, a MySQL first password with a backslash and a quote, and Redis healthy through a change | P07.S08, P07.S13, P07.S14, P07.S16, P07.S19 |
| `compose_options` | Raw mode deploys byte-identical, fresh volumes need a confirm, build command runs | Passes |
| `compose_service_ops` | Restart, stop and start one service; per-service logs; on Swarm too | Passes |
| `template_coolify_uptime_kuma` | Coolify uptime-kuma template deploys with its domain, redeploy keeps values | Passes |
| `service_db_backup` | Postgres service detected, backed up to S3, restored | Passes |
| `compose_workflow` | Merged files, deploy only if changed, one-off run | Passes |
| `compose_policy` | Project policy refuses privileged and host-network services | Passes |
| `compose_adopt` | Discovered project adopted and redeployed under its name | Passes |
| `compose_move` | Move a stateless stack to another server, refuse one with volumes | Passes |
| `compose_delete_confirm` | Volume delete needs its confirm, then volumes are gone | Passes |
| `compose_remote_stop_start` | Stop, start and delete a remote compose on its own server | Passes |
| `compose_implicit_volumes` | Uptime-kuma undeclared volume is declared and created | Passes |
| `ai_suggest_bundled` | Offline AI suggestion deploys the bundled template | Passes |
| `compose_git_magic` | Git-backed compose gets its magic password on first deploy | Passes |
| `compose_github_patch_repo` | Patch editor clones a private GitHub repo with its App token | Passes |
| `template_bundled_deploy` | Bundled template deploys from the stored file, no clone | Passes |
| `compose_delete_stack_volumes` | Swarm stack volume delete refused, plain delete leaves volumes | Passes |
| `compose_delete_unreachable` | Delete on an unreachable server fails 502 and keeps the row | Passes |
| `compose_token_magic` | Deploy by token generates the magic password once | Passes |
| `compose_converted_raw_path` | Converted-compose finds the deployed file of a raw compose | Passes |
| `compose_github_deploy` | Private GitHub compose deploys with its App token | Passes |
| `compose_content_default_raw` | Content with no source type deploys as raw | Passes |
| `compose_deploy_log_path` | Token, template and import deploy logs live in the data dir | Passes |
| `compose_cascade_magic` | Cascade and schedule runs generate magic passwords | Passes |
| `compose_converted_stored_suffix` | Converted-compose never suffixes a deployed file twice | Passes |
| `compose_empty_create_raw` | Empty create is raw and deploys the editor file | Passes |

The twelve scenarios after `smoke` are the table of P01.S03, in its order,
one file each. What each "Passes" rests on is in that plan's TST-006 row:
the last three runs of `just e2e` on the Docker test bed (software-emulated
VM), 32 to 35 minutes in all, all green; in the last `doctor` passed its 10
checks in 89 seconds and `smoke` its 46 in 831.
The S3 server of the harness is SeaweedFS, so `backup_restore_postgres`
backs up to S3 and not to MinIO itself. `two_node_smoke` is the scenario of
P01.S04; "Two nodes" below says what it has around it.

Five product bugs are reported on purpose in `smoke` and four in
`two_node_smoke`, and do not fail the run. Each `BUG` line names the plan
step that fixes it. When one of them is gone the line says `FIXED`: make it
a real check then. `FIXED` is said only when the product did what the bug
would have shown in. When it did not, because the server refused a deploy or
the deployment never ended, or answered something that is neither the thing
nor a refusal, the line is `FAIL` under the name the check should have, and
it says why: a bug nobody saw is not a bug that is gone.

A scenario for a feature that is not built yet is registered with
`Scenario::waiting`: it is printed as `IGNORED, waits for <step>` and not
run, unless `just e2e --ignored` asks for it. It exists, with every check
written, and fails until that step is done:

- `app_limits_applied`: the deploy builds an empty `Limit`
  (`core/crates/oxploy-jobs/src/deploy.rs:2036`), so the columns are stored
  and never read. P04.S01.
- `app_git_nixpacks`: Nixpacks is the `nixpacks` binary on the host the
  server runs on, and only the published image carries it. P05.S01.
- `crash_recovery`: P02.S06 implemented the recovery on 2026-12-02 (a job
  whose worker stopped is interrupted and put back on the queue), and the
  scenario has not been run against it yet. It stays ignored until the
  verification pass (D-21).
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
  `psql` in a managed Postgres, and a redeploy under a request loop:
  `redeploy_under_requests` does it and `kept_serving` records the check,
  which fails unless the server accepted the redeploy and it ended `done`.
  `deploy_watched` deploys for a check that looks for a known bug in what
  the deploy did, and `WatchedDeploy::why_not_ran` says when nothing came
  of the deploy that a bug could have shown in.

A Postgres container is probed over TCP, never on its Unix socket: a
managed one with `psql -h 127.0.0.1 ... select 1`, the harness's own with
`pg_isready -h 127.0.0.1`. The image's entrypoint runs a temporary server
on the socket alone while it sets the database up, and `pg_isready` on the
socket answers yes during that phase, before the server that stays is
there. On the Docker test bed that is about a second. In it, a write to a
managed database failed with `database "app" does not exist`, and once in
thirteen environments `oxploy migrate` could not connect and no scenario
started.

On a slow Docker host a database's first start can outlast its own image's
entrypoint. On the Docker test bed (software-emulated VM) the first start of
`mariadb:11` died that way in one of three runs on 2026-11-30. Its entrypoint
starts a temporary server and asks it 31 times, a second apart, before it
gives up with `Unable to start server.`. When it lives, that server answers
after about 21 seconds and port 3306 opens about 69 seconds after the
container. The smoke fails then, as it should: the product starts the
container with no restart policy and leaves its row `done` (DBS-026,
P07.S01). What makes the start slow on a given run is not known. On
2026-12-02 MongoDB's first start died in one of five runs, with exit code
48 while it listened, and MariaDB's in another of the five.

## Two nodes

A scenario registered with `Scenario::two_nodes` runs on two nodes. Node A
is the `docker:dind` container every environment has, the host the product
calls its local server. Node B is a second Docker-in-Docker container that
also runs `sshd`, and the product reaches it over SSH as a remote server.

- Node B is on one network, `oxploy-e2e-<run id>`, and on no other. It
  publishes no port, so that network is the only place its `sshd` and its
  daemon answer. The runner and the product reach it at the address the
  daemon gave it there, and the run says which: `started
  oxploy-e2e-<run id>-remote (no port published, 172.18.0.2 on its network)`.
- Its `sshd` makes itself a host key when the container starts, and lets
  `root` in with a key, never with a password.
- Before the scenario starts, the runner registers node B through the API as
  an operator would. The server generates a key pair
  (`POST /ssh-keys/generate`); the runner puts the public half into node B's
  `authorized_keys`; the server's row for node B (`POST /servers`) carries
  the key's id. A clean install has no organization and its admin is a
  member of none, so the runner takes the first organization there is, or
  makes the one the first project would make. Each step is a check, under
  `Node B` and `Remote server`.
- The last of those steps asks the server to reach node B over SSH
  (`GET /servers/{id}/prerequisites`) and records whether it could: a
  refusal fails the run, as P03.S01 requires.

Besides what every scenario has:

- `env.remote_server()`: node B's id at the API, which is a resource's
  `server_id`. `None` on one node.
- `env.node(Node::A)` and `env.node(Node::B)`: each node's own daemon, for
  the functions of `oxploy_e2e::docker`. Nothing is asked of the product
  about what is where. A daemon that is in no Swarm holds no services:
  asking it is not an error.
- `env.where_is(needle)`: what each node's Docker holds whose name contains
  `needle`, as a `Placement`.
- `env.assert_only_on(needle, node)`: the acceptance of P01.S04. One check
  that records "`needle` exists on node B and not on node A", and says what
  each node holds when it is not so. `Placement::only_on` asks the same
  without recording a check, for the line of a known bug.

```rust
env.assert_only_on(&app.service(), Node::B).await?;
```

`two_node_smoke` shows that the helper can be trusted, with a service on
each node. One is deployed locally by the product: the helper finds it on
node A alone, and refuses it for node B. The other the harness starts on
node B itself, through node B's own daemon: Swarm first, then the service
`oxploy-seed`, which the helper finds on node B alone, its task container
included. The rest of the scenario is real checks, each of which was a
known bug until P03 verified it: the server logs in to node B with the key
it generated, `validate` vouches for the healthy remote (P03.S01), a key
stored by its public half alone is refused while one stored with its
private half logs in (P03.S01), and an application assigned to the remote
server deploys there and not on the local host (P03.S02). The P03 scenarios
alongside it prove the same for compose, databases, backups, streams,
domains, build servers, SSH pooling, jump hosts and volume copies.

When a run fails, the diagnostics also print what node B's daemon, `sshd`
and container said.

## A stack for the browser suite

`just e2e --stack` does what the runner does for a scenario, and then holds
the environment instead of running checks against it. It is what
`cd admin && bunx playwright test` starts in place of a web server
(`admin/playwright.config.ts`), so that the admin's specs run against the
real product: the server under test, its Postgres and the admin SPA it
serves, on a clean install with Swarm and the proxy up.

1. The environment comes up as for any scenario, and the admin is created.
2. Through the API, the stack makes a project, `browser`, with an
   application, a compose and a Postgres in it. None is deployed: the pages
   have to render with nothing running, and the scenarios prove deploys.
3. The server under test serves the built admin SPA, from
   `OXPLOY_E2E_ADMIN_DIR`. Two checks see to it: its page answers, and the
   script the page starts with is served. Without a built SPA the product
   answers 200 with a notice instead, which a browser would show and no
   suite could run on.
4. One line says that the stack is ready, and what a browser needs to know:

   ```
   OXPLOY_E2E: stack ready url=http://127.0.0.1:3000 email=admin@example.com password=… project=browser application=browser-app compose=browser-compose database=browser-db proxy=http://127.0.0.1:8080 s3=http://127.0.0.1:8333
   ```

   The proxy field is the Docker host's published web port, where a request
   with a Host header for an application's domain reaches it through the
   proxy, as the scenarios send one. It is absent where no web port was
   published.

   The regex in the Playwright config reads each field by its name, and keeps
   it in the environment for the specs (`admin/e2e/stack.ts`). The password is
   made up for each run, and this line is the one place it is written.
5. The stack stays up until the suite lets go of it, and is then removed as
   after a scenario. The exit code is 0 when nothing was left behind.
   Playwright that is done sends SIGTERM to the stack's process group, which
   ends the stack on the machine it runs on. Over `OXPLOY_E2E_SSH` the
   recipe owns that wait instead (`scripts/e2e-ssh-stack.sh`): ssh runs in
   its own process group, out of the group's reach, fed by a feeder copying
   the recipe's standard input, and a signal to the recipe stops the feeder
   and closes ssh's stdin, so the remote stack sees the end of its standard
   input, prints its last lines through ssh, and the recipe exits with the
   remote stack's own status. By hand, Ctrl-C does the same, and closing the
   standard input does too.

The server under test listens on a free loopback port, and the stack's line
says so. When the browser is on another machine from the stack, as it is
where `OXPLOY_E2E_SSH` runs the stack on the Docker host, set
`OXPLOY_E2E_BIND` to an address the browser can reach, port and all: the
server listens there, and the line still names it at `127.0.0.1:<port>`,
which is where the browser finds it once that port is forwarded. With
`OXPLOY_E2E_SSH`, the recipe also brings the built SPA to the same path on
the other machine.

**An address other machines can reach exposes the stack to all of them.**
What listens there is the product's admin console, and through it whoever
logs in as the admin deploys on the throwaway Docker host. That host runs
as a privileged container, which can do almost everything the machine under
it can. So bind on such an address only where that is fine, and only for as
long as the suite runs: the stack goes when the suite lets go of it. The
admin's password is not in this repository, since anyone could read it
there: it is made up for each run, and the stack's ready line is the one
place it is written. A log that keeps that line keeps the password, for as
long as the stack is up.

## Output

One line per check, as the smoke script printed them:

```
PASS   image app deploys on a clean install
FAIL   service reaches 1 replica: expected '1/1', got '0/1'
BUG    CPU and memory limits are never applied -> P04.S01
FAIL   failed deploy detection: a crash-looping container reports deployment 'done' (P04.S03) was not judged: the server did not accept the deploy: 403 Forbidden
ABORT  project id is empty.
```

A failed check does not stop the scenario: one failure must not hide the
others. A missing prerequisite does (`ABORT`), because carrying on would
report false results. The fourth line is a check for a known bug that could
not judge, since its deploy was refused; it fails like any other check.
When a scenario fails the runner prints the last 80
lines of the server log and `docker service ps` for every service on the
throwaway host, then tears down. The exit code is 0 when everything passed,
1 when a scenario failed, 2 for an unknown scenario, 130 after an interrupt.

## Cleanup

Every container of a run carries the label `oxploy-e2e.run=<run id>`. Teardown
removes them by that label, with their volumes, looks again to make sure
none is left, and fails the scenario if one is. The network of a two-node
run carries the same label and goes the same way, after the containers: a
network in use is not removed. Teardown also stops the server, the Git
server and the sink, and removes the run's work directory.

Ctrl-C stops the scenario that runs and tears its environment down; a second
Ctrl-C ends the runner at once. A runner killed with `SIGKILL` cannot clean
up, so anything it left can be removed by hand:

```bash
docker rm -f -v $(docker ps -aq --filter label=oxploy-e2e.run)
```

The `-v` matters: each of the three images declares a volume
(`/var/lib/docker`, `/var/lib/postgresql/data` and `/data`), and the daemon
makes an anonymous one for every container. Those carry no label of the run,
so a removal without `-v` leaves three volumes on the daemon for every run
cleaned up that way.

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
| `OXPLOY_E2E_ADMIN_DIR` | unset | The built admin SPA, which the server under test serves. `just e2e --stack` sets it. |
| `OXPLOY_E2E_BIND` | unset | Where the server under test listens instead of a free loopback port, such as `0.0.0.0:20080`, for a browser on another machine. An address other machines can reach exposes the admin console to them, in front of a privileged Docker host: read the caution under "A stack for the browser suite" first. |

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
| `src/env.rs` | The environment: bring up, node B and its registration, install, teardown, the checks a scenario records, and the waits. |
| `src/api.rs` | The typed API client. Its request structs send only the fields a scenario sets. |
| `src/docker.rs` | The Docker API calls for the daemons of a run: throwaway containers, the test network, node B's image, `exec`, `run --rm`, services and tasks. |
| `src/nodes.rs` | The two-node topology: which nodes there are, what node B runs when it starts, its image and the build context that makes it, and where something is (`Placement`). |
| `src/stack.rs` | The stack for a browser suite (`--stack`): what it makes through the API, the line it prints when it is ready, and how long it stays up. |
| `src/signal.rs` | Waiting for Ctrl-C or SIGTERM. |
| `src/git.rs` | The sample repositories and their smart-HTTP server. |
| `src/sink.rs` | The webhook sink. |
| `src/checks.rs` | The check log. |
| `src/runner.rs` | Which scenarios run, and what came out. |
| `src/scenarios/` | The scenarios, one file each, and `steps.rs` with what they share. Register a new one in `scenarios/mod.rs`. |

## Tests

```bash
cd core && cargo test -p oxploy-e2e
```

125 tests need no Docker: the check log, the runner's selection, outcome
handling and topologies, the scenario registry against the plan, the smoke
script the runner replaced staying deleted, with no file of the repository
citing it as a file or a command again (P01.S07 and TST-026: a test finds
each line where a Markdown file shows the script or the test of its helpers
as code or as an address, which is a code span, a code block, the
destination of a link or HTML, and each line of any other file that names
either; tests of the reader hold each of those, the prose that stays prose,
and the walk that reads a directory whatever its name begins with), the
documents that sent people to that script sending them to the runner, the
placement helper (a service on node B and not on node A, and the three ways
that is not so), what node B runs when it starts, the image it runs and the
build context that makes it, a container's reachability from what the daemon
reports, a daemon that is in no Swarm, the API client against a stand-in
server on loopback (including the backup file list in the shape the server
answers it, a remote server registered with a key the server generated, and
an organization listed or made), the Git server against a real libgit2
client (two repositories by name, a commit that moves the branch, the
history in every pack), the sink, the request loop, how a redeploy under one
is judged (one the server refused, never answered, or that did not end
`done` fails the check, and so do too few requests and a failed one), how
each probe for a known bug of `smoke` is judged (the bug there, gone, or not
judged: a deploy the server refused or that never ended, an application the
admin cannot read, an answer that is neither the application nor a refusal,
a service or a document that is not there fail the check and never print
`FIXED`), how the smoke's stop and start are judged (a stop the server
refused or never answered fails its check with that answer, and so does a
start after a stop that did not scale the service), what a request through
the proxy brings back, what a failed `oxploy` command repeats of its error,
the units of the resource limits, the admin's password (made up for each
run, and within what the product takes of one), and the stack for the
browser suite: its ready line, with the run's password whole in it, the
address the server under test is started with, the SPA's page told from the
product's notice that there is none, a stack that cannot come up, and a
remote stack over ssh ending with its last lines and exit 0 when its group
is sent SIGTERM, when the recipe alone is sent SIGTERM, and when the
recipe's stdin closes (stand-ins for ssh and the remote runner, so no
Docker). The runner's command line has its own two.

One test needs a Docker daemon and pulls three images, so it is ignored by
default. It is the acceptance line "containers are removed afterwards, even
on failure", through the real runner: a scenario that cannot pass leaves
nothing on the daemon, and dumps the server log and `docker service ps`
before it tears down. It has to run on the Docker host itself, as the
runner does: the throwaway containers publish their ports on that host's
loopback alone.

```bash
cd core && cargo test -p oxploy-e2e --test teardown -- --ignored --nocapture
```

Where that host is another machine, the runner has to be there first, at
the path the test was built with. `just e2e --list` brings it and does
nothing else on that machine: it builds, copies both binaries through
`OXPLOY_E2E_SSH`, and lists the scenarios.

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
cannot go on. A scenario that needs node B is registered with
`Scenario::two_nodes(name, about, run)`: the runner brings node B up and
registers it before `run` starts. A scenario that must wait for another plan
step is registered with `Scenario::waiting(name, about, "P04.S01", run)`, and
the test
`a_scenario_that_waits_names_the_step_whose_verify_runs_it` has to name it
too. The `about` is what the plan's table says the scenario proves, word
for word: `the_runner_has_exactly_the_scenarios_of_the_step_table` compares
the two, so a new scenario is added to `docs/plans` first.

Put what a failure saw into the line. A count belongs in a `PASS` line that
would otherwise only say "none failed": `app_redeploy_zero_downtime` prints
`no request failed during a redeploy: 411 of 411 requests answered 200`, and
`smoke` prints `no failed requests during a redeploy: N of N requests
answered 200`. A check that watches something happen fails when it did not:
that line of `smoke` once passed while the old task simply served on,
because the redeploy's answer was thrown away. A check for a known bug is
held to the same: it says `FIXED` only when the product did what the bug
would have shown in, and `FAIL`, with the reason, when it did not. Three of
them once said `FIXED` for a deploy the server had refused.
