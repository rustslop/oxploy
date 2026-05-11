//! Migration stubs for OXploy database tables.
//!
//! These are placeholder migration functions. In a real implementation, these would
//! use `sea_orm_migration::prelude::*` to create proper migration files.
//!
//! Migrations should be managed via `sea-orm-migration` and run with the
//! `sea-orm-cli migrate` command or programmatically via `Database::apply_migrations()`.

use crate::error::InfraError;

/// Description of a pending migration.
#[derive(Debug, Clone)]
pub struct MigrationDescription {
    /// Migration name.
    pub name: String,
    /// DDL SQL statements to execute.
    pub up_sql: String,
    /// DDL SQL statements to roll back.
    pub down_sql: String,
}

// ---------------------------------------------------------------------------
// User table
// ---------------------------------------------------------------------------

/// Returns the CREATE TABLE statement for the `user` table.
pub fn create_users_table() -> MigrationDescription {
    MigrationDescription {
        name: "m20240101_000001_create_users_table".to_owned(),
        up_sql: r#"
            CREATE TABLE IF NOT EXISTS "user" (
                id TEXT PRIMARY KEY NOT NULL,
                "firstName" TEXT NOT NULL DEFAULT '',
                "lastName" TEXT NOT NULL DEFAULT '',
                "isRegistered" BOOLEAN NOT NULL DEFAULT false,
                "expirationDate" TEXT NOT NULL DEFAULT '',
                "createdAt" TEXT NOT NULL DEFAULT '',
                "twoFactorEnabled" BOOLEAN,
                email TEXT NOT NULL UNIQUE,
                "emailVerified" BOOLEAN NOT NULL,
                image TEXT,
                banned BOOLEAN,
                "banReason" TEXT,
                "banExpires" TIMESTAMP,
                "updatedAt" TIMESTAMP NOT NULL,
                role TEXT NOT NULL DEFAULT 'user',
                "enablePaidFeatures" BOOLEAN NOT NULL DEFAULT false,
                "allowImpersonation" BOOLEAN NOT NULL DEFAULT false,
                "enableEnterpriseFeatures" BOOLEAN NOT NULL DEFAULT false,
                "licenseKey" TEXT,
                "isValidEnterpriseLicense" BOOLEAN NOT NULL DEFAULT false,
                "stripeCustomerId" TEXT,
                "stripeSubscriptionId" TEXT,
                "serversQuantity" INTEGER NOT NULL DEFAULT 0,
                "sendInvoiceNotifications" BOOLEAN NOT NULL DEFAULT false,
                "isEnterpriseCloud" BOOLEAN NOT NULL DEFAULT false,
                "trustedOrigins" TEXT[],
                "bookmarkedTemplates" TEXT[] DEFAULT '{}'
            );
        "#
        .to_owned(),
        down_sql: r#"DROP TABLE IF EXISTS "user";"#.to_owned(),
    }
}

// ---------------------------------------------------------------------------
// Session table
// ---------------------------------------------------------------------------

/// Returns the CREATE TABLE statement for the `session` table.
pub fn create_sessions_table() -> MigrationDescription {
    MigrationDescription {
        name: "m20240101_000002_create_sessions_table".to_owned(),
        up_sql: r#"
            CREATE TABLE IF NOT EXISTS "session" (
                id TEXT PRIMARY KEY NOT NULL,
                "expiresAt" TIMESTAMP NOT NULL,
                token TEXT NOT NULL UNIQUE,
                "createdAt" TIMESTAMP NOT NULL,
                "updatedAt" TIMESTAMP NOT NULL,
                "ipAddress" TEXT,
                "userAgent" TEXT,
                "userId" TEXT NOT NULL REFERENCES "user"(id) ON DELETE CASCADE,
                "impersonatedBy" TEXT,
                "activeOrganizationId" TEXT
            );
            CREATE INDEX IF NOT EXISTS "session_userId_idx" ON "session"("userId");
        "#
        .to_owned(),
        down_sql: r#"DROP TABLE IF EXISTS "session";"#.to_owned(),
    }
}

// ---------------------------------------------------------------------------
// Account table
// ---------------------------------------------------------------------------

/// Returns the CREATE TABLE statement for the `account` table.
pub fn create_accounts_table() -> MigrationDescription {
    MigrationDescription {
        name: "m20240101_000003_create_accounts_table".to_owned(),
        up_sql: r#"
            CREATE TABLE IF NOT EXISTS "account" (
                id TEXT PRIMARY KEY NOT NULL,
                account_id TEXT NOT NULL DEFAULT '',
                provider_id TEXT NOT NULL,
                user_id TEXT NOT NULL REFERENCES "user"(id) ON DELETE CASCADE,
                "accessToken" TEXT,
                "refreshToken" TEXT,
                "idToken" TEXT,
                "accessTokenExpiresAt" TIMESTAMP,
                "refreshTokenExpiresAt" TIMESTAMP,
                scope TEXT,
                password TEXT,
                "is2FAEnabled" BOOLEAN NOT NULL DEFAULT false,
                "createdAt" TIMESTAMP NOT NULL,
                "updatedAt" TIMESTAMP NOT NULL,
                "resetPasswordToken" TEXT,
                "resetPasswordExpiresAt" TEXT,
                "confirmationToken" TEXT,
                "confirmationExpiresAt" TEXT
            );
            CREATE INDEX IF NOT EXISTS "account_userId_idx" ON "account"(user_id);
        "#
        .to_owned(),
        down_sql: r#"DROP TABLE IF EXISTS "account";"#.to_owned(),
    }
}

// ---------------------------------------------------------------------------
// Organization table
// ---------------------------------------------------------------------------

