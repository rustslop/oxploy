# Dokploy API Surface Extraction for Rust Implementation

Generated: 2026-05-11
Source: /Users/hmziq/ps/oxploy/dokploy/

## Architecture Overview

Dokploy uses **tRPC** as its primary API framework. All endpoints are tRPC procedures
accessed via POST to `/api/trpc/[router].[procedure]`. The tRPC merge point is at:

- `apps/dokploy/server/api/trpc.ts` - root config + middleware (auth, permissions)
- `apps/dokploy/server/api/root.ts` - merges all routers into `appRouter`

### Procedure Types (Middleware)
- `publicProcedure` - no auth required
- `protectedProcedure` - requires valid session (JWT/cookie)
- `adminProcedure` - requires session + admin/owner role
- `withPermission(resource, action)` - RBAC check against member permissions

### WebSocket
- Single WSS handler at `packages/server/src/wss/utils.ts` (utility functions only - 
  the actual WS server is likely in the main app setup)
- Live log streaming uses tRPC subscriptions (`.subscription()` on select procedures)

---

## 1. ALL tRPC ROUTERS AND PROCEDURES

### 1.1 admin (admin.ts)
| Procedure | Type | Auth | Input Schema | Description |
|-----------|------|------|-------------|-------------|
| `getAdmin` | query | protected | - | Get admin user data |
| `update` | mutation | adminProcedure | apiUpdateAdmin | Update admin profile |
| `resetPassword` | mutation | adminProcedure | apiResetAdminPassword | Reset admin password |

### 1.2 ai (ai.ts)
| Procedure | Type | Auth | Description |
|-----------|------|------|-------------|
| `one` | query | admin | Get single AI config |
| `getModels` | query | protected | List available AI models |
| `create` | mutation | admin | Create AI provider config |
| `update` | mutation | admin | Update AI provider config |
| `getAll` | query | admin | List all AI configs |
| `get` | query | admin | Get AI config by id |
| `delete` | mutation | admin | Delete AI config |
| `getEnabledProviders` | query | protected | List enabled AI providers |
| `analyzeLogs` | mutation | protected | Analyze logs with AI |
| `testConnection` | mutation | protected | Test AI provider connection |
| `suggest` | mutation | protected | Get AI suggestions |
| `deploy` | mutation | protected | Deploy AI-generated config |

### 1.3 application (application.ts) - LARGEST ROUTER
| Procedure | Type | Auth | Description |
|-----------|------|------|-------------|
| `create` | mutation | protected | Create new application |
| `one` | query | protected | Get application by id (with relations) |
| `reload` | mutation | protected | Reload application container |
| `delete` | mutation | protected | Delete application |
| `stop` | mutation | protected | Stop application |
| `start` | mutation | protected | Start application |
| `redeploy` | mutation | protected | Redeploy application |
| `saveEnvironment` | mutation | protected | Save environment variables |
| `saveBuildType` | mutation | protected | Save build type (nixpacks/dockerfile/static) |
| `saveGithubProvider` | mutation | protected | Connect GitHub repo |
| `saveGitlabProvider` | mutation | protected | Connect GitLab repo |
| `saveBitbucketProvider` | mutation | protected | Connect Bitbucket repo |
| `saveGiteaProvider` | mutation | protected | Connect Gitea repo |
| `saveDockerProvider` | mutation | protected | Connect Docker registry |
| `saveGitProvider` | mutation | protected | Connect generic git repo |
| `disconnectGitProvider` | mutation | protected | Disconnect git provider |
| `markRunning` | mutation | protected | Mark app as running |
| `update` | mutation | protected | Update application config |
| `refreshToken` | mutation | protected | Refresh OAuth token |
| `deploy` | mutation | protected | Deploy application |
| `cleanQueues` | mutation | protected | Clean deployment queues |
| `clearDeployments` | mutation | protected | Clear deployment history |
| `killBuild` | mutation | protected | Kill active build |
| `readTraefikConfig` | mutation | protected | Read app's Traefik config |
| `dropDeployment` | mutation | protected | Drop/stop deployment |
| `updateTraefikConfig` | mutation | protected | Update app's Traefik config |
| `move` | mutation | protected | Move app to different env |
| `cancelDeployment` | mutation | protected | Cancel active deployment |
| `search` | query | protected | Search applications (with pagination) |
| `readLogs` | subscription | protected | Stream application logs |

### 1.4 backup (backup.ts)
| Procedure | Type | Auth | Description |
|-----------|------|------|-------------|
| `create` | mutation | protected | Create backup schedule |
| `one` | query | protected | Get backup by id |
| `update` | mutation | protected | Update backup config |
| `remove` | mutation | protected | Delete backup |
| `manualBackupPostgres` | mutation | protected | Run manual Postgres backup |
| `manualBackupMySql` | mutation | protected | Run manual MySQL backup |
| `manualBackupMariadb` | mutation | protected | Run manual MariaDB backup |
| `manualBackupCompose` | mutation | protected | Run manual Compose backup |
| `manualBackupMongo` | mutation | protected | Run manual Mongo backup |
| `manualBackupLibsql` | mutation | protected | Run manual LibSQL backup |
| `manualBackupWebServer` | mutation | withPermission | Run manual web server backup |
| `listBackupFiles` | query | withPermission | List files in S3 backup destination |
| `restoreBackup` | mutation | protected | Restore from backup |

