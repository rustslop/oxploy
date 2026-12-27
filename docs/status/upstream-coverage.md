# Reference coverage map

Every reference unit maps to a feature row or to `N/A` with a written reason. `scripts/check_plan.py` extracts the units directly from `ref/` and fails if any unit is unmapped, so a new upstream router, action, job or model cannot slip past unnoticed.

**Units checked:**

- `dokploy:<router>.<procedure>`: every tRPC procedure
- `coolify:api:<segment>`: every first path segment in `routes/api.php`
- `coolify:action:<path>`, `coolify:job:<name>`, `coolify:model:<name>`: every file in those folders
- `komodo:<execute|write|read>:<module>.<Request>`: every API request type
- `pier:api:<path>`: every HTTP route. `pier:mod:<name>`: every subsystem folder
- `temps:crate:<name>`: every crate. `temps:api:<crate>:<group>`: every API path group
- `ployer:api:<path>`: every HTTP route. `ployer:service:<name>`: every background service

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
| `dokploy:application.saveEnvironment` | REP-013 ENV-001 |
| `dokploy:application.saveBuildType` | BLD-001 BLD-002 BLD-003 BLD-004 BLD-005 BLD-006 |
| `dokploy:application.saveGithubProvider` `dokploy:application.saveGitlabProvider` `dokploy:application.saveBitbucketProvider` `dokploy:application.saveGiteaProvider` `dokploy:application.disconnectGitProvider` | SRC-003 |
| `dokploy:application.saveDockerProvider` | SRC-004 |
| `dokploy:application.saveGitProvider` | SRC-001 SRC-002 |
| `dokploy:application.markRunning` | RUN-034 |
| `dokploy:application.highAvailabilityReplicas` `dokploy:application.highAvailabilityStatus` `dokploy:application.rebalanceHighAvailability` `dokploy:application.setHighAvailability` | RUN-025 |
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
| `dokploy:cloud-server.creditBalance` `dokploy:cloud-server.delete` `dokploy:cloud-server.disableFirewall` `dokploy:cloud-server.firewall` `dokploy:cloud-server.getDataCenters` `dokploy:cloud-server.getPlans` `dokploy:cloud-server.list` `dokploy:cloud-server.one` `dokploy:cloud-server.powerAction` `dokploy:cloud-server.powerActionStatus` `dokploy:cloud-server.purchase` `dokploy:cloud-server.reconnect` `dokploy:cloud-server.updateFirewall` `dokploy:cloud-server.upgrade` `dokploy:cloud-server.upgradeOptions` `dokploy:cloud-server.upgradePreview` `dokploy:cloud-server.vmInfo` | N/A: Dokploy Cloud, its hosted VM sales and billing. Oxploy is self-hosted; servers are added over SSH (SRV-001) and no VM is bought or billed through the panel. |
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
| `dokploy:domain.restriction` | N/A: Dokploy's mode for restricting which domains an application may use. Oxploy has no equivalent; it waits beyond 1.0. |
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
| `dokploy:notification.getEmailProviders` | NTF-023 |
| `dokploy:organization.create` `dokploy:organization.all` `dokploy:organization.one` `dokploy:organization.update` `dokploy:organization.delete` `dokploy:organization.setDefault` `dokploy:organization.active` | IAM-005 |
| `dokploy:organization.inviteMember` `dokploy:organization.allInvitations` `dokploy:organization.removeInvitation` | IAM-006 |
| `dokploy:organization.updateMemberRole` | IAM-007 |
| `dokploy:organization.signInCompliance` `dokploy:organization.updateSignInRequirement` `dokploy:user.signInRequirementOrgs` `dokploy:user.signInRequirementStatus` | IAM-018 |
| `dokploy:organization.updateSensitiveActionVerification` `dokploy:sensitive-action.ensureVerified` `dokploy:sensitive-action.methods` `dokploy:sensitive-action.verifyPassword` | IAM-035 |
| `dokploy:ownership-transfer.accept` `dokploy:ownership-transfer.cancel` `dokploy:ownership-transfer.create` `dokploy:ownership-transfer.decline` `dokploy:ownership-transfer.incoming` `dokploy:ownership-transfer.recipients` `dokploy:ownership-transfer.status` | IAM-005 IAM-007 |
| `dokploy:overview.*` | OBS-020 |
| `dokploy:patch.create` `dokploy:patch.one` `dokploy:patch.byEntityId` `dokploy:patch.update` `dokploy:patch.delete` `dokploy:patch.toggleEnabled` | APP-014 |
| `dokploy:patch.ensureRepo` `dokploy:patch.readRepoDirectories` `dokploy:patch.readRepoFile` `dokploy:patch.saveFileAsPatch` `dokploy:patch.markFileForDeletion` `dokploy:patch.cleanPatchRepos` | APP-015 |
| `dokploy:port.*` | RUN-004 |
| `dokploy:preview-deployment.all` `dokploy:preview-deployment.one` | PRV-001 |
| `dokploy:preview-deployment.delete` | PRV-004 |
| `dokploy:preview-deployment.redeploy` | PRV-005 |
| `dokploy:project.create` `dokploy:project.one` `dokploy:project.all` `dokploy:project.allForPermissions` `dokploy:project.homeStats` `dokploy:project.remove` `dokploy:project.update` `dokploy:project.duplicate` `dokploy:project.reassign` | PLT-012 |
| `dokploy:project.onboardingStatus` `dokploy:project.completeOnboarding` `dokploy:project.saveOnboardingStep` `dokploy:settings.isAdminPresent` | PLT-011 |
| `dokploy:project.search` | PLT-013 |
| `dokploy:project-export-import.export` | AUT-008 |
| `dokploy:project-export-import.import` `dokploy:project-export-import.importPreview` | REL-007 REL-008 |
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
| `dokploy:server.setup` `dokploy:server.setupWithLogs` `dokploy:server.connectFailure` `dokploy:server.connectStatus` `dokploy:server.generateConnectCommand` `dokploy:server.setupLog` | SRV-003 |
| `dokploy:server.validate` | SRV-004 EXE-012 |
| `dokploy:server.security` | SRV-005 |
| `dokploy:server.setupMonitoring` `dokploy:admin.setupMonitoring` | OBS-007 |
| `dokploy:server.updateBuildsConcurrency` | JOB-004 |
| `dokploy:server.publicIp` `dokploy:server.getServerTime` `dokploy:server.getDefaultCommand` | SRV-021 |
| `dokploy:sandbox.create` `dokploy:sandbox.exec` `dokploy:sandbox.kill` `dokploy:sandbox.list` `dokploy:sandbox.listFiles` `dokploy:sandbox.one` `dokploy:sandbox.readFile` `dokploy:sandbox.remove` `dokploy:sandbox.setTimeout` `dokploy:sandbox.templates` `dokploy:sandbox.writeFile` | AIX-004 |
| `dokploy:settings.getWebServerSettings` `dokploy:settings.assignDomainServer` `dokploy:settings.saveSSHPrivateKey` `dokploy:settings.cleanSSHPrivateKey` `dokploy:settings.getIp` `dokploy:settings.updateServerIp` | PLT-018 |
| `dokploy:settings.updateRemoteServersOnly` | SRV-024 |
| `dokploy:settings.reloadServer` `dokploy:settings.reloadTraefik` | PRX-005 |
| `dokploy:settings.cleanAllDeploymentQueue` | JOB-009 |
| `dokploy:settings.toggleDashboard` `dokploy:settings.haveTraefikDashboardPortEnabled` | PRX-004 |
| `dokploy:settings.cleanUnusedImages` `dokploy:settings.cleanUnusedVolumes` `dokploy:settings.cleanStoppedContainers` `dokploy:settings.cleanDockerBuilder` `dokploy:settings.cleanDockerPrune` `dokploy:settings.cleanAll` | DCK-015 |
| `dokploy:settings.getDockerDiskUsage` | DCK-008 |
| `dokploy:settings.updateDockerCleanup` | SRV-017 |
| `dokploy:settings.updateBuildsConcurrency` | JOB-004 |
| `dokploy:settings.updateEnforceSSO` | IAM-018 |
| `dokploy:settings.readTraefikConfig` `dokploy:settings.updateTraefikConfig` `dokploy:settings.readWebServerTraefikConfig` `dokploy:settings.updateWebServerTraefikConfig` `dokploy:settings.readMiddlewareTraefikConfig` `dokploy:settings.updateMiddlewareTraefikConfig` `dokploy:settings.readDirectories` `dokploy:settings.updateTraefikFile` `dokploy:settings.readTraefikFile` `dokploy:settings.readTraefikEnv` `dokploy:settings.writeTraefikEnv` `dokploy:settings.updateTraefikPorts` `dokploy:settings.getTraefikPorts` | PRX-003 |
| `dokploy:settings.getUpdateData` `dokploy:settings.updateServer` | PLT-003 |
| `dokploy:settings.certificateConflicts` `dokploy:settings.fixCertificateConflicts` | DOM-004 |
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
| `dokploy:admin.getAgentSettings` `dokploy:server.getAgentSettings` | OBS-007 OBS-008 |
| `dokploy:server.getAgentMetrics` | OBS-006 |
| `dokploy:server.getAgentContainerMetrics` `dokploy:server.getAgentLatestContainers` | OBS-009 |
| `dokploy:server.getAgentSendError` | OBS-044 |
| `dokploy:user.getMonitoringStatus` | OBS-007 |
| `dokploy:user.listImpersonatableUsers` | N/A: a picker of users across tenants for Dokploy Cloud. Impersonation itself is IAM-023. |
| `dokploy:application.saveAzureDevopsProvider` `dokploy:azure-devops.azureDevopsProviders` `dokploy:azure-devops.create` `dokploy:azure-devops.getBranches` `dokploy:azure-devops.getRepositories` `dokploy:azure-devops.one` `dokploy:azure-devops.testConnection` `dokploy:azure-devops.update` | GIT-077 |
| `dokploy:git-provider.repositoryExclusions` `dokploy:git-provider.updateRepositoryExclusions` | OPT-020 |
| `dokploy:mcp.settings` `dokploy:mcp.updateSettings` | PLT-017 |
| `dokploy:mcp.client` `dokploy:mcp.connections` `dokploy:mcp.revokeConnection` | OPT-017 |
| `dokploy:preview-deployment.create` | PRV-029 |
| `dokploy:preview-deployment.deploy` | PRV-005 PRV-010 |
| `dokploy:resource-limit-profile.all` `dokploy:resource-limit-profile.assign` `dokploy:resource-limit-profile.create` `dokploy:resource-limit-profile.forService` `dokploy:resource-limit-profile.remove` `dokploy:resource-limit-profile.servers` `dokploy:resource-limit-profile.setOverride` `dokploy:resource-limit-profile.update` | OPT-018 |
| `dokploy:server.checkConnection` | SRV-004 |
| `dokploy:settings.demo` | N/A: the read-only public demo mode of the vendor website. Oxploy runs no hosted demo. |
| `dokploy:settings.pullUpdateImage` | PLT-003 |
| `dokploy:settings.updateS3EnvAuth` | OPT-019 |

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
| `coolify:api:github-apps` `coolify:api:gitlab-apps` `coolify:api:gitea-apps` | GIT-001 GIT-002 GIT-009 |
| `coolify:api:vulnerabilities` | DEV-007 |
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
| `coolify:action:Server/CheckUpdates` `coolify:action:Server/UpdatePackage` `coolify:action:Server/RemoveUnusedPackages` `coolify:action:ImageScan/ScanHostPackages` `coolify:job:ScanHostPackagesJob` `coolify:model:ServerHostScan` | SRV-010 |
| `coolify:action:Server/AuthorizedKeys` | SRV-008 |
| `coolify:action:ImageScan/RefreshCandidates` `coolify:action:ImageScan/ScanImage` `coolify:action:ImageScan/SetServerImageScanning` `coolify:action:ImageScan/UpdateResourceImage` | DEV-007 |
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
| `coolify:job:CleanupLivewireTemporaryUploads` | N/A: cleans up Coolify's own Livewire file uploads. Oxploy's admin has no Livewire. |
| `coolify:job:SyncGithubDeploymentJob` | GIT-009 |
| `coolify:job:CleanupInstanceStuffsJob` `coolify:job:CleanupOrphanedPreviewContainersJob` | PRV-004 SRV-017 |
| `coolify:job:CleanupStaleMultiplexedConnections` | EXE-013 |
| `coolify:job:ConfigureDnsRecordJob` | DNS-004 |
| `coolify:job:CoolifyTask` | N/A: see the `CoolifyTask` action above. |
| `coolify:job:DatabaseBackupJob` | BAK-002 BAK-003 |
| `coolify:job:ImageRescanJob` `coolify:job:ImageScanAlertCheckJob` `coolify:job:ImageScanDigestJob` `coolify:job:PrepareImageScannerJob` `coolify:job:RefreshCandidatesJob` `coolify:job:RefreshImageScanSummariesJob` `coolify:job:ScanResourceImagesJob` | DEV-007 |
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
| `coolify:job:CloseServerDataDirectoryJob` | SRV-031 |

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
| `coolify:job:CleanupUnusedSshKeys` `coolify:job:RemoveRotatedAuthorizedKeyJob` `coolify:job:RotatePrivateKeyJob` | SRV-002 |
| `coolify:model:ResourceLink` | OPT-003 |
| `coolify:model:S3Storage` | BAK-001 |
| `coolify:model:ScheduledDatabaseBackup` `coolify:model:ScheduledDatabaseBackupExecution` | BAK-003 BAK-012 |
| `coolify:action:Database/DeleteScheduledDatabaseBackup` | BAK-003 BAK-004 |
| `coolify:model:ImageSbom` `coolify:model:ImageScan` `coolify:model:ImageScanIgnore` `coolify:model:ImageScanNotificationState` `coolify:model:ImageScanPolicy` | DEV-007 |
| `coolify:model:Star` | N/A: starring a resource in Coolify's UI. A favourite marker the simple frontend rule leaves out, like the recently-viewed lists above. |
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

