# Complete Feature & Architecture Reference
**Purpose:** 1:1 feature inventory for the Rust reimplementation. Every section cites the originating Dokploy file (vendored at `/Users/hmziq/ps/oxploy/dokploy/`) and the planned Rust target. Cross-references: `parity-matrix.md`, `architecture.md`, `stack-decisions.md`, `rust-conventions.md`.

---

## 1. Deployment & Build System

### 1.1 Build Types
*Dokploy:* `dokploy/packages/server/src/utils/builders/`. *Rust:* `oxploy-domain::build_type::BuildType` + `oxploy-infra::build::*` (see `parity-matrix.md` § 4).

| Build Type | Description | Key Details |
|-----------|-------------|-------------|
| **Nixpacks** | Auto-detect language, generate Docker image | Custom build commands via env vars, no Dockerfile needed |
| **Railpack** | Node.js, Python, Go, PHP, static, custom shell | Version selection, custom railup command, secrets hash for cache invalidation |
| **Dockerfile** | User-provided Dockerfile | Build args, multi-stage selection, BuildKit secrets, context folder |
| **Buildpacks** | Heroku/Paketo buildpacks | Legacy support, custom Heroku buildpack version |
| **Static** | NGINX-based static sites | SPA mode, custom nginx config |

### 1.2 Build Orchestration

```
Build Flow:
  Clone repo → Select builder → Generate build command → Execute build → Push image → Deploy service
```

- **Builder dispatch:** `match BuildType { ... }` enum dispatch in `oxploy-infra::build::dispatch`. Monomorphized; no vtable.
- **Registry push:** if `registry_id` set, push after build via bollard `image::push_image`.
- **Log streaming:** create log file → tokio `BufReader::lines` → `broadcast::channel` → axum WebSocket → browser.
- **Log file path:** `/etc/dokploy/logs/{appName}/{appName}-{timestamp}.log`.

### 1.3 Build Command Generation

Rust enum dispatch replaces Dokploy's TS switch-case:

```rust
match ctx.build_type {
    BuildType::Nixpacks            => NixpacksBuilder.execute(ctx, log).await,
    BuildType::Railpack            => RailpackBuilder.execute(ctx, log).await,
    BuildType::Dockerfile          => DockerfileBuilder.execute(ctx, log).await,
    BuildType::Buildpacks(Heroku)  => HerokuBuilder.execute(ctx, log).await,
    BuildType::Buildpacks(Paketo)  => PaketoBuilder.execute(ctx, log).await,
    BuildType::Static              => StaticBuilder.execute(ctx, log).await,
}
```

### 1.4 Build Arguments & Secrets

- Build-time args passed securely; production and preview keep separate sets.
- Docker BuildKit secrets via `--secret type=env,id={key}` (bollard `BuildImageOptions::buildargs` for non-secret args; secrets streamed via `Body::from`).
- Secrets hashing for cache invalidation: `sha2::Sha256::digest(sorted_env_pairs)`. `oxploy-infra::build::util::secrets_hash`.

### 1.5 Build Servers

- Build phase separable from deployment phase.
- Build server: clone repo → build image → push to registry.
- Deploy server: pull image → run container.
- Separate registries supported for builds vs rollbacks.

### 1.6 Multi-Architecture Support

- `linux/amd64` and `linux/arm64`.
- `uname -m` detection during server provisioning (`oxploy-infra::ssh::provision`).
- ARM and x86 servers may coexist in one Swarm cluster.

### 1.7 Docker Build Stage Selection

- `--target` flag for multi-stage Dockerfiles. bollard `BuildImageOptions::target`.

### 1.8 Create Environment File

- For Dockerfile builds, optionally write `.env` to the build context.

---

## 2. Deployment Features

### 2.1 Application Deployment
*Dokploy:* `services/application.ts`. *Rust:* `oxploy-infra::services::application` + `oxploy-jobs::deploy`.

- Deploy any app (web, API, static) via REST or admin SPA.
- Each app in its own container with its own build/runtime settings.
- Status flow: `idle → running → done | error`.

### 2.2 Zero-Downtime Deployments

`oxploy-domain::swarm::UpdateConfig` constructed with these defaults:

```rust
UpdateConfig {
    parallelism: 1,
    order: UpdateOrder::StartFirst,    // new tasks start before old stop
    delay: Duration::from_secs(0),
    failure_action: FailureAction::Pause,
    monitor: Duration::from_secs(5),
    max_failure_ratio: 0.0,
}
```

### 2.3 Rollbacks

- Automatic via Swarm health checks; manual via `POST /api/v1/rollback/{id}/restore`.
- Full context snapshot stored, not just image tag.
- Rollback row stores: image tag + full application state (env, ports, mounts, traefik config snapshot).
- Separate rollback registry supported.

### 2.4 Health Check Configuration

`oxploy-domain::swarm::HealthCheckSpec` mirrored from bollard:

```rust
HealthCheckSpec {
    test: vec!["CMD-SHELL".into(), "curl -f http://localhost:3000/health".into()],
    interval: Duration::from_secs(10),
    timeout: Duration::from_secs(10),
    start_period: Duration::from_secs(10),
    retries: 3,
}
```

### 2.5 Restart Policy

`oxploy-domain::swarm::RestartPolicy` with conditions: `None`, `OnFailure`, `Any`. Per-policy delay, max attempts, counting window.

### 2.6 Stop Grace Period

Time to wait before forcefully killing a container during stop/restart. `ContainerSpec::stop_grace_period`.

### 2.7 Preview Deployments

- Auto-spin for opened/synchronize/reopened PR/MR.
- Isolated domain per preview (wildcard or `traefik.me` generation).
- GitHub: PR comment updated with status table via octocrab.
- Security: verify author has write access (octocrab `repos::list_collaborators`).
- Auto-cleanup on PR close.
- Soft cap on active previews per app.
- Preview-specific build args, secrets, labels, resource limits.
- `OXPLOY_DEPLOY_URL` env var auto-set inside the preview container.

### 2.8 Deployment Queue Management