### 1.5 bitbucket (bitbucket.ts)
| Procedure | Type | Auth | Description |
|-----------|------|------|-------------|
| `create` | mutation | withPermission("gitProviders","create") | Create Bitbucket provider |
| `one` | query | protected | Get Bitbucket provider |
| `bitbucketProviders` | query | protected | List Bitbucket providers |
| `getBitbucketRepositories` | query | protected | List Bitbucket repos |
| `getBitbucketBranches` | query | protected | List Bitbucket branches |
| `testConnection` | mutation | protected | Test Bitbucket connection |
| `update` | mutation | withPermission | Update Bitbucket provider |

### 1.6 certificate (certificate.ts)
| Procedure | Type | Auth | Description |
|-----------|------|------|-------------|
| `create` | mutation | withPermission | Create SSL certificate |
| `one` | query | withPermission | Get certificate |
| `remove` | mutation | withPermission | Delete certificate |
| `all` | query | withPermission | List certificates |
| `update` | mutation | withPermission | Update certificate |

### 1.7 cluster (cluster.ts)
| Procedure | Type | Auth | Description |
|-----------|------|------|-------------|
| `create` | mutation | withPermission | Create cluster |
| `one` | query | withPermission | Get cluster |
| `all` | query | withPermission | List clusters |
| `remove` | mutation | withPermission | Delete cluster |
| `update` | mutation | withPermission | Update cluster |
| `refresh` | mutation | withPermission | Refresh cluster status |

### 1.8 compose (compose.ts)
| Procedure | Type | Auth | Description |
|-----------|------|------|-------------|
| `create` | mutation | protected | Create compose stack |
| `one` | query | protected | Get compose stack |
| `reload` | mutation | protected | Reload compose |
| `delete` | mutation | protected | Delete compose |
| `stop` | mutation | protected | Stop compose |
| `start` | mutation | protected | Start compose |
| `redeploy` | mutation | protected | Redeploy compose |
| `saveComposeRaw` | mutation | protected | Save raw compose file |
| `update` | mutation | protected | Update compose config |
| `deploy` | mutation | protected | Deploy compose |
| `cleanQueues` | mutation | protected | Clean compose queues |
| `readTraefikConfig` | mutation | protected | Read compose Traefik config |
| `move` | mutation | protected | Move compose to different env |
| `search` | query | protected | Search compose stacks |
| `readLogs` | subscription | protected | Stream compose logs |

### 1.9 deployment (deployment.ts)
| Procedure | Type | Auth | Description |
|-----------|------|------|-------------|
| `all` | query | protected | List deployments by application |
| `allByCompose` | query | protected | List deployments by compose |
| `allByServer` | query | withPermission | List deployments by server |
| `allCentralized` | query | withPermission | List all deployments (admin) |
| `queueList` | query | withPermission | Get deployment queue jobs |
| `allByType` | query | protected | List deployments by service type |
| `killProcess` | mutation | protected | Kill deployment process |
| `removeDeployment` | mutation | protected | Remove deployment |

### 1.10 destination (destination.ts)
| Procedure | Type | Auth | Description |
|-----------|------|------|-------------|
| `create` | mutation | withPermission | Create S3 backup destination |
| `testConnection` | mutation | withPermission | Test S3 connection |
| `one` | query | withPermission | Get destination |
| `all` | query | withPermission | List destinations |
| `remove` | mutation | withPermission | Delete destination |
| `update` | mutation | withPermission | Update destination |

### 1.11 docker (docker.ts)
| Procedure | Type | Auth | Description |
|-----------|------|------|-------------|
| `getContainerStats` | query | withPermission | Get container resource stats |
| `inspectContainers` | query | withPermission | Inspect containers |
| `listContainers` | query | withPermission | List Docker containers |
| `listImages` | query | withPermission | List Docker images |
| `listVolumes` | query | withPermission | List Docker volumes |
| `listNetworks` | query | withPermission | List Docker networks |
| `removeImage` | mutation | withPermission | Remove Docker image |
| `pruneImages` | mutation | withPermission | Prune unused images |

### 1.12 domain (domain.ts)
| Procedure | Type | Auth | Description |
|-----------|------|------|-------------|
| `create` | mutation | protected | Create domain |
| `one` | query | protected | Get domain |
| `remove` | mutation | protected | Delete domain |
| `all` | query | protected | List domains by service |
| `update` | mutation | protected | Update domain |
| `getSSLCertificates` | query | protected | Get SSL certs for domain |

### 1.13 environment (environment.ts)
| Procedure | Type | Auth | Description |
|-----------|------|------|-------------|
| `create` | mutation | protected | Create environment |
| `one` | query | protected | Get environment |
| `byProjectId` | query | protected | List envs by project |
| `remove` | mutation | protected | Delete environment |
| `update` | mutation | protected | Update environment |
| `duplicate` | mutation | protected | Duplicate environment + services |
| `search` | query | protected | Search environments |

