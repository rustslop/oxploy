# Parity Matrix — Dokploy → Oxploy (Rust)

> Every Dokploy source file with non-trivial logic has a target Rust crate and module here. Implementers translate top-to-bottom; reviewers verify nothing was skipped.
>
> Path conventions:
> - `dokploy:` prefix → relative to `/Users/hmziq/ps/oxploy/dokploy/` (vendored upstream).
> - `core:` prefix → relative to `/Users/hmziq/ps/oxploy/core/` (planned Rust workspace; not yet scaffolded).

---

## 1. Services (42)

Pure business logic. In Rust these split into pure ops on `oxploy-domain` types and persistence ops on `oxploy-infra`.

| # | Dokploy file | Rust target | Notes |
|---|---|---|---|
| 1 | `dokploy:packages/server/src/services/admin.ts` | `core:crates/oxploy-infra/src/services/admin.rs` | Owner/super-admin operations |
| 2 | `dokploy:packages/server/src/services/ai.ts` | `core:crates/oxploy-infra/src/services/ai.rs` | AI provider CRUD; calls dispatched in `oxploy-providers::ai` (if implemented) |
| 3 | `dokploy:packages/server/src/services/application.ts` | `core:crates/oxploy-infra/src/services/application.rs` | App CRUD + status transitions; spec generation in `oxploy-domain::swarm` |
| 4 | `dokploy:packages/server/src/services/backup.ts` | `core:crates/oxploy-infra/src/services/backup.rs` | Schedule + S3 destination wiring; execution in `oxploy-jobs::backup` |
| 5 | `dokploy:packages/server/src/services/bitbucket.ts` | `core:crates/oxploy-infra/src/services/bitbucket.rs` | Provider config CRUD; API calls in `oxploy-providers::bitbucket` |
| 6 | `dokploy:packages/server/src/services/cdn.ts` | `core:crates/oxploy-infra/src/services/cdn.rs` | S3/R2 CDN config; uploads in `oxploy-infra::s3` |
| 7 | `dokploy:packages/server/src/services/certificate.ts` | `core:crates/oxploy-infra/src/services/certificate.rs` | TLS cert upload, validation, write to Traefik certs dir |
| 8 | `dokploy:packages/server/src/services/cluster.ts` | `core:crates/oxploy-infra/src/services/cluster.rs` | Swarm cluster join/leave, manager/worker promotion |
| 9 | `dokploy:packages/server/src/services/compose.ts` | `core:crates/oxploy-infra/src/services/compose.rs` | Compose CRUD; parsing + randomization in `oxploy-domain::compose` |
| 10 | `dokploy:packages/server/src/services/deployment.ts` | `core:crates/oxploy-infra/src/services/deployment.rs` | Deployment row CRUD, log file open/rotate |
| 11 | `dokploy:packages/server/src/services/destination.ts` | `core:crates/oxploy-infra/src/services/destination.rs` | S3 destination CRUD + connectivity test |
| 12 | `dokploy:packages/server/src/services/docker.ts` | `core:crates/oxploy-infra/src/docker.rs` | bollard wrapper: list containers, inspect, exec, logs stream |
| 13 | `dokploy:packages/server/src/services/domain.ts` | `core:crates/oxploy-infra/src/services/domain.rs` | Domain CRUD; Traefik regen on change |
| 14 | `dokploy:packages/server/src/services/environment.ts` | `core:crates/oxploy-infra/src/services/environment.rs` + `core:crates/oxploy-domain/src/env_resolver.rs` | Project/env CRUD; resolution logic split into pure resolver |
| 15 | `dokploy:packages/server/src/services/git-provider.ts` | `core:crates/oxploy-infra/src/services/git_provider.rs` | Generic provider config table |
| 16 | `dokploy:packages/server/src/services/gitea.ts` | `core:crates/oxploy-infra/src/services/gitea.rs` | Provider-specific config |
| 17 | `dokploy:packages/server/src/services/github.ts` | `core:crates/oxploy-infra/src/services/github.rs` | GitHub App install + token refresh state |
| 18 | `dokploy:packages/server/src/services/gitlab.ts` | `core:crates/oxploy-infra/src/services/gitlab.rs` | OAuth refresh (60 s buffer) |
| 19 | `dokploy:packages/server/src/services/libsql.ts` | `core:crates/oxploy-infra/src/databases/libsql.rs` | DB provisioning |
| 20 | `dokploy:packages/server/src/services/mariadb.ts` | `core:crates/oxploy-infra/src/databases/mariadb.rs` | DB provisioning |
| 21 | `dokploy:packages/server/src/services/mongo.ts` | `core:crates/oxploy-infra/src/databases/mongo.rs` | DB provisioning incl. replica sets |
| 22 | `dokploy:packages/server/src/services/mount.ts` | `core:crates/oxploy-infra/src/services/mount.rs` | File / volume / bind mount CRUD |
| 23 | `dokploy:packages/server/src/services/mysql.ts` | `core:crates/oxploy-infra/src/databases/mysql.rs` | DB provisioning |
| 24 | `dokploy:packages/server/src/services/notification.ts` | `core:crates/oxploy-notifications/src/lib.rs` | Channel CRUD + trigger dispatch |
| 25 | `dokploy:packages/server/src/services/patch-repo.ts` | `core:crates/oxploy-infra/src/services/patch_repo.rs` | Patch application against cloned repo |
| 26 | `dokploy:packages/server/src/services/patch.ts` | `core:crates/oxploy-infra/src/services/patch.rs` | Patch metadata CRUD |
| 27 | `dokploy:packages/server/src/services/permission.ts` | `core:crates/oxploy-auth/src/rbac.rs` | RBAC matrix; pure logic in `oxploy-domain::permissions` |
| 28 | `dokploy:packages/server/src/services/port.ts` | `core:crates/oxploy-infra/src/services/port.rs` | Published/target port CRUD |
| 29 | `dokploy:packages/server/src/services/postgres.ts` | `core:crates/oxploy-infra/src/databases/postgres.rs` | DB provisioning |
| 30 | `dokploy:packages/server/src/services/preview-deployment.ts` | `core:crates/oxploy-infra/src/services/preview_deployment.rs` | PR/MR preview lifecycle |
| 31 | `dokploy:packages/server/src/services/project.ts` | `core:crates/oxploy-infra/src/services/project.rs` | Project CRUD |
| 32 | `dokploy:packages/server/src/services/redirect.ts` | `core:crates/oxploy-infra/src/services/redirect.rs` | Redirect middleware CRUD |
| 33 | `dokploy:packages/server/src/services/redis.ts` | `core:crates/oxploy-infra/src/databases/redis.rs` | DB provisioning |
| 34 | `dokploy:packages/server/src/services/registry.ts` | `core:crates/oxploy-infra/src/services/registry.rs` | Docker registry credential CRUD |
| 35 | `dokploy:packages/server/src/services/rollbacks.ts` | `core:crates/oxploy-infra/src/services/rollbacks.rs` | Rollback snapshot + restore |
| 36 | `dokploy:packages/server/src/services/schedule.ts` | `core:crates/oxploy-infra/src/services/schedule.rs` | Cron schedule CRUD; execution in `oxploy-jobs::schedule` |
| 37 | `dokploy:packages/server/src/services/security.ts` | `core:crates/oxploy-infra/src/services/security.rs` | Per-app basic auth, IP allowlist via Traefik middleware |
| 38 | `dokploy:packages/server/src/services/server.ts` | `core:crates/oxploy-infra/src/services/server.rs` | Remote server CRUD; SSH connectivity in `oxploy-infra::ssh` |
| 39 | `dokploy:packages/server/src/services/settings.ts` | `core:crates/oxploy-infra/src/services/settings.rs` | Global settings KV |
| 40 | `dokploy:packages/server/src/services/ssh-key.ts` | `core:crates/oxploy-infra/src/services/ssh_key.rs` | SSH keypair generation (RSA-4096 / ed25519) + storage |
| 41 | `dokploy:packages/server/src/services/user.ts` | `core:crates/oxploy-infra/src/services/user.rs` | User CRUD; password hashing in `oxploy-auth::password` |
| 42 | `dokploy:packages/server/src/services/volume-backups.ts` | `core:crates/oxploy-infra/src/services/volume_backups.rs` | Volume snapshot config; execution in `oxploy-jobs::volume_backup` |
| † | `dokploy:packages/server/src/services/web-server-settings.ts` | `core:crates/oxploy-infra/src/services/web_server_settings.rs` | Traefik global settings (entry points, ACME email, HTTP/3) |
| † | `dokploy:packages/server/src/services/proprietary/` | `core:crates/oxploy-infra/src/services/proprietary/` (cfg-gated `feature = "cloud"`) | Cloud-tier features |