- **apalis with Postgres backend** — replaces BullMQ + Redis.
- One deployment per server enforced via `pg_try_advisory_xact_lock(hashtext(server_id))` in `oxploy-jobs::layer::AdvisoryLockLayer`.
- Job kinds (from `dokploy/apps/dokploy/server/queues/queue-types.ts`):
  ```rust
  pub enum DeployJob {
      Application { application_id: ApplicationId, kind: DeployKind, title_log: String, description_log: String, server_id: Option<ServerId> },
      Compose     { compose_id: ComposeId,         kind: DeployKind, title_log: String, description_log: String, server_id: Option<ServerId> },
      ApplicationPreview { application_id: ApplicationId, preview_deployment_id: PreviewDeploymentId, kind: DeployKind, title_log: String, description_log: String, server_id: Option<ServerId> },
  }
  pub enum DeployKind { Deploy, Redeploy }
  ```
- Queue cleanup on service deletion.

### 2.9 Kill Deployment Process

- Force stop via `kill -TERM` against the recorded PID; row transitions to `error`.

### 2.10 Run Command

- Execute ad-hoc commands inside a container (migrations, maintenance) via `bollard::exec::create_exec` + `start_exec`.

### 2.11 Container Collision Detection

- Auto-detect Docker container name collisions.
- App prefix added to all service names.
- Validation in `oxploy-infra::docker::collision::validate_unique_server_app_name(server_id, app_name)` (parity with `dokploy/packages/server/src/utils/docker/collision.ts`).

### 2.12 Docker Safe Exec

- Wait for Docker to be idle before executing. Polled via `info()` until `containers_paused == 0` and there is no in-flight build operation we initiated.

### 2.13 Docker Cleanup Operations

- Automated cleanup: containers, images, volumes, builders, system pruning.
- Cron-scheduled (`oxploy-jobs::cleanup`).
- Cleans app caches, preview environments, compose stacks.
- Configurable retention policies per resource kind.

---

## 3. Swarm & Cluster Features

### 3.1 Service Modes

| Mode | Description |
|------|-------------|
| **Replicated** | Specified replica count |
| **Global** | One instance per node |

`oxploy-domain::swarm::ServiceMode { Replicated(u64), Global }`.

### 3.2 Endpoint Spec

- **VIP:** Virtual IP load balancing (default).
- **DNSRR:** DNS round-robin.

### 3.3 Placement

- Constraints: `node.role==manager`, `node.labels.zone==us-east`.
- Preferences: spread descriptor for even distribution.
- Max replicas per node.
- Platform constraints: architecture + OS.

### 3.4 Swarm Labels

- Custom key-value labels for organization and filtering.

### 3.5 Multi-Node & Horizontal Scaling

- Docker Swarm for multi-server.
- Add worker/manager nodes via `oxploy-infra::cluster::join`.
- Distribute containers across nodes.

### 3.6 Cluster Management

- Worker and manager nodes.
- External registry configuration.
- Add nodes to cluster.
- Scale horizontally (replicas) or vertically (resources).

---

## 4. Application & Service Management

### 4.1 General Operations

- Create, update, stop, delete applications and compose projects.
- Edit source repo, build settings, environment variables.

### 4.2 Environment Variables
*Dokploy:* `services/environment.ts` + `__test__/env/*`. *Rust:* pure resolver in `oxploy-domain::env_resolver`.

```
Resolution Hierarchy: Project.env → Environment.env → Service.env

References:
  ${{project.DATABASE_URL}}     → Project-level variable
  ${{environment.REDIS_HOST}}   → Environment-level variable
  ${{PORT}}                     → Service self-reference

Resolution: regex replace per-scope; cycles caught with EnvResolverError::Cycle
Preview: previewEnv + previewBuildArgs + OXPLOY_DEPLOY_URL
```

### 4.3 Monitoring & Metrics
*Dokploy:* `apps/monitoring/` (Go service). *Rust:* `oxploy-monitoring`.

**Free Tier (rotating JSON files):**
```
/etc/dokploy/monitoring/{appName}/
├── cpu.json       # [{value, time}] - 288 data points
├── memory.json
├── block.json
├── network.json
└── disk.json
```
- Retention: 288 points (~6 min at 1.3 s polling).
- Rotation: `Vec::remove(0)` when exceeding limit (`oxploy-monitoring::rotate`).

**Paid Tier (Postgres + sysinfo):**
```sql
server_metrics:    timestamp, cpu, mem_used, disk_used, network_in/out, cpu_model, os, distro
container_metrics: id, timestamp, container_id, container_name, metrics_json
```
- Same Postgres database; partitioned by week.
- Configurable retention.
- `bollard::container::stats` stream feeds the collector.
- System stats via `sysinfo` crate.

**Alert Thresholds:**
- CPU and memory percentage thresholds (`0` = disabled).
- Check after every metrics save.
- Send alert via configured notification providers (`oxploy-notifications`).

### 4.4 Logs Viewer

- Real-time log viewer per service.
- bollard `container::logs` with `follow=true`, `timestamps=true`, configurable `tail`.
- WebSocket streaming via `/ws/docker-container-logs` (`api-reference.md` § 5).

### 4.5 Deployments History

- Last 10 deployments per app/compose.
- Cancel queued deployments.
- Trigger via webhooks (`/api/v1/webhooks/{provider}`).
- Types: application, schedule, volume backup, server deployment.

### 4.6 Domain Management

- Generated `traefik.me` domains or custom domains.
- Route types: Host, PathPrefix, combined.
- HTTPS via Let's Encrypt (Traefik ACME) or custom certs.
- Security headers, redirects.

**`traefik.me` generation (Rust):**
```rust
let hash      = hex::encode(rand::random::<[u8; 3]>());        // 6 hex chars
let slug_ip   = server_ip.replace('.', "-");
let truncated = &project_name[..project_name.len().min(40)];
let domain    = format!("{truncated}-{hash}-{slug_ip}.traefik.me");
```

### 4.7 Internal Path Configuration

- Specify internal path the app expects (default `/`).

### 4.8 Strip Path Option

- Remove external path from requests before forwarding (Traefik `stripPrefix` middleware).

### 4.9 Redirect Presets

- "Redirect to www" / "Redirect to non-www".

### 4.10 Custom Certificate Resolver

- Configure custom certificate resolvers for HTTPS domains (`oxploy-traefik::types::CertResolver`).

### 4.11 Ports Management