### 1.14 git-provider (git-provider.ts)
| Procedure | Type | Auth | Description |
|-----------|------|------|-------------|
| `getAll` | query | protected | List all git providers (user + shared) |
| `toggleShare` | mutation | protected | Toggle org sharing |
| `allForPermissions` | query | withPermission | List for permission management |
| `remove` | mutation | withPermission | Delete git provider |

### 1.15 github (github.ts)
| Procedure | Type | Auth | Description |
|-----------|------|------|-------------|
| `one` | query | protected | Get GitHub provider |
| `getRepositories` | query | protected | List GitHub repos |
| `getBranches` | query | protected | List GitHub branches |
| `testConnection` | mutation | protected | Test GitHub connection |
| `update` | mutation | withPermission | Update GitHub provider |

### 1.16 gitlab (gitlab.ts)
Similar to github.ts:
| Procedure | Type | Auth |
|-----------|------|------|
| `create` | mutation | withPermission |
| `one` | query | protected |
| `getGitlabRepositories` | query | protected |
| `getGitlabBranches` | query | protected |
| `testConnection` | mutation | protected |
| `update` | mutation | withPermission |

### 1.17 gitea (gitea.ts)
Similar pattern:
| Procedure | Type | Auth |
|-----------|------|------|
| `create` | mutation | withPermission |
| `one` | query | protected |
| `getGiteaRepositories` | query | protected |
| `getGiteaBranches` | query | protected |
| `testConnection` | mutation | protected |
| `update` | mutation | withPermission |

### 1.18 libsql (libsql.ts)
| Procedure | Type | Auth | Description |
|-----------|------|------|-------------|
| `create` | mutation | protected | Create LibSQL database |
| `one` | query | protected | Get LibSQL database |
| `start` | mutation | protected | Start LibSQL |
| `stop` | mutation | protected | Stop LibSQL |
| `saveExternalPort` | mutation | protected | Save external port |
| `deploy` | mutation | protected | Deploy LibSQL |
| `deployWithLogs` | mutation | protected | Deploy with log streaming |
| `changeStatus` | mutation | protected | Change container status |
| `remove` | mutation | protected | Delete LibSQL |
| `saveEnvironment` | mutation | protected | Save env vars |
| `reload` | mutation | protected | Reload LibSQL container |
| `update` | mutation | protected | Update config |
| `move` | mutation | protected | Move to different env |
| `rebuild` | mutation | protected | Rebuild container |
| `search` | query | protected | Search LibSQL instances |
| `readLogs` | query | protected | Read LibSQL logs |

### 1.19 mariadb (mariadb.ts)
| Procedure | Type | Auth | Description |
|-----------|------|------|-------------|
| `create` | mutation | protected | Create MariaDB |
| `one` | query | protected | Get MariaDB |
| `start` | mutation | protected | Start MariaDB |
| `stop` | mutation | protected | Stop MariaDB |
| `saveExternalPort` | mutation | protected | Save external port |
| `deploy` | mutation | protected | Deploy MariaDB |
| `deployWithLogs` | subscription | protected | Deploy with log streaming |
| `changeStatus` | mutation | protected | Change status |
| `remove` | mutation | protected | Delete MariaDB |
| `saveEnvironment` | mutation | protected | Save env vars |
| `reload` | mutation | protected | Reload container |
| `update` | mutation | protected | Update config |
| `changePassword` | mutation | protected | Change DB password |
| `move` | mutation | protected | Move to different env |
| `rebuild` | mutation | protected | Rebuild container |
| `search` | query | protected | Search MariaDB instances |
| `readLogs` | subscription | protected | Stream logs |

### 1.20 mongo (mongo.ts)
| Procedure | Type | Auth | Description |
|-----------|------|------|-------------|
| `create` | mutation | protected | Create MongoDB |
| `one` | query | protected | Get MongoDB |
| `start` | mutation | protected | Start MongoDB |
| `stop` | mutation | protected | Stop MongoDB |
| `saveExternalPort` | mutation | protected | Save external port |
| `deploy` | mutation | protected | Deploy MongoDB |
| `deployWithLogs` | subscription | protected | Deploy with logs |
| `changeStatus` | mutation | protected | Change status |
| `reload` | mutation | protected | Reload container |
| `remove` | mutation | protected | Delete MongoDB |
| `saveEnvironment` | mutation | protected | Save env vars |
| `update` | mutation | protected | Update config |
| `changePassword` | mutation | protected | Change password |
| `move` | mutation | protected | Move to env |
| `rebuild` | mutation | protected | Rebuild |
| `search` | query | protected | Search |
| `readLogs` | subscription | protected | Stream logs |

### 1.21 mount (mount.ts)
| Procedure | Type | Auth | Description |
|-----------|------|------|-------------|
| `create` | mutation | protected | Create mount/volume |
| `remove` | mutation | protected | Delete mount |
| `one` | query | protected | Get mount |
| `update` | mutation | protected | Update mount |
| `allNamedByApplicationId` | query | protected | Get named volumes from container |
| `listByServiceId` | query | protected | List mounts by service |

