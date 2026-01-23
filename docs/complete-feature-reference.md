# Complete Feature & Architecture Reference
**Purpose:** Consolidated reference from all research iterations + feature documentation for Rust implementation

---

## 1. Deployment & Build System

### 1.1 Build Types

| Build Type | Description | Key Details |
|-----------|-------------|-------------|
| **Nixpacks** | Auto-detect language, generate Docker image | Custom build commands via env vars, no Dockerfile needed |
| **Railpack** | Node.js, Python, Go, PHP, static, custom shell | Version selection, custom railup command, secrets hash for cache invalidation |
| **Dockerfile** | User-provided Dockerfile | Build args, multi-stage selection, secrets, context folder |
| **Buildpacks** | Heroku/Paketo buildpacks | Legacy support, custom Heroku buildpack version |
| **Static** | NGINX-based static sites | SPA mode, custom nginx config |

### 1.2 Build Orchestration

```
Build Flow:
  Clone repo → Select builder → Generate build command → Execute build → Push image → Deploy service
```

- **Builder dispatch:** Switch-case pattern selecting build command per type
- **Registry push:** If registry/buildRegistry configured, push after build
- **Log streaming:** Create log file → `tail -f` → WebSocket → Browser
- **Log file path:** `/etc/dokploy/logs/{appName}/{appName}-{timestamp}.log`

### 1.3 Build Command Generation Pattern

```
switch (buildType) {
  nixpacks → getNixpacksCommand(app)
  heroku_buildpacks → getHerokuCommand(app)
  paketo_buildpacks → getPaketoCommand(app)
  static → getStaticCommand(app)
  dockerfile → getDockerCommand(app)
  railpack → getRailpackCommand(app)
}
```

### 1.4 Build Arguments & Secrets

- Pass build-time arguments securely during image builds
- Separate configurations for production and preview environments
- Docker BuildKit secrets: `--secret type=env,id={key}`
- Secrets hashing for cache invalidation: SHA-256 hash of sorted env vars

### 1.5 Build Servers

- Separate build phase from deployment
- Build server: clone repo → build image → push to registry
- Deploy server: pull image → run container
- Separate registries for builds and rollbacks

### 1.6 Multi-Architecture Support

- linux/amd64 and linux/arm64
- `uname -m` detection during server setup
- ARM and x86 servers in same cluster

### 1.7 Docker Build Stage Selection

- Specify which Docker build stage to use for multi-stage Dockerfiles
- `--target` flag in docker build

### 1.8 Create Environment File

- Option to create .env file in build directory for Dockerfile builds

---

## 2. Deployment Features

### 2.1 Application Deployment

- Deploy any app (web, API, static) via UI or API
- Each app in own container with own build/runtime settings
- Status flow: `idle → running → done/error`

### 2.2 Zero-Downtime Deployments

```
UpdateConfig: {
  Parallelism: 1,
  Order: "start-first",   // New tasks start before old stop
  Delay: 0,
  FailureAction: "pause", // Options: pause/continue/rollback
  Monitor: 5000000000,    // 5 seconds
  MaxFailureRatio: 0,
}
```

### 2.3 Rollbacks

- Automatic via Swarm health checks or manual selection
- Full context snapshot stored (not just image tag)
- Rollback stores: image tag + full application state
- Separate rollback registry support
- Config: parallelism, delay, failure action, monitor, max failure ratio, order

### 2.4 Health Check Configuration

```
healthCheckSwarm: {
  Test: ["CMD-SHELL", "curl -f http://localhost:3000/health"],
  Interval: 10_000_000_000,    // 10 seconds (nanoseconds)
  Timeout: 10_000_000_000,
  StartPeriod: 10_000_000_000, // Grace period
  Retries: 3
}
```

### 2.5 Restart Policy

- Conditions: none, on-failure, any
- Delay between restarts
- Maximum attempts
- Window for counting restarts

### 2.6 Stop Grace Period

- Time to wait before forcefully killing container during stop/restart

### 2.7 Preview Deployments

- Auto spin up for PR/MR
- Isolated domain per preview
- PR detection: `pull_request` webhook → opened/synchronize/reopened
- Domain: wildcard-based or `traefik.me` generation
- GitHub comment updates with status table
- Security: verify author has write access
- Auto-cleanup on PR close
- Preview limit (soft cap on active previews)
- Preview-specific: build args, secrets, labels, resource limits
- `DOKPLOY_DEPLOY_URL` env var auto-set