---

## 2. Routers (43)

One Axum `Router` per file, mounted at `/api/v1/{name}` in `oxploy-api::router::root`.

| # | Dokploy file | Rust target |
|---|---|---|
| 1 | `dokploy:apps/dokploy/server/api/routers/admin.ts` | `core:crates/oxploy-api/src/routers/admin.rs` |
| 2 | `dokploy:apps/dokploy/server/api/routers/ai.ts` | `core:crates/oxploy-api/src/routers/ai.rs` |
| 3 | `dokploy:apps/dokploy/server/api/routers/application.ts` | `core:crates/oxploy-api/src/routers/application.rs` |
| 4 | `dokploy:apps/dokploy/server/api/routers/backup.ts` | `core:crates/oxploy-api/src/routers/backup.rs` |
| 5 | `dokploy:apps/dokploy/server/api/routers/bitbucket.ts` | `core:crates/oxploy-api/src/routers/bitbucket.rs` |
| 6 | `dokploy:apps/dokploy/server/api/routers/certificate.ts` | `core:crates/oxploy-api/src/routers/certificate.rs` |
| 7 | `dokploy:apps/dokploy/server/api/routers/cluster.ts` | `core:crates/oxploy-api/src/routers/cluster.rs` |
| 8 | `dokploy:apps/dokploy/server/api/routers/compose.ts` | `core:crates/oxploy-api/src/routers/compose.rs` |
| 9 | `dokploy:apps/dokploy/server/api/routers/deployment.ts` | `core:crates/oxploy-api/src/routers/deployment.rs` |
| 10 | `dokploy:apps/dokploy/server/api/routers/destination.ts` | `core:crates/oxploy-api/src/routers/destination.rs` |
| 11 | `dokploy:apps/dokploy/server/api/routers/docker.ts` | `core:crates/oxploy-api/src/routers/docker.rs` |
| 12 | `dokploy:apps/dokploy/server/api/routers/domain.ts` | `core:crates/oxploy-api/src/routers/domain.rs` |
| 13 | `dokploy:apps/dokploy/server/api/routers/environment.ts` | `core:crates/oxploy-api/src/routers/environment.rs` |
| 14 | `dokploy:apps/dokploy/server/api/routers/git-provider.ts` | `core:crates/oxploy-api/src/routers/git_provider.rs` |
| 15 | `dokploy:apps/dokploy/server/api/routers/gitea.ts` | `core:crates/oxploy-api/src/routers/gitea.rs` |
| 16 | `dokploy:apps/dokploy/server/api/routers/github.ts` | `core:crates/oxploy-api/src/routers/github.rs` |
| 17 | `dokploy:apps/dokploy/server/api/routers/gitlab.ts` | `core:crates/oxploy-api/src/routers/gitlab.rs` |
| 18 | `dokploy:apps/dokploy/server/api/routers/libsql.ts` | `core:crates/oxploy-api/src/routers/libsql.rs` |
| 19 | `dokploy:apps/dokploy/server/api/routers/mariadb.ts` | `core:crates/oxploy-api/src/routers/mariadb.rs` |
| 20 | `dokploy:apps/dokploy/server/api/routers/mongo.ts` | `core:crates/oxploy-api/src/routers/mongo.rs` |
| 21 | `dokploy:apps/dokploy/server/api/routers/mount.ts` | `core:crates/oxploy-api/src/routers/mount.rs` |
| 22 | `dokploy:apps/dokploy/server/api/routers/mysql.ts` | `core:crates/oxploy-api/src/routers/mysql.rs` |
| 23 | `dokploy:apps/dokploy/server/api/routers/notification.ts` | `core:crates/oxploy-api/src/routers/notification.rs` |
| 24 | `dokploy:apps/dokploy/server/api/routers/organization.ts` | `core:crates/oxploy-api/src/routers/organization.rs` |
| 25 | `dokploy:apps/dokploy/server/api/routers/patch.ts` | `core:crates/oxploy-api/src/routers/patch.rs` |
| 26 | `dokploy:apps/dokploy/server/api/routers/port.ts` | `core:crates/oxploy-api/src/routers/port.rs` |
| 27 | `dokploy:apps/dokploy/server/api/routers/postgres.ts` | `core:crates/oxploy-api/src/routers/postgres.rs` |
| 28 | `dokploy:apps/dokploy/server/api/routers/preview-deployment.ts` | `core:crates/oxploy-api/src/routers/preview_deployment.rs` |
| 29 | `dokploy:apps/dokploy/server/api/routers/project.ts` | `core:crates/oxploy-api/src/routers/project.rs` |
| 30 | `dokploy:apps/dokploy/server/api/routers/redirects.ts` | `core:crates/oxploy-api/src/routers/redirects.rs` |
| 31 | `dokploy:apps/dokploy/server/api/routers/redis.ts` | `core:crates/oxploy-api/src/routers/redis.rs` |
| 32 | `dokploy:apps/dokploy/server/api/routers/registry.ts` | `core:crates/oxploy-api/src/routers/registry.rs` |
| 33 | `dokploy:apps/dokploy/server/api/routers/rollbacks.ts` | `core:crates/oxploy-api/src/routers/rollbacks.rs` |
| 34 | `dokploy:apps/dokploy/server/api/routers/schedule.ts` | `core:crates/oxploy-api/src/routers/schedule.rs` |
| 35 | `dokploy:apps/dokploy/server/api/routers/security.ts` | `core:crates/oxploy-api/src/routers/security.rs` |
| 36 | `dokploy:apps/dokploy/server/api/routers/server.ts` | `core:crates/oxploy-api/src/routers/server.rs` |
| 37 | `dokploy:apps/dokploy/server/api/routers/settings.ts` | `core:crates/oxploy-api/src/routers/settings.rs` |
| 38 | `dokploy:apps/dokploy/server/api/routers/ssh-key.ts` | `core:crates/oxploy-api/src/routers/ssh_key.rs` |
| 39 | `dokploy:apps/dokploy/server/api/routers/stripe.ts` | `core:crates/oxploy-api/src/routers/stripe.rs` (`cfg(feature = "cloud")`) |
| 40 | `dokploy:apps/dokploy/server/api/routers/swarm.ts` | `core:crates/oxploy-api/src/routers/swarm.rs` |
| 41 | `dokploy:apps/dokploy/server/api/routers/tag.ts` | `core:crates/oxploy-api/src/routers/tag.rs` |
| 42 | `dokploy:apps/dokploy/server/api/routers/user.ts` | `core:crates/oxploy-api/src/routers/user.rs` |
| 43 | `dokploy:apps/dokploy/server/api/routers/volume-backups.ts` | `core:crates/oxploy-api/src/routers/volume_backups.rs` |
| † | `dokploy:apps/dokploy/server/api/routers/proprietary/` | `core:crates/oxploy-api/src/routers/proprietary/` (`cfg(feature = "cloud")`) |

