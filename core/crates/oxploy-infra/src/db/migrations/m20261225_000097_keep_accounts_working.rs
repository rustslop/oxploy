use sea_orm_migration::prelude::*;

#[derive(DeriveMigrationName)]
pub struct Migration;

#[async_trait::async_trait]
impl MigrationTrait for Migration {
    async fn up(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        let db = manager.get_connection();
        db.execute_unprepared(
            r#"CREATE TABLE sso_email_match (
                user_id TEXT NOT NULL PRIMARY KEY REFERENCES "user" (id) ON DELETE CASCADE
            )"#,
        )
        .await?;
        db.execute_unprepared(
            r#"INSERT INTO sso_email_match (user_id) SELECT id FROM "user"
            WHERE EXISTS (SELECT 1 FROM sso_provider)
            AND id NOT IN (SELECT user_id FROM service_user)"#,
        )
        .await?;
        db.execute_unprepared(
            r#"INSERT INTO member (id, organization_id, user_id, role, created_at, is_default,
                can_create_projects, can_access_to_ssh_keys, can_create_services,
                can_delete_projects, can_delete_services, can_access_to_docker, can_access_to_api,
                can_access_to_git_providers, can_access_to_traefik_files, can_delete_environments,
                can_create_environments)
            SELECT upper(substr(md5(random()::text || person.id), 1, 26)), organization.id,
                person.id, 'member', now() AT TIME ZONE 'utc', TRUE, FALSE, FALSE, FALSE, FALSE,
                FALSE, FALSE, FALSE, FALSE, FALSE, FALSE, FALSE
            FROM "user" person CROSS JOIN organization
            WHERE (SELECT COUNT(*) FROM organization) = 1 AND person.role <> 'admin'
            AND person.id NOT IN (SELECT user_id FROM member)
            AND person.id NOT IN (SELECT user_id FROM service_user)"#,
        )
        .await?;
        Ok(())
    }

    async fn down(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        manager.get_connection().execute_unprepared("DROP TABLE IF EXISTS sso_email_match").await?;
        Ok(())
    }
}