/// Returns the CREATE TABLE statement for the `organization` table.
pub fn create_organizations_table() -> MigrationDescription {
    MigrationDescription {
        name: "m20240101_000004_create_organizations_table".to_owned(),
        up_sql: r#"
            CREATE TABLE IF NOT EXISTS "organization" (
                id TEXT PRIMARY KEY NOT NULL,
                name TEXT NOT NULL,
                slug TEXT UNIQUE,
                logo TEXT,
                "createdAt" TIMESTAMP NOT NULL,
                metadata TEXT,
                "ownerId" TEXT NOT NULL REFERENCES "user"(id) ON DELETE CASCADE
            );
            CREATE INDEX IF NOT EXISTS "organization_ownerId_idx" ON "organization"("ownerId");
        "#
        .to_owned(),
        down_sql: r#"DROP TABLE IF EXISTS "organization";"#.to_owned(),
    }
}

// ---------------------------------------------------------------------------
// Organization Role table
// ---------------------------------------------------------------------------

/// Returns the CREATE TABLE statement for the `organization_role` table.
pub fn create_organization_roles_table() -> MigrationDescription {
    MigrationDescription {
        name: "m20240101_000005_create_organization_roles_table".to_owned(),
        up_sql: r#"
            CREATE TABLE IF NOT EXISTS "organization_role" (
                id TEXT PRIMARY KEY NOT NULL,
                "organizationId" TEXT NOT NULL REFERENCES "organization"(id) ON DELETE CASCADE,
                role TEXT NOT NULL,
                permission TEXT NOT NULL,
                "createdAt" TIMESTAMP NOT NULL DEFAULT NOW(),
                "updatedAt" TIMESTAMP
            );
            CREATE INDEX IF NOT EXISTS "organizationRole_organizationId_idx" ON "organization_role"("organizationId");
            CREATE INDEX IF NOT EXISTS "organizationRole_role_idx" ON "organization_role"(role);
        "#
        .to_owned(),
        down_sql: r#"DROP TABLE IF EXISTS "organization_role";"#.to_owned(),
    }
}

// ---------------------------------------------------------------------------
// Member table
// ---------------------------------------------------------------------------

/// Returns the CREATE TABLE statement for the `member` table.
pub fn create_members_table() -> MigrationDescription {
    MigrationDescription {
        name: "m20240101_000006_create_members_table".to_owned(),
        up_sql: r#"
            CREATE TABLE IF NOT EXISTS "member" (
                id TEXT PRIMARY KEY NOT NULL,
                "organizationId" TEXT NOT NULL REFERENCES "organization"(id) ON DELETE CASCADE,
                "userId" TEXT NOT NULL REFERENCES "user"(id) ON DELETE CASCADE,
                role TEXT NOT NULL,
                "createdAt" TIMESTAMP NOT NULL,
                "teamId" TEXT,
                "isDefault" BOOLEAN NOT NULL DEFAULT false,
                "canCreateProjects" BOOLEAN NOT NULL DEFAULT false,
                "canAccessToSSHKeys" BOOLEAN NOT NULL DEFAULT false,
                "canCreateServices" BOOLEAN NOT NULL DEFAULT false,
                "canDeleteProjects" BOOLEAN NOT NULL DEFAULT false,
                "canDeleteServices" BOOLEAN NOT NULL DEFAULT false,
                "canAccessToDocker" BOOLEAN NOT NULL DEFAULT false,
                "canAccessToAPI" BOOLEAN NOT NULL DEFAULT false,
                "canAccessToGitProviders" BOOLEAN NOT NULL DEFAULT false,
                "canAccessToTraefikFiles" BOOLEAN NOT NULL DEFAULT false,
                "canDeleteEnvironments" BOOLEAN NOT NULL DEFAULT false,
                "canCreateEnvironments" BOOLEAN NOT NULL DEFAULT false,
                "accessedProjects" TEXT[] NOT NULL DEFAULT '{}',
                "accessedEnvironments" TEXT[] NOT NULL DEFAULT '{}',
                "accessedServices" TEXT[] NOT NULL DEFAULT '{}',
                "accessedGitProviders" TEXT[] NOT NULL DEFAULT '{}',
                "accessedServers" TEXT[] NOT NULL DEFAULT '{}'
            );
            CREATE INDEX IF NOT EXISTS "member_organizationId_idx" ON "member"("organizationId");
            CREATE INDEX IF NOT EXISTS "member_userId_idx" ON "member"("userId");
            CREATE UNIQUE INDEX IF NOT EXISTS "member_organizationId_userId_key" ON "member"("organizationId", "userId");
        "#
        .to_owned(),
        down_sql: r#"DROP TABLE IF EXISTS "member";"#.to_owned(),
    }
}

// ---------------------------------------------------------------------------
// Invitation table
// ---------------------------------------------------------------------------

/// Returns the CREATE TABLE statement for the `invitation` table.
pub fn create_invitations_table() -> MigrationDescription {
    MigrationDescription {
        name: "m20240101_000007_create_invitations_table".to_owned(),
        up_sql: r#"
            CREATE TABLE IF NOT EXISTS "invitation" (
                id TEXT PRIMARY KEY NOT NULL,
                "organizationId" TEXT NOT NULL REFERENCES "organization"(id) ON DELETE CASCADE,
                email TEXT NOT NULL,
                role TEXT,
                status TEXT NOT NULL,
                "expiresAt" TIMESTAMP NOT NULL,
                "inviterId" TEXT NOT NULL REFERENCES "user"(id) ON DELETE CASCADE,
                "teamId" TEXT,
                "createdAt" TIMESTAMP NOT NULL DEFAULT NOW()
            );
            CREATE INDEX IF NOT EXISTS "invitation_organizationId_idx" ON "invitation"("organizationId");
        "#
        .to_owned(),
        down_sql: r#"DROP TABLE IF EXISTS "invitation";"#.to_owned(),
    }
}