### 1.22 mysql (mysql.ts)
Same pattern as postgres/mariadb:
| Procedure | Type | Auth |
|-----------|------|------|
| `create` | mutation | protected |
| `one` | query | protected |
| `start` | mutation | protected |
| `stop` | mutation | protected |
| `saveExternalPort` | mutation | protected |
| `deploy` | mutation | protected |
| `deployWithLogs` | subscription | protected |
| `changeStatus` | mutation | protected |
| `remove` | mutation | protected |
| `saveEnvironment` | mutation | protected |
| `reload` | mutation | protected |
| `update` | mutation | protected |
| `changePassword` | mutation | protected |
| `move` | mutation | protected |
| `rebuild` | mutation | protected |
| `search` | query | protected |
| `readLogs` | subscription | protected |

### 1.23 notification (notification.ts) - MULTI-PROVIDER
Per-provider CRUD (create/update/test) for: Slack, Telegram, Discord, Email, Resend, Gotify, Ntfy, Mattermost, Custom, Lark, Pushover, Teams
| Procedure | Type | Auth | Description |
|-----------|------|------|-------------|
| `createSlack`/`createTelegram`/... | mutation | withPermission | Create notification channel |
| `updateSlack`/`updateTelegram`/... | mutation | withPermission | Update notification channel |
| `testSlackConnection`/`testTelegramConnection`/... | mutation | withPermission | Test notification |
| `remove` | mutation | withPermission | Delete notification |
| `one` | query | withPermission | Get notification |
| `all` | query | withPermission | List all notifications |
| `receiveNotification` | mutation | PUBLIC | Webhook for server threshold alerts |

### 1.24 organization (organization.ts)
| Procedure | Type | Auth | Description |
|-----------|------|------|-------------|
| `create` | mutation | protected | Create organization |
| `all` | query | protected | List user's organizations |
| `one` | query | protected | Get organization |
| `update` | mutation | protected | Update organization |
| `delete` | mutation | protected | Delete organization |
| `inviteMember` | mutation | withPermission | Invite member via email |
| `allInvitations` | query | withPermission | List invitations |
| `removeInvitation` | mutation | withPermission | Remove invitation |
| `updateMemberRole` | mutation | withPermission | Change member role |
| `setDefault` | mutation | protected | Set default organization |
| `active` | query | protected | Get active organization |

### 1.25 patch (patch.ts)
| Procedure | Type | Auth | Description |
|-----------|------|------|-------------|
| `create` | mutation | protected | Create patch (OS update) |
| `one` | query | protected | Get patch |
| `update` | mutation | protected | Update patch |
| `delete` | mutation | protected | Delete patch |

### 1.26 port (port.ts)
| Procedure | Type | Auth | Description |
|-----------|------|------|-------------|
| `create` | mutation | protected | Create port mapping |
| `one` | query | protected | Get port |
| `delete` | mutation | protected | Delete port |
| `update` | mutation | protected | Update port |

### 1.27 postgres (postgres.ts)
| Procedure | Type | Auth | Description |
|-----------|------|------|-------------|
| `create` | mutation | protected | Create Postgres database |
| `one` | query | protected | Get Postgres |
| `start` | mutation | protected | Start Postgres |
| `stop` | mutation | protected | Stop Postgres |
| `saveExternalPort` | mutation | protected | Save external port |
| `deploy` | mutation | protected | Deploy Postgres |
| `deployWithLogs` | subscription | protected | Deploy with log streaming |
| `changeStatus` | mutation | protected | Change container status |
| `remove` | mutation | protected | Delete Postgres |
| `saveEnvironment` | mutation | protected | Save env vars |
| `reload` | mutation | protected | Reload container |
| `update` | mutation | protected | Update config |
| `changePassword` | mutation | protected | Change DB password |
| `move` | mutation | protected | Move to different env |
| `rebuild` | mutation | protected | Rebuild container |
| `search` | query | protected | Search Postgres instances |
| `readLogs` | subscription | protected | Stream logs |

### 1.28 preview-deployment (preview-deployment.ts)
| Procedure | Type | Auth | Description |
|-----------|------|------|-------------|
| `all` | query | protected | List preview deployments |
| `one` | query | protected | Get preview deployment |
| `delete` | mutation | protected | Delete preview deployment |
| `redeploy` | mutation | protected | Redeploy preview |

### 1.29 project (project.ts)
| Procedure | Type | Auth | Description |
|-----------|------|------|-------------|
| `create` | mutation | protected | Create project |
| `one` | query | protected | Get project (with envs + services) |
| `all` | query | protected | List projects |
| `search` | query | protected | Search projects |
| `remove` | mutation | protected | Delete project |
| `update` | mutation | protected | Update project |

### 1.30 redirects (redirects.ts)
| Procedure | Type | Auth | Description |
|-----------|------|------|-------------|
| `create` | mutation | protected | Create redirect rule |
| `one` | query | protected | Get redirect |
| `delete` | mutation | protected | Delete redirect |
| `update` | mutation | protected | Update redirect |