### 2.8 Deployment Queue Management

- BullMQ + Redis for job queue
- One deployment per server to prevent conflicts
- Job types: `application`, `compose`, `application-preview`
- Job data: `deploy` or `redeploy` type
- Queue cleanup on service deletion

### 2.9 Kill Deployment Process

- Force stop running deployment by PID

### 2.10 Run Command

- Execute ad-hoc commands inside container (migrations, maintenance)
- Supports multiple arguments

### 2.11 Container Collision Detection

- Auto-detect Docker container name collisions
- App prefix added to all service names
- Validation: `validUniqueServerAppName(appName)`

### 2.12 Docker Safe Exec

- Wait for Docker to be idle before executing commands
- Busy-wait pattern with configurable check interval

### 2.13 Docker Cleanup Operations

- Automated cleanup: containers, images, volumes, builders, system pruning
- Schedule via cron expressions
- Clean app caches, preview environments, compose stacks
- Configurable retention policies

---

## 3. Swarm & Cluster Features

### 3.1 Service Modes

| Mode | Description |
|------|-------------|
| **Replicated** | Specified replica count |
| **Global** | One instance per node |

### 3.2 Endpoint Spec

- **VIP:** Virtual IP load balancing (default)
- **DNSRR:** DNS round-robin

### 3.3 Placement

- Constraints: `node.role==manager`, `node.labels.zone==us-east`
- Preferences: Spread descriptor for even distribution
- Max replicas per node
- Platform constraints: architecture + OS

### 3.4 Swarm Labels

- Custom key-value labels for organization and filtering

### 3.5 Multi-Node & Horizontal Scaling

- Docker Swarm for multi-server
- Add worker/manager nodes
- Distribute containers across nodes

### 3.6 Cluster Management

- Docker Swarm worker and manager nodes
- External registry configuration
- Add nodes to cluster
- Scale horizontally or vertically

---

## 4. Application & Service Management

### 4.1 General Operations

- Create, update, stop, delete applications and compose projects
- Edit source repo, build settings, environment variables

### 4.2 Environment Variables

```
Resolution Hierarchy: Project.env → Environment.env → Service.env

References:
  ${{project.DATABASE_URL}}     → Project-level variable
  ${{environment.REDIS_HOST}}   → Environment-level variable
  ${{PORT}}                     → Service self-reference

Resolution: regex replace ${{project.X}} with project vars
Preview: previewEnv + previewBuildArgs + DOKPLOY_DEPLOY_URL
```

### 4.3 Monitoring & Metrics

**Free Tier (JSON files):**
```
/etc/dokploy/monitoring/{appName}/
├── cpu.json       # [{value, time}] - 288 data points
├── memory.json
├── block.json
├── network.json
└── disk.json
```
- Retention: 288 points (~6 min at 1.3s polling)
- Rotation: shift() when exceeding limit

**Paid Tier (Go Service + SQLite):**
```sql
server_metrics: timestamp, cpu, mem_used, disk_used, network_in/out, cpu_model, os, distro
container_metrics: id, timestamp, container_id, container_name, metrics_json
```
- SQLite stored at `/etc/dokploy/monitoring/monitoring.db`
- Configurable retention

**Docker Stats Format:**
```
docker stats {containerId} --no-stream --format '{
  "BlockIO":"{{.BlockIO}}",
  "CPUPerc":"{{.CPUPerc}}",
  "MemPerc":"{{.MemPerc}}",
  "MemUsage":"{{.MemUsage}}",
  "NetIO":"{{.NetIO}}"
}'
```

**Alert Thresholds:**
- CPU and memory percentage thresholds (0 = disabled)
- Check after every metrics save
- Send alert via configured notification providers

### 4.4 Logs Viewer

- Real-time log viewer per service
- `docker logs --follow --timestamps --tail`
- WebSocket streaming

### 4.5 Deployments History

- Last 10 deployments per app/compose
- Cancel queued deployments
- Trigger new via webhooks
- Types: application, schedule, volume backup, server deployment

### 4.6 Domain Management

- Generated traefik.me domains or custom domains
- Route types: Host, PathPrefix, combined
- HTTPS via Let's Encrypt or custom certs
- Security headers, redirects