// ---------------------------------------------------------------------------
// Project table
// ---------------------------------------------------------------------------

/// Returns the CREATE TABLE statement for the `project` table.
pub fn create_projects_table() -> MigrationDescription {
    MigrationDescription {
        name: "m20240101_000008_create_projects_table".to_owned(),
        up_sql: r#"
            CREATE TABLE IF NOT EXISTS "project" (
                "projectId" TEXT PRIMARY KEY NOT NULL,
                name TEXT NOT NULL,
                description TEXT,
                "createdAt" TEXT NOT NULL DEFAULT '',
                "organizationId" TEXT NOT NULL REFERENCES "organization"(id) ON DELETE CASCADE,
                env TEXT NOT NULL DEFAULT ''
            );
            CREATE INDEX IF NOT EXISTS "project_organizationId_idx" ON "project"("organizationId");
        "#
        .to_owned(),
        down_sql: r#"DROP TABLE IF EXISTS "project";"#.to_owned(),
    }
}

// ---------------------------------------------------------------------------
// Environment table
// ---------------------------------------------------------------------------

/// Returns the CREATE TABLE statement for the `environment` table.
pub fn create_environments_table() -> MigrationDescription {
    MigrationDescription {
        name: "m20240101_000009_create_environments_table".to_owned(),
        up_sql: r#"
            CREATE TABLE IF NOT EXISTS "environment" (
                "environmentId" TEXT PRIMARY KEY NOT NULL,
                name TEXT NOT NULL,
                description TEXT,
                "createdAt" TEXT NOT NULL DEFAULT '',
                env TEXT NOT NULL DEFAULT '',
                "projectId" TEXT NOT NULL REFERENCES "project"("projectId") ON DELETE CASCADE,
                "isDefault" BOOLEAN NOT NULL DEFAULT false
            );
            CREATE INDEX IF NOT EXISTS "environment_projectId_idx" ON "environment"("projectId");
        "#
        .to_owned(),
        down_sql: r#"DROP TABLE IF EXISTS "environment";"#.to_owned(),
    }
}

// ---------------------------------------------------------------------------
// Application table
// ---------------------------------------------------------------------------

/// Returns the CREATE TABLE statement for the `application` table.
pub fn create_applications_table() -> MigrationDescription {
    MigrationDescription {
        name: "m20240101_000010_create_applications_table".to_owned(),
        up_sql: r#"
            CREATE TABLE IF NOT EXISTS "application" (
                "applicationId" TEXT PRIMARY KEY NOT NULL,
                name TEXT NOT NULL,
                "appName" TEXT NOT NULL UNIQUE,
                description TEXT,
                env TEXT,
                "previewEnv" TEXT,
                "watchPaths" TEXT[],
                "previewBuildArgs" TEXT,
                "previewBuildSecrets" TEXT,
                "previewLabels" TEXT[],
                "previewWildcard" TEXT,
                "previewPort" INTEGER DEFAULT 3000,
                "previewHttps" BOOLEAN NOT NULL DEFAULT false,
                "previewPath" TEXT DEFAULT '/',
                "previewCertificateType" TEXT NOT NULL DEFAULT 'none',
                "previewCustomCertResolver" TEXT,
                "previewLimit" INTEGER DEFAULT 3,
                "isPreviewDeploymentsActive" BOOLEAN DEFAULT false,
                "previewRequireCollaboratorPermissions" BOOLEAN DEFAULT true,
                "rollbackActive" BOOLEAN DEFAULT false,
                "buildArgs" TEXT,
                "buildSecrets" TEXT,
                "memoryReservation" TEXT,
                "memoryLimit" TEXT,
                "cpuReservation" TEXT,
                "cpuLimit" TEXT,
                title TEXT,
                enabled BOOLEAN,
                subtitle TEXT,
                command TEXT,
                args TEXT[],
                icon TEXT,
                "refreshToken" TEXT,
                "sourceType" TEXT NOT NULL DEFAULT 'github',
                "cleanCache" BOOLEAN DEFAULT false,
                repository TEXT,
                owner TEXT,
                branch TEXT,
                "buildPath" TEXT DEFAULT '/',
                "triggerType" TEXT DEFAULT 'push',
                "autoDeploy" BOOLEAN DEFAULT true,
                "gitlabProjectId" INTEGER,
                "gitlabRepository" TEXT,
                "gitlabOwner" TEXT,
                "gitlabBranch" TEXT,
                "gitlabBuildPath" TEXT DEFAULT '/',
                "gitlabPathNamespace" TEXT,
                "giteaRepository" TEXT,
                "giteaOwner" TEXT,
                "giteaBranch" TEXT,
                "giteaBuildPath" TEXT DEFAULT '/',
                "bitbucketRepository" TEXT,
                "bitbucketRepositorySlug" TEXT,
                "bitbucketOwner" TEXT,
                "bitbucketBranch" TEXT,
                "bitbucketBuildPath" TEXT DEFAULT '/',
                username TEXT,
                password TEXT,
                "dockerImage" TEXT,
                "registryUrl" TEXT,
                "customGitUrl" TEXT,
                "customGitBranch" TEXT,
                "customGitBuildPath" TEXT,
                "customGitSSHKeyId" TEXT,
                "enableSubmodules" BOOLEAN NOT NULL DEFAULT false,
                dockerfile TEXT DEFAULT 'Dockerfile',
                "dockerContextPath" TEXT,
                "dockerBuildStage" TEXT,
                "dropBuildPath" TEXT,
                "healthCheckSwarm" JSONB,
                "restartPolicySwarm" JSONB,
                "placementSwarm" JSONB,
                "updateConfigSwarm" JSONB,
                "rollbackConfigSwarm" JSONB,
                "modeSwarm" JSONB,
                "labelsSwarm" JSONB,
                "networkSwarm" JSONB,
                "stopGracePeriodSwarm" BIGINT,
                "endpointSpecSwarm" JSONB,
                "ulimitsSwarm" JSONB,
                replicas INTEGER NOT NULL DEFAULT 1,
                "applicationStatus" TEXT NOT NULL DEFAULT 'idle',
                "buildType" TEXT NOT NULL DEFAULT 'nixpacks',
                "railpackVersion" TEXT DEFAULT '0.15.4',
                "herokuVersion" TEXT DEFAULT '24',
                "publishDirectory" TEXT,
                "isStaticSpa" BOOLEAN,
                "createEnvFile" BOOLEAN NOT NULL DEFAULT true,
                "createdAt" TEXT NOT NULL DEFAULT '',
                "registryId" TEXT,
                "rollbackRegistryId" TEXT,
                "environmentId" TEXT NOT NULL REFERENCES "environment"("environmentId") ON DELETE CASCADE,
                "githubId" TEXT,
                "gitlabId" TEXT,
                "giteaId" TEXT,
                "bitbucketId" TEXT,
                "serverId" TEXT,
                "buildServerId" TEXT,
                "buildRegistryId" TEXT
            );
            CREATE INDEX IF NOT EXISTS "application_environmentId_idx" ON "application"("environmentId");
        "#
        .to_owned(),
        down_sql: r#"DROP TABLE IF EXISTS "application";"#.to_owned(),
    }
}