### 1.31 redis (redis.ts)
| Procedure | Type | Auth | Description |
|-----------|------|------|-------------|
| `create` | mutation | protected | Create Redis |
| `one` | query | protected | Get Redis |
| `start` | mutation | protected | Start Redis |
| `reload` | mutation | protected | Reload Redis |
| `stop` | mutation | protected | Stop Redis |
| `saveExternalPort` | mutation | protected | Save external port |
| `deploy` | mutation | protected | Deploy Redis |
| `deployWithLogs` | subscription | protected | Deploy with logs |
| `changeStatus` | mutation | protected | Change status |
| `remove` | mutation | protected | Delete Redis |
| `saveEnvironment` | mutation | protected | Save env vars |
| `update` | mutation | protected | Update config |
| `changePassword` | mutation | protected | Change password |
| `move` | mutation | protected | Move to env |
| `rebuild` | mutation | protected | Rebuild |
| `search` | query | protected | Search |

### 1.32 registry (registry.ts)
| Procedure | Type | Auth | Description |
|-----------|------|------|-------------|
| `create` | mutation | withPermission | Create Docker registry |
| `one` | query | withPermission | Get registry |
| `all` | query | withPermission | List registries |
| `remove` | mutation | withPermission | Delete registry |
| `update` | mutation | withPermission | Update registry |

### 1.33 rollbacks (rollbacks.ts)
| Procedure | Type | Auth | Description |
|-----------|------|------|-------------|
| `delete` | mutation | protected | Delete rollback |
| `rollback` | mutation | protected | Execute rollback |

### 1.34 schedule (schedule.ts)
| Procedure | Type | Auth | Description |
|-----------|------|------|-------------|
| `create` | mutation | protected | Create cron schedule |
| `update` | mutation | protected | Update schedule |
| `delete` | mutation | protected | Delete schedule |
| `list` | query | protected | List schedules |
| `one` | query | protected | Get schedule |

### 1.35 security (security.ts)
| Procedure | Type | Auth | Description |
|-----------|------|------|-------------|
| `create` | mutation | protected | Create security constraint |
| `one` | query | protected | Get security |
| `delete` | mutation | protected | Delete security |
| `update` | mutation | protected | Update security |

### 1.36 server (server.ts)
| Procedure | Type | Auth | Description |
|-----------|------|------|-------------|
| `create` | mutation | withPermission | Create remote server |
| `one` | query | withPermission | Get server |
| `all` | query | withPermission | List servers |
| `remove` | mutation | withPermission | Delete server |
| `update` | mutation | withPermission | Update server config |
| `refresh` | mutation | withPermission | Refresh server status |
| `testConnection` | mutation | withPermission | Test SSH connection |
| `getServerTraefikConfig` | mutation | withPermission | Get server Traefik config |
| `updateServerTraefikConfig` | mutation | withPermission | Update server Traefik config |

### 1.37 settings (settings.ts) - SYSTEM ADMIN
| Procedure | Type | Auth | Description |
|-----------|------|------|-------------|
| `getWebServerSettings` | query | protected | Get web server settings |
| `reloadServer` | mutation | admin | Reload Dokploy server |
| `cleanRedis` | mutation | admin | Flush Redis |
| `reloadRedis` | mutation | admin | Reload Redis container |
| `cleanAllDeploymentQueue` | mutation | admin | Clear deploy queue |
| `reloadTraefik` | mutation | admin | Reload Traefik |
| `toggleDashboard` | mutation | admin | Enable/disable Traefik dashboard |
| `cleanUnusedImages` | mutation | admin | Prune unused images |
| `cleanUnusedVolumes` | mutation | admin | Prune unused volumes |
| `cleanStoppedContainers` | mutation | admin | Remove stopped containers |
| `cleanDockerBuilder` | mutation | admin | Clean Docker builder |
| `cleanDockerPrune` | mutation | admin | Docker system prune |
| `cleanAll` | mutation | admin | Clean all Docker resources |
| `cleanMonitoring` | mutation | admin | Clean monitoring data |
| `getDockerDiskUsage` | query | admin | Get Docker disk usage |
| `saveSSHPrivateKey` | mutation | admin | Save SSH private key |
| `assignDomainServer` | mutation | admin | Set server domain |
| `cleanSSHPrivateKey` | mutation | admin | Remove SSH private key |
| `updateDockerCleanup` | mutation | admin | Toggle scheduled cleanup |
| `readTraefikConfig` | query | admin | Read Traefik main config |
| `updateTraefikConfig` | mutation | admin | Update Traefik config |
| `readWebServerTraefikConfig` | query | admin | Read web server Traefik config |
| `updateWebServerTraefikConfig` | mutation | admin | Update web server Traefik |
| `readMiddlewareTraefikConfig` | query | admin | Read middleware config |
| `updateMiddlewareTraefikConfig` | mutation | admin | Update middleware config |
| `getUpdateData` | mutation | protected | Check for updates |
| `updateServer` | mutation | admin | Update Dokploy server |
| `getDokployVersion` | query | protected | Get current version |
| `getReleaseTag` | query | protected | Get latest release tag |
| `readDirectories` | query | protected | Read directory listing |
| `updateTraefikFile` | mutation | protected | Update Traefik file config |
| `readTraefikFile` | mutation | protected | Read Traefik file config |
| `getIp` | query | protected | Get server public IP |
| `updateServerIp` | mutation | admin | Update server IP |
| `getOpenApiDocument` | query | protected | Get OpenAPI spec |
| `readTraefikEnv` | query | admin | Read Traefik env vars |
| `writeTraefikEnv` | mutation | admin | Write Traefik env vars |
| `haveTraefikDashboardPortEnabled` | query | admin | Check dashboard port |
| `readStatsLogs` | query | protected | Read stats logs |
| `readStats` | query | admin | Read system stats |
| `haveActivateRequests` | query | protected | Check request logging |
| `toggleRequests` | mutation | protected | Toggle request logging |
| `isCloud` | query | PUBLIC | Check if cloud version |
| `isUserSubscribed` | query | protected | Check subscription status |
| `health` | query | PUBLIC | Health check endpoint |
| `checkInfrastructureHealth` | query | admin | Check infra health |
| `setupGPU` | mutation | admin | Setup GPU support |