- Published port, published port mode, target port.
- Protocol: TCP/UDP.
- Port modes: `ingress` (load balanced) vs `host` (direct).

### 4.12 Volume Management

- Bind mounts: `../files/` folder.
- Named volumes: integrate with volume backups.
- Persistent storage per service.

### 4.13 File Mounts

- Inject config files directly into containers.
- Mount file content without creating volumes.
- Useful for configs, scripts, certificates.

### 4.14 Service Duplication

- Duplicate apps, compose services, databases within projects.
- Quick clone with modified settings.

### 4.15 Container Arguments Override

- Override entrypoints and arguments at runtime.
- `command` field in the compose schema.

### 4.16 WebSocket Streaming
*Dokploy:* `apps/dokploy/server/wss/`. *Rust:* `oxploy-api::ws::*`.

| Endpoint | Purpose | Bidirectional |
|----------|---------|---------------|
| `/ws/terminal` | SSH terminal (russh) | Yes |
| `/ws/docker-container-logs` | Container logs | No |
| `/ws/docker-container-terminal` | Container shell (exec) | Yes |
| `/ws/listen-deployment` | Build logs (tail) | No |
| `/ws/listen-docker-stats-monitoring` | Metrics (bollard stats) | No |
| `/ws/drawer-logs` | Multiplexed drawer view | No |

**Auth:** session cookie *or* `Sec-WebSocket-Protocol: bearer.{api_key}`.
**Keep-alive:** ping every 45 s.

See `api-reference.md` § 5 for frame formats.

### 4.17 Basic Auth Security

- Username/password basic auth per application via Traefik `basicAuth` middleware. Hashed via argon2id, then htpasswd-style stored in the dynamic file.

### 4.18 Redis Management

- Clean Redis cache, reload Redis configuration from UI.

### 4.19 Server Reload

- Reload the Oxploy server without restarting the container (`SIGHUP` triggers a config reread; long-lived workers continue).

### 4.20 Keyboard Shortcuts

- `Alt+R`: refresh.
- `Alt+L`: switch Logs/Deployments.

---

## 5. Compose & Stack Features

### 5.1 Compose Types

- Docker Compose (`docker compose up`).
- Docker Swarm Stack (`docker stack deploy`).

### 5.2 Compose Start/Stop/Reload

- Start, stop, reload without full rebuild.

### 5.3 Compose Import

- Import via Base64 encoding.
- Preview: compose, domains, env vars, mounts.

### 5.4 Service Loading Options

- `fetch`: clone repository.
- `cache`: read from last deployment.

### 5.5 Service Isolation

- `isolated_deployment` flag.
- Each service gets its own namespace and resources.
- Prevents conflicts between similar services.

### 5.6 Compose Randomization
*Dokploy:* `utils/docker/compose/index.ts` + `__test__/compose/*`. *Rust:* `oxploy-domain::compose::randomize`.

```
Suffix: hex::encode(rand::random::<[u8; 4]>())  // 8 hex chars

Transform Order:
1. Services → keys suffixed, references updated
2. Volumes → named suffixed, bind mounts preserved
3. Networks → all suffixed except "dokploy-network"
4. Configs → keys and references suffixed
5. Secrets → keys and references suffixed

Reference Updates:
  depends_on: [db]            → [db-{suffix}]
  container_name: web         → web-{suffix}
  links: [db:db]              → [db-{suffix}:db-{suffix}]

Volume Rules:
  Named:        db-data:/data           → db-data-{suffix}:/data
  Bind:         ./local:/data           → unchanged
  Subdirectory: named-vol/subdir:/path  → named-vol-{suffix}/subdir:/path

Network Exception:
  "dokploy-network" → never suffixed
```

### 5.7 Docker Compose Private Registry Support

- `--with-registry-auth` flag for worker nodes pulling private images.

### 5.8 Docker Compose Volume Options

- Bind mounts: simple persistence via `../files/`.
- Named volumes: backups & portability.

---

## 6. Database & Storage

### 6.1 Database Provisioning
*Dokploy:* `utils/databases/*.ts`. *Rust:* `oxploy-infra::databases::*`.

| Database | Features |
|----------|----------|
| **PostgreSQL** | Full provisioning, `pg_dump` backups |
| **MySQL** | Full provisioning, `mysqldump` backups |
| **MongoDB** | Replica sets support, `mongodump` backups |
| **MariaDB** | Full provisioning |
| **Redis** | Full provisioning |
| **libsql** | Embedded SQLite-compatible |

- Start/stop, restart, delete with one click.
- Custom Docker images.
- Initialization commands at startup.

### 6.2 Database Environment Settings

- User/password, ports.
- Custom variables specific to DB image.

### 6.3 Database Monitoring & Logs

- CPU, memory, disk, network usage.
- Log viewing from UI (uses the same `/ws/docker-container-logs` endpoint).

### 6.4 Database Backups
*Rust:* `oxploy-jobs::backup`.

**Commands:**
```
PostgreSQL: docker exec pg_dump -Fc --no-acl --no-owner -U {user} {db} | gzip
MySQL:      docker exec mysqldump --single-transaction --no-tablespaces -u root -p{pass} {db} | gzip
MongoDB:    docker exec mongodump -d {db} -u {user} -p {pass} --archive --authenticationDatabase admin --gzip
```

**Upload (aws-sdk-s3):**
- Streaming via multipart upload (`PutObject` for small dumps, `CreateMultipartUpload` + `UploadPart` for >5 MiB).
- Object key: `{prefix}/{timestamp}.sql.gz`.
- Storage class configurable (`STANDARD`, `STANDARD_IA`, `GLACIER`).

**Retention:**
- Keep latest N backups; delete older via S3 `ListObjectsV2` + `DeleteObjects`.

### 6.5 Resource Limits

- CPU/memory limits per database.
- Volume sizes for persistent storage.

### 6.6 Database Rebuild

- Completely rebuild containers with fresh configs.
- Preserve data volumes (`oxploy-infra::databases::rebuild`).

---

## 7. Backup & Recovery

### 7.1 Global Backup System

- Backup entire `/etc/dokploy` filesystem + internal Postgres to S3.
- Combine into a tarball and upload.

### 7.2 Restore Process

- Select an S3 object.
- Replace `/etc/dokploy` and the internal Postgres database.
- `oxploy restore --from s3://bucket/key` CLI subcommand (planned).

