# Sub-plan: Wiring fixes (broken happy paths)

> Coverage-audit round 2 (2026-09-07), wiring verifier. Master plan: `docs/master-plan.md` §11.
> **This is the highest-priority plan in the repo**: these are features the API surface claims
> work but that are broken in the code. Everything here is P0.

## Goal

Every chain that returns success must actually perform its work. No silent no-ops.

## Verified broken links (21, by chain)

1. **Traefik ↔ service mismatch (app deploy):** LB URL is `http://{app_name}:{port}` but the
   Swarm service is created as `oxploy-{app_name}` — DNS never resolves. Also Host rule is
   `Host(app_name)`; the domains table is never queried; no TLS.
   (`oxploy-jobs/src/deploy.rs:288` vs `:783`, `application.rs:321`)
2. **stop/start/reload inspect the wrong name** (`{app_name}` vs `oxploy-{app_name}`) and
   swallow the 404 via `if is_ok()` — stop is a silent no-op. (`application.rs:403,433,473`)
3. **No Swarm network attachments** on the service spec → unreachable even with correct name.
   (`deploy.rs` `create_or_update_swarm_service`)
4. **`internal_port: None` hardcoded at all 3 job-construction sites** → always port 80.
   (`application.rs:321,1186`, `github.rs:177`)
5. **Git credentials never resolved:** `git_token`/`ssh_key_path` = `None` at every spawn;
   `custom_git_ssh_key_id` never read → **private repos always fail to clone**.
   (`deploy.rs:553-558`)
6. **`push_image` never called** — image tagged for registry but never pushed.
   (`build.rs:359-366`, infra `client.rs:655`)
7. **`publish_directory` hardwired `None`** → static builds ship repo root. (`deploy.rs:279`)
8. **Advisory lock is a no-op:** `pg_try_advisory_xact_lock` runs outside any transaction →
   releases at statement end → concurrent deploys unserialized. (`layer.rs:37-42`, `deploy.rs:197`)
9. **Compose deploy:** local `docker` CLI only — `server_id`/`DockerClient` args dead; remote
   compose impossible. (`deploy.rs:830-892`)
10. **Compose/WebSocket logs:** `log_path` never written, no event broadcast → WS
    deployment logs permanently empty.
11. **Postgres deploy:** `Err(_)` swallow at `postgres.rs:210` → blind remove+recreate on ANY
    error (can delete a healthy container); plus no volume binds/network (databases-backups #1).
12. **`deploy_with_logs` (all 6 engines) is a dead end:** creates a Done deployment record,
    returns `"running"`, never deploys. (`postgres.rs:376-403`)
13. **Manual compose & web-server backups always fail:** `serde_json::to_string(&BackupType)`
    yields `"Compose"`/`"Database"` (quoted PascalCase); `run_backup` compares
    lowercase `"compose"`/`"web-server"` → falls into `dump_database` → "unsupported
    database type". DB backups work only by accident. (`backup.rs:1076`, `jobs/backup.rs:61`)
14. **`pg_dump -U postgres` hardcoded** — loaded `database_user` is dropped; mysqldump has no
    password flag. (`jobs/backup.rs:122-146`)
15. **Restore fails for oxploy-deployed DBs:** container lookup filters
    `com.docker.swarm.service.name` label, but oxploy containers only carry `com.oxploy.*`
    labels. (`jobs/restore.rs:110-141`)
16. **Compose volume restore passes AES-GCM ciphertext** as S3 credentials (only path that
    forgot to decrypt) → auth always fails. (`restore.rs` via `backup.rs:362-368`)
17. **Restore outcome never persisted** (`let _ = db`, `log_path: None`). (`restore.rs:44`)
18. **Webhook entry broken:** `AuthUser` + `require_permission` (git servers can't
    authenticate), no HMAC verification, no event broadcast. (`github.rs:65-70`)
19. **Deploy log directories never created:** `append_log` opens with create-but-no-parent-dirs;
    setup creates neither `deployments/` nor per-app dirs → **no deploy log file is ever
    written**; WS shows only the 3 event-bus JSON lines. (`deploy.rs:102-111`, `setup.rs:15-27`)
20. **Server schedules:** `server_id` dead (`// TODO`), non-zero exit returns Ok →
    Server/Dokploy schedules never record failure. (`scheduler.rs:388,496,557`)
21. **Spawned job results reduced to** `tracing::error!` + `let _ = update_status` — API
    returns success before work runs. (`github.rs:198`, `application.rs:1214`, `backup.rs:1160`)

## Tasks

| # | Task | Acceptance |
|---|------|------------|
| 1 | Single source of truth for service name (`oxploy-{app_name}`): traefik URL, stop/start/reload, restore container lookup (task 15) all read it | Deploy → routing works; stop actually stops |
| 2 | Traefik config generation queries the domains table: real Host rules, TLS, entrypoints | Domain-routed app reachable via HTTPS |
| 3 | Swarm network attachments + resolve `internal_port` from port config | Spec matches upstream `mechanizeDockerContainer` |
| 4 | Resolve git credentials (ssh key path / token) from entities at job spawn | Private repo deploys |
| 5 | Call `push_image` when registry configured; honor `publish_directory` | Registry tag exists after deploy; static builds serve the right dir |
| 6 | Advisory lock inside a transaction | Concurrent deploys to one server serialize (test) |
| 7 | Compose: route exec via `ProcessExecutor`/server_id; write log_path; broadcast events | Remote compose works; WS streams compose logs |
| 8 | Postgres/DB deploy: typed error handling, no blind recreate; implement `deploy_with_logs` | Engine error surfaces; deploy-with-logs actually deploys |
| 9 | Fix backup-type stringification (match on enum, not `serde_json::to_string`) | Compose + web-server manual backups succeed |
| 10 | `pg_dump` uses `database_user`; mysqldump password flag | Non-default-user backups succeed |
| 11 | Restore: oxploy label fallback, decrypt S3 creds, persist outcome + log_path | Restore works for oxploy-deployed DBs and compose volumes |
| 12 | Public webhook route + HMAC + event broadcast (with notifications-git #2) | Signed push deploys; logs stream |
| 13 | Create log dirs at job start (and in `setup`); typed spawn-result propagation (kill pattern `let _ = update_status`) | Every deploy has a readable log; failures set Error status |
| 14 | Schedules: server_id via RemoteExecutor; non-zero exit → Error status | Remote schedule runs; failures recorded |

## Verification gate

`just check`/`just test` green + dind e2e per chain: deploy→route, stop, private clone, backup compose type, restore, webhook push, schedule failure. Add a regression test per fixed link (21 total).