### 1.38 ssh-key (ssh-key.ts)
| Procedure | Type | Auth | Description |
|-----------|------|------|-------------|
| `create` | mutation | withPermission | Create SSH key |
| `remove` | mutation | withPermission | Delete SSH key |
| `one` | query | withPermission | Get SSH key |
| `all` | query | withPermission | List SSH keys |
| `allForApps` | query | protected | List SSH keys for app config |
| `generate` | mutation | withPermission | Generate SSH keypair |
| `update` | mutation | withPermission | Update SSH key |

### 1.39 stripe (stripe.ts)
| Procedure | Type | Auth | Description |
|-----------|------|------|-------------|
| `getCurrentPlan` | query | protected | Get current subscription plan |
| `getProducts` | query | admin | List Stripe products |
| `createCheckoutSession` | mutation | admin | Create checkout session |
| `createCustomerPortalSession` | mutation | admin | Create customer portal URL |
| `upgradeSubscription` | mutation | admin | Upgrade subscription |
| `canCreateMoreServers` | query | withPermission | Check server limit |
| `updateInvoiceNotifications` | mutation | admin | Toggle invoice emails |
| `getInvoices` | query | admin | List invoices |

### 1.40 swarm (swarm.ts)
| Procedure | Type | Auth | Description |
|-----------|------|------|-------------|
| `getNodes` | query | withPermission | Get swarm nodes |
| `getNodeInfo` | query | withPermission | Get node info |
| `getNodeApps` | query | withPermission | Get node applications |
| `getAppInfos` | query | withPermission | Get app info |
| `getContainerStats` | query | withPermission | Get container stats |

### 1.41 tag (tag.ts)
| Procedure | Type | Auth | Description |
|-----------|------|------|-------------|
| `create` | mutation | withPermission | Create tag |
| `all` | query | protected | List tags |
| `one` | query | protected | Get tag |
| `update` | mutation | withPermission | Update tag |
| `remove` | mutation | withPermission | Delete tag |

### 1.42 user (user.ts)
| Procedure | Type | Auth | Description |
|-----------|------|------|-------------|
| `get` | query | protected | Get current user |
| `update` | mutation | protected | Update user profile |
| `updatePassword` | mutation | protected | Change password |
| `confirm` | mutation | protected | Confirm user (email?) |

### 1.43 volume-backups (volume-backups.ts)
| Procedure | Type | Auth | Description |
|-----------|------|------|-------------|
| `list` | query | protected | List volume backups |
| `create` | mutation | protected | Create volume backup |
| `one` | query | protected | Get volume backup |
| `delete` | mutation | protected | Delete volume backup |
| `update` | mutation | protected | Update volume backup |
| `runManually` | mutation | protected | Run manual volume backup |
| `restoreVolumeBackupWithLogs` | subscription | withPermission | Restore with log streaming |

### 1.44 Proprietary Routers (proprietary/*.ts)
| Router | Procedures |
|--------|-----------|
| `whitelabeling` | CRUD for branding/customization |
| `sso` | SSO configuration |
| `license-key` | Enterprise license management |
| `custom-role` | Custom RBAC roles |
| `audit-log` | Audit log viewing |

---

## 2. DATABASE SCHEMA TABLES

Source: `packages/server/src/db/schema/` and `apps/dokploy/server/db/schema.ts`

### Core Tables
| Table | Description |
|-------|-------------|
| `user` | User accounts |
| `organization` | Organizations |
| `member` | Org membership (user + role) |
| `invitation` | Pending invitations |
| `project` | Projects |
| `environments` | Project environments |
| `servers` | Remote servers |
| `clusters` | Docker clusters |