### 7.3 Volume Backups
*Rust:* `oxploy-jobs::volume_backup`.

```
docker run --rm \
  -v {volumeName}:/volume_data \
  -v {backupPath}:/backup \
  ubuntu bash -c "cd /volume_data && tar cvf /backup/{file} ."
```
- Schedule backups for named volumes.
- S3 destinations.
- Optional: stop services before backup for consistency.

### 7.4 Compose Service Backups

- Backup databases within compose/stack services.
- Same scheduling and destination options.

### 7.5 S3 Destinations Management

- 30+ providers: AWS S3, Backblaze B2, GCS, Cloudflare R2, DigitalOcean Spaces, MinIO, Wasabi, Storj, Alibaba OSS, ArvanCloud, Ceph, etc.
- Fields: access key, secret key, bucket, region, optional endpoint.
- Create, edit, test (`HeadBucket`), delete.

---

## 8. CI/CD & Automation

### 8.1 Auto Deploy

- Webhooks trigger deployment on push to selected branch.
- Enable per application/compose.

### 8.2 Provider-Specific Webhooks

| Provider | Method | Signature Verification |
|----------|--------|----------------------|
| **GitHub** | GitHub App (JWT, octocrab) | SHA-256 HMAC |
| **GitLab** | OAuth (reqwest) | Token-based (no signature) |
| **Gitea** | OAuth (reqwest) | Token-based (no signature) |
| **Bitbucket** | API Token / App Password (reqwest) | Token-based (no signature) |
| **Docker Hub** | Registry webhook | N/A |

**Clone Pattern (git2 callbacks):**
```rust
let mut callbacks = git2::RemoteCallbacks::new();
callbacks.credentials(|_url, _user, _allowed| {
    git2::Cred::userpass_plaintext("oauth2", &token)
});
let mut fo = git2::FetchOptions::new();
fo.remote_callbacks(callbacks).depth(1);
let mut repo_builder = git2::build::RepoBuilder::new();
repo_builder
    .fetch_options(fo)
    .branch(branch)
    .clone(repo_url, output_path)?;
```

### 8.3 API-Based Deployments

- Generate API key, call `POST /api/v1/application/{id}/deploy` with `Authorization: Bearer ...`.

### 8.4 Watch Paths

- File/directory patterns that trigger deployments.
- Glob patterns, wildcards, regular expressions (`globset` crate).

### 8.5 Scheduled Jobs
*Dokploy:* `apps/schedules/`. *Rust:* `oxploy-jobs::schedule` + `tokio-cron-scheduler`.

- Cron-style jobs on apps, compose, remote servers.
- Tasks: cleanup, backups, custom scripts.
- Configure: timezone (`chrono-tz`), shell type (`bash` / `sh`).

### 8.6 Git LFS Support

- Auto-handle large binary files; system `git-lfs` filter is installed during server provisioning.

### 8.7 Tag-Based Deployments

```rust
fn extract_ref(payload_ref: &str) -> Ref {
    if let Some(branch) = payload_ref.strip_prefix("refs/heads/") { Ref::Branch(branch.into()) }
    else if let Some(tag) = payload_ref.strip_prefix("refs/tags/") { Ref::Tag(tag.into()) }
    else { Ref::Other(payload_ref.into()) }
}
```

### 8.8 Skip CI Keywords

- `[skip ci]`, `[ci skip]`, `[no ci]`, `[skip actions]`, `[actions skip]`.

### 8.9 Git Submodules

- `--recurse-submodules` equivalent: `git2::SubmoduleUpdateOptions` with `init(true)`.

---

## 9. Notification System
*Dokploy:* `services/notification.ts` + `utils/notifications/`. *Rust:* `oxploy-notifications`.

### 9.1 Notification Triggers

| Trigger | Description |
|---------|-------------|
| `app_deploy` | Application deployment complete |
| `app_build_error` | Build error occurred |
| `database_backup` | Database backup complete |
| `volume_backup` | Volume backup complete |
| `oxploy_restart` | Platform restart |
| `docker_cleanup` | Docker cleanup complete |
| `server_threshold` | CPU/memory threshold exceeded |

### 9.2 Providers

| Provider | Configuration |
|----------|---------------|
| **Slack** | Webhook URL, channel |
| **Telegram** | Bot token, chat ID, optional thread ID |
| **Discord** | Webhook URL, decoration emojis |
| **Lark** | Bot webhook URL |
| **Email** | SMTP via lettre: server, port, username, password, from/to |
| **Gotify** | Server URL, app token, priority, decoration |
| **ntfy** | Server URL, access token, topic, priority |
| **Custom Webhook** | HTTP endpoint, JSON format, custom headers (reqwest) |

### 9.3 Metric-Based Alerts

- CPU/memory threshold exceeded → alert via configured providers.
- Internal `tokio::sync::mpsc` channel from `oxploy-monitoring` → `oxploy-notifications` dispatcher (no Go callback URL needed).

### 9.4 Access Logging

- Traefik access logs for HTTP requests.
- Status code filtering, duration filtering.
- Custom log formats, automatic rotation.

---

## 10. Source & Registry Integrations
*Dokploy:* `utils/providers/`. *Rust:* `oxploy-providers`.

### 10.1 Git Providers

| Provider | Auth | Token format | Refresh |
|----------|------|--------------|---------|
| **GitHub** | GitHub App (octocrab JWT) | `oauth2:{token}@` | Auto (installation token) |
| **GitLab** | OAuth | `oauth2:{token}@` | Manual (60 s buffer) |
| **Gitea** | OAuth | `oauth2:{token}@` | Manual (300 s buffer) |
| **Bitbucket** | App Password / API Token | `x-bitbucket-api-token-auth:` or `user:pass@` | None |
| **Custom SSH** | SSH keys (russh + git2) | `git2::Cred::ssh_key_from_memory` | None |

### 10.2 Docker Registry Provider

- Deploy from Docker Hub, GHCR, or any registry.
- Image name, registry URL, username, token.

### 10.3 External Registry Support

- Docker Hub, GHCR, ECR, etc.
- Centralized credentials reused across apps.

### 10.4 Drag & Drop / Zip Uploads