**Traefik.me Generation:**
```
hash = randomBytes(3).hex()  // 6 hex chars
slugIp = serverIp.replaceAll(".", "-")
truncatedName = projectName[0..40]
domain = "{truncatedName}-{hash}-{slugIp}.traefik.me"
```

### 4.7 Internal Path Configuration

- Specify internal path where app expects requests (default "/")

### 4.8 Strip Path Option

- Remove external path from requests before forwarding

### 4.9 Redirect Presets

- "Redirect to www"
- "Redirect to non-www"

### 4.10 Custom Certificate Resolver

- Configure custom certificate resolvers for HTTPS domains

### 4.11 Ports Management

- Published port, published port mode, target port
- Protocol: TCP/UDP
- Port modes: `ingress` (load balanced) vs `host` (direct)

### 4.12 Volume Management

- Bind mounts: `../files/` folder
- Named volumes: integrate with volume backups
- Persistent storage per service

### 4.13 File Mounts

- Inject config files directly into containers
- Mount file content without creating volumes
- Useful for configs, scripts, certificates

### 4.14 Service Duplication

- Duplicate apps, compose services, databases within projects
- Quick clone with modified settings

### 4.15 Container Arguments Override

- Override entrypoints and arguments at runtime
- `command` field in compose schema

### 4.16 WebSocket Streaming

| Endpoint | Purpose | Bidirectional |
|----------|---------|---------------|
| `/terminal` | SSH terminal (ssh2) | Yes |
| `/docker-container-logs` | Container logs | No |
| `/docker-container-terminal` | Container shell (exec) | Yes |
| `/listen-deployment` | Build logs (tail) | No |
| `/listen-docker-stats-monitoring` | Metrics (docker stats) | No |

**Auth:** API key (x-api-key header) or Session cookie
**Keep-alive:** ping every 45 seconds

### 4.17 Basic Auth Security

- Username/password basic auth per application
- Via Traefik middleware

### 4.18 Redis Management

- Clean Redis cache
- Reload Redis configuration from UI

### 4.19 Server Reload

- Reload Dokploy server without restarting container

### 4.20 Keyboard Shortcuts

- Alt+R: refresh
- Alt+L: switch Logs/Deployments

---

## 5. Compose & Stack Features

### 5.1 Compose Types

- Docker Compose (docker-compose up)
- Docker Swarm Stack (docker stack deploy)

### 5.2 Compose Start/Stop/Reload

- Start, stop, reload without full rebuild

### 5.3 Compose Import

- Import via Base64 encoding
- Preview: compose, domains, env vars, mounts

### 5.4 Service Loading Options

- `fetch`: clone repository
- `cache`: read from last deployment

### 5.5 Service Isolation

- `isolatedDeployment` flag
- Each service gets own namespace and resources
- Prevents conflicts between similar services

### 5.6 Compose Randomization

```
Suffix: crypto.randomBytes(4).hex()  // 8 hex chars

Transform Order:
1. Services → keys suffixed, references updated
2. Volumes → named suffixed, bind mounts preserved
3. Networks → all suffixed except "dokploy-network"
4. Configs → keys and references suffixed
5. Secrets → keys and references suffixed

Reference Updates:
  depends_on: [db] → [db-{suffix}]
  container_name: web → web-{suffix}
  links: [db:db] → [db-{suffix}:db-{suffix}]

Volume Rules:
  Named: db-data:/data → db-data-{suffix}:/data
  Bind: ./local:/data → unchanged
  Subdirectory: named-vol/subdir:/path → named-vol-{suffix}/subdir:/path

Network Exception:
  "dokploy-network" → never suffixed
```

### 5.7 Docker Compose Private Registry Support

- `--with-registry-auth` flag for worker nodes pulling private images

### 5.8 Docker Compose Volume Options

- Bind mounts: simple persistence via `../files/`
- Named volumes: backups & portability

---

## 6. Database & Storage

### 6.1 Database Provisioning

| Database | Features |
|----------|----------|
| **PostgreSQL** | Full provisioning, pg_dump backups |
| **MySQL** | Full provisioning, mysqldump backups |
| **MongoDB** | Replica sets support, mongodump backups |
| **MariaDB** | Full provisioning |
| **Redis** | Full provisioning |

- Start/stop, restart, delete with one click
- Custom Docker images
- Initialization commands at startup

### 6.2 Database Environment Settings