### Service Tables
| Table | Description |
|-------|-------------|
| `application` | Application services |
| `compose` | Docker compose stacks |
| `postgres` | PostgreSQL databases |
| `mysql` | MySQL databases |
| `mariadb` | MariaDB databases |
| `mongo` | MongoDB databases |
| `redis` | Redis instances |
| `libsql` | LibSQL databases |

### Network Tables
| Table | Description |
|-------|-------------|
| `domain` | Custom domains |
| `certificate` | SSL certificates |
| `redirects` | HTTP redirects |
| `security` | Basic auth/security constraints |
| `port` | Port mappings |

### Infrastructure Tables
| Table | Description |
|-------|-------------|
| `deployments` | Deployment records |
| `rollbacks` | Rollback records |
| `backup` | Backup configurations |
| `mount` | Volume mounts |
| `destination` | S3 backup destinations |
| `sshKey` | SSH keys |
| `registry` | Docker registries |
| `gitProvider` | Git provider configs |
| `github`/`gitlab`/`bitbucket`/`gitea` | Provider-specific configs |
| `notification` | Notification channels |
| `slack`/`telegram`/`discord`/... | Provider-specific notification configs |
| `schedules` | Cron job schedules |
| `tags` | Service tags |
| `patches` | OS patches |
| `ai` | AI provider configs |
| `webServerSettings` | Global web server settings |

---

## 3. SERVICE LAYER

Source: `packages/server/src/services/` (46 files)

### Key Service Files
| File | Functions | Domain |
|------|-----------|--------|
| `application.ts` | createApplication, findApplicationById, removeApplication, updateApplication, deployApplication | Applications |
| `compose.ts` | createCompose, findComposeById, removeCompose, updateCompose, deployCompose | Compose |
| `postgres.ts` | createPostgres, findPostgresById, removePostgresById, updatePostgresById, deployPostgres | Databases |
| `mysql.ts` | createMysql, findMySqlById, removeMySqlById, updateMySqlById, deployMySql | Databases |
| `mariadb.ts` | createMariadb, findMariadbById, removeMariadbById, deployMariadb | Databases |
| `mongo.ts` | createMongo, findMongoById, removeMongoById, deployMongo | Databases |
| `redis.ts` | createRedis, findRedisById, removeRedisById, deployRedis | Databases |
| `libsql.ts` | createLibsql, findLibsqlById, removeLibsqlById, deployLibsql | Databases |
| `server.ts` | findServerById, createServer, removeServer, updateServer, testServerConnection | Servers |
| `project.ts` | createProject, findProjectById, removeProject, updateProject | Projects |
| `domain.ts` | createDomain, findDomainById, removeDomain, updateDomain | Domains |
| `deployment.ts` | findDeploymentById, findAllDeployments*, removeDeployment, updateDeploymentStatus | Deployments |
| `backup.ts` | createBackup, findBackupById, removeBackupById, updateBackupById, scheduleBackup | Backups |
| `destination.ts` | createDestination, findDestinationById, removeDestinationById | Destinations |
| `certificate.ts` | createCertificate, findCertificateById, removeCertificateById | Certificates |
| `ssh-key.ts` | createSshKey, findSSHKeyById, removeSSHKeyById, generateSSHKey | SSH Keys |
| `registry.ts` | createRegistry, findRegistryById, removeRegistryById | Registries |
| `git-provider.ts` | findGitProviderById, getAccessibleGitProviderIds, removeGitProvider | Git |
| `permission.ts` | checkServiceAccess, checkServicePermissionAndAccess, checkPermission, findMemberByUserId, addNewService | Auth/RBAC |
| `notification.ts` | createSlackNotification, sendSlackNotification, ... (per provider) | Notifications |
| `mount.ts` | createMount, findMountById, deleteMount, updateMount | Volumes |
| `schedule.ts` | createSchedule, findScheduleById, updateSchedule, deleteSchedule | Schedules |
| `cluster.ts` | createCluster, findClusterById, removeCluster, refreshCluster | Clusters |
| `license-key.ts` | hasValidLicense | Licensing |

---

## 4. UTILITY LAYER

Source: `packages/server/src/utils/` (50 files)

### Key Utilities
| File | Purpose |
|------|---------|
| `process/execAsync.ts` | `execAsync()`, `execAsyncRemote()` - shell execution |
| `process/spawnAsync.ts` | `spawnAsync()` - process spawning |
| `backup.ts` | `schedule()`, `removeJob()`, `updateJob()` - cron management |
| `deploy.ts` | `deploy()`, `fetchDeployApiJobs()` - deployment orchestration |
| `docker/docker.ts` | `getContainerLogs()`, `getServiceContainer()`, `getAllContainerStats()` |
| `docker/monitoring.ts` | Container stats, resource monitoring |
| `backups/compose.ts` | `runComposeBackup()`, `restoreComposeBackup()` |
| `backups/utils.ts` | `getS3Credentials()`, `normalizeS3Path()` |
| `restore.ts` | `restorePostgresBackup()`, `restoreMongoBackup()`, etc. |
| `traefik/traefik.ts` | `readConfig()`, `writeConfig()`, `writeMainConfig()` |
| `docker/constants.ts` | Docker image tags, paths |
| `notifications/*.ts` | Per-provider notification sending |
| `git/*.ts` | Git clone/pull operations |
| `docker/compose.ts` | Docker compose operations |