- Upload zipped projects directly without Git (`oxploy-infra::build::drop`, parity with `dokploy/packages/server/src/utils/builders/drop.ts`).

### 10.5 Raw Compose Provider

- Paste/upload `docker-compose.yml` from URL.

---

## 11. Remote Servers & Clustering
*Dokploy:* `utils/servers/`. *Rust:* `oxploy-infra::ssh` + `oxploy-infra::cluster`.

### 11.1 Remote Server Management

- Add servers via SSH (russh).
- Deploy apps to any server.
- Edit details, cleanup, view Traefik config.

### 11.2 Terminal Access

- SSH terminal via WebSocket (russh PTY allocation) — see `/ws/terminal`.
- Bidirectional real-time terminal.

### 11.3 Server Setup Automation

**OS Support:** Ubuntu, Debian, CentOS, Fedora, Arch, Alpine, SLES, openSUSE.

**Installed Components:**
- Docker v28.5.0
- Nixpacks v1.41.0
- Buildpacks v0.39.1
- Railpack v0.15.4
- aws-cli or rclone (for S3 backups; aws-cli preferred since `aws-sdk-s3` is the in-process choice)
- Git LFS

**Sequence:**
```
setup_directories() → init_swarm() → init_network()
  → write_default_traefik_config() → start_traefik_container()
  → start_redis_container()    // optional; not used by oxploy itself
  → start_postgres_container()
```

### 11.4 Server Validation

```rust
pub struct ServerStatus {
    pub docker:     ToolStatus { version: Version, enabled: bool },
    pub aws_cli:    ToolStatus,
    pub nixpacks:   ToolStatus,
    pub buildpacks: ToolStatus,
    pub railpack:   ToolStatus,
    pub network_installed:    bool,
    pub swarm_installed:      bool,
    pub directory_installed:  bool,
}
```

### 11.5 Security Checks

- UFW status.
- SSH config (key-based, password auth disabled).
- Fail2Ban status.
- Recommendations for insecure settings.

### 11.6 Build vs Deploy Servers

- `server_id`: deployment server (runs containers).
- `build_server_id`: build server (compiles, pushes to registry).

### 11.7 Cloud Connectivity

- Cloudflare Tunnels.
- Tailscale.
- Securely expose apps without opening ports.

### 11.8 IPv4/IPv6 Support

- Full dual-stack networking. Both IPv4 and IPv6 addresses on listeners.

### 11.9 GPU Support

- NVIDIA GPU passthrough.
- `nvidia-smi` detection.
- CUDA support validation.
- GPU resource allocation in Docker Swarm.
- Node labeling for GPU-enabled servers.

---

## 12. Security & Access Control
*Dokploy:* `services/permission.ts` + `__test__/permissions/*`. *Rust:* `oxploy-auth::rbac` + `oxploy-domain::permissions`.

### 12.1 Role-Based Access Control

| Role | Capabilities |
|------|-------------|
| **Owner** | Full control |
| **Admin** | Everything except managing owners/other admins |
| **Member** | Specific permissions only |

### 12.2 Granular Permissions (11 flags)

```rust
pub struct PermissionSet {
    pub can_create_projects:     bool,
    pub can_delete_projects:     bool,
    pub can_create_services:     bool,
    pub can_delete_services:     bool,
    pub can_create_environments: bool,
    pub can_delete_environments: bool,
    pub can_access_traefik_files: bool,
    pub can_access_docker:        bool,
    pub can_access_api:           bool,
    pub can_access_ssh_keys:      bool,
    pub can_access_git_providers: bool,
}
```

### 12.3 Resource-Level Access

```rust
pub struct ResourceAccess {
    pub accessed_projects:     Vec<ProjectId>,
    pub accessed_environments: Vec<EnvironmentId>,
    pub accessed_services:     Vec<ServiceId>,
}
```

### 12.4 Two-Factor Authentication

- TOTP (`totp-rs`), 6-digit, 30 s window, 1-step skew.
- QR code via `qrcode` crate.
- 10 recovery codes, argon2-hashed, single-use.
- Regeneration supported.
- CLI reset (`oxploy reset-2fa --user EMAIL`) if locked out.

### 12.5 SSH Key Management

- Generate: RSA 4096-bit or ed25519.
- Upload custom keys.
- Used for: cloning private repos, remote server auth.
- Validation regex for public/private key formats.

### 12.6 Certificate Management

- Upload TLS certificates (fullchain + private key).
- Integrate with Traefik via `oxploy-traefik::writer::write_cert`.

### 12.7 API Key Management

```rust
pub struct ApiKey {
    pub id:                       ApiKeyId,
    pub prefix:                   String,             // first 8 chars, indexed
    pub hash:                     [u8; 32],           // SHA-256 of full key
    pub rate_limit_time_window:   Duration,
    pub max_requests:             u32,
    pub refill_amount:            u32,
    pub refill_interval:          Duration,
    pub expires_at:               Option<OffsetDateTime>,
    pub organization_id:          OrganizationId,
}
```

### 12.8 User Banning System

- Ban temporarily or permanently.
- Reason tracking.
- Expiration dates.

### 12.9 Session Management

- 3-day session expiry (Dokploy parity).
- 24-hour rolling refresh.
- Session row tracks impersonation state.

### 12.10 Impersonation Mode

- Admins impersonate other users.
- `allow_impersonation` flag per user.
- Session tracking for audit.

### 12.11 Path Traversal Protection

`oxploy-domain::paths::DokployPath` newtype. Validates:
- No `..` segment.
- No null bytes (`\0`, `\x00`).
- Absolute paths must start with an allowed root prefix.

### 12.12 Password Hashing

- **argon2id**, parameters m=19456 KiB, t=2, p=1 (OWASP-min).
- `argon2::Argon2::default().hash_password(...)` / `verify_password(...)`.
- Replaces Dokploy's bcrypt(10).

---

## 13. AI & Automation
*Dokploy:* `services/ai.ts`. *Rust:* `oxploy-infra::services::ai` + provider clients (reqwest).

### 13.1 AI Providers (9+)

