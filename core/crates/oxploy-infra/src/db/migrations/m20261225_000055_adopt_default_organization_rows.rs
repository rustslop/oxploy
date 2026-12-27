use sea_orm_migration::prelude::*;

#[derive(DeriveMigrationName)]
pub struct Migration;

const OWNED: [(&str, &str); 22] = [
    ("ai", "organizationId"),
    ("automation_action", "organization_id"),
    ("automation_procedure", "organization_id"),
    ("automation_repo", "organization_id"),
    ("automation_schedule", "organization_id"),
    ("automation_webhook", "organization_id"),
    ("certificate", "organizationId"),
    ("cloud_init_script", "organizationId"),
    ("cloud_provider_token", "organizationId"),
    ("destination", "organization_id"),
    ("dns_provider", "organizationId"),
    ("git_provider", "organization_id"),
    ("network", "organizationId"),
    ("notification", "organizationId"),
    ("registry", "organization_id"),
    ("resource_sync", "organization_id"),
    ("server", "organization_id"),
    ("server_import", "organizationId"),
    ("ssh_key", "organization_id"),
    ("tag", "organizationId"),
    ("telemetry_provider", "organizationId"),
    ("vault_provider", "organizationId"),
];

const OWNERLESS: [(&str, &str); 7] = [
    ("audit_log", "organizationId"),
    ("automation_action", "organization_id"),
    ("automation_procedure", "organization_id"),
    ("automation_repo", "organization_id"),
    ("automation_schedule", "organization_id"),
    ("automation_webhook", "organization_id"),
    ("resource_sync", "organization_id"),
];

const FIRST: &str = "(SELECT id FROM organization ORDER BY created_at, id LIMIT 1)";

#[async_trait::async_trait]
impl MigrationTrait for Migration {
    async fn up(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        let db = manager.get_connection();
        db.execute_unprepared(
            "UPDATE git_provider SET organization_id = own.organization_id FROM member own              WHERE git_provider.organization_id = 'default' AND own.user_id = git_provider.user_id              AND (SELECT COUNT(*) FROM member WHERE member.user_id = own.user_id) = 1",
        )
        .await?;
        for statement in [
            format!(
                r#"UPDATE project_tag SET "tagId" = kept."tagId" FROM tag old JOIN tag kept
                ON kept.name = old.name AND kept."organizationId" = {FIRST}
                WHERE old."organizationId" = 'default' AND project_tag."tagId" = old."tagId"
                AND NOT EXISTS (SELECT 1 FROM project_tag other
                    WHERE other."projectId" = project_tag."projectId"
                    AND other."tagId" = kept."tagId")"#
            ),
            format!(
                r#"DELETE FROM project_tag USING tag old, tag kept
                WHERE project_tag."tagId" = old."tagId" AND old."organizationId" = 'default'
                AND kept.name = old.name AND kept."organizationId" = {FIRST}"#
            ),
            format!(
                r#"DELETE FROM tag USING tag kept WHERE tag."organizationId" = 'default'
                AND kept.name = tag.name AND kept."organizationId" = {FIRST}"#
            ),
        ] {
            db.execute_unprepared(&statement).await?;
        }
        for (table, column) in OWNED {
            db.execute_unprepared(&format!(
                r#"UPDATE {table} SET "{column}" = {FIRST} WHERE "{column}" = 'default'
                AND EXISTS (SELECT 1 FROM organization)"#
            ))
            .await?;
        }
        for (table, column) in OWNERLESS {
            db.execute_unprepared(&format!(
                r#"UPDATE {table} SET "{column}" = {FIRST} WHERE "{column}" IS NULL
                AND (SELECT COUNT(*) FROM organization) = 1"#
            ))
            .await?;
        }
        Ok(())
    }

    async fn down(&self, _manager: &SchemaManager) -> Result<(), DbErr> {
        Ok(())
    }
}