---

## 5. SETUP / INITIALIZATION

Source: `packages/server/src/setup/` (9 files)

### Setup Sequence
1. `setup.ts` - Main setup entry point
2. Database initialization (Drizzle ORM)
3. Admin user creation (first-run)
4. Traefik container setup
5. Redis container setup  
6. Web server settings initialization
7. File system paths creation
8. Cron job initialization (backup schedules, cleanup)
9. Docker network creation

---

## 6. WEBSOCKET / SUBSCRIPTIONS

Dokploy uses **tRPC subscriptions** for real-time log streaming:

### Subscription Endpoints
| Router | Procedure | Stream Type |
|--------|-----------|-------------|
| `application` | `readLogs` | Container log stream |
| `compose` | `readLogs` | Compose log stream |
| `postgres` | `readLogs` | DB container log stream |
| `mysql` | `readLogs` | DB container log stream |
| `mariadb` | `deployWithLogs` | Deploy log stream |
| `mongo` | `readLogs` | DB container log stream |
| `redis` | `deployWithLogs` | Deploy log stream |
| `volume-backups` | `restoreVolumeBackupWithLogs` | Restore log stream |

### External Webhooks
| Endpoint | Auth | Description |
|----------|------|-------------|
| `notification.receiveNotification` | PUBLIC | Server threshold alerts (CPU/Memory) |
| Stripe webhooks | PUBLIC | Payment/subscription events |

---

## 7. REST API (OpenAPI)

The project generates an OpenAPI spec at `/Users/hmziq/ps/oxploy/dokploy/openapi.json` (~48K lines).
This is generated from the tRPC router via `@dokploy/trpc-openapi`.

The OpenAPI spec maps tRPC procedures to REST endpoints:
- Queries → GET
- Mutations → POST
- Subscriptions → WebSocket

Most routes follow the pattern: `/api/trpc/{router}.{procedure}`

Notable explicit REST overrides:
- `swarm.getAppInfos` → POST `/drop-deployment` (disabled)

---

## 8. RUST IMPLEMENTATION NOTES

### Recommended Crate Structure
```
oxploy-api/
├── src/
│   ├── main.rs           # Server setup, DB pool
│   ├── config.rs         # Environment config
│   ├── db/
│   │   ├── mod.rs        # Schema definitions (Drizzle → SQLx/SeaORM)
│   │   ├── user.rs
│   │   ├── organization.rs
│   │   ├── application.rs
│   │   ├── compose.rs
│   │   ├── postgres_db.rs
│   │   ├── ...
│   ├── routers/
│   │   ├── mod.rs        # Router aggregation
│   │   ├── admin.rs
│   │   ├── application.rs
│   │   ├── compose.rs
│   │   ├── ...
│   ├── services/
│   │   ├── mod.rs
│   │   ├── application.rs
│   │   ├── deployment.rs
│   │   ├── backup.rs
│   │   ├── docker.rs
│   │   ├── ...
│   ├── auth/
│   │   ├── mod.rs        # JWT auth middleware
│   │   ├── rbac.rs       # Permission checking
│   │   └── session.rs
│   ├── ws/
│   │   ├── mod.rs        # WebSocket handler
│   │   └── logs.rs       # Log streaming
│   └── utils/
│       ├── mod.rs
│       ├── exec.rs       # Command execution
│       ├── docker.rs     # Docker API client
│       ├── traefik.rs    # Traefik config management
│       └── git.rs        # Git operations
```

### Key Framework Choices for Rust
- **Web**: `axum` (with `axum-extra` for tRPC-like routing)
- **DB**: `sqlx` (async, compile-time checked SQL)
- **Auth**: `jsonwebtoken` + tower middleware
- **Docker**: `bollard` (async Docker API)
- **Validation**: `validator` derive macros
- **WebSocket**: `axum::extract::ws`
- **Background Jobs**: `tokio-cron-scheduler` + `tokio` tasks
- **Serialization**: `serde` + `serde_json`

### Total Endpoint Count
- **48 router files** (including proprietary)
- **~350+ individual tRPC procedures** (queries + mutations + subscriptions)
- **7 subscription endpoints** (log streaming)
- **2 public webhook endpoints**

### Common Patterns
1. **Permission-based access**: Most routes use `withPermission(resource, action)` 
   - Resources: application, compose, deployment, backup, destination, server, 
     certificate, notification, sshKeys, gitProviders, member, tag, volumeBackup
   - Actions: create, read, update, delete, cancel (deployment-specific)

2. **Service-scoped permissions**: Database service routes use 
   `checkServicePermissionAndAccess(ctx, serviceId, { deployment: ["read"] })`

3. **Organization scoping**: Most list queries filter by `ctx.session.activeOrganizationId`

4. **Dual-mode (IS_CLOUD)**: Many procedures check `IS_CLOUD` to route between 
   local execution and remote server execution

5. **Audit trail**: Most mutations call `audit(ctx, { action, resourceType, resourceId })`