// ---------------------------------------------------------------------------
// Compose table
// ---------------------------------------------------------------------------

/// Returns the CREATE TABLE statement for the `compose` table.
pub fn create_compose_table() -> MigrationDescription {
    MigrationDescription {
        name: "m20240101_000011_create_compose_table".to_owned(),
        up_sql: r#"
            CREATE TABLE IF NOT EXISTS "compose" (
                "composeId" TEXT PRIMARY KEY NOT NULL,
                name TEXT NOT NULL,
                "appName" TEXT NOT NULL UNIQUE,
                description TEXT,
                env TEXT,
                "composeFile" TEXT NOT NULL DEFAULT '',
                "refreshToken" TEXT,
                "sourceType" TEXT NOT NULL DEFAULT 'github',
                "composeType" TEXT NOT NULL DEFAULT 'docker-compose',
                repository TEXT,
                owner TEXT,
                branch TEXT,
                "autoDeploy" BOOLEAN DEFAULT true,
                "gitlabProjectId" INTEGER,
                "gitlabRepository" TEXT,
                "gitlabOwner" TEXT,
                "gitlabBranch" TEXT,
                "gitlabPathNamespace" TEXT,
                "bitbucketRepository" TEXT,
                "bitbucketRepositorySlug" TEXT,
                "bitbucketOwner" TEXT,
                "bitbucketBranch" TEXT,
                "giteaRepository" TEXT,
                "giteaOwner" TEXT,
                "giteaBranch" TEXT,
                "customGitUrl" TEXT,
                "customGitBranch" TEXT,
                "customGitSSHKeyId" TEXT,
                command TEXT NOT NULL DEFAULT '',
                "enableSubmodules" BOOLEAN NOT NULL DEFAULT false,
                "composePath" TEXT NOT NULL DEFAULT './docker-compose.yml',
                suffix TEXT NOT NULL DEFAULT '',
                randomize BOOLEAN NOT NULL DEFAULT false,
                "isolatedDeployment" BOOLEAN NOT NULL DEFAULT false,
                "isolatedDeploymentsVolume" BOOLEAN NOT NULL DEFAULT false,
                "triggerType" TEXT DEFAULT 'push',
                "composeStatus" TEXT NOT NULL DEFAULT 'idle',
                "environmentId" TEXT NOT NULL REFERENCES "environment"("environmentId") ON DELETE CASCADE,
                "createdAt" TEXT NOT NULL DEFAULT '',
                "watchPaths" TEXT[],
                "githubId" TEXT,
                "gitlabId" TEXT,
                "bitbucketId" TEXT,
                "giteaId" TEXT,
                "serverId" TEXT
            );
            CREATE INDEX IF NOT EXISTS "compose_environmentId_idx" ON "compose"("environmentId");
        "#
        .to_owned(),
        down_sql: r#"DROP TABLE IF EXISTS "compose";"#.to_owned(),
    }
}

// ---------------------------------------------------------------------------
// Deployment table
// ---------------------------------------------------------------------------

