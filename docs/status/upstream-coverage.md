# Upstream coverage map

Every upstream unit maps to a feature row or to `N/A` with a written reason. `scripts/check_plan.py` extracts the units directly from `ref/` and fails if any unit is unmapped, so a new upstream router, action, job or model cannot slip past unnoticed.

**Units checked:**

- `dokploy:<router>.<procedure>`: every tRPC procedure
- `coolify:api:<segment>`: every first path segment in `routes/api.php`
- `coolify:action:<path>`, `coolify:job:<name>`, `coolify:model:<name>`: every file in those folders

A `*` suffix matches a whole group. Pinned upstream versions are in [references](../references.md). This maps features, not code. Copying rules are in [D-11 and D-12](../decisions.md#locked-decisions).

## Dokploy procedures

| Upstream units | Features |
|---|---|
| `dokploy:application.create` `dokploy:application.one` `dokploy:application.update` `dokploy:application.delete` | APP-001 |
| `dokploy:application.deploy` `dokploy:application.redeploy` `dokploy:application.stop` `dokploy:application.start` `dokploy:application.reload` | APP-002 |
| `dokploy:application.search` | APP-003 |
| `dokploy:application.move` | APP-004 |
| `dokploy:application.readLogs` | APP-007 |
| `dokploy:application.deployNginxQuickstart` | APP-016 |
| `dokploy:application.readTraefikConfig` `dokploy:application.updateTraefikConfig` | APP-017 |
| `dokploy:application.readAppMonitoring` | APP-018 |
| `dokploy:application.saveEnvironment` | REP-013 ENV-001 |
| `dokploy:application.saveBuildType` | BLD-001 BLD-002 BLD-003 BLD-004 BLD-005 BLD-006 |
| `dokploy:application.saveGithubProvider` `dokploy:application.saveGitlabProvider` `dokploy:application.saveBitbucketProvider` `dokploy:application.saveGiteaProvider` `dokploy:application.disconnectGitProvider` | SRC-003 |
| `dokploy:application.saveDockerProvider` | SRC-004 |
| `dokploy:application.saveGitProvider` | SRC-001 SRC-002 |
| `dokploy:application.markRunning` | RUN-034 |
| `dokploy:application.refreshToken` | APP-011 |
| `dokploy:application.cleanQueues` `dokploy:application.clearDeployments` | JOB-009 |
| `dokploy:application.killBuild` | JOB-007 |
| `dokploy:application.cancelDeployment` | JOB-006 |
| `dokploy:application.dropDeployment` | SRC-006 |
| `dokploy:backup.create` `dokploy:backup.one` `dokploy:backup.update` `dokploy:backup.remove` | BAK-003 BAK-004 |
| `dokploy:backup.manualBackupPostgres` `dokploy:backup.manualBackupMySql` `dokploy:backup.manualBackupMariadb` `dokploy:backup.manualBackupMongo` `dokploy:backup.manualBackupLibsql` | BAK-002 |
| `dokploy:backup.manualBackupCompose` | BAK-007 |
| `dokploy:backup.manualBackupWebServer` | BAK-008 |
| `dokploy:backup.listBackupFiles` `dokploy:backup.listBackupFilesByBackupId` | BAK-010 |
| `dokploy:backup.getDownloadUrl` | BAK-011 |
| `dokploy:backup.restoreBackupWithLogs` | BAK-006 |
| `dokploy:bitbucket.create` `dokploy:bitbucket.one` `dokploy:bitbucket.bitbucketProviders` `dokploy:bitbucket.update` `dokploy:gitea.create` `dokploy:gitea.one` `dokploy:gitea.giteaProviders` `dokploy:gitea.update` `dokploy:gitea.getGiteaUrl` `dokploy:gitlab.create` `dokploy:gitlab.one` `dokploy:gitlab.gitlabProviders` `dokploy:gitlab.update` `dokploy:github.one` `dokploy:github.githubProviders` `dokploy:github.update` `dokploy:git-provider.getAll` `dokploy:git-provider.remove` `dokploy:git-provider.allForPermissions` | GIT-001 |
| `dokploy:bitbucket.getBitbucketRepositories` `dokploy:gitea.getGiteaRepositories` `dokploy:gitlab.getGitlabRepositories` `dokploy:github.getGithubRepositories` | GIT-002 |
| `dokploy:bitbucket.getBitbucketBranches` `dokploy:gitea.getGiteaBranches` `dokploy:gitlab.getGitlabBranches` | GIT-003 |
| `dokploy:github.getGithubBranches` | GIT-004 |
| `dokploy:bitbucket.testConnection` `dokploy:gitea.testConnection` `dokploy:gitlab.testConnection` `dokploy:github.testConnection` | GIT-005 |
| `dokploy:git-provider.toggleShare` | GIT-006 |
| `dokploy:certificate.create` `dokploy:certificate.one` `dokploy:certificate.remove` `dokploy:certificate.all` | DOM-004 |
| `dokploy:certificate.update` | DOM-005 |
| `dokploy:cluster.*` | DCK-013 |
| `dokploy:compose.create` `dokploy:compose.one` `dokploy:compose.update` `dokploy:compose.delete` | CMP-001 |
| `dokploy:compose.saveEnvironment` | REP-013 ENV-001 |
| `dokploy:compose.cleanQueues` `dokploy:compose.clearDeployments` | JOB-009 |
| `dokploy:compose.killBuild` | JOB-007 |
| `dokploy:compose.cancelDeployment` | JOB-006 |
| `dokploy:compose.loadServices` `dokploy:compose.loadMountsByService` `dokploy:compose.getConvertedCompose` `dokploy:compose.fetchSourceType` `dokploy:compose.getDefaultCommand` | CMP-009 |
| `dokploy:compose.randomizeCompose` | CMP-006 |
| `dokploy:compose.isolatedDeployment` | CMP-007 |
| `dokploy:compose.deploy` `dokploy:compose.redeploy` | CMP-002 CMP-003 |
| `dokploy:compose.stop` `dokploy:compose.start` | CMP-010 |
| `dokploy:compose.refreshToken` | APP-011 |
| `dokploy:compose.disconnectGitProvider` | CMP-003 |
| `dokploy:compose.move` | APP-004 |
| `dokploy:compose.search` | PLT-013 |
| `dokploy:compose.readLogs` | CMP-015 |
| `dokploy:compose.deployTemplate` `dokploy:compose.templates` `dokploy:compose.processTemplate` `dokploy:compose.previewTemplate` `dokploy:compose.import` | TPL-002 TPL-003 |
| `dokploy:compose.getTags` | TPL-010 |
| `dokploy:deployment.all` `dokploy:deployment.allByCompose` `dokploy:deployment.allByServer` `dokploy:deployment.allCentralized` `dokploy:deployment.allByType` `dokploy:deployment.readLogs` `dokploy:deployment.removeDeployment` | JOB-012 |
| `dokploy:deployment.queueList` | JOB-003 |
| `dokploy:deployment.killProcess` | JOB-007 |
| `dokploy:destination.*` | BAK-001 BAK-020 |
| `dokploy:dns-provider.create` `dokploy:dns-provider.update` `dokploy:dns-provider.remove` `dokploy:dns-provider.all` `dokploy:dns-provider.one` `dokploy:dns-provider.testConnection` | DNS-001 |
| `dokploy:dns-provider.listZones` `dokploy:dns-provider.listRecords` `dokploy:dns-provider.createRecord` `dokploy:dns-provider.deleteRecord` | DNS-002 |
| `dokploy:dns-provider.updateRecord` | DNS-003 |
| `dokploy:docker-disk-usage.*` | DCK-008 |
| `dokploy:docker-image.*` | DCK-005 |
| `dokploy:docker-volume.getVolumes` `dokploy:docker-volume.getVolumesSize` `dokploy:docker-volume.getVolumeConfig` `dokploy:docker-volume.removeVolume` | DCK-006 |
| `dokploy:docker-volume.listVolumeFiles` `dokploy:docker-volume.readVolumeFile` `dokploy:docker-volume.writeVolumeFile` `dokploy:docker-volume.deleteVolumeFile` | DCK-007 |
| `dokploy:docker.getContainers` `dokploy:docker.restartContainer` `dokploy:docker.startContainer` `dokploy:docker.stopContainer` `dokploy:docker.killContainer` `dokploy:docker.removeContainer` `dokploy:docker.getConfig` | DCK-001 |
| `dokploy:docker.getServerHealth` `dokploy:docker.getEvents` | DCK-009 |
| `dokploy:docker.getContainersByAppNameMatch` `dokploy:docker.getContainersByAppLabel` `dokploy:docker.getStackContainersByAppName` `dokploy:docker.getServiceContainersByAppName` | DCK-004 |
| `dokploy:docker.uploadFileToContainer` | DCK-003 |
| `dokploy:docker.listContainerFiles` `dokploy:docker.readContainerFile` `dokploy:docker.writeContainerFile` `dokploy:docker.deleteContainerFile` | DCK-002 |
| `dokploy:domain.create` `dokploy:domain.byApplicationId` `dokploy:domain.byComposeId` `dokploy:domain.update` `dokploy:domain.one` `dokploy:domain.delete` | DOM-001 |
| `dokploy:domain.generateDomain` `dokploy:domain.canGenerateTraefikMeDomains` | DOM-006 |
| `dokploy:domain.toggleEnable` | DOM-007 |
| `dokploy:domain.validateDomain` | DOM-008 |
| `dokploy:environment.*` | PLT-012 |
| `dokploy:libsql.create` `dokploy:libsql.one` `dokploy:libsql.remove` | DBS-006 |
| `dokploy:libsql.saveExternalPorts` | DBS-015 |
| `dokploy:libsql.start` `dokploy:libsql.stop` `dokploy:libsql.deploy` `dokploy:libsql.deployWithLogs` `dokploy:libsql.changeStatus` `dokploy:libsql.reload` `dokploy:libsql.rebuild` | DBS-012 |
| `dokploy:libsql.saveEnvironment` | DBS-017 |
| `dokploy:libsql.update` | DBS-016 DBS-007 |
| `dokploy:libsql.move` | DBS-018 |
| `dokploy:libsql.readLogs` | DBS-019 |
| `dokploy:postgres.create` `dokploy:postgres.one` `dokploy:postgres.remove` | DBS-001 |
| `dokploy:mysql.create` `dokploy:mysql.one` `dokploy:mysql.remove` | DBS-002 |
| `dokploy:mariadb.create` `dokploy:mariadb.one` `dokploy:mariadb.remove` | DBS-003 |
| `dokploy:mongo.create` `dokploy:mongo.one` `dokploy:mongo.remove` | DBS-004 |
| `dokploy:redis.create` `dokploy:redis.one` `dokploy:redis.remove` | DBS-005 |
| `dokploy:postgres.start` `dokploy:postgres.stop` `dokploy:postgres.deploy` `dokploy:postgres.deployWithLogs` `dokploy:postgres.changeStatus` `dokploy:postgres.reload` `dokploy:postgres.rebuild` `dokploy:mysql.start` `dokploy:mysql.stop` `dokploy:mysql.deploy` `dokploy:mysql.deployWithLogs` `dokploy:mysql.changeStatus` `dokploy:mysql.reload` `dokploy:mysql.rebuild` `dokploy:mariadb.start` `dokploy:mariadb.stop` `dokploy:mariadb.deploy` `dokploy:mariadb.deployWithLogs` `dokploy:mariadb.changeStatus` `dokploy:mariadb.reload` `dokploy:mariadb.rebuild` `dokploy:mongo.start` `dokploy:mongo.stop` `dokploy:mongo.deploy` `dokploy:mongo.deployWithLogs` `dokploy:mongo.changeStatus` `dokploy:mongo.reload` `dokploy:mongo.rebuild` `dokploy:redis.start` `dokploy:redis.stop` `dokploy:redis.deploy` `dokploy:redis.deployWithLogs` `dokploy:redis.changeStatus` `dokploy:redis.reload` `dokploy:redis.rebuild` | DBS-012 |
| `dokploy:postgres.saveExternalPort` `dokploy:mysql.saveExternalPort` `dokploy:mariadb.saveExternalPort` `dokploy:mongo.saveExternalPort` `dokploy:redis.saveExternalPort` | DBS-015 |
| `dokploy:postgres.saveEnvironment` `dokploy:mysql.saveEnvironment` `dokploy:mariadb.saveEnvironment` `dokploy:mongo.saveEnvironment` `dokploy:redis.saveEnvironment` | DBS-017 |
| `dokploy:postgres.update` `dokploy:mysql.update` `dokploy:mariadb.update` `dokploy:mongo.update` `dokploy:redis.update` | DBS-016 |
| `dokploy:postgres.changePassword` `dokploy:mysql.changePassword` `dokploy:mariadb.changePassword` `dokploy:mongo.changePassword` `dokploy:redis.changePassword` | DBS-013 |
| `dokploy:postgres.move` `dokploy:mysql.move` `dokploy:mariadb.move` `dokploy:mongo.move` `dokploy:redis.move` | DBS-018 |
| `dokploy:postgres.search` `dokploy:mysql.search` `dokploy:mariadb.search` `dokploy:mongo.search` `dokploy:redis.search` | PLT-013 |
| `dokploy:postgres.readLogs` `dokploy:mysql.readLogs` `dokploy:mariadb.readLogs` `dokploy:mongo.readLogs` `dokploy:redis.readLogs` | DBS-019 |
| `dokploy:mount.create` `dokploy:mount.remove` `dokploy:mount.one` `dokploy:mount.update` `dokploy:mount.readFileContent` `dokploy:mount.allNamedByApplicationId` `dokploy:mount.listByServiceId` | RUN-005 |
| `dokploy:network.all` `dokploy:network.one` `dokploy:network.create` `dokploy:network.networksToSync` `dokploy:network.import` `dokploy:network.resync` `dokploy:network.remove` | DCK-010 |
| `dokploy:network.inspect` `dokploy:network.recreate` | DCK-011 |
| `dokploy:notification.createSlack` `dokploy:notification.updateSlack` `dokploy:notification.testSlackConnection` `dokploy:notification.createTelegram` `dokploy:notification.updateTelegram` `dokploy:notification.testTelegramConnection` `dokploy:notification.createDiscord` `dokploy:notification.updateDiscord` `dokploy:notification.testDiscordConnection` `dokploy:notification.createEmail` `dokploy:notification.updateEmail` `dokploy:notification.testEmailConnection` `dokploy:notification.createResend` `dokploy:notification.updateResend` `dokploy:notification.testResendConnection` `dokploy:notification.createGotify` `dokploy:notification.updateGotify` `dokploy:notification.testGotifyConnection` `dokploy:notification.createNtfy` `dokploy:notification.updateNtfy` `dokploy:notification.testNtfyConnection` | NTF-001 |
| `dokploy:notification.createMattermost` `dokploy:notification.updateMattermost` `dokploy:notification.testMattermostConnection` `dokploy:notification.createCustom` `dokploy:notification.updateCustom` `dokploy:notification.testCustomConnection` `dokploy:notification.createLark` `dokploy:notification.updateLark` `dokploy:notification.testLarkConnection` `dokploy:notification.createTeams` `dokploy:notification.updateTeams` `dokploy:notification.testTeamsConnection` `dokploy:notification.createPushover` `dokploy:notification.updatePushover` `dokploy:notification.testPushoverConnection` | NTF-002 |
| `dokploy:notification.remove` `dokploy:notification.one` `dokploy:notification.all` | NTF-003 |
| `dokploy:notification.receiveNotification` | NTF-025 |
| `dokploy:notification.getEmailProviders` | NTF-023 |
| `dokploy:organization.create` `dokploy:organization.all` `dokploy:organization.one` `dokploy:organization.update` `dokploy:organization.delete` `dokploy:organization.setDefault` `dokploy:organization.active` | IAM-005 |
| `dokploy:organization.inviteMember` `dokploy:organization.allInvitations` `dokploy:organization.removeInvitation` | IAM-006 |
| `dokploy:organization.updateMemberRole` | IAM-007 |
| `dokploy:overview.*` | OBS-020 |
| `dokploy:patch.create` `dokploy:patch.one` `dokploy:patch.byEntityId` `dokploy:patch.update` `dokploy:patch.delete` `dokploy:patch.toggleEnabled` | APP-014 |
| `dokploy:patch.ensureRepo` `dokploy:patch.readRepoDirectories` `dokploy:patch.readRepoFile` `dokploy:patch.saveFileAsPatch` `dokploy:patch.markFileForDeletion` `dokploy:patch.cleanPatchRepos` | APP-015 |
| `dokploy:port.*` | RUN-004 |
| `dokploy:preview-deployment.all` `dokploy:preview-deployment.one` | PRV-001 |
| `dokploy:preview-deployment.delete` | PRV-004 |
| `dokploy:preview-deployment.redeploy` | PRV-005 |
| `dokploy:project.create` `dokploy:project.one` `dokploy:project.all` `dokploy:project.allForPermissions` `dokploy:project.homeStats` `dokploy:project.remove` `dokploy:project.update` `dokploy:project.duplicate` | PLT-012 |
| `dokploy:project.onboardingStatus` `dokploy:project.completeOnboarding` | PLT-011 |
| `dokploy:project.search` | PLT-013 |
| `dokploy:audit-log.*` | IAM-024 |
| `dokploy:custom-role.*` | IAM-010 |
| `dokploy:forward-auth.*` | PRX-018 |
| `dokploy:license-key.*` | OPT-002 |
| `dokploy:scim.*` | IAM-020 |
| `dokploy:sso.showSignInWithSSO` `dokploy:sso.listProviders` `dokploy:sso.one` `dokploy:sso.update` `dokploy:sso.deleteProvider` `dokploy:sso.register` | IAM-016 IAM-017 |
| `dokploy:sso.enforceSSO` | IAM-018 |
| `dokploy:sso.getTrustedOrigins` `dokploy:sso.addTrustedOrigin` `dokploy:sso.removeTrustedOrigin` `dokploy:sso.updateTrustedOrigin` | IAM-019 |
| `dokploy:whitelabeling.*` | IAM-028 |
| `dokploy:redirects.*` | PRX-006 |
| `dokploy:registry.*` | GIT-018 |
| `dokploy:rollbacks.*` | APP-009 |
| `dokploy:schedule.*` | OBS-021 |
| `dokploy:security.*` | PRX-007 |
| `dokploy:server-security.fail2banStatus` `dokploy:server-security.configureFail2ban` `dokploy:server-security.setFail2banEnabled` `dokploy:server-security.banIp` `dokploy:server-security.unbanIp` | SRV-006 |
| `dokploy:server-security.exposedPorts` | SRV-007 |
| `dokploy:server-security.sshSecurity` `dokploy:server-security.updateSshSettings` `dokploy:server-security.removeAuthorizedKey` | SRV-008 |
| `dokploy:server-security.pendingUpdates` | SRV-010 |
| `dokploy:server-security.disconnectSession` `dokploy:server-security.activity` | SRV-009 |
| `dokploy:server.create` `dokploy:server.one` `dokploy:server.getServices` `dokploy:server.all` `dokploy:server.allForPermissions` `dokploy:server.count` `dokploy:server.withSSHKey` `dokploy:server.update` | SRV-001 |
| `dokploy:server.remove` | SRV-001 SRV-015 |
| `dokploy:server.buildServers` | SRV-016 |
| `dokploy:server.setup` `dokploy:server.setupWithLogs` | SRV-003 |
| `dokploy:server.validate` | SRV-004 EXE-012 |
| `dokploy:server.security` | SRV-005 |
| `dokploy:server.setupMonitoring` `dokploy:admin.setupMonitoring` | OBS-007 |
| `dokploy:server.updateBuildsConcurrency` | JOB-004 |
| `dokploy:server.publicIp` `dokploy:server.getServerTime` `dokploy:server.getDefaultCommand` | SRV-021 |
| `dokploy:server.getServerMetrics` | OBS-006 |
| `dokploy:settings.getWebServerSettings` `dokploy:settings.assignDomainServer` `dokploy:settings.saveSSHPrivateKey` `dokploy:settings.cleanSSHPrivateKey` `dokploy:settings.getIp` `dokploy:settings.updateServerIp` | PLT-018 |
| `dokploy:settings.updateRemoteServersOnly` | SRV-024 |
| `dokploy:settings.reloadServer` `dokploy:settings.reloadTraefik` | PRX-005 |
| `dokploy:settings.cleanAllDeploymentQueue` | JOB-009 |
| `dokploy:settings.toggleDashboard` `dokploy:settings.haveTraefikDashboardPortEnabled` | PRX-004 |
| `dokploy:settings.cleanUnusedImages` `dokploy:settings.cleanUnusedVolumes` `dokploy:settings.cleanStoppedContainers` `dokploy:settings.cleanDockerBuilder` `dokploy:settings.cleanDockerPrune` `dokploy:settings.cleanAll` | DCK-015 |
| `dokploy:settings.cleanMonitoring` | OBS-012 |
| `dokploy:settings.getDockerDiskUsage` | DCK-008 |
| `dokploy:settings.updateDockerCleanup` | SRV-017 |
| `dokploy:settings.updateBuildsConcurrency` | JOB-004 |
| `dokploy:settings.updateEnforceSSO` | IAM-018 |
| `dokploy:settings.readTraefikConfig` `dokploy:settings.updateTraefikConfig` `dokploy:settings.readWebServerTraefikConfig` `dokploy:settings.updateWebServerTraefikConfig` `dokploy:settings.readMiddlewareTraefikConfig` `dokploy:settings.updateMiddlewareTraefikConfig` `dokploy:settings.readDirectories` `dokploy:settings.updateTraefikFile` `dokploy:settings.readTraefikFile` `dokploy:settings.readTraefikEnv` `dokploy:settings.writeTraefikEnv` `dokploy:settings.updateTraefikPorts` `dokploy:settings.getTraefikPorts` | PRX-003 |
| `dokploy:settings.getUpdateData` `dokploy:settings.updateServer` | PLT-003 |
| `dokploy:settings.getDokployVersion` `dokploy:settings.health` `dokploy:settings.checkInfrastructureHealth` | PLT-008 |
| `dokploy:settings.getReleaseTag` | PLT-020 |
| `dokploy:settings.getOpenApiDocument` | PLT-007 |
| `dokploy:settings.getPanelPortStatus` `dokploy:settings.togglePanelPort` | PRX-013 |
| `dokploy:settings.readStatsLogs` `dokploy:settings.readStats` `dokploy:settings.haveActivateRequests` `dokploy:settings.toggleRequests` | OBS-011 |
| `dokploy:settings.setupGPU` `dokploy:settings.checkGPUStatus` | RUN-029 |
| `dokploy:settings.getTraefikOverview` | PRX-012 |
| `dokploy:settings.updateTraefik` | PRX-011 |
| `dokploy:settings.updateLogCleanup` `dokploy:settings.getLogCleanupStatus` | OBS-012 |
| `dokploy:settings.isCloud` `dokploy:settings.getPostHogConfig` `dokploy:settings.isUserSubscribed` `dokploy:settings.getDokployCloudIps` | N/A: Dokploy's own hosted-service and analytics plumbing. Oxploy sends no telemetry, and has no cloud to report on. |
| `dokploy:ssh-key.*` | SRV-002 |
| `dokploy:stripe.*` | OPT-001 OPT-007 |
| `dokploy:swarm.*` | DCK-012 |
| `dokploy:tag.*` | PLT-010 |
| `dokploy:telemetry-provider.*` | OBS-018 |
| `dokploy:transfer.*` | APP-005 |
| `dokploy:user.all` `dokploy:user.one` `dokploy:user.session` `dokploy:user.get` `dokploy:user.update` `dokploy:user.remove` `dokploy:user.haveRootAccess` `dokploy:user.createUserWithCredentials` `dokploy:user.getUserByToken` `dokploy:user.checkUserOrganizations` `dokploy:user.hasPassword` | IAM-001 IAM-005 |
| `dokploy:user.getPermissions` `dokploy:user.assignPermissions` | IAM-009 |
| `dokploy:user.listPasskeys` | IAM-021 |
| `dokploy:user.getBackups` | BAK-010 |
| `dokploy:user.getServerMetrics` | OBS-006 |
| `dokploy:user.getContainerMetrics` | OBS-009 |
| `dokploy:user.getMetricsToken` | OBS-008 |
| `dokploy:user.listSessions` `dokploy:user.revokeSession` | IAM-004 |
| `dokploy:user.requestAccountDeletionCode` `dokploy:user.deleteAccount` `dokploy:user.deleteAccountByEmail` | IAM-022 |
| `dokploy:user.getInvitations` `dokploy:user.sendInvitation` | IAM-006 |
| `dokploy:user.generateToken` `dokploy:user.deleteApiKey` `dokploy:user.createApiKey` | IAM-011 |
| `dokploy:user.getBookmarkedTemplates` `dokploy:user.toggleTemplateBookmark` | TPL-004 |
| `dokploy:vault-provider.create` `dokploy:vault-provider.update` `dokploy:vault-provider.remove` `dokploy:vault-provider.all` `dokploy:vault-provider.one` `dokploy:vault-provider.testConnection` | SEC-004 SEC-007 SEC-008 |
| `dokploy:vault-provider.listSecretNames` | SEC-005 |
| `dokploy:volume-backups.*` | BAK-009 |
| `dokploy:ai.create` `dokploy:ai.update` `dokploy:ai.delete` `dokploy:ai.analyzeLogs` | PLT-014 |
| `dokploy:ai.suggest` `dokploy:ai.deploy` | PLT-015 |
| `dokploy:ai.saveCustomProviders` `dokploy:ai.getEnabledProviders` | PLT-016 |

## Coolify API route groups

| Upstream units | Features |
|---|---|
| `coolify:api:applications` | APP-001 APP-002 APP-005 APP-006 APP-009 ENV-007 RUN-005 PRV-010 PLT-010 RUN-025 |
| `coolify:api:services` | CMP-001 CMP-014 TPL-003 APP-005 APP-006 |
| `coolify:api:databases` | DBS-001 DBS-023 DBS-024 BAK-003 BAK-009 ENV-007 |
| `coolify:api:deploy` `coolify:api:resources` | PLT-009 |
| `coolify:api:deployments` | JOB-006 JOB-012 |
| `coolify:api:destinations` | RUN-024 |
| `coolify:api:cloud-tokens` | CLD-001 |
| `coolify:api:cloud-init-scripts` | CLD-006 |
| `coolify:api:hetzner` | CLD-002 |
| `coolify:api:vultr` | CLD-003 |
| `coolify:api:digitalocean` | CLD-004 |
| `coolify:api:hostinger` | CLD-005 |
| `coolify:api:dns` | DNS-006 |
| `coolify:api:github-apps` `coolify:api:gitlab-apps` | GIT-001 GIT-002 GIT-009 |
| `coolify:api:health` `coolify:api:version` | PLT-008 |
| `coolify:api:mcp` | PLT-017 |
| `coolify:api:notifications` | NTF-001 NTF-002 NTF-005 |
| `coolify:api:projects` | PLT-012 ENV-004 |
| `coolify:api:s3-storages` | BAK-001 |
| `coolify:api:security` | SRV-002 DNS-006 |
| `coolify:api:sentinel` | OBS-006 |
| `coolify:api:servers` | SRV-001 SRV-018 OBS-014 OBS-007 DNS-008 SRV-004 SRV-023 PRX-003 SRV-022 ENV-004 CLD-002 |
| `coolify:api:settings` | PLT-019 |
| `coolify:api:tags` | PLT-010 |
| `coolify:api:team` `coolify:api:teams` | IAM-005 ENV-004 |
| `coolify:api:audit-events` | IAM-024 |
| `coolify:api:{resource_type}` | SEC-009 |
| `coolify:api:disable` | PLT-009 |
| `coolify:api:feedback` | N/A: sends feedback to Coolify's own team. Not a product feature to port. |

## Coolify actions

| Upstream units | Features |
|---|---|
| `coolify:action:Application/CleanupPreviewDeployment` `coolify:action:Application/StopApplicationPreview` | PRV-004 |
| `coolify:action:Application/CleanupCancelledDeployment` | JOB-006 |
| `coolify:action:Application/GetRollbackImages` | APP-009 |
| `coolify:action:Application/StopApplication` | APP-002 |
| `coolify:action:Application/StopApplicationOneServer` | RUN-025 |
| `coolify:action:Application/LoadComposeFile` | CMP-003 |
| `coolify:action:Application/GenerateConfig` | APP-001 |
| `coolify:action:Application/IsHorizonQueueEmpty` | N/A: checks a Laravel Horizon queue. Oxploy's queue is in P02. |
| `coolify:action:CoolifyTask/*` | N/A: Coolify's remote process runner. Oxploy's equivalent is `ServerContext` (EXE-001). |
| `coolify:action:Database/StartPostgresql` | DBS-001 |
| `coolify:action:Database/StartMysql` | DBS-002 |
| `coolify:action:Database/StartMariadb` | DBS-003 |
| `coolify:action:Database/StartMongodb` | DBS-004 |
| `coolify:action:Database/StartRedis` | DBS-005 |
| `coolify:action:Database/StartKeydb` | DBS-008 |
| `coolify:action:Database/StartDragonfly` | DBS-009 |
| `coolify:action:Database/StartClickhouse` | DBS-010 |
| `coolify:action:Database/StartSqlite` | DBS-011 |
| `coolify:action:Database/StartDatabase` `coolify:action:Database/StopDatabase` `coolify:action:Database/RestartDatabase` | DBS-012 |
| `coolify:action:Database/StartDatabaseProxy` `coolify:action:Database/StopDatabaseProxy` | DBS-015 |
| `coolify:action:Database/StartDatabaseImport` | DBS-023 |
| `coolify:action:Database/FlushDatabase` | DBS-025 |
| `coolify:action:Destination/*` | RUN-024 |
| `coolify:action:Development/*` | N/A: Coolify's own developer tooling (QEMU VMs, seed data). |
| `coolify:action:Docker/*` | RUN-032 |
| `coolify:action:Fortify/*` | IAM-001 IAM-002 |
| `coolify:action:IntegrationToken/*` | DNS-006 |
| `coolify:action:Proxy/StartProxy` `coolify:action:Proxy/StopProxy` `coolify:action:Proxy/CheckProxy` `coolify:action:Proxy/GetProxyConfiguration` `coolify:action:Proxy/SaveProxyConfiguration` | PRX-001 PRX-003 PRX-005 PRX-009 |
| `coolify:action:Proxy/GetTraefikCertificates` `coolify:action:Proxy/DeleteTraefikCertificate` `coolify:action:Proxy/SaveTraefikAcmeFile` | DOM-010 |
| `coolify:action:Proxy/ListTraefikAcmeBackups` `coolify:action:Proxy/RestoreTraefikAcmeBackup` `coolify:action:Proxy/DeleteTraefikAcmeBackup` | DOM-011 |
| `coolify:action:Server/CheckUpdates` `coolify:action:Server/UpdatePackage` | SRV-010 |
| `coolify:action:Server/ConfigureAutomaticSecurityUpdates` | SRV-011 |
| `coolify:action:Server/RebootServer` | SRV-012 |
| `coolify:action:Server/CleanupDocker` | SRV-017 SRV-018 |
| `coolify:action:Server/ValidateServer` `coolify:action:Server/ValidatePrerequisites` | SRV-004 |
| `coolify:action:Server/InstallDocker` `coolify:action:Server/InstallPrerequisites` | SRV-003 |
| `coolify:action:Server/StartLogDrain` `coolify:action:Server/StopLogDrain` | OBS-014 OBS-015 OBS-016 OBS-017 |
| `coolify:action:Server/RestartContainer` `coolify:action:Server/RunCommand` | DCK-001 SRV-019 |
| `coolify:action:Server/StartSentinel` `coolify:action:Server/StopSentinel` | OBS-007 |
| `coolify:action:Server/ConfigureCloudflared` `coolify:action:Server/UpdateCloudflared` | DNS-008 |
| `coolify:action:Server/InstallSysbox` | RUN-030 |
| `coolify:action:Server/UpdateCoolify` | PLT-003 |
| `coolify:action:Server/ConfigureTrafficAnalytics` | OBS-019 |
| `coolify:action:Server/DeleteServer` | SRV-001 CLD-007 |
| `coolify:action:Service/*` | CMP-001 CMP-010 CMP-014 |
| `coolify:action:Shared/CheckDomainDns` | DOM-008 |
| `coolify:action:Shared/DeleteScheduledVolumeBackup` | BAK-009 |
| `coolify:action:Shared/MigrateResourceToDestination` | APP-005 |
| `coolify:action:Shared/CloneVolumeDataWithSourceStopped` | EXE-018 |
| `coolify:action:Shared/EnsureContentFilesOnServer` | RUN-005 |
| `coolify:action:Shared/ComplexStatusCheck` | RUN-032 |
| `coolify:action:Stripe/*` | OPT-001 |
| `coolify:action:Team/*` | IAM-030 |
| `coolify:action:User/*` | IAM-022 |

## Coolify jobs

| Upstream units | Features |
|---|---|
| `coolify:job:ApiTokenExpirationWarningJob` | IAM-013 |
| `coolify:job:ApplicationDeploymentJob` | APP-002 RUN-023 |
| `coolify:job:ApplicationPullRequestUpdateJob` | PRV-003 |
| `coolify:job:CancelSupersededDeploymentJob` | JOB-008 |
| `coolify:job:CheckAndStartSentinelJob` | OBS-007 |
| `coolify:job:CheckDomainDnsJob` | DOM-008 |
| `coolify:job:CheckForUpdatesJob` | PLT-004 |
| `coolify:job:CheckHelperImageJob` | N/A: Coolify runs builds in a helper image. Oxploy builds from the binary and image it ships. |
| `coolify:job:CheckMissingDatabaseBackupsJob` `coolify:job:CheckMissingVolumeBackupsJob` | BAK-014 |
| `coolify:job:CheckTraefikVersionForServerJob` `coolify:job:CheckTraefikVersionJob` | PRX-011 |
| `coolify:job:CheckTransferFinishStepsJob` `coolify:job:MigrateServerToInstanceJob` | SRV-022 |
| `coolify:job:CleanupGithubRunnerJob` `coolify:job:DeregisterGithubRunnerJob` `coolify:job:ProvisionGithubRunnerJob` `coolify:job:ReconcileGithubRunnersJob` | OPT-005 |
| `coolify:job:CleanupHelperContainersJob` | N/A: same helper-image design as above. |
| `coolify:job:CleanupInstanceStuffsJob` `coolify:job:CleanupOrphanedPreviewContainersJob` | PRV-004 SRV-017 |
| `coolify:job:CleanupStaleMultiplexedConnections` | EXE-013 |
| `coolify:job:ConfigureDnsRecordJob` | DNS-004 |
| `coolify:job:CoolifyTask` | N/A: see the `CoolifyTask` action above. |
| `coolify:job:DatabaseBackupJob` | BAK-002 BAK-003 |
| `coolify:job:DatabaseStartJob` | DBS-012 |
| `coolify:job:DeleteFileDownloadJob` `coolify:job:PrepareFileDownloadJob` | BAK-011 |
| `coolify:job:DeleteResourceJob` | APP-001 |
| `coolify:job:DockerCleanupJob` | SRV-017 SRV-018 |
| `coolify:job:FinalizeResourceMigrationJob` | APP-005 |
| `coolify:job:GithubAppPermissionJob` | GIT-016 |
| `coolify:job:HostPathCloneJob` `coolify:job:VolumeCloneJob` | EXE-018 |
| `coolify:job:NotifyResourceStoppedJob` | NTF-009 |
| `coolify:job:ProcessGithubPullRequestWebhook` | PRV-001 |
| `coolify:job:PullChangelog` | PLT-020 |
| `coolify:job:PullTemplatesFromCDN` | TPL-009 |
| `coolify:job:PushServerUpdateJob` | OBS-006 RUN-032 |
| `coolify:job:RegenerateSslCertJob` | DBS-020 |
| `coolify:job:ReleaseManagedDnsRecordsJob` `coolify:job:ReleaseRemovedDnsHostnamesJob` | DNS-005 |
| `coolify:job:RemoveContainerJob` `coolify:job:ServerFilesFromServerJob` | DCK-001 RUN-005 |
| `coolify:job:RestartProxyJob` | PRX-005 |
| `coolify:job:RevalidateUnusableS3StoragesJob` | BAK-015 |
| `coolify:job:ScheduledJobManager` | JOB-015 |
| `coolify:job:ScheduledTaskJob` | OBS-021 OBS-022 |
| `coolify:job:SendMessageToDiscordJob` `coolify:job:SendMessageToPushoverJob` `coolify:job:SendMessageToSlackJob` `coolify:job:SendMessageToTelegramJob` `coolify:job:SendVerificationEmailJob` `coolify:job:SendWebhookJob` | NTF-001 NTF-002 NTF-022 |
| `coolify:job:ServerCheckJob` `coolify:job:ServerManagerJob` `coolify:job:ServerConnectionCheckJob` | SRV-013 RUN-032 |
| `coolify:job:ServerCloudProviderStatusCheckJob` `coolify:job:ValidateNewCloudServerJob` | CLD-007 |
| `coolify:job:ServerLimitCheckJob` `coolify:job:StripeProcessJob` `coolify:job:SubscriptionCheckoutReminderJob` `coolify:job:SubscriptionInvoiceFailedJob` `coolify:job:UpdateStripeCustomerEmailJob` `coolify:job:VerifyStripeSubscriptionStatusJob` | OPT-001 OPT-007 |
| `coolify:job:ServerPatchCheckJob` | SRV-010 |
| `coolify:job:ServerStorageCheckJob` `coolify:job:ServerStorageSaveJob` | SRV-014 |
| `coolify:job:UpdateCoolifyJob` | PLT-003 |
| `coolify:job:ValidateAndInstallServerJob` | SRV-003 SRV-004 |
| `coolify:job:VolumeBackupJob` `coolify:job:VolumeBackupRecoveryJob` | BAK-009 |

## Coolify models

| Upstream units | Features |
|---|---|
| `coolify:model:Application` `coolify:model:ApplicationSetting` | APP-001 |
| `coolify:model:ApplicationDeploymentQueue` | JOB-001 |
| `coolify:model:ApplicationPreview` | PRV-001 |
| `coolify:model:AuditEvent` | IAM-024 |
| `coolify:model:BaseModel` `coolify:model:Scopes/*` | N/A: framework base classes, with no product feature. |
| `coolify:model:CloudInitScript` | CLD-006 |
| `coolify:model:CloudProviderToken` | CLD-001 |
| `coolify:model:DatabaseBackupS3Replica` `coolify:model:VolumeBackupS3Replica` | BAK-013 |
| `coolify:model:DiscordNotificationSettings` `coolify:model:EmailNotificationSettings` `coolify:model:PushoverNotificationSettings` `coolify:model:SlackNotificationSettings` `coolify:model:TelegramNotificationSettings` `coolify:model:WebhookNotificationSettings` | NTF-001 NTF-002 |
| `coolify:model:DnsProviderZone` `coolify:model:IntegrationToken` | DNS-006 |
| `coolify:model:DockerCleanupExecution` | SRV-018 |
| `coolify:model:Environment` `coolify:model:Project` `coolify:model:ProjectSetting` | PLT-012 |
| `coolify:model:EnvironmentVariable` | ENV-005 ENV-006 |
| `coolify:model:GiteaApp` `coolify:model:GitlabApp` | GIT-001 |
| `coolify:model:GithubApp` | GIT-009 GIT-010 |
| `coolify:model:GithubRunnerConfig` `coolify:model:GithubRunnerExecution` | OPT-005 |
| `coolify:model:InstanceSettings` | PLT-018 IAM-026 IAM-029 |
| `coolify:model:LocalFileVolume` `coolify:model:LocalPersistentVolume` | RUN-005 |
| `coolify:model:ManagedDnsRecord` `coolify:model:ManagedDnsRecordReference` | DNS-004 DNS-005 |
| `coolify:model:NotificationThrottle` | NTF-019 |
| `coolify:model:OauthIdentity` `coolify:model:OauthSetting` | IAM-015 |
| `coolify:model:PersonalAccessToken` | IAM-011 IAM-012 |
| `coolify:model:PrivateKey` | SRV-002 |
| `coolify:model:ResourceLink` | OPT-003 |
| `coolify:model:S3Storage` | BAK-001 |
| `coolify:model:ScheduledDatabaseBackup` `coolify:model:ScheduledDatabaseBackupExecution` | BAK-003 BAK-012 |
| `coolify:model:ScheduledJobDelivery` `coolify:model:ScheduledJobState` | JOB-015 |
| `coolify:model:ScheduledTask` `coolify:model:ScheduledTaskExecution` | OBS-021 OBS-022 |
| `coolify:model:ScheduledVolumeBackup` `coolify:model:ScheduledVolumeBackupExecution` | BAK-009 BAK-012 |
| `coolify:model:SecretManagerLink` | SEC-009 |
| `coolify:model:Server` `coolify:model:ServerSetting` | SRV-001 |
| `coolify:model:Service` `coolify:model:ServiceApplication` | CMP-001 |
| `coolify:model:ServiceDatabase` | TPL-008 |
| `coolify:model:SharedEnvironmentVariable` | ENV-004 |
| `coolify:model:SslCertificate` | DBS-020 DNS-009 |
| `coolify:model:StandaloneClickhouse` | DBS-010 |
| `coolify:model:StandaloneDocker` `coolify:model:SwarmDocker` | RUN-022 RUN-024 |
| `coolify:model:StandaloneDragonfly` | DBS-009 |
| `coolify:model:StandaloneKeydb` | DBS-008 |
| `coolify:model:StandaloneMariadb` | DBS-003 |
| `coolify:model:StandaloneMongodb` | DBS-004 |
| `coolify:model:StandaloneMysql` | DBS-002 |
| `coolify:model:StandalonePostgresql` | DBS-001 |
| `coolify:model:StandaloneRedis` | DBS-005 |
| `coolify:model:StandaloneSqlite` | DBS-011 |
| `coolify:model:Subscription` | OPT-001 |
| `coolify:model:Tag` | PLT-010 |
| `coolify:model:Team` `coolify:model:TeamInvitation` | IAM-005 IAM-006 |
| `coolify:model:User` | IAM-001 |
| `coolify:model:UserChangelogRead` | PLT-020 |