- User/password, ports
- Custom variables specific to DB image

### 6.3 Database Monitoring & Logs

- CPU, memory, disk, network usage
- Log viewing from UI

### 6.4 Database Backups

**Commands:**
```
PostgreSQL: docker exec pg_dump -Fc --no-acl --no-owner -U {user} {db} | gzip
MySQL: docker exec mysqldump --single-transaction --no-tablespaces -u root -p{pass} {db} | gzip
MongoDB: docker exec mongodump -d {db} -u {user} -p {pass} --archive --authenticationDatabase admin --gzip
```

**Upload (RClone):**
```
Streaming: rclone rcat --s3-access-key-id=... --s3-secret-access-key=... :s3:{bucket}/{path}/{timestamp}.sql.gz
File: rclone copyto {flags} "{localFile}" ":s3:{bucket}/{remotePath}"
```

**Retention:**
```
Keep latest N backups, delete older via rclone lsf + delete
```

### 6.5 Resource Limits

- CPU/memory limits per database
- Volume sizes for persistent storage

### 6.6 Database Rebuild

- Completely rebuild containers with fresh configs
- Preserve data volumes

---

## 7. Backup & Recovery

### 7.1 Global Backup System

- Backup entire filesystem + internal PostgreSQL to S3
- Combine into zip file and upload

### 7.2 Restore Process

- Select S3 file
- Replace `/etc/dokploy` and `dokploy-postgres` database

### 7.3 Volume Backups

```
docker run --rm \
  -v {volumeName}:/volume_data \
  -v {backupPath}:/backup \
  ubuntu bash -c "cd /volume_data && tar cvf /backup/{file} ."
```
- Schedule backups for named volumes
- S3 destinations
- Optional: stop services before backup for consistency

### 7.4 Compose Service Backups

- Backup databases within compose/stack services
- Same scheduling and destination options

### 7.5 S3 Destinations Management

- 30+ providers: AWS S3, Backblaze B2, GCS, Cloudflare R2, DigitalOcean Spaces, MinIO, Wasabi, Storj, Alibaba OSS, ArvanCloud, Ceph, etc.
- Fields: access key, secret key, bucket, region, optional endpoint
- Create, edit, test, delete

---

## 8. CI/CD & Automation

### 8.1 Auto Deploy

- Webhooks trigger deployment on push to selected branch
- Enable per application/compose

### 8.2 Provider-Specific Webhooks

| Provider | Method | Signature Verification |
|----------|--------|----------------------|
| **GitHub** | GitHub App (JWT) | SHA-256 HMAC |
| **GitLab** | OAuth | Token-based (no signature) |
| **Gitea** | OAuth | Token-based (no signature) |
| **Bitbucket** | API Token/App Password | Token-based (no signature) |
| **Docker Hub** | Registry webhook | N/A |

**Clone Pattern:**
```
git clone --branch {branch} --depth 1 [--recurse-submodules] \
  https://oauth2:{token}@{repo} {outputPath}
```

### 8.3 API-Based Deployments

- Generate token, call endpoint with project/application IDs

### 8.4 Watch Paths

- File/directory patterns that trigger deployments
- Glob patterns, wildcards, regular expressions

### 8.5 Scheduled Jobs

- Cron-style jobs on apps, compose, remote servers
- Tasks: cleanup, backups, custom scripts
- Configure: timezone, shell type (bash/sh)

### 8.6 Git LFS Support

- Auto-handle large binary files
- Installed on all distros during server setup

### 8.7 Tag-Based Deployments

```
Branch/Tag Detection:
  Push: ref.replace("refs/heads/", "")
  Tag: ref.startsWith("refs/tags/") → ref.replace("refs/tags/", "")
```

### 8.8 Skip CI Keywords

- `[skip ci]`, `[ci skip]`, `[no ci]`, `[skip actions]`, `[actions skip]`

### 8.9 Git Submodules

- `--recurse-submodules` flag for repos with submodule dependencies

---

## 9. Notification System

### 9.1 Notification Triggers

| Trigger | Description |
|---------|-------------|
| `appDeploy` | Application deployment complete |
| `appBuildError` | Build error occurred |
| `databaseBackup` | Database backup complete |
| `volumeBackup` | Volume backup complete |
| `dokployRestart` | Platform restart |
| `dockerCleanup` | Docker cleanup complete |
| `serverThreshold` | CPU/memory threshold exceeded |