/// Returns the CREATE TABLE statement for the `deployment` table.
pub fn create_deployments_table() -> MigrationDescription {
    MigrationDescription {
        name: "m20240101_000012_create_deployments_table".to_owned(),
        up_sql: r#"
            CREATE TABLE IF NOT EXISTS "deployment" (
                "deploymentId" TEXT PRIMARY KEY NOT NULL,
                title TEXT NOT NULL,
                description TEXT,
                status TEXT DEFAULT 'running',
                "logPath" TEXT NOT NULL,
                pid TEXT,
                "applicationId" TEXT REFERENCES "application"("applicationId") ON DELETE CASCADE,
                "composeId" TEXT REFERENCES "compose"("composeId") ON DELETE CASCADE,
                "serverId" TEXT REFERENCES "server"("serverId") ON DELETE CASCADE,
                "isPreviewDeployment" BOOLEAN DEFAULT false,
                "previewDeploymentId" TEXT REFERENCES "preview_deployments"("previewDeploymentId") ON DELETE CASCADE,
                "createdAt" TEXT NOT NULL DEFAULT '',
                "startedAt" TEXT,
                "finishedAt" TEXT,
                "errorMessage" TEXT,
                "scheduleId" TEXT REFERENCES "schedule"("scheduleId") ON DELETE CASCADE,
                "backupId" TEXT REFERENCES "backup"("backupId") ON DELETE CASCADE,
                "rollbackId" TEXT REFERENCES "rollback"("rollbackId") ON DELETE CASCADE,
                "volumeBackupId" TEXT REFERENCES "volume_backup"("volumeBackupId") ON DELETE CASCADE,
                "buildServerId" TEXT REFERENCES "server"("serverId") ON DELETE CASCADE
            );
            CREATE INDEX IF NOT EXISTS "deployment_applicationId_idx" ON "deployment"("applicationId");
            CREATE INDEX IF NOT EXISTS "deployment_composeId_idx" ON "deployment"("composeId");
        "#
        .to_owned(),
        down_sql: r#"DROP TABLE IF EXISTS "deployment";"#.to_owned(),
    }
}

// ---------------------------------------------------------------------------
// Server table
// ---------------------------------------------------------------------------

/// Returns the CREATE TABLE statement for the `server` table.
pub fn create_servers_table() -> MigrationDescription {
    MigrationDescription {
        name: "m20240101_000013_create_servers_table".to_owned(),
        up_sql: r#"
            CREATE TABLE IF NOT EXISTS "server" (
                "serverId" TEXT PRIMARY KEY NOT NULL,
                name TEXT NOT NULL,
                description TEXT,
                "ipAddress" TEXT NOT NULL,
                port INTEGER NOT NULL,
                username TEXT NOT NULL DEFAULT 'root',
                "appName" TEXT NOT NULL UNIQUE,
                "enableDockerCleanup" BOOLEAN NOT NULL DEFAULT false,
                "createdAt" TEXT NOT NULL,
                "organizationId" TEXT NOT NULL REFERENCES "organization"(id) ON DELETE CASCADE,
                "serverStatus" TEXT NOT NULL DEFAULT 'active',
                "serverType" TEXT NOT NULL DEFAULT 'deploy',
                command TEXT NOT NULL DEFAULT '',
                "sshKeyId" TEXT REFERENCES "ssh-key"("sshKeyId") ON DELETE SET NULL,
                "metricsConfig" JSONB NOT NULL DEFAULT '{}'
            );
            CREATE INDEX IF NOT EXISTS "server_organizationId_idx" ON "server"("organizationId");
        "#
        .to_owned(),
        down_sql: r#"DROP TABLE IF EXISTS "server";"#.to_owned(),
    }
}

// ---------------------------------------------------------------------------
// Domain table
// ---------------------------------------------------------------------------

/// Returns the CREATE TABLE statement for the `domain` table.
pub fn create_domains_table() -> MigrationDescription {
    MigrationDescription {
        name: "m20240101_000014_create_domains_table".to_owned(),
        up_sql: r#"
            CREATE TABLE IF NOT EXISTS "domain" (
                "domainId" TEXT PRIMARY KEY NOT NULL,
                host TEXT NOT NULL,
                https BOOLEAN NOT NULL DEFAULT false,
                port INTEGER DEFAULT 3000,
                "customEntrypoint" TEXT,
                path TEXT DEFAULT '/',
                "serviceName" TEXT,
                "domainType" TEXT DEFAULT 'application',
                "uniqueConfigKey" SERIAL,
                "createdAt" TEXT NOT NULL DEFAULT '',
                "composeId" TEXT REFERENCES "compose"("composeId") ON DELETE CASCADE,
                "customCertResolver" TEXT,
                "applicationId" TEXT REFERENCES "application"("applicationId") ON DELETE CASCADE,
                "previewDeploymentId" TEXT REFERENCES "preview_deployments"("previewDeploymentId") ON DELETE CASCADE,
                "certificateType" TEXT NOT NULL DEFAULT 'none',
                "internalPath" TEXT DEFAULT '/',
                "stripPath" BOOLEAN NOT NULL DEFAULT false,
                middlewares TEXT[] DEFAULT '{}'
            );
            CREATE INDEX IF NOT EXISTS "domain_applicationId_idx" ON "domain"("applicationId");
            CREATE INDEX IF NOT EXISTS "domain_composeId_idx" ON "domain"("composeId");
        "#
        .to_owned(),
        down_sql: r#"DROP TABLE IF EXISTS "domain";"#.to_owned(),
    }
}

// ---------------------------------------------------------------------------
// Port, Redirect, Certificate, Mount tables
// ---------------------------------------------------------------------------

/// Returns the CREATE TABLE statement for the `port` table.
pub fn create_ports_table() -> MigrationDescription {
    MigrationDescription {
        name: "m20240101_000015_create_ports_table".to_owned(),
        up_sql: r#"
            CREATE TABLE IF NOT EXISTS "port" (
                "portId" TEXT PRIMARY KEY NOT NULL,
                "publishedPort" INTEGER NOT NULL,
                "publishMode" TEXT NOT NULL DEFAULT 'host',
                "targetPort" INTEGER NOT NULL,
                protocol TEXT NOT NULL,
                "applicationId" TEXT NOT NULL REFERENCES "application"("applicationId") ON DELETE CASCADE
            );
            CREATE INDEX IF NOT EXISTS "port_applicationId_idx" ON "port"("applicationId");
        "#
        .to_owned(),
        down_sql: r#"DROP TABLE IF EXISTS "port";"#.to_owned(),
    }
}

