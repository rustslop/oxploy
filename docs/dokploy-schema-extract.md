# Dokploy Database Schema Reference

Generated from: `dokploy/packages/server/src/db/schema/`

Source: 45 schema files using Drizzle ORM with PostgreSQL.

---

## Table of Contents

1. [Enums (pgEnum)](#enums-pgenum)
2. [Tables (pgTable)](#tables-pgtable)
3. [Relations](#relations)
4. [Shared Types](#shared-types)

---

## 1. ENUMS (pgEnum)

| Enum Name | Values |
|-----------|--------|
| `applicationStatus` | `idle`, `running`, `done`, `error` |
| `certificateType` | `letsencrypt`, `none`, `custom` |
| `triggerType` | `push`, `tag` |
| `sqldNode` | `primary`, `replica` |
| `sourceType` | `docker`, `git`, `github`, `gitlab`, `bitbucket`, `gitea`, `drop` |
| `buildType` | `dockerfile`, `heroku_buildpacks`, `paketo_buildpacks`, `nixpacks`, `static`, `railpack` |
| `sourceTypeCompose` | `git`, `github`, `gitlab`, `bitbucket`, `gitea`, `raw` |
| `composeType` | `docker-compose`, `stack` |
| `deploymentStatus` | `running`, `done`, `error`, `cancelled` |
| `domainType` | `compose`, `application`, `preview` |
| `databaseType` | `postgres`, `mariadb`, `mysql`, `mongo`, `web-server`, `libsql` |
| `backupType` | `database`, `compose` |
| `gitProviderType` | `github`, `gitlab`, `bitbucket`, `gitea` |
| `serviceType` | `application`, `postgres`, `mysql`, `mariadb`, `mongo`, `redis`, `compose`, `libsql` |
| `mountType` | `bind`, `volume`, `file` |
| `protocolType` | `tcp`, `udp` |
| `publishModeType` | `ingress`, `host` |
| `notificationType` | `slack`, `telegram`, `discord`, `email`, `resend`, `gotify`, `ntfy`, `mattermost`, `pushover`, `custom`, `lark`, `teams` |
| `patchType` | `create`, `update`, `delete` |
| `serverStatus` | `active`, `inactive` |
| `serverType` | `deploy`, `build` |
| `scheduleType` | `application`, `compose`, `server`, `dokploy-server` |
| `shellType` | `bash`, `sh` |
| `registryType` (RegistryType) | `selfHosted`, `cloud` |

---

## 2. TABLES (pgTable)

### 2.1 `user` (DB table: `user`)

**Primary Key:** `id` (text)

| Column | Type | Constraints | Notes |
|--------|------|-------------|-------|
| id | text | PK, not null, default nanoid | |
| firstName | text | not null, default `""` | |
| lastName | text | not null, default `""` | |
| isRegistered | boolean | not null, default false | |
| expirationDate | text | not null, default now ISO | |
| createdAt2 | text | not null, default now ISO | DB col: `createdAt` |
| createdAt | timestamp | defaultNow | DB col: `created_at` |
| twoFactorEnabled | boolean | | |
| email | text | not null, unique | |
| emailVerified | boolean | not null | |
| image | text | | |
| banned | boolean | | |
| banReason | text | | |
| banExpires | timestamp | | |
| updatedAt | timestamp | not null | |
| role | text | not null, default `"user"` | |
| enablePaidFeatures | boolean | not null, default false | |
| allowImpersonation | boolean | not null, default false | |
| enableEnterpriseFeatures | boolean | not null, default false | |
| licenseKey | text | | |
| isValidEnterpriseLicense | boolean | not null, default false | |
| stripeCustomerId | text | | |
| stripeSubscriptionId | text | | |
| serversQuantity | integer | not null, default 0 | |
| sendInvoiceNotifications | boolean | not null, default false | |
| isEnterpriseCloud | boolean | not null, default false | |
| trustedOrigins | text[] | | |
| bookmarkedTemplates | text[] | default empty array | |

---

### 2.2 `account` (DB table: `account`)

**Primary Key:** `id` (text)

| Column | Type | Constraints | Notes |
|--------|------|-------------|-------|
| id | text | PK, default nanoid | |
| accountId | text | not null, default nanoid | DB col: `account_id` |
| providerId | text | not null | DB col: `provider_id` |
| userId | text | not null, FK -> user.id (cascade) | DB col: `user_id` |
| accessToken | text | | |
| refreshToken | text | | |
| idToken | text | | |
| accessTokenExpiresAt | timestamp | | |
| refreshTokenExpiresAt | timestamp | | |
| scope | text | | |
| password | text | | |
| is2FAEnabled | boolean | not null, default false | |
| createdAt | timestamp | not null | |
| updatedAt | timestamp | not null | |
| resetPasswordToken | text | | |
| resetPasswordExpiresAt | text | | |
| confirmationToken | text | | |
| confirmationExpiresAt | text | | |

---

### 2.3 `verification` (DB table: `verification`)

**Primary Key:** `id` (text)

| Column | Type | Constraints |
|--------|------|-------------|
| id | text | PK |
| identifier | text | not null |
| value | text | not null |
| expiresAt | timestamp | not null |
| createdAt | timestamp | |
| updatedAt | timestamp | |

---

### 2.4 `organization` (DB table: `organization`)

**Primary Key:** `id` (text)

| Column | Type | Constraints |
|--------|------|-------------|
| id | text | PK, default nanoid |
| name | text | not null |
| slug | text | unique |
| logo | text | |
| createdAt | timestamp | not null |
| metadata | text | |
| ownerId | text | not null, FK -> user.id (cascade) |

---

### 2.5 `organization_role` (DB table: `organization_role`)

**Primary Key:** `id` (text)

| Column | Type | Constraints |
|--------|------|-------------|
| id | text | PK, default nanoid |
| organizationId | text | not null, FK -> organization.id (cascade) |
| role | text | not null |
| permission | text | not null |
| createdAt | timestamp | not null, defaultNow |
| updatedAt | timestamp | $onUpdate |

**Indexes:** `organizationRole_organizationId_idx`, `organizationRole_role_idx`

---

### 2.6 `member` (DB table: `member`)

**Primary Key:** `id` (text)

| Column | Type | Constraints |
|--------|------|-------------|
| id | text | PK, default nanoid |
| organizationId | text | not null, FK -> organization.id (cascade) |
| userId | text | not null, FK -> user.id (cascade) |
| role | text | not null | type: `"owner" \| "member" \| "admin"` |
| createdAt | timestamp | not null |
| teamId | text | |
| isDefault | boolean | not null, default false |
| canCreateProjects | boolean | not null, default false |
| canAccessToSSHKeys | boolean | not null, default false |
| canCreateServices | boolean | not null, default false |
| canDeleteProjects | boolean | not null, default false |
| canDeleteServices | boolean | not null, default false |
| canAccessToDocker | boolean | not null, default false |
| canAccessToAPI | boolean | not null, default false |
| canAccessToGitProviders | boolean | not null, default false |
| canAccessToTraefikFiles | boolean | not null, default false |
| canDeleteEnvironments | boolean | not null, default false |
| canCreateEnvironments | boolean | not null, default false |
| accessedProjects | text[] | not null, default empty |
| accessedEnvironments | text[] | not null, default empty |
| accessedServices | text[] | not null, default empty |
| accessedGitProviders | text[] | not null, default empty |
| accessedServers | text[] | not null, default empty |

---

### 2.7 `invitation` (DB table: `invitation`)

**Primary Key:** `id` (text)

| Column | Type | Constraints |
|--------|------|-------------|
| id | text | PK |
| organizationId | text | not null, FK -> organization.id (cascade) |
| email | text | not null |
| role | text | type: `"owner" \| "member" \| "admin"` |
| status | text | not null |
| expiresAt | timestamp | not null |
| inviterId | text | not null, FK -> user.id (cascade) |
| teamId | text | |
| createdAt | timestamp | not null, defaultNow |

---

### 2.8 `two_factor` (DB table: `two_factor`)

**Primary Key:** `id` (text)

| Column | Type | Constraints |
|--------|------|-------------|
| id | text | PK |
| secret | text | not null |
| backupCodes | text | not null |
| userId | text | not null, FK -> user.id (cascade) |

---

### 2.9 `apikey` (DB table: `apikey`)

**Primary Key:** `id` (text)

| Column | Type | Constraints |
|--------|------|-------------|
| id | text | PK |
| name | text | |
| start | text | |
| prefix | text | |
| key | text | not null |
| configId | text | not null, default `"default"` |
| referenceId | text | not null, FK -> user.id (cascade) |
| refillInterval | integer | |
| refillAmount | integer | |
| lastRefillAt | timestamp | |
| enabled | boolean | |
| rateLimitEnabled | boolean | |
| rateLimitTimeWindow | integer | |
| rateLimitMax | integer | |
| requestCount | integer | |
| remaining | integer | |
| lastRequest | timestamp | |
| expiresAt | timestamp | |
| createdAt | timestamp | not null |
| updatedAt | timestamp | not null |
| permissions | text | |
| metadata | text | |

---

### 2.10 `session` (DB table: `session`)

**Primary Key:** `id` (text)

| Column | Type | Constraints |
|--------|------|-------------|
| id | text | PK |
| expiresAt | timestamp | not null |
| token | text | not null, unique |
| createdAt | timestamp | not null |
| updatedAt | timestamp | not null |
| ipAddress | text | |
| userAgent | text | |
| userId | text | not null, FK -> user.id (cascade) |
| impersonatedBy | text | |
| activeOrganizationId | text | |

---

### 2.11 `sso_provider` (DB table: `sso_provider`)

**Primary Key:** `id` (text)

| Column | Type | Constraints |
|--------|------|-------------|
| id | text | PK |
| issuer | text | not null |
| oidcConfig | text | JSON string |
| samlConfig | text | JSON string |
| providerId | text | not null, unique |
| userId | text | FK -> user.id (cascade) |
| organizationId | text | FK -> organization.id (cascade) |
| domain | text | not null |
| createdAt | timestamp | not null, defaultNow |

---

### 2.12 `project` (DB table: `project`)

**Primary Key:** `projectId` (text)

| Column | Type | Constraints |
|--------|------|-------------|
| projectId | text | PK, not null, default nanoid |
| name | text | not null |
| description | text | |
| createdAt | text | not null, default now ISO |
| organizationId | text | not null, FK -> organization.id (cascade) |
| env | text | not null, default `""` |

---

### 2.13 `environment` (DB table: `environment`)

**Primary Key:** `environmentId` (text)

| Column | Type | Constraints |
|--------|------|-------------|
| environmentId | text | PK, not null, default nanoid |
| name | text | not null |
| description | text | |
| createdAt | text | not null, default now ISO |
| env | text | not null, default `""` |
| projectId | text | not null, FK -> project.projectId (cascade) |
| isDefault | boolean | not null, default false |

---

### 2.14 `application` (DB table: `application`)

**Primary Key:** `applicationId` (text)

| Column | Type | Constraints |
|--------|------|-------------|
| applicationId | text | PK, not null, default nanoid |
| name | text | not null |
| appName | text | not null, unique, default generated |
| description | text | |
| env | text | |
| previewEnv | text | |
| watchPaths | text[] | |
| previewBuildArgs | text | |
| previewBuildSecrets | text | |
| previewLabels | text[] | |
| previewWildcard | text | |
| previewPort | integer | default 3000 |
| previewHttps | boolean | not null, default false |
| previewPath | text | default `"/"` |
| previewCertificateType | certificateType | not null, default `"none"` |
| previewCustomCertResolver | text | |
| previewLimit | integer | default 3 |
| isPreviewDeploymentsActive | boolean | default false |
| previewRequireCollaboratorPermissions | boolean | default true |
| rollbackActive | boolean | default false |
| buildArgs | text | |
| buildSecrets | text | |
| memoryReservation | text | |
| memoryLimit | text | |
| cpuReservation | text | |
| cpuLimit | text | |
| title | text | |
| enabled | boolean | |
| subtitle | text | |
| command | text | |
| args | text[] | |
| icon | text | |
| refreshToken | text | default nanoid |
| sourceType | sourceType | not null, default `"github"` |
| cleanCache | boolean | default false |
| repository | text | |
| owner | text | |
| branch | text | |
| buildPath | text | default `"/"` |
| triggerType | triggerType | default `"push"` |
| autoDeploy | boolean | default true |
| gitlabProjectId | integer | |
| gitlabRepository | text | |
| gitlabOwner | text | |
| gitlabBranch | text | |
| gitlabBuildPath | text | default `"/"` |
| gitlabPathNamespace | text | |
| giteaRepository | text | |
| giteaOwner | text | |
| giteaBranch | text | |
| giteaBuildPath | text | default `"/"` |
| bitbucketRepository | text | |
| bitbucketRepositorySlug | text | |
| bitbucketOwner | text | |
| bitbucketBranch | text | |
| bitbucketBuildPath | text | default `"/"` |
| username | text | |
| password | text | |
| dockerImage | text | |
| registryUrl | text | |
| customGitUrl | text | |
| customGitBranch | text | |
| customGitBuildPath | text | |
| customGitSSHKeyId | text | FK -> sshKeys.sshKeyId (set null) |
| enableSubmodules | boolean | not null, default false |
| dockerfile | text | default `"Dockerfile"` |
| dockerContextPath | text | |
| dockerBuildStage | text | |
| dropBuildPath | text | |
| healthCheckSwarm | json | HealthCheckSwarm |
| restartPolicySwarm | json | RestartPolicySwarm |
| placementSwarm | json | PlacementSwarm |
| updateConfigSwarm | json | UpdateConfigSwarm |
| rollbackConfigSwarm | json | UpdateConfigSwarm |
| modeSwarm | json | ServiceModeSwarm |
| labelsSwarm | json | LabelsSwarm |
| networkSwarm | json | NetworkSwarm[] |
| stopGracePeriodSwarm | bigint | |
| endpointSpecSwarm | json | EndpointSpecSwarm |
| ulimitsSwarm | json | UlimitsSwarm |
| replicas | integer | not null, default 1 |
| applicationStatus | applicationStatus | not null, default `"idle"` |
| buildType | buildType | not null, default `"nixpacks"` |
| railpackVersion | text | default `"0.15.4"` |
| herokuVersion | text | default `"24"` |
| publishDirectory | text | |
| isStaticSpa | boolean | |
| createEnvFile | boolean | not null, default true |
| createdAt | text | not null, default now ISO |
| registryId | text | FK -> registry.registryId (set null) |
| rollbackRegistryId | text | FK -> registry.registryId (set null) |
| environmentId | text | not null, FK -> environments.environmentId (cascade) |
| githubId | text | FK -> github.githubId (set null) |
| gitlabId | text | FK -> gitlab.gitlabId (set null) |
| giteaId | text | FK -> gitea.giteaId (set null) |
| bitbucketId | text | FK -> bitbucket.bitbucketId (set null) |
| serverId | text | FK -> server.serverId (cascade) |
| buildServerId | text | FK -> server.serverId (set null) |
| buildRegistryId | text | FK -> registry.registryId (set null) |

---

### 2.15 `compose` (DB table: `compose`)

**Primary Key:** `composeId` (text)

| Column | Type | Constraints |
|--------|------|-------------|
| composeId | text | PK, not null, default nanoid |
| name | text | not null |
| appName | text | not null, default generated |
| description | text | |
| env | text | |
| composeFile | text | not null, default `""` |
| refreshToken | text | default nanoid |
| sourceType | sourceTypeCompose | not null, default `"github"` |
| composeType | composeType | not null, default `"docker-compose"` |
| repository | text | |
| owner | text | |
| branch | text | |
| autoDeploy | boolean | default true |
| gitlabProjectId | integer | |
| gitlabRepository | text | |
| gitlabOwner | text | |
| gitlabBranch | text | |
| gitlabPathNamespace | text | |
| bitbucketRepository | text | |
| bitbucketRepositorySlug | text | |
| bitbucketOwner | text | |
| bitbucketBranch | text | |
| giteaRepository | text | |
| giteaOwner | text | |
| giteaBranch | text | |
| customGitUrl | text | |
| customGitBranch | text | |
| customGitSSHKeyId | text | FK -> sshKeys.sshKeyId (set null) |
| command | text | not null, default `""` |
| enableSubmodules | boolean | not null, default false |
| composePath | text | not null, default `"./docker-compose.yml"` |
| suffix | text | not null, default `""` |
| randomize | boolean | not null, default false |
| isolatedDeployment | boolean | not null, default false |
| isolatedDeploymentsVolume | boolean | not null, default false |
| triggerType | triggerType | default `"push"` |
| composeStatus | applicationStatus | not null, default `"idle"` |
| environmentId | text | not null, FK -> environments.environmentId (cascade) |
| createdAt | text | not null, default now ISO |
| watchPaths | text[] | |
| githubId | text | FK -> github.githubId (set null) |
| gitlabId | text | FK -> gitlab.gitlabId (set null) |
| bitbucketId | text | FK -> bitbucket.bitbucketId (set null) |
| giteaId | text | FK -> gitea.giteaId (set null) |
| serverId | text | FK -> server.serverId (cascade) |

---

### 2.16 `deployment` (DB table: `deployment`)

**Primary Key:** `deploymentId` (text)

| Column | Type | Constraints |
|--------|------|-------------|
| deploymentId | text | PK, not null, default nanoid |
| title | text | not null |
| description | text | |
| status | deploymentStatus | default `"running"` |
| logPath | text | not null |
| pid | text | |
| applicationId | text | FK -> applications.applicationId (cascade) |
| composeId | text | FK -> compose.composeId (cascade) |
| serverId | text | FK -> server.serverId (cascade) |
| isPreviewDeployment | boolean | default false |
| previewDeploymentId | text | FK -> previewDeployments.previewDeploymentId (cascade) |
| createdAt | text | not null, default now ISO |
| startedAt | text | |
| finishedAt | text | |
| errorMessage | text | |
| scheduleId | text | FK -> schedules.scheduleId (cascade) |
| backupId | text | FK -> backups.backupId (cascade) |
| rollbackId | text | FK -> rollbacks.rollbackId (cascade) |
| volumeBackupId | text | FK -> volumeBackups.volumeBackupId (cascade) |
| buildServerId | text | FK -> server.serverId (cascade) |

---

### 2.17 `domain` (DB table: `domain`)

**Primary Key:** `domainId` (text)

| Column | Type | Constraints |
|--------|------|-------------|
| domainId | text | PK, not null, default nanoid |
| host | text | not null |
| https | boolean | not null, default false |
| port | integer | default 3000 |
| customEntrypoint | text | |
| path | text | default `"/"` |
| serviceName | text | |
| domainType | domainType | default `"application"` |
| uniqueConfigKey | serial | |
| createdAt | text | not null, default now ISO |
| composeId | text | FK -> compose.composeId (cascade) |
| customCertResolver | text | |
| applicationId | text | FK -> applications.applicationId (cascade) |
| previewDeploymentId | text | FK -> previewDeployments.previewDeploymentId (cascade) |
| certificateType | certificateType | not null, default `"none"` |
| internalPath | text | default `"/"` |
| stripPath | boolean | not null, default false |
| middlewares | text[] | default empty |

---

### 2.18 `preview_deployments` (DB table: `preview_deployments`)

**Primary Key:** `previewDeploymentId` (text)

| Column | Type | Constraints |
|--------|------|-------------|
| previewDeploymentId | text | PK, not null, default nanoid |
| branch | text | not null |
| pullRequestId | text | not null |
| pullRequestNumber | text | not null |
| pullRequestURL | text | not null |
| pullRequestTitle | text | not null |
| pullRequestCommentId | text | not null |
| previewStatus | applicationStatus | not null, default `"idle"` |
| appName | text | not null, unique, default generated |
| applicationId | text | not null, FK -> applications.applicationId (cascade) |
| domainId | text | FK -> domains.domainId (cascade) |
| createdAt | text | not null, default now ISO |
| expiresAt | text | |

---

### 2.19 `server` (DB table: `server`)

**Primary Key:** `serverId` (text)

| Column | Type | Constraints |
|--------|------|-------------|
| serverId | text | PK, not null, default nanoid |
| name | text | not null |
| description | text | |
| ipAddress | text | not null |
| port | integer | not null |
| username | text | not null, default `"root"` |
| appName | text | not null, default generated |
| enableDockerCleanup | boolean | not null, default false |
| createdAt | text | not null |
| organizationId | text | not null, FK -> organization.id (cascade) |
| serverStatus | serverStatus | not null, default `"active"` |
| serverType | serverType | not null, default `"deploy"` |
| command | text | not null, default `""` |
| sshKeyId | text | FK -> sshKeys.sshKeyId (set null) |
| metricsConfig | jsonb | typed (server monitoring config), not null, default object |

**metricsConfig type:**
```
{
  server: { type, refreshRate, port, token, urlCallback, retentionDays, cronJob, thresholds: { cpu, memory } },
  containers: { refreshRate, services: { include[], exclude[] } }
}
```

---

### 2.20 `git_provider` (DB table: `git_provider`)

**Primary Key:** `gitProviderId` (text)

| Column | Type | Constraints |
|--------|------|-------------|
| gitProviderId | text | PK, not null, default nanoid |
| name | text | not null |
| providerType | gitProviderType | not null, default `"github"` |
| createdAt | text | not null, default now ISO |
| organizationId | text | not null, FK -> organization.id (cascade) |
| userId | text | not null, FK -> user.id (cascade) |
| sharedWithOrganization | boolean | not null, default false |

---

### 2.21 `github` (DB table: `github`)

**Primary Key:** `githubId` (text)

| Column | Type | Constraints |
|--------|------|-------------|
| githubId | text | PK, not null, default nanoid |
| githubAppName | text | |
| githubAppId | integer | |
| githubClientId | text | |
| githubClientSecret | text | |
| githubInstallationId | text | |
| githubPrivateKey | text | |
| githubWebhookSecret | text | |
| gitProviderId | text | not null, FK -> gitProvider.gitProviderId (cascade) |

---

### 2.22 `gitlab` (DB table: `gitlab`)

**Primary Key:** `gitlabId` (text)

| Column | Type | Constraints |
|--------|------|-------------|
| gitlabId | text | PK, not null, default nanoid |
| gitlabUrl | text | not null, default `"https://gitlab.com"` |
| gitlabInternalUrl | text | |
| applicationId | text | DB col: `application_id` |
| redirectUri | text | DB col: `redirect_uri` |
| secret | text | |
| accessToken | text | |
| refreshToken | text | |
| groupName | text | |
| expiresAt | integer | |
| gitProviderId | text | not null, FK -> gitProvider.gitProviderId (cascade) |

---

### 2.23 `gitea` (DB table: `gitea`)

**Primary Key:** `giteaId` (text)

| Column | Type | Constraints |
|--------|------|-------------|
| giteaId | text | PK, not null, default nanoid |
| giteaUrl | text | not null, default `"https://gitea.com"` |
| giteaInternalUrl | text | |
| redirectUri | text | DB col: `redirect_uri` |
| clientId | text | DB col: `client_id` |
| clientSecret | text | DB col: `client_secret` |
| gitProviderId | text | not null, FK -> gitProvider.gitProviderId (cascade) |
| accessToken | text | |
| refreshToken | text | |
| expiresAt | integer | |
| scopes | text | default `"repo,repo:status,read:user,read:org"` |
| lastAuthenticatedAt | integer | |

---

### 2.24 `bitbucket` (DB table: `bitbucket`)

**Primary Key:** `bitbucketId` (text)

| Column | Type | Constraints |
|--------|------|-------------|
| bitbucketId | text | PK, not null, default nanoid |
| bitbucketUsername | text | |
| bitbucketEmail | text | |
| appPassword | text | |
| apiToken | text | |
| bitbucketWorkspaceName | text | |
| gitProviderId | text | not null, FK -> gitProvider.gitProviderId (cascade) |

---

### 2.25 `registry` (DB table: `registry`)

**Primary Key:** `registryId` (text)

| Column | Type | Constraints |
|--------|------|-------------|
| registryId | text | PK, not null, default nanoid |
| registryName | text | not null |
| imagePrefix | text | |
| username | text | not null |
| password | text | not null |
| registryUrl | text | not null, default `""` |
| createdAt | text | not null, default now ISO |
| registryType | registryType | not null, default `"cloud"` |
| organizationId | text | not null, FK -> organization.id (cascade) |

---

### 2.26 `ssh-key` (DB table: `ssh-key`)

**Primary Key:** `sshKeyId` (text)

| Column | Type | Constraints |
|--------|------|-------------|
| sshKeyId | text | PK, not null, default nanoid |
| privateKey | text | not null, default `""` |
| publicKey | text | not null |
| name | text | not null |
| description | text | |
| createdAt | text | not null, default now ISO |
| lastUsedAt | text | |
| organizationId | text | not null, FK -> organization.id (cascade) |

---

### 2.27 `destination` (DB table: `destination`)

**Primary Key:** `destinationId` (text)

| Column | Type | Constraints |
|--------|------|-------------|
| destinationId | text | PK, not null, default nanoid |
| name | text | not null |
| provider | text | |
| accessKey | text | not null |
| secretAccessKey | text | not null |
| bucket | text | not null |
| region | text | not null |
| endpoint | text | not null |
| additionalFlags | text[] | |
| organizationId | text | not null, FK -> organization.id (cascade) |
| createdAt | timestamp | not null, defaultNow |

---

### 2.28 `backup` (DB table: `backup`)

**Primary Key:** `backupId` (text)

| Column | Type | Constraints |
|--------|------|-------------|
| backupId | text | PK, not null, default nanoid |
| appName | text | not null, unique, default generated |
| schedule | text | not null |
| enabled | boolean | |
| database | text | not null |
| prefix | text | not null |
| serviceName | text | |
| destinationId | text | not null, FK -> destinations.destinationId (cascade) |
| keepLatestCount | integer | |
| backupType | backupType | not null, default `"database"` |
| databaseType | databaseType | not null |
| composeId | text | FK -> compose.composeId (cascade) |
| postgresId | text | FK -> postgres.postgresId (cascade) |
| mariadbId | text | FK -> mariadb.mariadbId (cascade) |
| mysqlId | text | FK -> mysql.mysqlId (cascade) |
| mongoId | text | FK -> mongo.mongoId (cascade) |
| libsqlId | text | FK -> libsql.libsqlId (cascade) |
| userId | text | FK -> user.id |
| metadata | jsonb | typed backup metadata |

---

### 2.29 `volume_backup` (DB table: `volume_backup`)

**Primary Key:** `volumeBackupId` (text)

| Column | Type | Constraints |
|--------|------|-------------|
| volumeBackupId | text | PK, not null, default nanoid |
| name | text | not null |
| volumeName | text | not null |
| prefix | text | not null |
| serviceType | serviceType | not null, default `"application"` |
| appName | text | not null, default generated |
| serviceName | text | |
| turnOff | boolean | not null, default false |
| cronExpression | text | not null |
| keepLatestCount | integer | |
| enabled | boolean | |
| applicationId | text | FK -> applications.applicationId (cascade) |
| postgresId | text | FK -> postgres.postgresId (cascade) |
| mariadbId | text | FK -> mariadb.mariadbId (cascade) |
| mongoId | text | FK -> mongo.mongoId (cascade) |
| mysqlId | text | FK -> mysql.mysqlId (cascade) |
| redisId | text | FK -> redis.redisId (cascade) |
| libsqlId | text | FK -> libsql.libsqlId (cascade) |
| composeId | text | FK -> compose.composeId (cascade) |
| createdAt | text | not null, default now ISO |
| destinationId | text | not null, FK -> destinations.destinationId (cascade) |

---

### 2.30 `postgres` (DB table: `postgres`)

**Primary Key:** `postgresId` (text)

| Column | Type | Constraints |
|--------|------|-------------|
| postgresId | text | PK, not null, default nanoid |
| name | text | not null |
| appName | text | not null, unique, default generated |
| databaseName | text | not null |
| databaseUser | text | not null |
| databasePassword | text | not null |
| description | text | |
| dockerImage | text | not null |
| command | text | |
| args | text[] | |
| env | text | |
| memoryReservation | text | |
| externalPort | integer | |
| memoryLimit | text | |
| cpuReservation | text | |
| cpuLimit | text | |
| applicationStatus | applicationStatus | not null, default `"idle"` |
| healthCheckSwarm | json | HealthCheckSwarm |
| restartPolicySwarm | json | RestartPolicySwarm |
| placementSwarm | json | PlacementSwarm |
| updateConfigSwarm | json | UpdateConfigSwarm |
| rollbackConfigSwarm | json | UpdateConfigSwarm |
| modeSwarm | json | ServiceModeSwarm |
| labelsSwarm | json | LabelsSwarm |
| networkSwarm | json | NetworkSwarm[] |
| stopGracePeriodSwarm | bigint | |
| endpointSpecSwarm | json | EndpointSpecSwarm |
| ulimitsSwarm | json | UlimitsSwarm |
| replicas | integer | not null, default 1 |
| createdAt | text | not null, default now ISO |
| environmentId | text | not null, FK -> environments.environmentId (cascade) |
| serverId | text | FK -> server.serverId (cascade) |

---

### 2.31 `mysql` (DB table: `mysql`)

**Primary Key:** `mysqlId` (text)

Same columns as `postgres` table plus:
- `databaseRootPassword` (text, DB col: `rootPassword`, not null)
- Same swarm config columns as postgres
- Same FK columns (environmentId, serverId)

---

### 2.32 `mariadb` (DB table: `mariadb`)

**Primary Key:** `mariadbId` (text)

Same structure as `mysql` (same columns: name, appName, description, databaseName, databaseUser, databasePassword, databaseRootPassword, dockerImage, command, args, env, memory*, cpu*, externalPort, swarm configs, replicas, createdAt, environmentId, serverId).

---

### 2.33 `mongo` (DB table: `mongo`)

**Primary Key:** `mongoId` (text)

| Column | Type | Constraints |
|--------|------|-------------|
| mongoId | text | PK, not null, default nanoid |
| name | text | not null |
| appName | text | not null, unique, default generated |
| description | text | |
| databaseUser | text | not null |
| databasePassword | text | not null |
| dockerImage | text | not null, default `"mongo:8"` |
| command | text | |
| args | text[] | |
| env | text | |
| memoryReservation | text | |
| memoryLimit | text | |
| cpuReservation | text | |
| cpuLimit | text | |
| externalPort | integer | |
| applicationStatus | applicationStatus | not null, default `"idle"` |
| healthCheckSwarm | json | HealthCheckSwarm |
| restartPolicySwarm | json | RestartPolicySwarm |
| placementSwarm | json | PlacementSwarm |
| updateConfigSwarm | json | UpdateConfigSwarm |
| rollbackConfigSwarm | json | UpdateConfigSwarm |
| modeSwarm | json | ServiceModeSwarm |
| labelsSwarm | json | LabelsSwarm |
| networkSwarm | json | NetworkSwarm[] |
| stopGracePeriodSwarm | bigint | |
| endpointSpecSwarm | json | EndpointSpecSwarm |
| ulimitsSwarm | json | UlimitsSwarm |
| replicas | integer | not null, default 1 |
| createdAt | text | not null, default now ISO |
| environmentId | text | not null, FK -> environments.environmentId (cascade) |
| serverId | text | FK -> server.serverId (cascade) |
| replicaSets | boolean | default false |

---

### 2.34 `redis` (DB table: `redis`)

**Primary Key:** `redisId` (text)

| Column | Type | Constraints |
|--------|------|-------------|
| redisId | text | PK, not null, default nanoid |
| name | text | not null |
| appName | text | not null, unique, default generated |
| description | text | |
| databasePassword | text | not null, DB col: `password` |
| dockerImage | text | not null |
| command | text | |
| args | text[] | |
| env | text | |
| memoryReservation | text | |
| memoryLimit | text | |
| cpuReservation | text | |
| cpuLimit | text | |
| externalPort | integer | |
| createdAt | text | not null, default now ISO |
| applicationStatus | applicationStatus | not null, default `"idle"` |
| healthCheckSwarm | json | HealthCheckSwarm |
| restartPolicySwarm | json | RestartPolicySwarm |
| placementSwarm | json | PlacementSwarm |
| updateConfigSwarm | json | UpdateConfigSwarm |
| rollbackConfigSwarm | json | UpdateConfigSwarm |
| modeSwarm | json | ServiceModeSwarm |
| labelsSwarm | json | LabelsSwarm |
| networkSwarm | json | NetworkSwarm[] |
| stopGracePeriodSwarm | bigint | |
| endpointSpecSwarm | json | EndpointSpecSwarm |
| ulimitsSwarm | json | UlimitsSwarm |
| replicas | integer | not null, default 1 |
| environmentId | text | not null, FK -> environments.environmentId (cascade) |
| serverId | text | FK -> server.serverId (cascade) |

---

### 2.35 `libsql` (DB table: `libsql`)

**Primary Key:** `libsqlId` (text)

| Column | Type | Constraints |
|--------|------|-------------|
| libsqlId | text | PK, not null, default nanoid |
| name | text | not null |
| appName | text | not null, unique, default generated |
| description | text | |
| databaseUser | text | not null |
| databasePassword | text | not null |
| sqldNode | sqldNode | not null, default `"primary"` |
| sqldPrimaryUrl | text | |
| enableNamespaces | boolean | not null, default false |
| dockerImage | text | not null |
| command | text | |
| env | text | |
| memoryReservation | text | |
| memoryLimit | text | |
| cpuReservation | text | |
| cpuLimit | text | |
| externalPort | integer | |
| externalGRPCPort | integer | |
| externalAdminPort | integer | |
| applicationStatus | applicationStatus | not null, default `"idle"` |
| healthCheckSwarm | json | HealthCheckSwarm |
| restartPolicySwarm | json | RestartPolicySwarm |
| placementSwarm | json | PlacementSwarm |
| updateConfigSwarm | json | UpdateConfigSwarm |
| rollbackConfigSwarm | json | UpdateConfigSwarm |
| modeSwarm | json | ServiceModeSwarm |
| labelsSwarm | json | LabelsSwarm |
| networkSwarm | json | NetworkSwarm[] |
| stopGracePeriodSwarm | bigint | |
| endpointSpecSwarm | json | EndpointSpecSwarm |
| replicas | integer | not null, default 1 |
| createdAt | text | not null, default now ISO |
| environmentId | text | not null, FK -> environments.environmentId (cascade) |
| serverId | text | FK -> server.serverId (cascade) |

---

### 2.36 `mount` (DB table: `mount`)

**Primary Key:** `mountId` (text)

| Column | Type | Constraints |
|--------|------|-------------|
| mountId | text | PK, not null, default nanoid |
| type | mountType | not null |
| hostPath | text | |
| volumeName | text | |
| filePath | text | |
| content | text | |
| serviceType | serviceType | not null, default `"application"` |
| mountPath | text | not null |
| applicationId | text | FK -> applications.applicationId (cascade) |
| composeId | text | FK -> compose.composeId (cascade) |
| libsqlId | text | FK -> libsql.libsqlId (cascade) |
| mariadbId | text | FK -> mariadb.mariadbId (cascade) |
| mongoId | text | FK -> mongo.mongoId (cascade) |
| mysqlId | text | FK -> mysql.mysqlId (cascade) |
| postgresId | text | FK -> postgres.postgresId (cascade) |
| redisId | text | FK -> redis.redisId (cascade) |

---

### 2.37 `port` (DB table: `port`)

**Primary Key:** `portId` (text)

| Column | Type | Constraints |
|--------|------|-------------|
| portId | text | PK, not null, default nanoid |
| publishedPort | integer | not null |
| publishMode | publishModeType | not null, default `"host"` |
| targetPort | integer | not null |
| protocol | protocolType | not null |
| applicationId | text | not null, FK -> applications.applicationId (cascade) |

---

### 2.38 `redirect` (DB table: `redirect`)

**Primary Key:** `redirectId` (text)

| Column | Type | Constraints |
|--------|------|-------------|
| redirectId | text | PK, not null, default nanoid |
| regex | text | not null |
| replacement | text | not null |
| permanent | boolean | not null, default false |
| uniqueConfigKey | serial | |
| createdAt | text | not null, default now ISO |
| applicationId | text | not null, FK -> applications.applicationId (cascade) |

---

### 2.39 `security` (DB table: `security`)

**Primary Key:** `securityId` (text)

| Column | Type | Constraints |
|--------|------|-------------|
| securityId | text | PK, not null, default nanoid |
| username | text | not null |
| password | text | not null |
| createdAt | text | not null, default now ISO |
| applicationId | text | not null, FK -> applications.applicationId (cascade) |

**Unique constraint:** (username, applicationId)

---

### 2.40 `notification` (DB table: `notification`)

**Primary Key:** `notificationId` (text)

| Column | Type | Constraints |
|--------|------|-------------|
| notificationId | text | PK, not null, default nanoid |
| name | text | not null |
| appDeploy | boolean | not null, default false |
| appBuildError | boolean | not null, default false |
| databaseBackup | boolean | not null, default false |
| volumeBackup | boolean | not null, default false |
| dokployRestart | boolean | not null, default false |
| dokployBackup | boolean | not null, default false |
| dockerCleanup | boolean | not null, default false |
| serverThreshold | boolean | not null, default false |
| notificationType | notificationType | not null |
| createdAt | text | not null, default now ISO |
| slackId | text | FK -> slack.slackId (cascade) |
| telegramId | text | FK -> telegram.telegramId (cascade) |
| discordId | text | FK -> discord.discordId (cascade) |
| emailId | text | FK -> email.emailId (cascade) |
| resendId | text | FK -> resend.resendId (cascade) |
| gotifyId | text | FK -> gotify.gotifyId (cascade) |
| ntfyId | text | FK -> ntfy.ntfyId (cascade) |
| mattermostId | text | FK -> mattermost.mattermostId (cascade) |
| customId | text | FK -> custom.customId (cascade) |
| larkId | text | FK -> lark.larkId (cascade) |
| pushoverId | text | FK -> pushover.pushoverId (cascade) |
| teamsId | text | FK -> teams.teamsId (cascade) |
| organizationId | text | not null, FK -> organization.id (cascade) |

---

### 2.41 `slack` (DB table: `slack`)

**Primary Key:** `slackId` (text)

| Column | Type | Constraints |
|--------|------|-------------|
| slackId | text | PK, not null, default nanoid |
| webhookUrl | text | not null |
| channel | text | |

---

### 2.42 `telegram` (DB table: `telegram`)

**Primary Key:** `telegramId` (text)

| Column | Type | Constraints |
|--------|------|-------------|
| telegramId | text | PK, not null, default nanoid |
| botToken | text | not null |
| chatId | text | not null |
| messageThreadId | text | |

---

### 2.43 `discord` (DB table: `discord`)

**Primary Key:** `discordId` (text)

| Column | Type | Constraints |
|--------|------|-------------|
| discordId | text | PK, not null, default nanoid |
| webhookUrl | text | not null |
| decoration | boolean | |

---

### 2.44 `email` (DB table: `email`)

**Primary Key:** `emailId` (text)

| Column | Type | Constraints |
|--------|------|-------------|
| emailId | text | PK, not null, default nanoid |
| smtpServer | text | not null |
| smtpPort | integer | not null |
| username | text | not null |
| password | text | not null |
| fromAddress | text | not null |
| toAddresses | text[] | not null |

---

### 2.45 `resend` (DB table: `resend`)

**Primary Key:** `resendId` (text)

| Column | Type | Constraints |
|--------|------|-------------|
| resendId | text | PK, not null, default nanoid |
| apiKey | text | not null |
| fromAddress | text | not null |
| toAddresses | text[] | not null |

---

### 2.46 `gotify` (DB table: `gotify`)

**Primary Key:** `gotifyId` (text)

| Column | Type | Constraints |
|--------|------|-------------|
| gotifyId | text | PK, not null, default nanoid |
| serverUrl | text | not null |
| appToken | text | not null |
| priority | integer | not null, default 5 |
| decoration | boolean | |

---

### 2.47 `ntfy` (DB table: `ntfy`)

**Primary Key:** `ntfyId` (text)

| Column | Type | Constraints |
|--------|------|-------------|
| ntfyId | text | PK, not null, default nanoid |
| serverUrl | text | not null |
| topic | text | not null |
| accessToken | text | |
| priority | integer | not null, default 3 |

---

### 2.48 `mattermost` (DB table: `mattermost`)

**Primary Key:** `mattermostId` (text)

| Column | Type | Constraints |
|--------|------|-------------|
| mattermostId | text | PK, not null, default nanoid |
| webhookUrl | text | not null |
| channel | text | |
| username | text | |

---

### 2.49 `custom` (DB table: `custom`)

**Primary Key:** `customId` (text)

| Column | Type | Constraints |
|--------|------|-------------|
| customId | text | PK, not null, default nanoid |
| endpoint | text | not null |
| headers | jsonb | Record<string, string> |

---

### 2.50 `lark` (DB table: `lark`)

**Primary Key:** `larkId` (text)

| Column | Type | Constraints |
|--------|------|-------------|
| larkId | text | PK, not null, default nanoid |
| webhookUrl | text | not null |

---

### 2.51 `pushover` (DB table: `pushover`)

**Primary Key:** `pushoverId` (text)

| Column | Type | Constraints |
|--------|------|-------------|
| pushoverId | text | PK, not null, default nanoid |
| userKey | text | not null |
| apiToken | text | not null |
| priority | integer | not null, default 0 |
| retry | integer | |
| expire | integer | |

---

### 2.52 `teams` (DB table: `teams`)

**Primary Key:** `teamsId` (text)

| Column | Type | Constraints |
|--------|------|-------------|
| teamsId | text | PK, not null, default nanoid |
| webhookUrl | text | not null |

---

### 2.53 `certificate` (DB table: `certificate`)

**Primary Key:** `certificateId` (text)

| Column | Type | Constraints |
|--------|------|-------------|
| certificateId | text | PK, not null, default nanoid |
| name | text | not null |
| certificateData | text | not null |
| privateKey | text | not null |
| certificatePath | text | not null, unique, default generated |
| autoRenew | boolean | |
| organizationId | text | not null, FK -> organization.id (cascade) |
| serverId | text | FK -> server.serverId (cascade) |

---

### 2.54 `schedule` (DB table: `schedule`)

**Primary Key:** `scheduleId` (text)

| Column | Type | Constraints |
|--------|------|-------------|
| scheduleId | text | PK, not null, default nanoid |
| name | text | not null |
| description | text | |
| cronExpression | text | not null |
| appName | text | not null, default generated |
| serviceName | text | |
| shellType | shellType | not null, default `"bash"` |
| scheduleType | scheduleType | not null, default `"application"` |
| command | text | not null |
| script | text | |
| applicationId | text | FK -> applications.applicationId (cascade) |
| composeId | text | FK -> compose.composeId (cascade) |
| serverId | text | FK -> server.serverId (cascade) |
| userId | text | FK -> user.id (cascade) |
| enabled | boolean | not null, default true |
| timezone | text | |
| createdAt | text | not null, default now ISO |

---

### 2.55 `patch` (DB table: `patch`)

**Primary Key:** `patchId` (text)

| Column | Type | Constraints |
|--------|------|-------------|
| patchId | text | PK, not null, default nanoid |
| type | patchType | not null, default `"update"` |
| filePath | text | not null |
| enabled | boolean | not null, default true |
| content | text | not null |
| createdAt | text | not null, default now ISO |
| updatedAt | text | default now ISO |
| applicationId | text | FK -> applications.applicationId (cascade) |
| composeId | text | FK -> compose.composeId (cascade) |

**Unique constraints:** (filePath, applicationId), (filePath, composeId)

---

### 2.56 `rollback` (DB table: `rollback`)

**Primary Key:** `rollbackId` (text)

| Column | Type | Constraints |
|--------|------|-------------|
| rollbackId | text | PK, not null, default nanoid |
| deploymentId | text | not null, FK -> deployments.deploymentId (cascade) |
| version | serial | |
| image | text | |
| createdAt | text | not null, default now ISO |
| fullContext | jsonb | Application + environment + mounts + ports + registry |

---

### 2.57 `audit_log` (DB table: `audit_log`)

**Primary Key:** `id` (text)

| Column | Type | Constraints |
|--------|------|-------------|
| id | text | PK, default nanoid |
| organizationId | text | FK -> organization.id (set null) |
| userId | text | FK -> user.id (set null) |
| userEmail | text | not null |
| userRole | text | not null |
| action | text | not null |
| resourceType | text | not null |
| resourceId | text | |
| resourceName | text | |
| metadata | text | |
| createdAt | timestamp | not null, defaultNow |

**Indexes:** `auditLog_organizationId_idx`, `auditLog_userId_idx`, `auditLog_createdAt_idx`

---

### 2.58 `ai` (DB table: `ai`)

**Primary Key:** `aiId` (text)

| Column | Type | Constraints |
|--------|------|-------------|
| aiId | text | PK, not null, default nanoid |
| name | text | not null |
| apiUrl | text | not null |
| apiKey | text | not null |
| model | text | not null |
| isEnabled | boolean | not null, default true |
| organizationId | text | not null, FK -> organization.id (cascade) |
| createdAt | text | not null, default now ISO |

---

### 2.59 `tag` (DB table: `tag`)

**Primary Key:** `tagId` (text)

| Column | Type | Constraints |
|--------|------|-------------|
| tagId | text | PK, not null, default nanoid |
| name | text | not null |
| color | text | |
| createdAt | text | not null, default now ISO |
| organizationId | text | not null, FK -> organization.id (cascade) |

**Unique constraint:** (organizationId, name)

---

### 2.60 `project_tag` (DB table: `project_tag`)

**Primary Key:** `id` (text)

| Column | Type | Constraints |
|--------|------|-------------|
| id | text | PK, default nanoid |
| projectId | text | not null, FK -> projects.projectId (cascade) |
| tagId | text | not null, FK -> tags.tagId (cascade) |

**Unique constraint:** (projectId, tagId)

---

### 2.61 `webServerSettings` (DB table: `webServerSettings`)

**Primary Key:** `id` (text)

| Column | Type | Constraints |
|--------|------|-------------|
| id | text | PK, not null, default nanoid |
| serverIp | text | |
| certificateType | certificateType | not null, default `"none"` |
| https | boolean | not null, default false |
| host | text | |
| letsEncryptEmail | text | |
| sshPrivateKey | text | |
| enableDockerCleanup | boolean | not null, default true |
| logCleanupCron | text | default `"0 0 * * *"` |
| metricsConfig | jsonb | typed (server/containers monitoring) |
| whitelabelingConfig | jsonb | typed (whitelabel settings) |
| cleanupCacheApplications | boolean | not null, default false |
| cleanupCacheOnPreviews | boolean | not null, default false |
| cleanupCacheOnCompose | boolean | not null, default false |
| createdAt | timestamp | defaultNow |
| updatedAt | timestamp | not null, defaultNow |

**whitelabelingConfig type:**
```
{ appName, appDescription, logoUrl, faviconUrl, customCss, loginLogoUrl,
  supportUrl, docsUrl, errorPageTitle, errorPageDescription, metaTitle, footerText }
```

---

## 3. RELATIONS

### user
- one -> account (via user.id = account.userId)
- many -> organization (via organization.ownerId)
- many -> projects (via projects createdBy)
- many -> apikey
- many -> ssoProvider
- many -> backups
- many -> schedules

### account
- one -> user (via account.userId = user.id)

### organization
- one -> user (owner, via organization.ownerId = user.id)
- many -> server
- many -> projects
- many -> member
- many -> ssoProvider
- many -> organizationRole

### member
- one -> organization
- one -> user

### project
- one -> organization
- many -> environments
- many -> projectTags

### environment
- one -> project
- many -> applications
- many -> compose
- many -> libsql
- many -> mariadb
- many -> mongo
- many -> mysql
- many -> postgres
- many -> redis

### application
- one -> environment
- one -> registry (applicationRegistry)
- one -> rollbackRegistry
- one -> buildRegistry
- one -> github
- one -> gitlab
- one -> gitea
- one -> bitbucket
- one -> server (applicationServer)
- one -> buildServer
- one -> sshKeys (customGitSSHKey)
- many -> deployments
- many -> domains
- many -> mounts
- many -> redirects
- many -> security
- many -> ports
- many -> previewDeployments
- many -> patches

### compose
- one -> environment
- one -> github
- one -> gitlab
- one -> bitbucket
- one -> gitea
- one -> server
- one -> sshKeys (customGitSSHKey)
- many -> deployments
- many -> mounts
- many -> domains
- many -> backups
- many -> schedules
- many -> patches

### deployment
- one -> application
- one -> compose
- one -> server (deploymentServer)
- one -> buildServer (deploymentBuildServer)
- one -> previewDeployment
- one -> schedule
- one -> backup
- one -> rollback (via deployments.deploymentId = rollbacks.deploymentId)
- one -> volumeBackup

### server
- one -> sshKey
- one -> organization
- many -> deployments (deploymentServer)
- many -> buildDeployments (deploymentBuildServer)
- many -> applications (applicationServer)
- many -> buildApplications (applicationBuildServer)
- many -> compose
- many -> libsql
- many -> redis
- many -> mariadb
- many -> mongo
- many -> mysql
- many -> postgres
- many -> certificates
- many -> schedules

### domain
- one -> application
- one -> compose
- one -> previewDeployment

### preview_deployments
- one -> application
- one -> domain
- many -> deployments

### registry
- many -> applications (applicationRegistry)
- many -> buildApplications (applicationBuildRegistry)
- many -> rollbackApplications (applicationRollbackRegistry)

### git_provider
- one -> github
- one -> gitlab
- one -> bitbucket
- one -> gitea
- one -> organization
- one -> user

### github / gitlab / gitea / bitbucket
- one -> gitProvider

### backup
- one -> destination
- one -> postgres / mariadb / mysql / mongo / libsql / compose
- one -> user
- many -> deployments

### volume_backup
- one -> application / postgres / mariadb / mongo / mysql / redis / libsql / compose
- one -> destination
- many -> deployments

### postgres / mysql / mariadb / mongo / redis / libsql
- one -> environment
- one -> server
- many -> mounts
- many -> backups (postgres, mysql, mariadb, mongo, libsql only)

### mount
- one -> application / compose / libsql / mariadb / mongo / mysql / postgres / redis

### notification
- one -> slack / telegram / discord / email / resend / gotify / ntfy / mattermost / custom / lark / pushover / teams
- one -> organization

### tag
- one -> organization
- many -> projectTags

### project_tag
- one -> project
- one -> tag

---

## 4. SHARED TYPES (from `shared.ts`)

These TypeScript interfaces are stored as JSON columns in database services:

### HealthCheckSwarm
```
{ Test?: string[], Interval?: number, Timeout?: number, StartPeriod?: number, Retries?: number }
```

### RestartPolicySwarm
```
{ Condition?: string, Delay?: number, MaxAttempts?: number, Window?: number }
```

### PlacementSwarm
```
{ Constraints?: string[], Preferences?: { Spread: { SpreadDescriptor: string } }[], MaxReplicas?: number, Platforms?: { Architecture: string, OS: string }[] }
```

### UpdateConfigSwarm
```
{ Parallelism: number, Delay?: number, FailureAction?: string, Monitor?: number, MaxFailureRatio?: number, Order: string }
```

### ServiceModeSwarm
```
{ Replicated?: { Replicas?: number }, Global?: {}, ReplicatedJob?: { MaxConcurrent?: number, TotalCompletions?: number }, GlobalJob?: {} }
```

### NetworkSwarm
```
{ Target?: string, Aliases?: string[], DriverOpts?: { [key: string]: string } }
```

### LabelsSwarm
```
{ [name: string]: string }
```

### EndpointSpecSwarm
```
{ Mode?: string, Ports?: { Protocol?: string, TargetPort?: number, PublishedPort?: number, PublishMode?: string }[] }
```

### UlimitsSwarm
```
{ Name: string, Soft: number, Hard: number }[]
```

---

## 5. ADDITIONAL TYPE REFERENCES

### AuditAction (from `audit-log.ts`)
`"create" | "update" | "delete" | "deploy" | "cancel" | "redeploy" | "login" | "logout" | "restore" | "run" | "start" | "stop" | "reload" | "rebuild" | "move"`

### AuditResourceType (from `audit-log.ts`)
`"project" | "service" | "environment" | "deployment" | "user" | "customRole" | "domain" | "certificate" | "registry" | "server" | "sshKey" | "gitProvider" | "destination" | "notification" | "settings" | "session" | "port" | "redirect" | "security" | "schedule" | "backup" | "volumeBackup" | "docker" | "swarm" | "previewDeployment" | "organization" | "cluster" | "mount" | "application" | "compose"`

### Template (from `types/template.ts`)
```typescript
interface Template {
  metadata: { id, name, description, version, logo, links: { github, website?, docs? }, tags }
  variables: Record<string, string>
  config: { domains: { serviceName, port, path?, host? }[], env: Record<string, string>, mounts?: { filePath, content }[] }
}
```

---

## Summary Statistics

- **Total pgEnum declarations:** 24
- **Total pgTable declarations:** 61 (across 44 TypeScript files)
- **Total DB tables:** 61 (some files define multiple tables)
- **Schema files processed:** 45
- **ORM:** Drizzle ORM with PostgreSQL (drizzle-orm/pg-core)
- **Primary key strategy:** nanoid (text) for most tables, some legacy tables use plain text PK