## Komodo API requests

Komodo is GPL-3.0, so these rows map features only. See [D-11](../decisions.md#locked-decisions).

| Upstream units | Features |
|---|---|
| `komodo:execute:action.RunAction` `komodo:execute:action.CancelAction` | AUT-003 |
| `komodo:execute:action.BatchRunAction` `komodo:execute:build.BatchRunBuild` `komodo:execute:deployment.BatchDeploy` `komodo:execute:deployment.BatchDestroyDeployment` `komodo:execute:procedure.BatchRunProcedure` `komodo:execute:repo.BatchCloneRepo` `komodo:execute:repo.BatchPullRepo` `komodo:execute:repo.BatchBuildRepo` `komodo:execute:stack.BatchDeployStack` `komodo:execute:stack.BatchDeployStackIfChanged` `komodo:execute:stack.BatchPullStack` `komodo:execute:stack.BatchDestroyStack` | AUT-002 |
| `komodo:execute:alerter.TestAlerter` `komodo:execute:alerter.SendAlert` | NTF-003 |
| `komodo:execute:build.RunBuild` `komodo:execute:build.CancelBuild` | BLD-021 |
| `komodo:execute:deployment.Deploy` `komodo:execute:deployment.PullDeployment` `komodo:execute:deployment.StartDeployment` `komodo:execute:deployment.RestartDeployment` `komodo:execute:deployment.StopDeployment` `komodo:execute:deployment.DestroyDeployment` | APP-002 |
| `komodo:execute:deployment.CancelDeploy` `komodo:execute:stack.CancelStackDeploy` | JOB-006 |
| `komodo:execute:deployment.PauseDeployment` `komodo:execute:deployment.UnpauseDeployment` `komodo:execute:server.PauseContainer` `komodo:execute:server.UnpauseContainer` `komodo:execute:stack.PauseStack` `komodo:execute:stack.UnpauseStack` | RUN-036 |
| `komodo:execute:maintenance.ClearRepoCache` | AUT-009 |
| `komodo:execute:maintenance.BackupCoreDatabase` | BAK-008 |
| `komodo:execute:maintenance.GlobalAutoUpdate` | APP-020 |
| `komodo:execute:maintenance.RotateEncryptionKey` | SEC-002 |
| `komodo:execute:maintenance.RotateAllServerKeys` `komodo:execute:maintenance.RotateCoreKeys` | MSH-002 |
| `komodo:execute:procedure.RunProcedure` `komodo:execute:procedure.CancelProcedure` | AUT-001 |
| `komodo:execute:repo.CloneRepo` `komodo:execute:repo.PullRepo` `komodo:execute:repo.BuildRepo` `komodo:execute:repo.CancelRepoBuild` | AUT-009 |
| `komodo:execute:server.StartContainer` `komodo:execute:server.RestartContainer` `komodo:execute:server.StopContainer` `komodo:execute:server.DestroyContainer` | DCK-001 |
| `komodo:execute:server.StartAllContainers` `komodo:execute:server.RestartAllContainers` `komodo:execute:server.PauseAllContainers` `komodo:execute:server.UnpauseAllContainers` `komodo:execute:server.StopAllContainers` | SRV-025 |
| `komodo:execute:server.PruneContainers` `komodo:execute:server.PruneNetworks` `komodo:execute:server.PruneImages` `komodo:execute:server.PruneVolumes` `komodo:execute:server.PruneDockerBuilders` `komodo:execute:server.PruneSystem` | DCK-015 |
| `komodo:execute:server.PruneBuildx` | DCK-018 |
| `komodo:execute:server.DeleteNetwork` | DCK-010 |
| `komodo:execute:server.DeleteImage` | DCK-005 |
| `komodo:execute:server.DeleteVolume` | DCK-006 |
| `komodo:execute:stack.DeployStack` `komodo:execute:stack.PullStack` `komodo:execute:stack.StartStack` `komodo:execute:stack.RestartStack` `komodo:execute:stack.StopStack` `komodo:execute:stack.DestroyStack` | CMP-002 CMP-010 |
| `komodo:execute:stack.DeployStackIfChanged` | CMP-018 |
| `komodo:execute:stack.RunStackService` | CMP-019 |
| `komodo:execute:swarm.RemoveSwarmNodes` `komodo:execute:swarm.UpdateSwarmNode` `komodo:execute:swarm.RemoveSwarmStacks` `komodo:execute:swarm.RemoveSwarmServices` | DCK-020 |
| `komodo:execute:swarm.CreateSwarmConfig` `komodo:execute:swarm.RotateSwarmConfig` `komodo:execute:swarm.RemoveSwarmConfigs` `komodo:execute:swarm.CreateSwarmSecret` `komodo:execute:swarm.RotateSwarmSecret` `komodo:execute:swarm.RemoveSwarmSecrets` | DCK-019 |
| `komodo:execute:sync.RunSync` | AUT-006 |
| `komodo:write:action.*` `komodo:read:action.*` | AUT-003 |
| `komodo:write:alert.CloseAlert` `komodo:read:alert.*` | NTF-029 |
| `komodo:write:alerter.*` `komodo:read:alerter.*` | NTF-003 |
| `komodo:write:api_key.*` `komodo:read:user.ListApiKeysForServiceUser` `komodo:write:user.CreateServiceUser` `komodo:write:user.UpdateServiceUserDescription` `komodo:read:user.ListSigningKeys` `komodo:read:user.ListSigningKeysForServiceUser` `komodo:write:signing_key.CreateSigningKeyForServiceUser` `komodo:write:signing_key.DeleteSigningKeyForServiceUser` `komodo:write:signing_key.UpdateSigningKey` | IAM-034 |
| `komodo:write:build.*` `komodo:read:build.GetBuild` `komodo:read:build.ListBuilds` `komodo:read:build.ListFullBuilds` `komodo:read:build.GetBuildActionState` `komodo:read:build.GetBuildsSummary` | BLD-021 |
| `komodo:read:build.GetBuildMonthlyStats` | BLD-023 |
| `komodo:read:build.ListBuildVersions` | BLD-020 |
| `komodo:read:build.ListCommonBuildExtraArgs` `komodo:read:deployment.ListCommonDeploymentExtraArgs` `komodo:read:stack.ListCommonStackExtraArgs` `komodo:read:stack.ListCommonStackBuildExtraArgs` `komodo:write:user.PushRecentlyViewed` `komodo:write:user.SetLastSeenUpdate` | N/A: form suggestions and recently-viewed lists. Conveniences that the simple frontend rule leaves out |
| `komodo:write:builder.*` `komodo:read:builder.*` | EXE-011 BLD-022 |
| `komodo:write:deployment.CreateDeployment` `komodo:write:deployment.DeleteDeployment` `komodo:write:deployment.UpdateDeployment` `komodo:write:deployment.RenameDeployment` `komodo:read:deployment.GetDeployment` `komodo:read:deployment.ListDeployments` `komodo:read:deployment.ListFullDeployments` `komodo:read:deployment.GetDeploymentActionState` `komodo:read:deployment.GetDeploymentsSummary` | APP-001 |
| `komodo:write:deployment.CopyDeployment` | APP-006 |
| `komodo:write:deployment.CreateDeploymentFromContainer` | APP-021 |
| `komodo:write:deployment.CheckDeploymentForUpdate` `komodo:write:deployment.BatchCheckDeploymentForUpdate` | APP-020 NTF-027 |
| `komodo:read:deployment.GetDeploymentContainer` `komodo:read:deployment.InspectDeploymentContainer` `komodo:read:deployment.InspectDeploymentSwarmService` `komodo:read:deployment.GetDeploymentStats` | DCK-004 OBS-003 |
| `komodo:write:onboarding_key.*` `komodo:read:onboarding_key.*` `komodo:write:server.UpdateServerPublicKey` `komodo:write:server.RotateServerKeys` | MSH-002 |
| `komodo:write:permissions.UpdatePermissionOnTarget` `komodo:write:permissions.UpdatePermissionOnResourceType` `komodo:write:permissions.UpdateUserBasePermissions` `komodo:read:permission.*` | IAM-033 |
| `komodo:write:permissions.UpdateUserAdmin` | IAM-007 |
| `komodo:write:procedure.*` `komodo:read:procedure.*` | AUT-001 |
| `komodo:write:provider.CreateGitProviderAccount` `komodo:write:provider.UpdateGitProviderAccount` `komodo:write:provider.DeleteGitProviderAccount` `komodo:read:provider.GetGitProviderAccount` `komodo:read:provider.ListGitProviderAccounts` | GIT-001 |
| `komodo:write:provider.CreateImageRegistryAccount` `komodo:write:provider.UpdateImageRegistryAccount` `komodo:write:provider.DeleteImageRegistryAccount` `komodo:read:provider.GetImageRegistryAccount` `komodo:read:provider.ListImageRegistryAccounts` | GIT-018 |
| `komodo:write:repo.*` `komodo:read:repo.*` | AUT-009 |
| `komodo:write:resource.UpdateResourceMeta` `komodo:write:tags.*` `komodo:read:tag.*` | PLT-010 |
| `komodo:write:server.CreateServer` `komodo:write:server.DeleteServer` `komodo:write:server.UpdateServer` `komodo:write:server.RenameServer` `komodo:read:server.GetServer` `komodo:read:server.ListServers` `komodo:read:server.ListFullServers` `komodo:read:server.GetServerState` `komodo:read:server.GetServerActionState` `komodo:read:server.GetServersSummary` | SRV-001 |
| `komodo:read:server.GetServerResourceCounts` | OBS-006 |
| `komodo:read:user.ListLoginRecords` | SRV-009 |
| `komodo:write:user.EndUserSessions` | IAM-004 |
| `komodo:write:server.CopyServer` `komodo:write:stack.CopyStack` `komodo:write:swarm.CopySwarm` `komodo:write:action.CopyAction` `komodo:write:alerter.CopyAlerter` `komodo:write:build.CopyBuild` `komodo:write:builder.CopyBuilder` `komodo:write:procedure.CopyProcedure` `komodo:write:repo.CopyRepo` `komodo:write:sync.CopyResourceSync` | AUT-011 |
| `komodo:write:server.CreateNetwork` | DCK-010 |
| `komodo:read:server.GetPeripheryInformation` | MSH-001 |
| `komodo:read:server.GetSystemInformation` `komodo:read:server.GetSystemStats` | OBS-001 |
| `komodo:read:server.ListSystemProcesses` | SRV-026 |
| `komodo:read:server.GetHistoricalServerStats` | OBS-002 |
| `komodo:write:stack.CreateStack` `komodo:write:stack.DeleteStack` `komodo:write:stack.UpdateStack` `komodo:write:stack.RenameStack` `komodo:read:stack.GetStack` `komodo:read:stack.ListStacks` `komodo:read:stack.ListFullStacks` `komodo:read:stack.GetStackActionState` `komodo:read:stack.GetStacksSummary` | CMP-001 |
| `komodo:write:stack.WriteStackFileContents` `komodo:write:stack.RefreshStackCache` | CMP-020 |
| `komodo:write:stack.CheckStackForUpdate` `komodo:write:stack.BatchCheckStackForUpdate` | CMP-018 |
| `komodo:read:stack.ListStackServices` `komodo:read:stack.ListAllStackServices` `komodo:read:stack.InspectStackContainer` `komodo:read:stack.InspectStackSwarmService` `komodo:read:stack.InspectStackSwarmInfo` | CMP-009 |
| `komodo:write:swarm.CreateSwarm` `komodo:write:swarm.DeleteSwarm` `komodo:write:swarm.UpdateSwarm` `komodo:write:swarm.RenameSwarm` `komodo:read:swarm.GetSwarm` `komodo:read:swarm.ListSwarms` `komodo:read:swarm.ListFullSwarms` `komodo:read:swarm.GetSwarmActionState` `komodo:read:swarm.GetSwarmsSummary` `komodo:read:swarm.InspectSwarm` `komodo:read:swarm.ListSwarmNodes` `komodo:read:swarm.InspectSwarmNode` | DCK-012 DCK-013 |
| `komodo:read:swarm.ListSwarmServices` `komodo:read:swarm.InspectSwarmService` `komodo:read:swarm.ListSwarmTasks` `komodo:read:swarm.InspectSwarmTask` `komodo:read:swarm.ListSwarmStacks` `komodo:read:swarm.InspectSwarmStack` `komodo:read:swarm.ListSwarmNetworks` | DCK-020 |
| `komodo:read:swarm.ListSwarmSecrets` `komodo:read:swarm.InspectSwarmSecret` `komodo:read:swarm.ListSwarmConfigs` `komodo:read:swarm.InspectSwarmConfig` | DCK-019 |
| `komodo:write:sync.CreateResourceSync` `komodo:write:sync.DeleteResourceSync` `komodo:write:sync.UpdateResourceSync` `komodo:write:sync.RenameResourceSync` `komodo:read:sync.*` | AUT-005 |
| `komodo:write:sync.RefreshResourceSyncPending` | AUT-006 |
| `komodo:write:sync.WriteSyncFileContents` `komodo:write:sync.CommitSync` | AUT-007 |
| `komodo:write:terminal.*` `komodo:read:terminal.*` | SRV-028 |
| `komodo:write:user.DeleteUser` | IAM-022 |
| `komodo:write:user.CreateLocalUser` | IAM-001 |
| `komodo:write:user_group.*` `komodo:read:user_group.*` | IAM-032 |
| `komodo:write:variable.*` `komodo:read:variable.*` | ENV-011 |
| `komodo:read:docker.GetContainersSummary` `komodo:read:docker.ListAllContainers` `komodo:read:docker.ListContainers` `komodo:read:docker.InspectContainer` | DCK-001 |
| `komodo:read:docker.GetResourceMatchingContainer` | DCK-004 |
| `komodo:read:docker.ListComposeProjects` | CMP-022 |
| `komodo:read:docker.ListNetworks` `komodo:read:docker.InspectNetwork` | DCK-010 DCK-011 |
| `komodo:read:docker.ListImages` `komodo:read:docker.InspectImage` | DCK-005 |
| `komodo:read:docker.ListImageHistory` | DCK-018 |
| `komodo:read:docker.ListVolumes` `komodo:read:docker.InspectVolume` | DCK-006 |
| `komodo:read:deployment.GetDeploymentLog` `komodo:read:deployment.SearchDeploymentLog` `komodo:read:docker.GetContainerLog` `komodo:read:docker.SearchContainerLog` | APP-007 OBS-004 |
| `komodo:read:stack.GetStackLog` `komodo:read:stack.SearchStackLog` | CMP-015 |
| `komodo:read:swarm.GetSwarmServiceLog` `komodo:read:swarm.SearchSwarmServiceLog` | DCK-020 |
| `komodo:read:schedule.ListSchedules` | AUT-004 |
| `komodo:read:toml.*` | AUT-008 |
| `komodo:read:update.*` | JOB-017 |
| `komodo:read:user.ListApiKeys` | IAM-011 |
| `komodo:read:user.FindUser` `komodo:read:user.ListUsers` `komodo:read:user.GetUsername` | IAM-005 |

## Pier routes and modules

Pier is AGPL-3.0, so these rows map features only. See [D-11](../decisions.md#locked-decisions).

| Upstream units | Features |
|---|---|
| `pier:api:/account/2fa*` | IAM-003 |
| `pier:api:/account/me` `pier:api:/auth/login` `pier:api:/auth/login/2fa` `pier:api:/auth/logout` `pier:api:/auth/session` | IAM-001 |
| `pier:api:/account/password` | IAM-002 |
| `pier:api:/account/sessions*` | IAM-004 |
| `pier:api:/account/tokens*` | IAM-011 |
| `pier:api:/admin/settings/railpack` | BLD-025 |
| `pier:api:/alerts` `pier:api:/alerts/{id}` `pier:api:/alerts/{id}/test` `pier:api:/alerts/{id}/toggle` | OBS-005 |
| `pier:api:/alerts/events` `pier:api:/alerts/{id}/events` | NTF-029 |
| `pier:api:/audit/events` | IAM-024 |
| `pier:api:/auth/setup` | IAM-037 |
| `pier:api:/backups/{backup_id}` | BAK-010 |
| `pier:api:/backups/{backup_id}/download` | BAK-011 |
| `pier:api:/backups/{backup_id}/restore` | BAK-005 |
| `pier:api:/backups` | BAK-002 BAK-010 |
| `pier:api:/backup-schedules` | BAK-003 |
| `pier:api:/canvas*` | OPT-003 |
| `pier:api:/catalog*` | TPL-003 |
| `pier:api:/containers` `pier:api:/containers/{id}` `pier:api:/containers/{id}/start` `pier:api:/containers/{id}/stop` `pier:api:/containers/{id}/restart` | DCK-001 |
| `pier:api:/containers/{id}/logs*` | OBS-004 |
| `pier:api:/containers/{id}/stats` `pier:api:/containers/all-stats` | OBS-003 |
| `pier:api:/domains` `pier:api:/domains/{id}` | DOM-001 |
| `pier:api:/domains/dns-check` | DOM-008 |
| `pier:api:/domains/{id}/activate` `pier:api:/domains/{id}/deactivate` | DOM-007 |
| `pier:api:/events/ws` | DCK-009 |
| `pier:api:/export` `pier:api:/projects/{id}/export` `pier:api:/resources/{id}/export` `pier:api:/servers/{id}/export` `pier:api:/export-runs` `pier:api:/export-runs/{id}` `pier:api:/export-runs/{id}/download` `pier:api:/export-schedules` `pier:api:/export-schedules/{id}` `pier:api:/export-schedules/{id}/run` | BAK-024 |
| `pier:api:/federation-tokens*` `pier:api:/federation/projects` `pier:api:/federation/stacks` `pier:api:/federation/status` `pier:api:/federation/sync` `pier:api:/grants*` `pier:api:/peers/*` `pier:api:/servers/{id}/federation-token` | MSH-008 |
| `pier:api:/federation/peer/*` `pier:api:/release/{stack_id}` `pier:api:/rotate-token` | MSH-009 |
| `pier:api:/health` | PLT-008 |
| `pier:api:/images*` | DCK-005 |
| `pier:api:/install-helper.sh` `pier:api:/network/mesh*` | MSH-004 |
| `pier:api:/network/service-dns*` | MSH-005 |
| `pier:api:/invitations*` `pier:api:/users/invite` | IAM-006 |
| `pier:api:/networks*` | DCK-010 |
| `pier:api:/notifications/alerts*` | NTF-005 |
| `pier:api:/notifications/channels/*` | NTF-001 NTF-003 |
| `pier:api:/projects` `pier:api:/projects/{id}` | PLT-012 |
| `pier:api:/projects/{id}/members*` | IAM-009 |
| `pier:api:/projects/{id}/services/{name}/deploy` `pier:api:/services/{id}/deploy` | APP-002 |
| `pier:api:/proxy/disable` `pier:api:/proxy/enable` `pier:api:/proxy/settings` `pier:api:/proxy/status` | PRX-005 |
| `pier:api:/proxy/update` `pier:api:/proxy/version` | PRX-011 |
| `pier:api:/registries*` | GIT-018 |
| `pier:api:/registry/npm/*` `pier:api:/registry/packages/*` `pier:api:/registry/settings` | DEV-005 |
| `pier:api:/registry/proxy/*` | DEV-006 |
| `pier:api:/resources` `pier:api:/resources/{id}` `pier:api:/resources/{id}/rename` `pier:api:/resources/{id}/settings` | APP-001 |
| `pier:api:/resources/{id}/backup-schedules*` | BAK-003 |
| `pier:api:/resources/{id}/backups*` | BAK-002 |
| `pier:api:/resources/{id}/compose-services` | CMP-009 |
| `pier:api:/resources/{id}/databases*` | DBS-030 |
| `pier:api:/resources/{id}/db-browser/mongo/*` | DEV-003 |
| `pier:api:/resources/{id}/db-browser/redis/*` | DEV-004 |
| `pier:api:/resources/{id}/db-browser/databases` `pier:api:/resources/{id}/db-browser/objects` `pier:api:/resources/{id}/db-browser/rows*` `pier:api:/resources/{id}/db-browser/structure` | DEV-001 |
| `pier:api:/resources/{id}/db-browser/query*` | DEV-002 |
| `pier:api:/resources/{id}/dependencies*` | APP-022 |
| `pier:api:/resources/{id}/deploy` `pier:api:/resources/{id}/redeploy` `pier:api:/resources/{id}/restart` `pier:api:/resources/{id}/start` `pier:api:/resources/{id}/stop` | APP-002 |
| `pier:api:/resources/{id}/deployment-logs` `pier:api:/resources/{id}/deployments` `pier:api:/resources/{id}/deployments/{dep_id}` | JOB-012 |
| `pier:api:/resources/{id}/deployments/{dep_id}/cancel` | JOB-006 |
| `pier:api:/resources/{id}/domains` | DOM-001 |
| `pier:api:/resources/{id}/env` | ENV-001 |
| `pier:api:/resources/{id}/git` | SRC-001 |
| `pier:api:/resources/{id}/git-compose` `pier:api:/resources/{id}/reload-compose` | CMP-003 |
| `pier:api:/resources/{id}/load-balance` `pier:api:/resources/{id}/nodes` | MSH-006 |
| `pier:api:/resources/{id}/network` | RUN-006 |
| `pier:api:/resources/{id}/pgdata-repair` `pier:api:/resources/{id}/pgdata-status` | DBS-031 |
| `pier:api:/resources/{id}/port-public` `pier:api:/resources/{id}/port-protocol` | RUN-004 |
| `pier:api:/resources/{id}/pgvector` | DBS-029 |
| `pier:api:/resources/{id}/rollback` | APP-009 |
| `pier:api:/resources/{id}/scale` | RUN-003 |
| `pier:api:/s3*` | BAK-001 |
| `pier:api:/schedules*` | OBS-021 |
| `pier:api:/security/settings` | IAM-035 |
| `pier:api:/servers` `pier:api:/servers/{id}` `pier:api:/servers/{id}/name` | SRV-001 |
| `pier:api:/servers/download/{name}` `pier:api:/servers/heartbeat` `pier:api:/servers/install-script` `pier:api:/servers/{id}/deploy` `pier:api:/servers/{id}/stop` `pier:api:/servers/{id}/proxy/{*rest}` | MSH-001 |
| `pier:api:/servers/{id}/handshake` `pier:api:/servers/{id}/rotate` | MSH-002 |
| `pier:api:/servers/{id}/containers` | DCK-001 |
| `pier:api:/servers/{id}/metrics` | OBS-006 |
| `pier:api:/servers/{id}/promote*` | MSH-010 |
| `pier:api:/servers/{id}/test` | EXE-012 |
| `pier:api:/sources` `pier:api:/sources/{id}` `pier:api:/sources/{id}/branches/{*repo}` `pier:api:/sources/{id}/repos` | GIT-001 GIT-002 |
| `pier:api:/sources/github/*` | GIT-010 |
| `pier:api:/sources/{id}/file` | GIT-020 |
| `pier:api:/stacks` `pier:api:/stacks/{id}` | CMP-001 |
| `pier:api:/stacks/{id}/deploy` `pier:api:/stacks/{id}/down` `pier:api:/stacks/{id}/restart` | CMP-002 CMP-010 |
| `pier:api:/stacks/{id}/logs*` | CMP-015 |
| `pier:api:/stacks/{id}/migrate` | CMP-023 |
| `pier:api:/system/cleanup` `pier:api:/system/cleanup-info` `pier:api:/system/cleanup-settings` | SRV-017 |
| `pier:api:/system/disk-usage` | DCK-008 |
| `pier:api:/system/docker` `pier:api:/system/info` | SRV-021 |
| `pier:api:/system/logs*` | SRV-027 |
| `pier:api:/system/metrics` | OBS-001 |
| `pier:api:/system/timezone` | PLT-019 |
| `pier:api:/system/update*` | PLT-003 |
| `pier:api:/tasks/runs*` | JOB-017 |
| `pier:api:/tasks/templates*` | JOB-018 |
| `pier:api:/users` `pier:api:/users/{id}` | IAM-005 |
| `pier:api:/users/{id}/role` | IAM-007 |
| `pier:api:/webhooks/*` | GIT-007 |
| `pier:mod:alerts` | OBS-005 NTF-001 |
| `pier:mod:auth` | IAM-001 IAM-003 |
| `pier:mod:backup` | BAK-002 BAK-005 |
| `pier:mod:catalog` | TPL-003 MSH-014 |
| `pier:mod:deploy` | APP-002 APP-009 |
| `pier:mod:docker` | DCK-001 SRV-017 |
| `pier:mod:export` | BAK-024 |
| `pier:mod:federation` | MSH-008 MSH-009 |
| `pier:mod:git` | GIT-002 GIT-009 |
| `pier:mod:i18n` | OPT-006 |
| `pier:mod:network` `pier:mod:pier-net-helper` | MSH-004 |
| `pier:mod:pier-agent` | MSH-001 |
| `pier:mod:proxy` | PRX-001 PRX-019 |
| `pier:mod:registry` | DEV-005 DEV-006 |
| `pier:mod:s3` | BAK-001 BAK-025 |
| `pier:mod:scheduler` | OBS-021 |
| `pier:mod:tasks` | JOB-017 |
| `pier:mod:tls` | DOM-014 |
| `pier:api:/system-backups` `pier:api:/system-backups/{name}/download` | BAK-008 |
| `pier:api:/x/{name}` | N/A: a throwaway route inside a Pier unit test, not a feature. |
| `pier:mod:updates` | SRV-010 SRV-011 PLT-003 |

## Temps crates and route groups

Temps is MIT or Apache-2.0, so its code may be reused with attribution. A crate is one unit, plus one unit per API path group.

| Upstream units | Features |
|---|---|
| `temps:crate:temps-agent-core` `temps:crate:temps-ai-agent-cli` `temps:crate:temps-ai-agents` `temps:api:temps-ai-agents:agents` `temps:api:temps-ai-agents:projects` | AIX-003 |
| `temps:api:temps-ai-agents:preview-gateway` `temps:crate:temps-preview-gateway` | AIX-006 |
| `temps:api:temps-ai-agents:settings` `temps:crate:temps-ai-cli` | AIX-007 |
| `temps:crate:temps-agents-mcp-proxy` | AIX-008 |
| `temps:crate:temps-ai` `temps:crate:temps-ai-gateway` `temps:api:temps-ai-gateway:*` | AIX-001 |
| `temps:crate:temps-ai-api-tools` `temps:api:temps-ai-api-tools:*` `temps:crate:temps-ai-chat` `temps:api:temps-ai-chat:*` | AIX-002 |
| `temps:crate:temps-memory` | AIX-009 |
| `temps:crate:temps-alarms` | APM-015 |
| `temps:crate:temps-analytics` `temps:api:temps-analytics:*` `temps:crate:temps-analytics-backend` `temps:crate:temps-analytics-events` `temps:api:temps-analytics-events:*` | APM-001 |
| `temps:crate:temps-analytics-funnels` `temps:api:temps-analytics-funnels:*` | APM-002 |
| `temps:crate:temps-analytics-performance` `temps:api:temps-analytics-performance:*` | APM-003 |
| `temps:crate:temps-analytics-session-replay` `temps:api:temps-analytics-session-replay:*` | APM-004 |
| `temps:crate:temps-audit` `temps:api:temps-audit:*` | IAM-024 |
| `temps:crate:temps-auth` `temps:api:temps-auth:auth` `temps:api:temps-auth:logout` `temps:api:temps-auth:user` | IAM-001 IAM-003 IAM-035 IAM-036 |
| `temps:api:temps-auth:admin` | IAM-016 |
| `temps:api:temps-auth:api-keys` | IAM-011 |
| `temps:api:temps-auth:users` `temps:crate:temps-teams` `temps:api:temps-teams:*` | IAM-005 IAM-009 |
| `temps:crate:temps-authz` | IAM-008 |
| `temps:crate:temps-backup` `temps:api:temps-backup:*` | BAK-002 BAK-005 BAK-023 |
| `temps:crate:temps-blob` `temps:api:temps-blob:*` | SVC-004 |
| `temps:crate:temps-captcha-wasm` `temps:crate:temps-shield` | EDG-003 |
| `temps:crate:temps-ci-tokens` `temps:api:temps-ci-tokens:*` | BLD-026 |
| `temps:crate:temps-cli` `temps:api:temps-cli:*` | PLT-024 |
| `temps:crate:temps-clickhouse` | APM-008 |
| `temps:crate:temps-cloud` `temps:api:temps-cloud:*` `temps:crate:temps-cloud-client` `temps:crate:temps-cloud-protocol` | N/A: client for Temps' own paid hosted service. There is no equivalent service to connect to |
| `temps:api:temps-insights:projects` `temps:crate:temps-insights` | APM-001 |
| `temps:api:temps-service-access:access-services` `temps:api:temps-service-access:access-sessions` `temps:api:temps-service-access:access-vaults` `temps:api:temps-service-access:projects` `temps:api:temps-service-access:service-access` `temps:crate:temps-service-access` `temps:crate:temps-service-access-runtime` | EDG-005 |
| `temps:api:temps-service-access:sandboxes` `temps:crate:temps-workload-egress` | AIX-004 |
| `temps:api:temps-surveys:_temps` `temps:api:temps-surveys:projects` `temps:crate:temps-surveys` | N/A: Temps surveys its own users. Not a product feature to port. |
| `temps:api:temps-workflows:projects` `temps:api:temps-workflows:workflow-runs` `temps:api:temps-workflows:workflows` `temps:crate:temps-workflows` `temps:crate:temps-workflows-sdk` | AIX-003 |
| `temps:crate:temps-connector-pins` | EDG-008 |
| `temps:crate:temps-uptime-probe` | APM-012 |
| `temps:crate:temps-config` `temps:crate:temps-config-handlers` `temps:api:temps-config-handlers:settings` | PLT-018 MSH-007 |
| `temps:api:temps-config-handlers:platform` | PLT-026 |
| `temps:crate:temps-core` `temps:api:temps-core:*` `temps:crate:temps-database` `temps:crate:temps-docker-capture` `temps:crate:temps-docker-util` `temps:crate:temps-entities` `temps:crate:temps-file-store` `temps:crate:temps-migrations` `temps:crate:temps-schema` `temps:crate:temps-service-protocol` `temps:crate:temps-test-utils` `temps:crate:temps-test-containers` | N/A: internal library or test tool with no user-facing feature of its own |
| `temps:crate:temps-credential-checks` | DEV-010 |
| `temps:crate:temps-deployer` `temps:crate:temps-deployments` `temps:api:temps-deployments:*` | APP-002 RUN-002 |
| `temps:crate:temps-deployment-logs` | JOB-012 |
| `temps:crate:temps-dns` `temps:api:temps-dns:dns-providers` `temps:api:temps-dns:dns-records` `temps:api:temps-dns:internal` | DNS-001 DNS-002 |
| `temps:api:temps-dns:delivery-capabilities` `temps:api:temps-dns:delivery-profiles` `temps:api:temps-dns:projects` | EDG-007 |
| `temps:crate:temps-docker-housekeeping` `temps:api:temps-docker-housekeeping:*` | SRV-017 DCK-008 |
| `temps:crate:temps-domains` `temps:api:temps-domains:*` | DOM-001 DOM-002 DOM-008 DOM-016 |
| `temps:crate:temps-edge` | MSH-013 |
| `temps:crate:temps-edge-rules` | EDG-001 |
| `temps:crate:temps-email` `temps:api:temps-email:*` | SVC-001 |
| `temps:crate:temps-email-tracking` `temps:api:temps-email-tracking:*` | SVC-002 |
| `temps:crate:temps-environments` `temps:api:temps-environments:*` | ENV-001 PLT-012 |
| `temps:crate:temps-error-tracking` `temps:api:temps-error-tracking:*` | APM-006 APM-007 |
| `temps:crate:temps-external-plugins` `temps:api:temps-external-plugins:*` `temps:crate:temps-plugin-protocol` `temps:crate:temps-plugin-sdk` | DEV-012 |
| `temps:crate:temps-flags` `temps:api:temps-flags:*` | SVC-005 |
| `temps:crate:temps-geo` `temps:api:temps-geo:*` | OBS-019 |
| `temps:crate:temps-git` `temps:api:temps-git:git` `temps:api:temps-git:git-connections` `temps:api:temps-git:git-providers` `temps:api:temps-git:webhook` | GIT-001 GIT-005 GIT-007 |
| `temps:api:temps-git:repositories` `temps:api:temps-git:repository` | GIT-002 GIT-020 |
| `temps:crate:temps-git-credential` | SRC-002 |
| `temps:crate:temps-import` `temps:api:temps-import:*` `temps:crate:temps-import-caprover` `temps:crate:temps-import-docker` `temps:crate:temps-import-kamal` `temps:crate:temps-import-kubernetes` `temps:crate:temps-import-portainer` `temps:crate:temps-import-types` | DEV-009 |
| `temps:crate:temps-import-coolify` | REL-008 |
| `temps:crate:temps-import-dokploy` | REL-007 |
| `temps:crate:temps-infra` `temps:api:temps-infra:*` | PLT-008 DOM-008 |
| `temps:crate:temps-ingress` `temps:api:temps-ingress:ingress` `temps:api:temps-ingress:projects` `temps:api:temps-ingress:settings` | EDG-008 |
| `temps:api:temps-ingress:cloudflare-access` | EDG-006 |
| `temps:api:temps-ingress:gate` | EDG-005 |
| `temps:crate:temps-kv` `temps:api:temps-kv:*` | SVC-003 |
| `temps:crate:temps-log-aggregator` `temps:api:temps-log-aggregator:*` | APM-011 |
| `temps:crate:temps-mcp-server` | PLT-017 |
| `temps:crate:temps-metrics` | OBS-009 |
| `temps:crate:temps-monitoring` `temps:api:temps-monitoring:*` | APM-012 APM-014 APM-015 |
| `temps:crate:temps-netpol-ebpf` `temps:crate:temps-netpol-ebpf-common` `temps:crate:temps-netpol-probe` `temps:crate:temps-network-policy` `temps:api:temps-network-policy:*` `temps:crate:temps-workload-netpol` | MSH-011 |
| `temps:crate:temps-network` `temps:crate:temps-wireguard` | MSH-004 |
| `temps:crate:temps-node-agent` `temps:api:temps-node-agent:*` | MSH-001 |
| `temps:crate:temps-node-dns` | MSH-005 |
| `temps:crate:temps-nodes` `temps:api:temps-nodes:*` | MSH-006 MSH-007 |
| `temps:crate:temps-notifications` `temps:api:temps-notifications:notification-preferences` `temps:api:temps-notifications:notification-providers` | NTF-001 NTF-003 |
| `temps:api:temps-notifications:notification-routes` | NTF-031 |
| `temps:api:temps-notifications:weekly-digest` | NTF-030 |
| `temps:crate:temps-observability` `temps:api:temps-observability:*` | APM-009 |
| `temps:crate:temps-otel` `temps:api:temps-otel:*` | APM-008 APM-009 APM-010 |
| `temps:crate:temps-presets` | BLD-024 CMP-021 ENV-012 |
| `temps:crate:temps-product-telemetry` `temps:api:temps-product-telemetry:*` | N/A: reports anonymous usage to the Temps maintainers. Oxploy does not phone home, and a platform people self-host for control should not start to |
| `temps:crate:temps-project-groups` `temps:api:temps-project-groups:*` | DEV-013 |
| `temps:crate:temps-projects` `temps:api:temps-projects:*` | APP-001 PLT-012 SRC-006 |
| `temps:crate:temps-providers` `temps:api:temps-providers:*` `temps:crate:temps-providers-core` | DBS-012 DBS-026 DBS-034 BAK-022 |
| `temps:crate:temps-providers-postgres` | DBS-001 DBS-031 MSH-014 |
| `temps:crate:temps-providers-mariadb` | DBS-003 |
| `temps:crate:temps-providers-mongodb` | DBS-004 |
| `temps:crate:temps-providers-redis` | DBS-005 |
| `temps:crate:temps-providers-s3` | DBS-033 |
| `temps:crate:temps-proxy` `temps:api:temps-proxy:lb` `temps:api:temps-proxy:projects` | EDG-001 PRX-001 |
| `temps:api:temps-proxy:ip-access-control` | EDG-002 |
| `temps:api:temps-proxy:proxy-logs` | APM-016 |
| `temps:api:temps-proxy:settings` | EDG-003 |
| `temps:crate:temps-pty-agent` `temps:crate:temps-sandbox` `temps:api:temps-sandbox:*` | AIX-004 |
| `temps:crate:temps-queue` | JOB-001 |
| `temps:crate:temps-revenue` `temps:api:temps-revenue:*` | APM-017 |
| `temps:crate:temps-routes` | PRX-020 |
| `temps:crate:temps-runtime-health` | OBS-023 |
| `temps:crate:temps-sandbox-providers` `temps:crate:temps-vm-agent` | AIX-005 |
| `temps:crate:temps-screenshots` | DEV-008 |
| `temps:crate:temps-signatures` | EDG-004 |
| `temps:crate:temps-status-page` `temps:api:temps-status-page:*` | APM-012 APM-013 |
| `temps:crate:temps-traefik-discovery` `temps:api:temps-traefik-discovery:*` | PRX-021 |
| `temps:crate:temps-vulnerability-scanner` `temps:api:temps-vulnerability-scanner:*` | DEV-007 |
| `temps:crate:temps-webhooks` `temps:api:temps-webhooks:*` | NTF-002 NTF-031 |
| `temps:crate:temps-workload` `temps:crate:temps-workload-docker` `temps:crate:temps-workload-env` `temps:crate:temps-workload-ingress` `temps:crate:temps-workload-node` `temps:crate:temps-workload-plane` `temps:crate:temps-workload-volumes` | MSH-006 |
| `temps:crate:temps-workload-activator` | MSH-012 |
| `temps:crate:temps-email-inbound` `temps:api:temps-email-inbound:email-inbound` `temps:api:temps-email-inbound:t` | OPT-021 |
| `temps:crate:temps-image-automation` `temps:api:temps-image-automation:projects` | OPT-023 |
| `temps:crate:temps-image-pins` | OPT-028 |
| `temps:crate:temps-registry-logins` `temps:api:temps-registry-logins:registry-logins` | OPT-024 |
| `temps:api:temps-notifications:security-notifications` | NTF-033 |
| `temps:api:temps-service-access:vault-access-events` `temps:api:temps-service-access:vault-agent` | OPT-022 |

## Ployer routes and services

| Upstream units | Features |
|---|---|
| `ployer:api:/applications` `ployer:api:/applications/:id` | APP-001 |
| `ployer:api:/applications/:id/deploy` `ployer:service:deployment` | APP-002 |
| `ployer:api:/applications/:id/deploy-key` | SRC-002 |
| `ployer:api:/applications/:id/envs*` | ENV-001 |
| `ployer:api:/applications/:id/expose` | RUN-004 |
| `ployer:api:/applications/:id/terminal` | EXE-008 |
| `ployer:api:/applications/:app_id/domains` `ployer:api:/applications/:app_id/domains/:domain` | DOM-001 |
| `ployer:api:/applications/:app_id/domains/:domain/primary` | DOM-018 |
| `ployer:api:/applications/:app_id/domains/:domain/verify` | DOM-008 |
| `ployer:api:/applications/:app_id/domains/:domain/wildcard` | DOM-003 |
| `ployer:api:/applications/:app_id/health-check*` `ployer:service:app_health_monitor` | OBS-023 |
| `ployer:api:/applications/:app_id/stats` `ployer:service:stats_aggregator` | OBS-009 |
| `ployer:api:/applications/:app_id/webhooks` `ployer:service:webhook` | GIT-007 |
| `ployer:api:/applications/:app_id/webhooks/deliveries` | GIT-019 |
| `ployer:api:/webhooks/*` | GIT-007 |
| `ployer:api:/auth/*` | IAM-001 IAM-026 |
| `ployer:api:/containers*` | DCK-001 OBS-003 OBS-004 |
| `ployer:api:/deployments` `ployer:api:/deployments/:id` | JOB-012 |
| `ployer:api:/deployments/:id/cancel` | JOB-006 |
| `ployer:api:/health` | PLT-008 |
| `ployer:service:health_monitor` | SRV-013 |
| `ployer:api:/internal/tls-ask` | DOM-016 |
| `ployer:api:/networks*` | DCK-010 |
| `ployer:api:/volumes*` | DCK-006 |
| `ployer:api:/servers` `ployer:api:/servers/:id` | SRV-001 |
| `ployer:api:/servers/:id/resources` | OBS-001 |
| `ployer:api:/servers/:id/validate` | EXE-012 |
| `ployer:api:/settings` | PLT-018 |
| `ployer:api:/settings/cloudflare/zones` | DNS-002 |
| `ployer:api:/settings/dashboard-domain` | DOM-017 DOM-015 |
| `ployer:api:/system/update` | PLT-003 |
| `ployer:api:/system/version` | PLT-008 |
| `ployer:api:/templates*` | TPL-003 |
| `ployer:api:/ws` | OBS-004 |
| `ployer:service:caddy_reconcile` | PRX-009 PRX-020 |