/// Returns the CREATE TABLE statement for the `redirect` table.
pub fn create_redirects_table() -> MigrationDescription {
    MigrationDescription {
        name: "m20240101_000016_create_redirects_table".to_owned(),
        up_sql: r#"
            CREATE TABLE IF NOT EXISTS "redirect" (
                "redirectId" TEXT PRIMARY KEY NOT NULL,
                regex TEXT NOT NULL,
                replacement TEXT NOT NULL,
                permanent BOOLEAN NOT NULL DEFAULT false,
                "uniqueConfigKey" SERIAL,
                "createdAt" TEXT NOT NULL DEFAULT '',
                "applicationId" TEXT NOT NULL REFERENCES "application"("applicationId") ON DELETE CASCADE
            );
            CREATE INDEX IF NOT EXISTS "redirect_applicationId_idx" ON "redirect"("applicationId");
        "#
        .to_owned(),
        down_sql: r#"DROP TABLE IF EXISTS "redirect";"#.to_owned(),
    }
}

/// Returns the CREATE TABLE statement for the `certificate` table.
pub fn create_certificates_table() -> MigrationDescription {
    MigrationDescription {
        name: "m20240101_000017_create_certificates_table".to_owned(),
        up_sql: r#"
            CREATE TABLE IF NOT EXISTS "certificate" (
                "certificateId" TEXT PRIMARY KEY NOT NULL,
                name TEXT NOT NULL,
                "certificateData" TEXT NOT NULL,
                "privateKey" TEXT NOT NULL,
                "certificatePath" TEXT NOT NULL UNIQUE,
                "autoRenew" BOOLEAN,
                "organizationId" TEXT NOT NULL REFERENCES "organization"(id) ON DELETE CASCADE,
                "serverId" TEXT REFERENCES "server"("serverId") ON DELETE CASCADE
            );
            CREATE INDEX IF NOT EXISTS "certificate_organizationId_idx" ON "certificate"("organizationId");
        "#
        .to_owned(),
        down_sql: r#"DROP TABLE IF EXISTS "certificate";"#.to_owned(),
    }
}

/// Returns the CREATE TABLE statement for the `mount` table.
pub fn create_mounts_table() -> MigrationDescription {
    MigrationDescription {
        name: "m20240101_000018_create_mounts_table".to_owned(),
        up_sql: r#"
            CREATE TABLE IF NOT EXISTS "mount" (
                "mountId" TEXT PRIMARY KEY NOT NULL,
                type TEXT NOT NULL,
                "hostPath" TEXT,
                "volumeName" TEXT,
                "filePath" TEXT,
                content TEXT,
                "serviceType" TEXT NOT NULL DEFAULT 'application',
                "mountPath" TEXT NOT NULL,
                "applicationId" TEXT REFERENCES "application"("applicationId") ON DELETE CASCADE,
                "composeId" TEXT REFERENCES "compose"("composeId") ON DELETE CASCADE,
                "libsqlId" TEXT REFERENCES "libsql"("libsqlId") ON DELETE CASCADE,
                "mariadbId" TEXT REFERENCES "mariadb"("mariadbId") ON DELETE CASCADE,
                "mongoId" TEXT REFERENCES "mongo"("mongoId") ON DELETE CASCADE,
                "mysqlId" TEXT REFERENCES "mysql"("mysqlId") ON DELETE CASCADE,
                "postgresId" TEXT REFERENCES "postgres"("postgresId") ON DELETE CASCADE,
                "redisId" TEXT REFERENCES "redis"("redisId") ON DELETE CASCADE
            );
        "#
        .to_owned(),
        down_sql: r#"DROP TABLE IF EXISTS "mount";"#.to_owned(),
    }
}

// ---------------------------------------------------------------------------
// Destination, Registry, SSH Key, Git Provider tables
// ---------------------------------------------------------------------------

/// Returns the CREATE TABLE statement for the `destination` table.
pub fn create_destinations_table() -> MigrationDescription {
    MigrationDescription {
        name: "m20240101_000019_create_destinations_table".to_owned(),
        up_sql: r#"
            CREATE TABLE IF NOT EXISTS "destination" (
                "destinationId" TEXT PRIMARY KEY NOT NULL,
                name TEXT NOT NULL,
                provider TEXT,
                "accessKey" TEXT NOT NULL,
                "secretAccessKey" TEXT NOT NULL,
                bucket TEXT NOT NULL,
                region TEXT NOT NULL,
                endpoint TEXT NOT NULL,
                "additionalFlags" TEXT[],
                "organizationId" TEXT NOT NULL REFERENCES "organization"(id) ON DELETE CASCADE,
                "createdAt" TIMESTAMP NOT NULL DEFAULT NOW()
            );
            CREATE INDEX IF NOT EXISTS "destination_organizationId_idx" ON "destination"("organizationId");
        "#
        .to_owned(),
        down_sql: r#"DROP TABLE IF EXISTS "destination";"#.to_owned(),
    }
}

/// Returns the CREATE TABLE statement for the `registry` table.
pub fn create_registries_table() -> MigrationDescription {
    MigrationDescription {
        name: "m20240101_000020_create_registries_table".to_owned(),
        up_sql: r#"
            CREATE TABLE IF NOT EXISTS "registry" (
                "registryId" TEXT PRIMARY KEY NOT NULL,
                "registryName" TEXT NOT NULL,
                "imagePrefix" TEXT,
                username TEXT NOT NULL,
                password TEXT NOT NULL,
                "registryUrl" TEXT NOT NULL DEFAULT '',
                "createdAt" TEXT NOT NULL DEFAULT '',
                "registryType" TEXT NOT NULL DEFAULT 'cloud',
                "organizationId" TEXT NOT NULL REFERENCES "organization"(id) ON DELETE CASCADE
            );
            CREATE INDEX IF NOT EXISTS "registry_organizationId_idx" ON "registry"("organizationId");
        "#
        .to_owned(),
        down_sql: r#"DROP TABLE IF EXISTS "registry";"#.to_owned(),
    }
}