| Provider | Detection | Auth Header |
|----------|-----------|-------------|
| OpenAI | `api.openai.com` | `Authorization: Bearer {api_key}` |
| Anthropic | `api.anthropic.com` | `x-api-key: {api_key}`, `anthropic-version: 2023-06-01` |
| Azure OpenAI | `*.azure.com` | `Authorization: Bearer {api_key}` |
| Cohere | `api.cohere.ai` | `Authorization: Bearer {api_key}` |
| Mistral | `api.mistral.ai` | `Authorization: {api_key}` (no `Bearer`) |
| DeepInfra | `api.deepinfra.com` | `Authorization: Bearer {api_key}` |
| Ollama | `:11434` or `ollama` host | None |
| Perplexity | `api.perplexity.ai` | `Authorization: Bearer {api_key}` |
| Google Gemini | `generativelanguage.googleapis.com` | `Authorization: Bearer {api_key}` |
| Custom | fallback | `Authorization: Bearer {api_key}` |

### 13.2 Two-Stage Generation

**Stage 1 — Suggestions:** user input → 3 variants (e.g. WordPress + MySQL, Ghost + SQLite, Hugo + Nginx).

**Stage 2 — Full Config per variant:**
```rust
pub struct AiPlan {
    pub docker_compose:  String,                   // full YAML
    pub env_variables:   Vec<EnvPair>,
    pub domains:         Vec<DomainSpec>,          // serviceName, port, host
    pub config_files:    Vec<ConfigFile>,          // filePath, content
}
```

### 13.3 Compose Generation Rules

- Use `image:` only, never `build:`.
- Specific version tags; avoid `latest`.
- Ports as `"3000"` not `"3000:3000"`.
- Variables as `${VAR-default}` format.
- Config files use `../files/` prefix.

### 13.4 3-Step Wizard UI

1. User input + AI provider + server selection.
2. Display variants, generate config, allow editing.
3. Review and finalize before deployment.

---

## 14. Template System
*Dokploy:* `apps/dokploy/templates/` + `__test__/templates/*`. *Rust:* `oxploy-templates`.

### 14.1 TOML Template Format

```toml
[variables]
main_domain = "${domain}"
secret_key = "${base64:64}"
admin_pass = "${password:32}"

[[config.domains]]
serviceName = "web"
port = 8000
host = "${main_domain}"

[config.env]
BASE_URL = "http://${main_domain}"
SECRET_KEY = "${secret_key}"

[[config.mounts]]
filePath = "/app/config.yml"
content = """..."""
```

### 14.2 Variable Helpers

| Helper | Output |
|--------|--------|
| `${domain}` | `{project}-{hash}-{ip}.traefik.me` |
| `${base64:N}` | N-byte base64 string |
| `${password:N}` | N-char alphanumeric password |
| `${hash:N}` | N-char hex string |
| `${uuid}` | UUID v4 |
| `${timestamp}` | Milliseconds since epoch |
| `${randomPort}` | Random port 1024–65535 |
| `${jwt:secret:payload}` | HS256 JWT token (jsonwebtoken crate) |
| `${username}` | fake username (`fake` crate) |
| `${email}` | fake email (`fake` crate) |

### 14.3 Template Fetching

- List: `GET https://templates.dokploy.com/meta.json`
- Fetch: `GET /blueprints/{id}/template.toml` + `/blueprints/{id}/docker-compose.yml`