Authentication entry-points (`/api/v1/auth/*`: login, logout, register, password-reset, 2fa) live in `core:crates/oxploy-api/src/routers/auth.rs` — Dokploy handles these via `better-auth`'s embedded routes; in Oxploy they are explicit.

---

## 3. DB schemas (41)

Each becomes a SeaORM entity in `core:crates/oxploy-infra/src/db/entities/{name}.rs` with a corresponding migration in `core:migrations/`. PK is ULID; timestamps are `created_at: DateTimeWithTimeZone`, `updated_at: DateTimeWithTimeZone`.

| # | Dokploy file | Rust entity |
|---|---|---|
| 1 | `dokploy:packages/server/src/db/schema/account.ts` | `entities::account::Model` |
| 2 | `dokploy:packages/server/src/db/schema/ai.ts` | `entities::ai::Model` |
| 3 | `dokploy:packages/server/src/db/schema/application.ts` | `entities::application::Model` |
| 4 | `dokploy:packages/server/src/db/schema/audit-log.ts` | `entities::audit_log::Model` |
| 5 | `dokploy:packages/server/src/db/schema/backups.ts` | `entities::backup::Model` |
| 6 | `dokploy:packages/server/src/db/schema/bitbucket.ts` | `entities::bitbucket::Model` |
| 7 | `dokploy:packages/server/src/db/schema/certificate.ts` | `entities::certificate::Model` |
| 8 | `dokploy:packages/server/src/db/schema/compose.ts` | `entities::compose::Model` |
| 9 | `dokploy:packages/server/src/db/schema/deployment.ts` | `entities::deployment::Model` (polymorphic FK to app/compose/preview/server/schedule/backup) |
| 10 | `dokploy:packages/server/src/db/schema/destination.ts` | `entities::destination::Model` |
| 11 | `dokploy:packages/server/src/db/schema/domain.ts` | `entities::domain::Model` |
| 12 | `dokploy:packages/server/src/db/schema/environment.ts` | `entities::environment::Model` |
| 13 | `dokploy:packages/server/src/db/schema/git-provider.ts` | `entities::git_provider::Model` |
| 14 | `dokploy:packages/server/src/db/schema/gitea.ts` | `entities::gitea::Model` |
| 15 | `dokploy:packages/server/src/db/schema/github.ts` | `entities::github::Model` |
| 16 | `dokploy:packages/server/src/db/schema/gitlab.ts` | `entities::gitlab::Model` |
| 17 | `dokploy:packages/server/src/db/schema/libsql.ts` | `entities::libsql::Model` |
| 18 | `dokploy:packages/server/src/db/schema/mariadb.ts` | `entities::mariadb::Model` |
| 19 | `dokploy:packages/server/src/db/schema/mongo.ts` | `entities::mongo::Model` |
| 20 | `dokploy:packages/server/src/db/schema/mount.ts` | `entities::mount::Model` |
| 21 | `dokploy:packages/server/src/db/schema/mysql.ts` | `entities::mysql::Model` |
| 22 | `dokploy:packages/server/src/db/schema/notification.ts` | `entities::notification::Model` |
| 23 | `dokploy:packages/server/src/db/schema/patch.ts` | `entities::patch::Model` |
| 24 | `dokploy:packages/server/src/db/schema/port.ts` | `entities::port::Model` |
| 25 | `dokploy:packages/server/src/db/schema/postgres.ts` | `entities::postgres::Model` |
| 26 | `dokploy:packages/server/src/db/schema/preview-deployments.ts` | `entities::preview_deployment::Model` |
| 27 | `dokploy:packages/server/src/db/schema/project.ts` | `entities::project::Model` |
| 28 | `dokploy:packages/server/src/db/schema/redirects.ts` | `entities::redirect::Model` |
| 29 | `dokploy:packages/server/src/db/schema/redis.ts` | `entities::redis::Model` |
| 30 | `dokploy:packages/server/src/db/schema/registry.ts` | `entities::registry::Model` |
| 31 | `dokploy:packages/server/src/db/schema/rollbacks.ts` | `entities::rollback::Model` |
| 32 | `dokploy:packages/server/src/db/schema/schedule.ts` | `entities::schedule::Model` |
| 33 | `dokploy:packages/server/src/db/schema/security.ts` | `entities::security::Model` |
| 34 | `dokploy:packages/server/src/db/schema/server.ts` | `entities::server::Model` |
| 35 | `dokploy:packages/server/src/db/schema/session.ts` | `entities::session::Model` |
| 36 | `dokploy:packages/server/src/db/schema/ssh-key.ts` | `entities::ssh_key::Model` |
| 37 | `dokploy:packages/server/src/db/schema/sso.ts` | `entities::sso::Model` |
| 38 | `dokploy:packages/server/src/db/schema/tag.ts` | `entities::tag::Model` |
| 39 | `dokploy:packages/server/src/db/schema/user.ts` | `entities::user::Model` |
| 40 | `dokploy:packages/server/src/db/schema/volume-backups.ts` | `entities::volume_backup::Model` |
| 41 | `dokploy:packages/server/src/db/schema/web-server-settings.ts` | `entities::web_server_settings::Model` |
| † | `dokploy:packages/server/src/db/schema/{index,dbml,shared,utils}.ts` | Aggregator/utility files. Their analogue is `core:crates/oxploy-infra/src/db/entities/mod.rs` and `core:crates/oxploy-infra/src/db/shared.rs` |