/// Returns the CREATE TABLE statement for the `ssh-key` table.
pub fn create_ssh_keys_table() -> MigrationDescription {
    MigrationDescription {
        name: "m20240101_000021_create_ssh_keys_table".to_owned(),
        up_sql: r#"
            CREATE TABLE IF NOT EXISTS "ssh-key" (
                "sshKeyId" TEXT PRIMARY KEY NOT NULL,
                "privateKey" TEXT NOT NULL DEFAULT '',
                "publicKey" TEXT NOT NULL,
                name TEXT NOT NULL,
                description TEXT,
                "createdAt" TEXT NOT NULL DEFAULT '',
                "lastUsedAt" TEXT,
                "organizationId" TEXT NOT NULL REFERENCES "organization"(id) ON DELETE CASCADE
            );
            CREATE INDEX IF NOT EXISTS "ssh_key_organizationId_idx" ON "ssh-key"("organizationId");
        "#
        .to_owned(),
        down_sql: r#"DROP TABLE IF EXISTS "ssh-key";"#.to_owned(),
    }
}

/// Returns the CREATE TABLE statement for the `git_provider` table.
pub fn create_git_providers_table() -> MigrationDescription {
    MigrationDescription {
        name: "m20240101_000022_create_git_providers_table".to_owned(),
        up_sql: r#"
            CREATE TABLE IF NOT EXISTS "git_provider" (
                "gitProviderId" TEXT PRIMARY KEY NOT NULL,
                name TEXT NOT NULL,
                "providerType" TEXT NOT NULL DEFAULT 'github',
                "createdAt" TEXT NOT NULL DEFAULT '',
                "organizationId" TEXT NOT NULL REFERENCES "organization"(id) ON DELETE CASCADE,
                "userId" TEXT NOT NULL REFERENCES "user"(id) ON DELETE CASCADE,
                "sharedWithOrganization" BOOLEAN NOT NULL DEFAULT false
            );
            CREATE INDEX IF NOT EXISTS "git_provider_organizationId_idx" ON "git_provider"("organizationId");
        "#
        .to_owned(),
        down_sql: r#"DROP TABLE IF EXISTS "git_provider";"#.to_owned(),
    }
}

// ---------------------------------------------------------------------------
// Notification, Backup, Schedule, Audit Log tables
// ---------------------------------------------------------------------------

/// Returns the CREATE TABLE statement for the `notification` table.
pub fn create_notifications_table() -> MigrationDescription {
    MigrationDescription {
        name: "m20240101_000023_create_notifications_table".to_owned(),
        up_sql: r#"
            CREATE TABLE IF NOT EXISTS "notification" (
                "notificationId" TEXT PRIMARY KEY NOT NULL,
                name TEXT NOT NULL,
                "appDeploy" BOOLEAN NOT NULL DEFAULT false,
                "appBuildError" BOOLEAN NOT NULL DEFAULT false,
                "databaseBackup" BOOLEAN NOT NULL DEFAULT false,
                "volumeBackup" BOOLEAN NOT NULL DEFAULT false,
                "dokployRestart" BOOLEAN NOT NULL DEFAULT false,
                "dokployBackup" BOOLEAN NOT NULL DEFAULT false,
                "dockerCleanup" BOOLEAN NOT NULL DEFAULT false,
                "serverThreshold" BOOLEAN NOT NULL DEFAULT false,
                "notificationType" TEXT NOT NULL,
                "createdAt" TEXT NOT NULL DEFAULT '',
                "slackId" TEXT,
                "telegramId" TEXT,
                "discordId" TEXT,
                "emailId" TEXT,
                "resendId" TEXT,
                "gotifyId" TEXT,
                "ntfyId" TEXT,
                "mattermostId" TEXT,
                "customId" TEXT,
                "larkId" TEXT,
                "pushoverId" TEXT,
                "teamsId" TEXT,
                "organizationId" TEXT NOT NULL REFERENCES "organization"(id) ON DELETE CASCADE
            );
            CREATE INDEX IF NOT EXISTS "notification_organizationId_idx" ON "notification"("organizationId");
        "#
        .to_owned(),
        down_sql: r#"DROP TABLE IF EXISTS "notification";"#.to_owned(),
    }
}

/// Returns the CREATE TABLE statement for the `backup` table.
pub fn create_backups_table() -> MigrationDescription {
    MigrationDescription {
        name: "m20240101_000024_create_backups_table".to_owned(),
        up_sql: r#"
            CREATE TABLE IF NOT EXISTS "backup" (
                "backupId" TEXT PRIMARY KEY NOT NULL,
                "appName" TEXT NOT NULL UNIQUE,
                schedule TEXT NOT NULL,
                enabled BOOLEAN,
                database TEXT NOT NULL,
                prefix TEXT NOT NULL,
                "serviceName" TEXT,
                "destinationId" TEXT NOT NULL REFERENCES "destination"("destinationId") ON DELETE CASCADE,
                "keepLatestCount" INTEGER,
                "backupType" TEXT NOT NULL DEFAULT 'database',
                "databaseType" TEXT NOT NULL,
                "composeId" TEXT REFERENCES "compose"("composeId") ON DELETE CASCADE,
                "postgresId" TEXT REFERENCES "postgres"("postgresId") ON DELETE CASCADE,
                "mariadbId" TEXT REFERENCES "mariadb"("mariadbId") ON DELETE CASCADE,
                "mysqlId" TEXT REFERENCES "mysql"("mysqlId") ON DELETE CASCADE,
                "mongoId" TEXT REFERENCES "mongo"("mongoId") ON DELETE CASCADE,
                "libsqlId" TEXT REFERENCES "libsql"("libsqlId") ON DELETE CASCADE,
                "userId" TEXT REFERENCES "user"(id),
                metadata JSONB
            );
        "#
        .to_owned(),
        down_sql: r#"DROP TABLE IF EXISTS "backup";"#.to_owned(),
    }
}