(We may eventually publish our own template registry; until then we pull from Dokploy's.)

### 14.4 Template Categories (200+)

Analytics, Auth, Automation, CMS, Databases, Development, Monitoring, Media, Storage, VPN, and more.

---

## 15. Traefik Integration
*Dokploy:* `utils/traefik/`. *Rust:* `oxploy-traefik`.

### 15.1 Directory Structure

```
/etc/dokploy/traefik/
├── traefik.yml              # Main config
└── dynamic/
    ├── acme.json            # Let's Encrypt certs
    ├── certificates/        # Custom TLS certs
    ├── middlewares.yml      # Shared middlewares
    └── {appName}.yml        # Per-app config
```

### 15.2 Naming Conventions

```
Router:     {app_name}-router-{key}            (HTTP)
            {app_name}-router-websecure-{key}  (HTTPS)
Service:    {app_name}-service-{key}
Middleware: auth-{app_name}, redirect-{app_name}-{key}
```

### 15.3 Router Rule Pattern

```
Host(`{host}`) && PathPrefix(`{path}`)
```

### 15.4 Certificate Types

| Type | Description |
|------|-------------|
| `letsencrypt` | Automatic ACME with HTTP challenge |
| `custom` | Custom certificate resolver |
| `none` | No TLS |

### 15.5 Docker Labels for Compose

```
traefik.http.routers.{name}.rule=Host(`{host}`) && PathPrefix(`{path}`)
traefik.http.services.{name}.loadbalancer.server.port={port}
traefik.http.routers.{name}.entrypoints=websecure
traefik.http.routers.{name}.tls.certresolver=letsencrypt
traefik.http.routers.{name}.middlewares=stripprefix-{app},addprefix-{app}
```

### 15.6 Middleware Types (20+)

| Category | Middlewares |
|----------|------------|
| **Path** | `addPrefix`, `stripPrefix`, `replacePath`, `replacePathRegex` |
| **Auth** | `basicAuth`, `digestAuth`, `forwardAuth` |
| **Security** | `ipWhiteList`, `rateLimit`, `headers` |
| **Traffic** | `circuitBreaker`, `retry`, `compress` |
| **Redirect** | `redirectRegex`, `redirectScheme` |

### 15.7 Advanced TLS Configuration

- Min/max TLS versions.
- Cipher suites.
- Curve preferences.
- SNI strict mode.
- Client certificate passthrough.

### 15.8 Traefik Dashboard Access

- Enable insecure API and dashboard on port 8080 (dev only).

### 15.9 Custom Entry Points

- Additional entry points beyond HTTP/HTTPS.

### 15.10 Custom ACME Email

- Custom email for Let's Encrypt notifications.

### 15.11 HTTP/3 Support

- Modern transport protocol via Traefik's `:443/udp` entrypoint.

### 15.12 Service Discovery

1. Docker Swarm Provider: auto-detect services.
2. Docker Provider: compose services.
3. File-Based: dynamic YAML configs (this is where Oxploy writes).
4. Network: all on `dokploy-network`.

### 15.13 Load Balancing

- Swarm VIP (default).
- Round Robin.
- Sticky Sessions (cookie-based).
- Port modes: ingress vs host.

---

## 16. Organization & Billing
*Dokploy:* `apps/dokploy/server/api/routers/organization.ts`, `stripe.ts`. *Rust:* `oxploy-api::routers::organization`, `oxploy-api::routers::stripe` (`cfg(feature = "cloud")`).

### 16.1 Multi-Organization Support

- Create/manage multiple orgs with isolated resources.
- Switch between orgs seamlessly.
- Default organization per user.
- Minimum one org required.

### 16.2 Organization Hierarchy

```
organization
  ├── servers (deployment targets)
  ├── projects
  │   └── environments
  │       ├── applications
  │       ├── compose
  │       └── databases
  ├── ssh-keys
  ├── certificates
  ├── destinations (S3 backup)
  └── registries
```

### 16.3 Organization Invitations

- Invite via email with role selection (admin/member).
- Status: `pending`, `accepted`, `canceled`, `expired`.
- Expiration dates.
- Copy invitation links.
- Send via notification providers.

### 16.4 Resource Quotas

- Server quantity limits per organization.
- Automatic activation/deactivation enforcement.

### 16.5 Stripe Billing Integration (cloud feature)

**Events Handled:**
- `checkout.session.completed`
- `customer.subscription.created/updated/deleted`
- `invoice.payment_succeeded/failed`
- `customer.deleted`

**Features:**
- Checkout sessions + customer portal.
- Plan management.
- Payment methods and billing info.
- Invoice listing with PDF download.

(Implemented via the `stripe-rust` crate behind `cfg(feature = "cloud")`.)

### 16.6 LemonSqueezy Support

- Alternative payment provider.

### 16.7 Email Provider Selection

- Choose notification provider for invitation emails.

---

## 17. CLI & Management Tools
*Rust:* `oxploy-cli` (clap subcommands).

### 17.1 Available Commands

| Command | Purpose |
|---------|---------|
| `oxploy serve` | Long-running mode (default) |
| `oxploy setup` | One-shot init: Docker Swarm, networks, Traefik, Postgres |
| `oxploy reset-password [--user EMAIL]` | Reset admin password (auto-generated) |
| `oxploy reset-2fa --user EMAIL` | Disable 2FA when locked out |
| `oxploy migrate {up,down,fresh,generate NAME}` | SeaORM migrations |
| `oxploy wait-for-db [--timeout SECS]` | Block until Postgres reachable |
| `oxploy openapi [--out PATH]` | Emit `openapi.json` from utoipa |
| `oxploy doctor` | Runtime diagnostics |

### 17.2 OpenAPI Generation

- Auto-generated from utoipa annotations on routers.
- Drives the admin SPA's TypeScript client codegen (`bun -C admin run gen:api` → `openapi-typescript`).

### 17.3 Docker Build & Push Scripts

- Multi-architecture builds (`docker buildx`).
- Push to registries for production and canary.

---

## 18. Network & Infrastructure

### 18.1 Docker Networks

- **Default:** `dokploy-network` (overlay, attachable).
- **Isolated:** per-app bridge networks.
- **Traefik:** connected to all app networks.

### 18.2 Network Customization

- Network aliases.
- Custom driver options.
- Network targets.

---

## 19. Distributed Tracing (Planned)

| Integration | Description |
|-------------|-------------|
| Jaeger | Distributed tracing (OTLP via `tracing-opentelemetry`) |
| Zipkin | Distributed tracing |
| Datadog | APM + tracing (`dd-trace`) |
| Elastic APM | APM |
| Honeycomb | OTLP |

---

## 20. Metrics Exporters (Planned)

| Exporter | Description |
|----------|-------------|
| Prometheus | Metrics scraping (`/metrics` endpoint, baseline) |
| Datadog | Metrics export (`statsd`/`dogstatsd`) |
| StatsD | UDP metrics |
| InfluxDB / InfluxDB v2 | Time-series DB |
| OTLP | OpenTelemetry Collector |

---

## 21. Miscellaneous Features

### 21.1 Chatwoot Widget

- Customer support chat widget.
- Position, type, launcher title, dark mode options.

### 21.2 HubSpot Integration

- UTK tracking.
- Form submission for lead capture.

### 21.3 Password Reset Flow

- Email-based.
- One-time tokens stored argon2-hashed in `password_resets` with 1 h expiry.

### 21.4 Troubleshooting & Installation Guides

- Step-by-step install.
- Reset password / 2FA.
- Uninstall.
- Common issues.

---

## Architecture Patterns

### API Layer (Axum)
*Replaces Dokploy's tRPC.*

```
Extractors:
  AuthSession             → loads session from cookie or bearer
  OrgContext              → resolves & validates organization
  RequireRole<R>          → role gating (Owner/Admin/Member)
  RequirePermission<P>    → granular flag check
  JsonValidated<T>        → garde validation, 422 on miss
  RateLimited             → tower_governor

Errors: AppError → IntoResponse → application/problem+json (RFC 9457)
Codes:  PERMISSION_DENIED, NOT_FOUND, VALIDATION_FAILED, CONFLICT, INTERNAL, etc.
```

### Docker Integration
*Replaces dockerode.*

```rust
// Local
let docker = bollard::Docker::connect_with_local_defaults()?;

// Remote (SSH)
let docker = bollard::Docker::connect_with_ssh(
    &format!("ssh://{user}@{host}"),
    timeout,
    bollard::API_DEFAULT_VERSION,
)?;

// Service create / update
docker.create_service(spec, None).await?;
docker.update_service(name, spec.into(), opts, None).await?;  // version + ForceUpdate increment
```

### Remote Execution Abstraction

```rust
pub async fn exec_remote(server_id: Option<ServerId>, cmd: &Cmd) -> Result<Output> {
    match server_id {
        None => exec_local(cmd).await,
        Some(id) => {
            let session = ssh_pool.get(id).await?;
            session.exec(cmd).await
        }
    }
}
```

### Database Schema

```
ID Generation:    Ulid::new()
Cascading:        org → servers/projects (cascade), project → environments (cascade)
Optional refs:    on_delete = SetNull
Polymorphic:      `deployment` table links via (kind, ref_id) discriminator
```

### Error Handling

```rust
pub enum AppError {
    NotFound,
    Forbidden(String),
    Invalid(garde::Report),
    Conflict(String),
    Db(#[from] sea_orm::DbErr),
    Docker(#[from] bollard::errors::Error),
    Git(#[from] git2::Error),
    Provider(#[from] ProviderError),
    Internal(#[from] anyhow::Error),  // catch-all at the binary edge
}
```

Deployment workers do not retry by default (matches Dokploy's intentional no-retry policy). The user re-deploys explicitly.

`ExecError` carries `command, stdout, stderr, exit_code, server_id` for shell-out failures (parity with Dokploy's `ExecError`).

### Configuration Directory

```
/etc/dokploy/
├── traefik/          # Reverse proxy config
│   ├── traefik.yml
│   └── dynamic/
├── logs/             # Deployment logs
├── applications/     # App source code
├── compose/          # Compose files
├── ssh/              # SSH keys
├── monitoring/       # Metrics data
└── volume-backups/   # Volume snapshots
```

(Path retained for parity. Configurable via `OXPLOY_DATA_DIR`.)

### Environment Variables

| Variable | Purpose |
|----------|---------|
| `OXPLOY_PORT` | HTTP listen port (default 3000) |
| `OXPLOY_DATABASE_URL` | PostgreSQL connection string |
| `OXPLOY_DATA_KEY` | AES-256 key for at-rest secret encryption |
| `OXPLOY_DATA_DIR` | Root for `/etc/dokploy`-style storage |
| `OXPLOY_TRAEFIK_DIR` | Traefik config root (default `${DATA_DIR}/traefik`) |
| `OXPLOY_LOG_FORMAT` | `json` (default) or `pretty` |
| `OXPLOY_VERBOSE_ERRORS` | `1` to echo internal error strings to clients (dev only) |
| `OXPLOY_TELEMETRY` | `0` to disable telemetry |
| `OXPLOY_OTEL_ENDPOINT` | OTLP exporter endpoint |
| `IS_CLOUD` | Enables cloud-tier features (`cfg(feature = "cloud")`) |
| `TRAEFIK_PORT` | HTTP port (default 80) |
| `TRAEFIK_SSL_PORT` | HTTPS port (default 443) |
| `TRAEFIK_VERSION` | Traefik version |

---

## Anti-Patterns to Avoid

1. **Command string concatenation** → use `tokio::process::Command::arg`/`args` (no shell).
2. **Plain text secrets** → AES-256-GCM at rest; `redact::Secret<T>` newtype around in-memory references.
3. **Hardcoded delays** → use event-based waits (`tokio::sync::Notify`, `broadcast`, Docker event stream).
4. **Silent error swallowing** → `?` propagation; `Result` everywhere; `tracing::error!` at the boundary.
5. **N+1 queries** → SeaORM `find_with_related` / `find_also_related`.
6. **Unbounded WebSocket connections** → per-IP and per-user caps via `tower::limit::ConcurrencyLimitLayer`.
7. **Synchronous file I/O on the runtime** → `tokio::fs`; or `tokio::task::spawn_blocking` for libraries that don't async (e.g. `git2`).
8. **Polling instead of events** → bollard's Docker event stream for container lifecycle.
9. **No caching** → in-process LRU (`moka`) for hot read-mostly config; Postgres for everything durable.
10. **No database indexes** → migration reviews require an index plan for any new query pattern.

---

## Security Recommendations

1. **Input sanitization** — path traversal, null bytes, command injection (`oxploy-domain::DokployPath` newtype).
2. **Command injection prevention** — `Command::arg`/`args` only; never `Command::new("sh").arg("-c").arg(format!(...))`.
3. **Secrets encryption** — AES-256-GCM at rest, `aes-gcm` crate.
4. **Rate limiting** — auth endpoints, WebSocket upgrades, API keys (`tower_governor`).
5. **Audit logging** — `audit_log` table; every state-changing route writes a row through `tower::Layer<AuditLogLayer>`.
6. **Secrets rotation** — auto-expire and force renewal (out of v1 scope; planned).
7. **Session management** — short expiry (3 d), rolling refresh (24 h), `__Host-` cookie prefix, `Secure; HttpOnly; SameSite=Lax`.

---

## Performance Recommendations

1. **Application-level caching** — `moka` LRU for hot configs.
2. **WebSocket connection limits** — max per user/server.
3. **Database indexes** — on `created_at`, FK columns, compound indexes for paginated lists.
4. **Event-driven monitoring** — Docker event stream instead of polling.
5. **Async file operations** — `tokio::fs` with batching where appropriate.
6. **Selective relation loading** — load only needed relations per query.
7. **Query result caching** — TTL-based for expensive queries (`moka` with per-org keys).

---

## Extensibility Patterns

### Adding Custom Builders

1. Add a variant to `oxploy_domain::build_type::BuildType`.
2. Create a builder module in `oxploy_infra::build::*` implementing `Builder`.
3. Add the variant to `BuilderImpl` and wire `match` arm in `dispatch`.
4. Add UI configuration fields in `admin/`.

### Adding Notification Providers

1. Create a Postgres table for provider creds (token, webhook URL, etc.).
2. Add a variant to `oxploy_notifications::Channel`.
3. Implement `send_event(&self, event: &Event) -> Result<()>` for the variant.
4. Wire it into `dispatch`.
5. Add UI configuration fields.

### Adding Templates

1. Create `template.toml` with metadata + variables.
2. Create `docker-compose.yml` with `${variable}` syntax.
3. Update `meta.json` registry.

---

## Testing Patterns
*See `test-parity-matrix.md` for the full mapping.*

- **Framework:** `cargo test` + `rstest` + `insta` + `wiremock` + `testcontainers` + `proptest`.
- **Parallelism:** `cargo nextest run --workspace`.
- **Coverage:** `cargo llvm-cov --workspace --html` (≥ 85 % on `oxploy-domain`/`oxploy-auth`).
- **Pattern:** parse input → transform → assert output (mirrors Dokploy's vitest pattern).
- **Path aliases:** N/A — Cargo workspace handles cross-crate imports natively.
- **Mandatory bar:** every Dokploy `__test__/**/*.test.ts` has a Rust counterpart, plus the 10 added test categories listed in `test-parity-matrix.md` § 2.