### 9.2 Providers

| Provider | Configuration |
|----------|---------------|
| **Slack** | Webhook URL, channel |
| **Telegram** | Bot token, chat ID, optional thread ID |
| **Discord** | Webhook URL, decoration emojis |
| **Lark** | Bot webhook URL |
| **Email** | SMTP: server, port, username, password, from/to |
| **Gotify** | Server URL, app token, priority, decoration |
| **ntfy** | Server URL, access token, topic, priority |
| **Custom Webhook** | HTTP endpoint, JSON format, custom headers |

### 9.3 Metric-Based Alerts

- CPU/memory threshold exceeded → alert via configured providers
- Callback URL pattern for Go monitoring service

### 9.4 Access Logging

- Traefik access logs for HTTP requests
- Status code filtering, duration filtering
- Custom log formats, automatic rotation

---

## 10. Source & Registry Integrations

### 10.1 Git Providers

| Provider | Auth Method | Token Format | Refresh |
|----------|-------------|--------------|---------|
| **GitHub** | GitHub App (JWT) | `oauth2:{token}@` | Auto (installation) |
| **GitLab** | OAuth | `oauth2:{token}@` | Manual (60s buffer) |
| **Gitea** | OAuth | `oauth2:{token}@` | Manual (300s buffer) |
| **Bitbucket** | API Token/App Password | `x-bitbucket-api-token-auth:` or `user:pass@` | None |
| **Custom SSH** | SSH keys | `GIT_SSH_COMMAND="ssh -i /tmp/id_rsa"` | None |

### 10.2 Docker Registry Provider

- Deploy from Docker Hub, GHCR, or any registry
- Image name, registry URL, username, token

### 10.3 External Registry Support

- Docker Hub, GHCR, ECR, etc.
- Centralized credentials reused across apps

### 10.4 Drag & Drop / Zip Uploads

- Upload zipped projects directly without Git

### 10.5 Raw Compose Provider

- Paste/upload docker-compose from URL

---

## 11. Remote Servers & Clustering

### 11.1 Remote Server Management

- Add servers via SSH
- Deploy apps to any server
- Edit details, cleanup, view Traefik config

### 11.2 Terminal Access

- SSH terminal via WebSocket (ssh2 library)
- Bidirectional real-time terminal

### 11.3 Server Setup Automation

**OS Support:** Ubuntu, Debian, CentOS, Fedora, Arch, Alpine, SLES, openSUSE

**Installed Components:**
- Docker v28.5.0
- Nixpacks v1.41.0
- Buildpacks v0.39.1
- Railpack v0.15.4
- RClone (for S3 backups)
- Git LFS

**Sequence:**
```
setupDirectories() → initializeSwarm() → initializeNetwork()
  → createDefaultTraefikConfig() → initializeStandaloneTraefik()
  → initializeRedis() → initializePostgres()
```

### 11.4 Server Validation

```
Validate: {
  docker: { version, enabled },
  rclone: { version, enabled },
  nixpacks: { version, enabled },
  buildpacks: { version, enabled },
  railpack: { version, enabled },
  isDokployNetworkInstalled: boolean,
  isSwarmInstalled: boolean,
  isMainDirectoryInstalled: boolean
}
```

### 11.5 Security Checks

- UFW status
- SSH configuration (key-based, password auth disabled)
- Fail2Ban status
- Recommendations for insecure settings

### 11.6 Build vs Deploy Servers

- `serverId`: deployment server (runs containers)
- `buildServerId`: build server (compiles, pushes to registry)

### 11.7 Cloud Connectivity

- Cloudflare Tunnels
- Tailscale
- Securely expose apps without opening ports

### 11.8 IPv4/IPv6 Support

- Full dual-stack networking
- Both IPv4 and IPv6 addresses

### 11.9 GPU Support

- NVIDIA GPU passthrough
- `nvidia-smi` detection
- CUDA support validation
- GPU resource allocation in Docker Swarm
- Node labeling for GPU-enabled servers

---

## 12. Security & Access Control

### 12.1 Role-Based Access Control

| Role | Capabilities |
|------|-------------|
| **Owner** | Full control |
| **Admin** | Everything except manage owners/other admins |
| **Member** | Specific permissions only |

### 12.2 Granular Permissions (11 Flags)