/// Returns the CREATE TABLE statement for the `schedule` table.
pub fn create_schedules_table() -> MigrationDescription {
    MigrationDescription {
        name: "m20240101_000025_create_schedules_table".to_owned(),
        up_sql: r#"
            CREATE TABLE IF NOT EXISTS "schedule" (
                "scheduleId" TEXT PRIMARY KEY NOT NULL,
                name TEXT NOT NULL,
                description TEXT,
                "cronExpression" TEXT NOT NULL,
                "appName" TEXT NOT NULL UNIQUE,
                "serviceName" TEXT,
                "shellType" TEXT NOT NULL DEFAULT 'bash',
                "scheduleType" TEXT NOT NULL DEFAULT 'application',
                command TEXT NOT NULL,
                script TEXT,
                "applicationId" TEXT REFERENCES "application"("applicationId") ON DELETE CASCADE,
                "composeId" TEXT REFERENCES "compose"("composeId") ON DELETE CASCADE,
                "serverId" TEXT REFERENCES "server"("serverId") ON DELETE CASCADE,
                "userId" TEXT REFERENCES "user"(id) ON DELETE CASCADE,
                enabled BOOLEAN NOT NULL DEFAULT true,
                timezone TEXT,
                "createdAt" TEXT NOT NULL DEFAULT ''
            );
        "#
        .to_owned(),
        down_sql: r#"DROP TABLE IF EXISTS "schedule";"#.to_owned(),
    }
}

/// Returns the CREATE TABLE statement for the `audit_log` table.
pub fn create_audit_log_table() -> MigrationDescription {
    MigrationDescription {
        name: "m20240101_000026_create_audit_log_table".to_owned(),
        up_sql: r#"
            CREATE TABLE IF NOT EXISTS "audit_log" (
                id TEXT PRIMARY KEY NOT NULL,
                "organizationId" TEXT REFERENCES "organization"(id) ON DELETE SET NULL,
                "userId" TEXT REFERENCES "user"(id) ON DELETE SET NULL,
                "userEmail" TEXT NOT NULL,
                "userRole" TEXT NOT NULL,
                action TEXT NOT NULL,
                "resourceType" TEXT NOT NULL,
                "resourceId" TEXT,
                "resourceName" TEXT,
                metadata TEXT,
                "createdAt" TIMESTAMP NOT NULL DEFAULT NOW()
            );
            CREATE INDEX IF NOT EXISTS "auditLog_organizationId_idx" ON "audit_log"("organizationId");
            CREATE INDEX IF NOT EXISTS "auditLog_userId_idx" ON "audit_log"("userId");
            CREATE INDEX IF NOT EXISTS "auditLog_createdAt_idx" ON "audit_log"("createdAt");
        "#
        .to_owned(),
        down_sql: r#"DROP TABLE IF EXISTS "audit_log";"#.to_owned(),
    }
}

// ---------------------------------------------------------------------------
// All migrations collector
// ---------------------------------------------------------------------------

/// Returns all migration descriptions in dependency order.
pub fn all_migrations() -> Vec<MigrationDescription> {
    vec![
        create_users_table(),
        create_sessions_table(),
        create_accounts_table(),
        create_organizations_table(),
        create_organization_roles_table(),
        create_members_table(),
        create_invitations_table(),
        create_projects_table(),
        create_environments_table(),
        create_applications_table(),
        create_compose_table(),
        create_deployments_table(),
        create_servers_table(),
        create_domains_table(),
        create_ports_table(),
        create_redirects_table(),
        create_certificates_table(),
        create_mounts_table(),
        create_destinations_table(),
        create_registries_table(),
        create_ssh_keys_table(),
        create_git_providers_table(),
        create_notifications_table(),
        create_backups_table(),
        create_schedules_table(),
        create_audit_log_table(),
    ]
}

/// Apply all migrations against a database connection.
///
/// This executes the raw SQL from each migration description in order.
/// In production, use `sea-orm-migration` framework for proper tracking.
pub async fn apply_migrations(db: &sea_orm::DatabaseConnection) -> Result<(), InfraError> {
    let migrations = all_migrations();
    let pool = db.get_database_backend();

    for migration in &migrations {
        tracing::info!(migration = %migration.name, "applying migration");
        let stmt = sea_orm::Statement::from_string(pool, migration.up_sql.clone());
        db.execute(stmt).await?;
    }

    tracing::info!(count = migrations.len(), "all migrations applied successfully");
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn all_migrations_count() {
        let migrations = all_migrations();
        assert_eq!(migrations.len(), 26);
    }

    #[test]
    fn migration_names_are_unique() {
        let migrations = all_migrations();
        let mut names: Vec<&str> = migrations.iter().map(|m| m.name.as_str()).collect();
        names.sort();
        names.dedup();
        assert_eq!(names.len(), 26, "migration names must be unique");
    }

    #[test]
    fn migration_descriptions_have_required_fields() {
        for migration in all_migrations() {
            assert!(!migration.name.is_empty(), "migration name must not be empty");
            assert!(!migration.up_sql.is_empty(), "migration {} must have up_sql", migration.name);
            assert!(
                !migration.down_sql.is_empty(),
                "migration {} must have down_sql",
                migration.name
            );
        }
    }
}