`organization` is in `better-auth`'s schema, not Dokploy's `db/schema/`. We add it as `entities::organization::Model` plus `entities::organization_member::Model`.

---

## 4. Builders (10)

`core:crates/oxploy-infra/src/build/` with one module per dispatch arm. Variant of `oxploy-domain::build_type::BuildType`.

| # | Dokploy file | Rust target | BuildType variant |
|---|---|---|---|
| 1 | `dokploy:packages/server/src/utils/builders/nixpacks.ts` | `build/nixpacks.rs` | `Nixpacks` |
| 2 | `dokploy:packages/server/src/utils/builders/railpack.ts` | `build/railpack.rs` | `Railpack` |
| 3 | `dokploy:packages/server/src/utils/builders/docker-file.ts` | `build/dockerfile.rs` | `Dockerfile` |
| 4 | `dokploy:packages/server/src/utils/builders/heroku.ts` | `build/heroku.rs` | `Buildpacks(Heroku)` |
| 5 | `dokploy:packages/server/src/utils/builders/paketo.ts` | `build/paketo.rs` | `Buildpacks(Paketo)` |
| 6 | `dokploy:packages/server/src/utils/builders/static.ts` | `build/static_site.rs` | `Static` |
| 7 | `dokploy:packages/server/src/utils/builders/compose.ts` | `build/compose.rs` | (compose path, no `BuildType`) |
| 8 | `dokploy:packages/server/src/utils/builders/drop.ts` | `build/drop.rs` | (zip-upload path) |
| 9 | `dokploy:packages/server/src/utils/builders/utils.ts` | `build/util.rs` | secrets-hash, env hashing, build args |
| 10 | `dokploy:packages/server/src/utils/builders/index.ts` | `build/dispatch.rs` | `match BuildType { ... }` enum dispatch |

