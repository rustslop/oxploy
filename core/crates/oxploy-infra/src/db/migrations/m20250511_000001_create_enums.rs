//! Create all 24 PostgreSQL enum types.

#![allow(clippy::doc_markdown, clippy::too_many_lines, clippy::wildcard_imports)]

use sea_orm_migration::prelude::*;

#[derive(DeriveMigrationName)]
pub struct Migration;

const ENUMS: &[(&str, &[&str])] = &[
    ("application_status", &["idle", "running", "done", "error"]),
    ("certificate_type", &["letsencrypt", "none", "custom"]),
    ("trigger_type", &["push", "tag"]),
    ("sqld_node", &["primary", "replica"]),
    ("source_type", &["docker", "git", "github", "gitlab", "bitbucket", "gitea", "drop"]),
    (
        "build_type",
        &["dockerfile", "heroku_buildpacks", "paketo_buildpacks", "nixpacks", "static", "railpack"],
    ),
    ("source_type_compose", &["git", "github", "gitlab", "bitbucket", "gitea", "raw"]),
    ("compose_type", &["docker-compose", "stack"]),
    ("deployment_status", &["running", "done", "error", "cancelled"]),
    ("domain_type", &["compose", "application", "preview"]),
    ("database_type", &["postgres", "mariadb", "mysql", "mongo", "web-server", "libsql"]),
    ("backup_type", &["database", "compose"]),
    ("git_provider_type", &["github", "gitlab", "bitbucket", "gitea"]),
    (
        "service_type",
        &["application", "postgres", "mysql", "mariadb", "mongo", "redis", "compose", "libsql"],
    ),
    ("mount_type", &["bind", "volume", "file"]),
    ("protocol_type", &["tcp", "udp"]),
    ("publish_mode_type", &["ingress", "host"]),
    (
        "notification_type",
        &[
            "slack",
            "telegram",
            "discord",
            "email",
            "resend",
            "gotify",
            "ntfy",
            "mattermost",
            "pushover",
            "custom",
            "lark",
            "teams",
        ],
    ),
    ("patch_type", &["create", "update", "delete"]),
    ("server_status", &["active", "inactive"]),
    ("server_type", &["deploy", "build"]),
    ("schedule_type", &["application", "compose", "server", "dokploy-server"]),
    ("shell_type", &["bash", "sh"]),
    ("registry_type", &["selfHosted", "cloud"]),
];

#[async_trait::async_trait]
impl MigrationTrait for Migration {
    async fn up(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        for (name, values) in ENUMS {
            let values_list: Vec<String> = values.iter().map(|v| format!("'{v}'")).collect();
            let sql = format!("CREATE TYPE \"{}\" AS ENUM ({})", name, values_list.join(", "));
            manager.get_connection().execute_unprepared(&sql).await?;
        }
        Ok(())
    }

    async fn down(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        for (name, _) in ENUMS.iter().rev() {
            let sql = format!("DROP TYPE IF EXISTS \"{name}\"");
            manager.get_connection().execute_unprepared(&sql).await?;
        }
        Ok(())
    }
}