```
canCreateProjects, canDeleteProjects
canCreateServices, canDeleteServices
canCreateEnvironments, canDeleteEnvironments
canAccessToTraefikFiles
canAccessToDocker
canAccessToAPI
canAccessToSSHKeys
canAccessToGitProviders
```

### 12.3 Resource-Level Access

```
accessedProjects: text[]
accessedEnvironments: text[]
accessedServices: text[]
```

### 12.4 Two-Factor Authentication

- QR code generation
- Backup codes (download/copy)
- Regeneration
- CLI reset if locked out

### 12.5 SSH Key Management

- Generate: RSA 4096-bit or ed25519
- Upload custom keys
- Used for: cloning private repos, remote server auth
- Validation regex for public/private key formats

### 12.6 Certificate Management

- Upload TLS certificates (fullchain + private key)
- Integrate with Traefik

### 12.7 API Key Management

```
apiKey: {
  rateLimitTimeWindow: number,  // Time window for rate limiting
  maxRequests: number,          // Max requests per window
  refillAmount: number,         // Token refill amount
  refillInterval: number,       // Refill interval
  expiresAt: timestamp,         // Optional expiration
  organizationId: FK            // Organization association
}
```

### 12.8 User Banning System

- Ban temporarily or permanently
- Reason tracking
- Expiration dates

### 12.9 Session Management

- 3-day session expiry
- 24-hour update age
- Session tracks impersonation state

### 12.10 Impersonation Mode

- Admins impersonate other users
- `allowImpersonation` flag per user
- Session tracking for audit

### 12.11 Path Traversal Protection

```
Validate:
  - No "../" or "..\\"
  - No null bytes ("\0", "\x00")
  - Absolute paths must start with allowed prefix
```

### 12.12 Password Hashing

- bcrypt with salt rounds = 10
- `hashSync(password, 10)` / `compareSync(password, hash)`

---

## 13. AI & Automation

### 13.1 AI Providers (9+)

| Provider | Detection | Auth Header |
|----------|-----------|-------------|
| OpenAI | `api.openai.com` | `Bearer {apiKey}` |
| Anthropic | `api.anthropic.com` | `x-api-key: {apiKey}`, `anthropic-version: 2023-06-01` |
| Azure OpenAI | `azure.com` | `Bearer {apiKey}` |
| Cohere | `api.cohere.ai` | `Bearer {apiKey}` |
| Mistral | `api.mistral.ai` | `{apiKey}` (no Bearer) |
| DeepInfra | `api.deepinfra.com` | `Bearer {apiKey}` |
| Ollama | `:11434` or `ollama` | None |
| Perplexity | `api.perplexity.ai` | `Bearer {apiKey}` |
| Google Gemini | `generativelanguage.googleapis.com` | `Bearer {apiKey}` |
| Custom | fallback | `Bearer {apiKey}` |

### 13.2 Two-Stage Generation

**Stage 1: Suggestions**
```
User input: "deploy blog" → 3 variants
  - WordPress with MySQL
  - Ghost with SQLite
  - Hugo with Nginx
```

**Stage 2: Full Config per variant**
```
{
  dockerCompose: "full YAML",
  envVariables: [{name, value}],
  domains: [{serviceName, port, host}],
  configFiles: [{filePath, content}]
}
```

### 13.3 Docker Compose Generation Rules

- Use `image:` only, NEVER `build:`
- Specific version tags, avoid `latest`
- Ports as `"3000"` not `"3000:3000"`
- Variables as `${VAR-default}` format
- Config files use `../files/` prefix

### 13.4 3-Step Wizard UI

1. User input + AI provider + server selection
2. Display variants, generate config, allow editing
3. Review and finalize before deployment

---

## 14. Template System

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
| `${randomPort}` | Random port 0-65535 |
| `${jwt:secret:payload}` | HS256 JWT token |
| `${username}` | Faker username |
| `${email}` | Faker email |

### 14.3 Template Fetching

```
List: GET https://templates.dokploy.com/meta.json
Fetch: GET /blueprints/{id}/template.toml + /blueprints/{id}/docker-compose.yml
```

### 14.4 Template Categories (200+)

Analytics, Auth, Automation, CMS, Databases, Development, Monitoring, Media, Storage, VPN, and more.

---

## 15. Traefik Integration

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
Router:     {appName}-router-{key} (HTTP)
            {appName}-router-websecure-{key} (HTTPS)