---

## 5. Database adapters (7)

`core:crates/oxploy-infra/src/databases/`. Each generates container spec, backup/restore commands, and connection-string templates.

| # | Dokploy file | Rust target |
|---|---|---|
| 1 | `dokploy:packages/server/src/utils/databases/postgres.ts` | `databases/postgres.rs` |
| 2 | `dokploy:packages/server/src/utils/databases/mysql.ts` | `databases/mysql.rs` |
| 3 | `dokploy:packages/server/src/utils/databases/mariadb.ts` | `databases/mariadb.rs` |
| 4 | `dokploy:packages/server/src/utils/databases/mongo.ts` | `databases/mongo.rs` |
| 5 | `dokploy:packages/server/src/utils/databases/redis.ts` | `databases/redis.rs` |
| 6 | `dokploy:packages/server/src/utils/databases/libsql.ts` | `databases/libsql.rs` |
| 7 | `dokploy:packages/server/src/utils/databases/rebuild.ts` | `databases/rebuild.rs` |

---

## 6. Git providers (7)

`core:crates/oxploy-providers/src/`. Uniform `GitProvider` trait + `enum GitProviderKind` for dispatch.

| # | Dokploy file | Rust target |
|---|---|---|
| 1 | `dokploy:packages/server/src/utils/providers/github.ts` | `providers/github.rs` (octocrab; OAuth + GitHub Apps) |
| 2 | `dokploy:packages/server/src/utils/providers/gitlab.ts` | `providers/gitlab.rs` (reqwest; OAuth refresh) |
| 3 | `dokploy:packages/server/src/utils/providers/gitea.ts` | `providers/gitea.rs` (reqwest; OAuth refresh) |
| 4 | `dokploy:packages/server/src/utils/providers/bitbucket.ts` | `providers/bitbucket.rs` (reqwest; app password) |
| 5 | `dokploy:packages/server/src/utils/providers/git.ts` | `providers/git_raw.rs` (git2 over HTTPS+SSH) |
| 6 | `dokploy:packages/server/src/utils/providers/raw.ts` | `providers/raw_compose.rs` (paste-or-URL compose) |
| 7 | `dokploy:packages/server/src/utils/providers/docker.ts` | `providers/docker_registry.rs` (Docker Hub / GHCR / ECR / etc.) |

