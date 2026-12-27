use sea_orm::{ConnectionTrait, DatabaseBackend, DatabaseConnection, Statement};
use serde_json::{Map, Value};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Target {
    table: &'static str,
    key: &'static str,
    pub id: String,
}

const TABLES: &[(&str, &str, &str)] = &[
    ("applications", "application", "applicationId"),
    ("compose", "compose", "composeId"),
    ("postgres", "postgres", "postgresId"),
    ("mysql", "mysql", "mysqlId"),
    ("mariadb", "mariadb", "mariadbId"),
    ("mongo", "mongo", "mongoId"),
    ("redis", "redis", "redisId"),
    ("libsql", "libsql", "libsqlId"),
    ("clickhouse", "engine_database", "engineDatabaseId"),
    ("dragonfly", "engine_database", "engineDatabaseId"),
    ("keydb", "engine_database", "engineDatabaseId"),
    ("valkey", "engine_database", "engineDatabaseId"),
    ("timescaledb", "engine_database", "engineDatabaseId"),
    ("postgis", "engine_database", "engineDatabaseId"),
    ("sqlite", "engine_database", "engineDatabaseId"),
    ("rustfs", "engine_database", "engineDatabaseId"),
    ("cassandra", "engine_database", "engineDatabaseId"),
    ("scylla", "engine_database", "engineDatabaseId"),
    ("projects", "project", "projectId"),
    ("environments", "environment", "environmentId"),
    ("domains", "domain", "domainId"),
    ("servers", "server", "serverId"),
    ("registry", "registry", "registryId"),
    ("destinations", "destination", "destinationId"),
    ("ssh-keys", "ssh_key", "sshKeyId"),
    ("certificates", "certificate", "certificateId"),
    ("api-keys", "apikey", "id"),
    ("notifications", "notification", "notificationId"),
    ("users", "user", "id"),
    ("organizations", "organization", "id"),
    ("ports", "port", "portId"),
    ("redirects", "redirect", "redirectId"),
    ("security", "security", "securityId"),
    ("mounts", "mount", "mountId"),
    ("backups", "backup", "backupId"),
    ("schedules", "schedule", "scheduleId"),
    ("volume-backups", "volume_backup", "volumeBackupId"),
    ("rollbacks", "rollback", "rollbackId"),
    ("preview-deployments", "preview_deployment", "previewDeploymentId"),
    ("patches", "patch", "patchId"),
    ("git-providers", "git_provider", "gitProviderId"),
    ("dns-providers", "dns_provider", "dnsProviderId"),
    ("vault-providers", "vault_provider", "vaultProviderId"),
    ("ai", "ai", "aiId"),
    ("networks", "network", "networkId"),
    ("tags", "tag", "tagId"),
];

fn of_family(family: &str, id: &str) -> Option<Target> {
    TABLES.iter().find(|(name, ..)| *name == family).map(|&(_, table, key)| Target {
        table,
        key,
        id: id.to_owned(),
    })
}

pub fn of_route(template: &[&str], path: &[&str]) -> Option<Target> {
    let param = |at: usize| {
        template.get(at).filter(|s| s.starts_with('{')).and_then(|_| path.get(at)).copied()
    };
    match template {
        ["organizations", _, "members", _, ..] => {
            param(3).map(|id| Target { table: "member", key: "id", id: id.to_owned() })
        }
        ["sso", "providers", _, ..] => {
            param(2).map(|id| Target { table: "sso_provider", key: "id", id: id.to_owned() })
        }
        ["settings", ..] => {
            Some(Target { table: "web_server_settings", key: "id", id: "default".to_owned() })
        }
        ["admin", "users", _, ..] => param(2).and_then(|id| of_family("users", id)),
        [family, ..] => param(1).and_then(|id| of_family(family, id)),
        [] => None,
    }
}

impl Target {
    pub fn family(family: &str, id: &str) -> Option<Self> {
        of_family(family, id)
    }

    pub async fn load(&self, db: &DatabaseConnection) -> Option<Map<String, Value>> {
        let statement = Statement::from_sql_and_values(
            DatabaseBackend::Postgres,
            format!(
                r#"SELECT row_to_json(t)::text AS row FROM "{}" t WHERE t."{}" = $1"#,
                self.table, self.key
            ),
            [self.id.clone().into()],
        );
        let row = db.query_one(statement).await.ok().flatten()?;
        let text: String = row.try_get("", "row").ok()?;
        serde_json::from_str(&text).ok()
    }
}