Service:    {appName}-service-{key}
Middleware: auth-{appName}, redirect-{appName}-{key}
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
| **Path** | addPrefix, stripPrefix, replacePath, replacePathRegex |
| **Auth** | basicAuth, digestAuth, forwardAuth |
| **Security** | ipWhiteList, rateLimit, headers |
| **Traffic** | circuitBreaker, retry, compress |
| **Redirect** | redirectRegex, redirectScheme |

### 15.7 Advanced TLS Configuration

- Min/max TLS versions
- Cipher suites
- Curve preferences
- SNI strict mode
- Client certificate passthrough

### 15.8 Traefik Dashboard Access

- Enable insecure API and dashboard on port 8080

### 15.9 Custom Entry Points

- Additional entry points beyond HTTP/HTTPS

### 15.10 Custom ACME Email

- Custom email for Let's Encrypt notifications

### 15.11 HTTP/3 Support

- Modern transport protocol

### 15.12 Service Discovery

1. Docker Swarm Provider: auto-detect services
2. Docker Provider: compose services
3. File-Based: dynamic YAML configs
4. Network: all on `dokploy-network`

### 15.13 Load Balancing

- Swarm VIP (default)
- Round Robin
- Sticky Sessions (cookie-based)
- Port modes: ingress vs host

---

## 16. Organization & Billing

### 16.1 Multi-Organization Support

- Create/manage multiple orgs with isolated resources
- Switch between orgs seamlessly
- Default organization per user
- Minimum one org required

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

- Invite via email with role selection (admin/member)
- Status: pending, accepted, canceled, expired
- Expiration dates
- Copy invitation links
- Send via notification providers

### 16.4 Resource Quotas

- Server quantity limits per organization
- Automatic activation/deactivation enforcement

### 16.5 Stripe Billing Integration

**Events Handled:**
- `checkout.session.completed`
- `customer.subscription.created/updated/deleted`
- `invoice.payment_succeeded/failed`
- `customer.deleted`

**Features:**
- Checkout sessions + customer portal
- Plan management
- Payment methods and billing info
- Invoice listing with PDF download

### 16.6 LemonSqueezy Support

- Alternative payment provider

### 16.7 Email Provider Selection

- Choose notification provider for invitation emails

---

## 17. CLI & Management Tools

### 17.1 Available Commands

| Command | Purpose |
|---------|---------|
| `setup` | One-command init: Docker Swarm, networks, Traefik, Redis, PostgreSQL |
| `reset-password` | Reset admin password (auto-generated) |
| `reset-2fa` | Disable 2FA when locked out |
| `migration:run` | Run Drizzle migrations |
| `migration:generate` | Generate migration files |
| `db:push` | Push schema to database |
| `db:truncate` | Reset database |

### 17.2 OpenAPI Generation

- Auto-generate OpenAPI spec files for API integration

### 17.3 Docker Build & Push Scripts

- Multi-architecture builds
- Push to registries for production and canary

---

## 18. Network & Infrastructure

### 18.1 Docker Networks

- **Default:** `dokploy-network` (overlay, attachable)
- **Isolated:** Per-app bridge networks
- **Traefik:** Connected to all app networks

### 18.2 Network Customization

- Network aliases
- Custom driver options
- Network targets

---

## 19. Distributed Tracing (Planned)

| Integration | Description |
|-------------|-------------|
| Jaeger | Distributed tracing |
| Zipkin | Distributed tracing |
| Datadog | APM + tracing |
| Instana | APM |
| Haystack | Tracing |
| Elastic APM | APM |

---

## 20. Metrics Exporters (Planned)

| Exporter | Description |
|----------|-------------|
| Prometheus | Metrics scraping |
| Datadog | Metrics export |
| StatsD | UDP metrics |
| InfluxDB | Time-series DB |
| InfluxDB2 | Time-series DB v2 |

---

## 21. Miscellaneous Features

### 21.1 Chatwoot Widget

- Customer support chat widget
- Position, type, launcher title, dark mode options

### 21.2 HubSpot Integration

- UTK tracking
- Form submission for lead capture

### 21.3 Password Reset Flow

- Via email

### 21.4 Troubleshooting & Installation Guides

- Step-by-step install
- Reset password/2FA
- Uninstall
- Common issues

---

## Architecture Patterns

### API Layer (tRPC)