---

## 7. Traefik utilities (8)

`core:crates/oxploy-traefik/src/`.

| # | Dokploy file | Rust target |
|---|---|---|
| 1 | `dokploy:packages/server/src/utils/traefik/application.ts` | `application.rs` (per-app dynamic config builder) |
| 2 | `dokploy:packages/server/src/utils/traefik/domain.ts` | `domain.rs` (host rule format, Host(\`x\`) / PathPrefix(\`y\`)) |
| 3 | `dokploy:packages/server/src/utils/traefik/file-types.ts` | `types.rs` (TraefikDynamic, Router, Service, Middleware, TLSConfig, Entrypoint) |
| 4 | `dokploy:packages/server/src/utils/traefik/middleware.ts` | `middleware.rs` (basicAuth, ipAllowList, rateLimit, etc.) |
| 5 | `dokploy:packages/server/src/utils/traefik/redirect.ts` | `redirect.rs` (redirectRegex / redirectScheme presets) |
| 6 | `dokploy:packages/server/src/utils/traefik/security.ts` | `security.rs` (forwardAuth, headers middleware) |
| 7 | `dokploy:packages/server/src/utils/traefik/types.ts` | (merged into `types.rs`) |
| 8 | `dokploy:packages/server/src/utils/traefik/web-server.ts` | `web_server.rs` (traefik.yml main config + entrypoints) |

Plus `core:crates/oxploy-traefik/src/writer.rs` — atomic file writer (`tempfile::NamedTempFile::persist`) for hot-reload-safe updates.

---

## 8. Docker utilities (11)

`core:crates/oxploy-infra/src/docker/`.

| Dokploy file | Rust target |
|---|---|
| `dokploy:packages/server/src/utils/docker/utils.ts` | `docker/util.rs` |
| `dokploy:packages/server/src/utils/docker/types.ts` | (merged into `oxploy-domain::swarm`) |
| `dokploy:packages/server/src/utils/docker/domain.ts` | `docker/domain.rs` |
| `dokploy:packages/server/src/utils/docker/collision.ts` | `docker/collision.rs` (validUniqueServerAppName) |
| `dokploy:packages/server/src/utils/docker/collision/` | `docker/collision/` submodule |
| `dokploy:packages/server/src/utils/docker/compose.ts` | `oxploy-domain::compose::root` |
| `dokploy:packages/server/src/utils/docker/compose/configs.ts` | `oxploy-domain::compose::configs` |
| `dokploy:packages/server/src/utils/docker/compose/network.ts` | `oxploy-domain::compose::network` |
| `dokploy:packages/server/src/utils/docker/compose/root-network.ts` | `oxploy-domain::compose::root_network` |
| `dokploy:packages/server/src/utils/docker/compose/secrets.ts` | `oxploy-domain::compose::secrets` |
| `dokploy:packages/server/src/utils/docker/compose/service.ts` | `oxploy-domain::compose::service` |
| `dokploy:packages/server/src/utils/docker/compose/volume.ts` | `oxploy-domain::compose::volume` |

---

## 9. Compose subsystem & collision detection

The compose subsystem is large enough that it warrants its own module tree under `core:crates/oxploy-domain/src/compose/`:

```
oxploy-domain/src/compose/
  mod.rs            # pub use re-exports
  root.rs           # Compose top-level (services, volumes, networks, secrets, configs, version)
  service.rs        # Service { image, build, command, depends_on, volumes_from, links, container_name, ... }
  volume.rs         # named vs bind vs subdirectory volumes
  network.rs        # network refs (per-service)
  root_network.rs   # top-level networks dict
  secrets.rs        # top-level secrets + per-service refs
  configs.rs        # top-level configs + per-service refs
  randomize.rs      # suffix logic + dokploy-network exception
  validation.rs     # depends_on cycles, container_name uniqueness, label format
```

The TS implementations in `dokploy:packages/server/src/utils/docker/compose/` and tests in `dokploy:apps/dokploy/__test__/compose/` map module-for-module; see `test-parity-matrix.md` for the test mapping.

`docker/collision.ts` becomes `core:crates/oxploy-infra/src/docker/collision.rs` with a single function `validate_unique_server_app_name(server_id, app_name) -> Result<(), CollisionError>`.

---

## 10. WebSocket endpoints (6)

`core:crates/oxploy-api/src/ws/`.

| # | Dokploy file | Rust target | Endpoint | Direction |
|---|---|---|---|---|
| 1 | `dokploy:apps/dokploy/server/wss/terminal.ts` | `ws/terminal.rs` | `/ws/terminal` | bidirectional (PTY via russh) |
| 2 | `dokploy:apps/dokploy/server/wss/docker-container-logs.ts` | `ws/container_logs.rs` | `/ws/docker-container-logs` | server→client |
| 3 | `dokploy:apps/dokploy/server/wss/docker-container-terminal.ts` | `ws/container_terminal.rs` | `/ws/docker-container-terminal` | bidirectional (bollard exec) |
| 4 | `dokploy:apps/dokploy/server/wss/listen-deployment.ts` | `ws/deployment.rs` | `/ws/listen-deployment` | server→client (tail log file) |
| 5 | `dokploy:apps/dokploy/server/wss/docker-stats.ts` | `ws/docker_stats.rs` | `/ws/listen-docker-stats-monitoring` | server→client |
| 6 | `dokploy:apps/dokploy/server/wss/drawer-logs.ts` | `ws/drawer_logs.rs` | `/ws/drawer-logs` | server→client |
| †| `dokploy:apps/dokploy/server/wss/utils.ts` | `ws/util.rs` | shared helpers (`read_valid_directory`, frame helpers) | — |
| † | `dokploy:packages/server/src/wss/utils.ts` | (merged into `ws/util.rs`) | — | — |

Auth subprotocol negotiation: `core:crates/oxploy-api/src/ws/auth.rs`. All 6 endpoints accept either a session cookie or `Sec-WebSocket-Protocol: bearer.{api_key}`. Keep-alive ping every 45 s.

---

## 11. Queue jobs

`core:crates/oxploy-jobs/src/`. apalis Postgres backend.

| Dokploy file | Rust target |
|---|---|
| `dokploy:apps/dokploy/server/queues/deployments-queue.ts` | `jobs/deploy.rs` (worker) |
| `dokploy:apps/dokploy/server/queues/queue-types.ts` | `jobs/types.rs` (`enum DeployJob { Application{deploy/redeploy}, Compose{deploy/redeploy}, ApplicationPreview{deploy/redeploy} }`) |
| `dokploy:apps/dokploy/server/queues/queueSetup.ts` | `jobs/setup.rs` (worker pool config) |
| `dokploy:apps/dokploy/server/queues/redis-connection.ts` | (deleted — Postgres-backed) |

Plus jobs that have no Dokploy file because they live in separate apps in Dokploy — see Section 13.

Per-server serialization: `core:crates/oxploy-jobs/src/layer/advisory_lock.rs` is a `tower::Layer` that wraps deploy-related jobs. It calls `pg_try_advisory_xact_lock(hashtext(server_id))`; on contention the job is requeued with exponential backoff (250 ms, 500 ms, 1 s, … capped at 30 s).

---

## 12. CLI scripts

`core:crates/oxploy-cli/src/main.rs` with clap subcommands.

| Dokploy file | Rust subcommand |
|---|---|
| `dokploy:apps/dokploy/setup.ts` | `oxploy setup` (one-shot init: Postgres, Swarm, networks, Traefik) |
| `dokploy:apps/dokploy/reset-password.ts` | `oxploy reset-password [--user EMAIL]` |
| `dokploy:apps/dokploy/reset-2fa.ts` | `oxploy reset-2fa --user EMAIL` |
| `dokploy:apps/dokploy/migration.ts` | `oxploy migrate {up,down,fresh,generate NAME}` |
| `dokploy:apps/dokploy/wait-for-postgres.ts` | `oxploy wait-for-db [--timeout SECS]` |

Plus new subcommands without a Dokploy analogue:
- `oxploy serve` — long-running mode (default).
- `oxploy openapi [--out PATH]` — emit `openapi.json` from `utoipa`.
- `oxploy doctor` — runtime diagnostics (`docker info`, Traefik dir writable, DB reachable).

---

## 13. Auxiliary apps

Dokploy splits these out as separate processes; Oxploy folds them into the single `oxploy-cli` binary.

| Dokploy app | Replacement in Oxploy |
|---|---|
| `dokploy:apps/api/` (Hono on Inngest) | Routes folded into `core:crates/oxploy-api/src/routers/` (CLI/integration endpoints become `oxploy-api::routers::cli`) |
| `dokploy:apps/schedules/` (separate scheduler) | `core:crates/oxploy-jobs/src/schedule.rs` worker + tokio-cron-scheduler trigger |
| `dokploy:apps/monitoring/` (Go service writing JSON / SQLite) | `core:crates/oxploy-monitoring/` worker writing JSON (free tier) or Postgres (paid tier) |
| `dokploy:packages/server/src/index.ts` | `core:crates/oxploy-infra/src/lib.rs` (re-exports) |
| `dokploy:packages/server/src/setup/` | `core:crates/oxploy-infra/src/setup/` (server provisioning sequence) |
| `dokploy:packages/server/src/utils/access-log/` | `core:crates/oxploy-infra/src/access_log/` |
| `dokploy:packages/server/src/utils/cluster/` | `core:crates/oxploy-infra/src/cluster/` |
| `dokploy:packages/server/src/utils/crons/` | `core:crates/oxploy-jobs/src/cleanup.rs` |
| `dokploy:packages/server/src/utils/notifications/` | (merged into `core:crates/oxploy-notifications/`) |
| `dokploy:packages/server/src/utils/process/` | `core:crates/oxploy-infra/src/process/` (`tokio::process::Command` wrapper with stream capture) |
| `dokploy:packages/server/src/utils/restore/` | `core:crates/oxploy-jobs/src/restore.rs` |
| `dokploy:packages/server/src/utils/schedules/` | (merged into `oxploy-jobs::schedule`) |
| `dokploy:packages/server/src/utils/servers/` | `core:crates/oxploy-infra/src/ssh/` (russh client + provisioning scripts) |
| `dokploy:packages/server/src/utils/startup/` | `core:crates/oxploy-cli/src/startup.rs` |
| `dokploy:packages/server/src/utils/tracking/` | (telemetry — opt-out via `OXPLOY_TELEMETRY=0`) |
| `dokploy:packages/server/src/utils/volume-backups/` | (merged into `oxploy-jobs::volume_backup`) |
| `dokploy:packages/server/src/utils/watch-paths/` | `core:crates/oxploy-infra/src/watch_paths.rs` (glob/regex matcher for webhook deploy gating) |
| `dokploy:packages/server/src/utils/git-branch-validation.ts` | `core:crates/oxploy-domain/src/git_branch.rs` |
| `dokploy:packages/server/src/utils/gpu-setup.ts` | `core:crates/oxploy-infra/src/setup/gpu.rs` |
| `dokploy:packages/server/src/auth/` | `core:crates/oxploy-auth/` |
| `dokploy:packages/server/src/constants/` | `core:crates/oxploy-domain/src/constants.rs` |
| `dokploy:packages/server/src/emails/` | `core:crates/oxploy-notifications/src/email_templates/` (minijinja) |
| `dokploy:packages/server/src/lib/` | (split per concern across crates) |
| `dokploy:packages/server/src/templates/` | `core:crates/oxploy-templates/` |
| `dokploy:packages/server/src/types/` | (merged into `oxploy-domain`) |
| `dokploy:packages/server/src/verification/` | `core:crates/oxploy-auth/src/verification.rs` |

---

## Admin (Svelte SPA) layout

The `admin/` directory after implementation will mirror the Dokploy Next.js pages tree under `core:crates/oxploy-api`'s OpenAPI surface, but using svelte-spa-router routes instead.

| Dokploy page | Admin SPA route |
|---|---|
| `dokploy:apps/dokploy/pages/index.tsx` | `admin:src/pages/Dashboard.svelte` (`/`) |
| `dokploy:apps/dokploy/pages/projects/...` | `admin:src/pages/projects/*` (`/projects/:id`) |
| `dokploy:apps/dokploy/pages/applications/...` | `admin:src/pages/applications/*` |
| `dokploy:apps/dokploy/pages/compose/...` | `admin:src/pages/compose/*` |
| `dokploy:apps/dokploy/pages/databases/...` | `admin:src/pages/databases/*` |
| `dokploy:apps/dokploy/pages/servers/...` | `admin:src/pages/servers/*` |
| `dokploy:apps/dokploy/pages/settings/...` | `admin:src/pages/settings/*` |
| `dokploy:apps/dokploy/pages/login.tsx` | `admin:src/pages/auth/Login.svelte` |
| `dokploy:apps/dokploy/pages/register.tsx` | `admin:src/pages/auth/Register.svelte` |
| `dokploy:apps/dokploy/pages/2fa.tsx` | `admin:src/pages/auth/TwoFactor.svelte` |

Stack reused from `~/os/vibekit`: shadcn-svelte component layout, oxlint/oxfmt config, Tailwind v4 entry. Data fetched via TanStack Query factories under `admin:src/lib/queries/`. Forms via TanStack Form + zod under `admin:src/lib/components/forms/`. Tables via TanStack Table under `admin:src/lib/components/tables/`.

---

## Counts (verifiable)

```bash
# Run from repo root to verify each section is complete
find dokploy/packages/server/src/services       -maxdepth 1 -name '*.ts' | grep -v proprietary | wc -l   # 42 + dirs
find dokploy/apps/dokploy/server/api/routers    -maxdepth 1 -name '*.ts' | wc -l                         # 43
find dokploy/packages/server/src/db/schema      -maxdepth 1 -name '*.ts' | grep -vE '(index|dbml|shared|utils)\.ts' | wc -l  # 41
find dokploy/packages/server/src/utils/builders -maxdepth 1 -name '*.ts' | wc -l                         # 10
find dokploy/packages/server/src/utils/databases -maxdepth 1 -name '*.ts' | wc -l                        # 7
find dokploy/packages/server/src/utils/providers -maxdepth 1 -name '*.ts' | wc -l                        # 7
find dokploy/packages/server/src/utils/traefik   -maxdepth 1 -name '*.ts' | wc -l                        # 8
find dokploy/apps/dokploy/server/wss             -maxdepth 1 -name '*.ts' | wc -l                        # 7 (6 endpoints + utils)
find dokploy/apps/dokploy/__test__               -name '*.test.ts' | wc -l                               # 48
```