```
Procedure Types:
  publicProcedure      → No auth
  protectedProcedure   → Requires session + user
  adminProcedure       → Owner/admin only
  cliProcedure         → Same as admin
  uploadProcedure      → Multipart with 2GB max part

Validation: drizzle-zod schemas + custom refinements + superRefine + transform
Error Codes: UNAUTHORIZED, NOT_FOUND, BAD_REQUEST, CONFLICT, INTERNAL_SERVER_ERROR
```

### Docker Integration

```
Local: Docker() singleton
Remote: Dockerode({ host, port, username, protocol: "ssh", sshOptions: { privateKey } })

Service Creation:
  Name, TaskTemplate (ContainerSpec, Networks, RestartPolicy, Placement, Resources),
  Mode (Replicated/Global), RollbackConfig, UpdateConfig, EndpointSpec

Update: version + ForceUpdate increment
```

### Remote Execution Abstraction

```
execAsyncRemote(serverId, command):
  if (!serverId) → execAsync(command)  // local
  else → ssh2 Client.exec(command)     // remote
```

### Database Schema

```
ID Generation: nanoid()
Cascading: org → servers/projects (cascade), project → environments (cascade)
Optional refs: set null on delete
Polymorphic: deployment table links to application/compose/server/preview/schedule/backup
```

### Error Handling

```
Pattern:
  try { business logic }
  catch (error) {
    if (error instanceof TRPCError) throw error;
    throw new TRPCError({ code, message, cause: error });
  }

Deployment: no retries (intentional)
Custom: ExecError { command, stdout, stderr, exitCode, serverId }
```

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

### Environment Variables

| Variable | Purpose |
|----------|---------|
| `IS_CLOUD` | Cloud vs self-hosted mode |
| `DATABASE_URL` | PostgreSQL connection |
| `TRAEFIK_PORT` | HTTP port (default 80) |
| `TRAEFIK_SSL_PORT` | HTTPS port (default 443) |
| `TRAEFIK_VERSION` | Traefik version |
| `RELEASE_TAG` | Docker image tag |

---

## Anti-Patterns to Avoid

1. **Command string concatenation** → Use argument arrays
2. **Plain text secrets** → Encrypt at rest
3. **Hardcoded delays** → Use event-based waits
4. **Silent error swallowing** → Log and propagate
5. **N+1 queries** → Selective relation loading
6. **No connection limits** → Throttle WebSocket connections
7. **Synchronous file I/O** → Async with batching
8. **Polling instead of events** → Docker event stream
9. **No caching** → Redis for hot data
10. **No database indexes** → Plan schema with query patterns

---

## Security Recommendations

1. **Input sanitization** - Path traversal, null bytes, command injection
2. **Command injection prevention** - Argument arrays, shell-quote
3. **Secrets encryption** - Database-level or external vault
4. **Rate limiting** - Auth endpoints, WebSocket, API keys
5. **Audit logging** - All state-changing operations with user/timestamp/IP
6. **Secrets rotation** - Auto-expire and force renewal
7. **Session management** - Short expiry, update age, secure cookies

---

## Performance Recommendations

1. **Application-level caching** - Redis for frequently accessed configs
2. **WebSocket connection limits** - Max per user/server
3. **Database indexes** - On createdAt, FK columns, compound indexes
4. **Event-driven monitoring** - Docker event stream instead of polling
5. **Async file operations** - Non-blocking I/O with batching
6. **Selective relation loading** - Load only needed relations per query
7. **Query result caching** - Cache expensive queries with TTL

---

## Extensibility Patterns

### Adding Custom Builders

1. Add enum value to buildType
2. Create builder module with command generation
3. Add case in dispatcher
4. Add UI configuration fields

### Adding Notification Providers

1. Create provider table (token, webhookUrl, etc.)
2. Add FK reference in notifications table
3. Create CRUD service functions
4. Implement sender function
5. Add to event dispatch

### Adding Templates

1. Create `template.toml` with metadata + variables
2. Create `docker-compose.yml` with `${variable}` syntax
3. Update `meta.json` registry

---

## Testing Patterns

- **Framework:** Vitest with `pool: "forks"`
- **Coverage:** Compose transforms, env vars, deployments, templates, routing, uploads
- **Pattern:** Parse input → Transform → Assert output
- **Path aliases:** tsconfigPaths plugin
