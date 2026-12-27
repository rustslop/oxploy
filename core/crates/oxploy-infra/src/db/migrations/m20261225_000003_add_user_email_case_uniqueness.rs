use sea_orm_migration::prelude::*;

#[derive(DeriveMigrationName)]
pub struct Migration;

#[async_trait::async_trait]
impl MigrationTrait for Migration {
    async fn up(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        manager.get_connection().execute_unprepared(r#"
            CREATE INDEX user_email_lower_idx ON "user" (lower(email));

            CREATE FUNCTION user_email_case_unique() RETURNS trigger LANGUAGE plpgsql AS $$
            BEGIN
                IF TG_OP = 'UPDATE' AND lower(OLD.email) = lower(NEW.email) THEN
                    RETURN NEW;
                END IF;
                PERFORM pg_advisory_xact_lock(hashtext('user_email:' || lower(NEW.email)));
                IF EXISTS (SELECT 1 FROM "user" WHERE lower(email) = lower(NEW.email) AND id <> NEW.id) THEN
                    RAISE unique_violation USING MESSAGE = 'email is already in use';
                END IF;
                RETURN NEW;
            END
            $$;

            CREATE TRIGGER user_email_case_unique BEFORE INSERT OR UPDATE OF email ON "user"
                FOR EACH ROW EXECUTE FUNCTION user_email_case_unique();
            "#).await?;
        Ok(())
    }

    async fn down(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        manager
            .get_connection()
            .execute_unprepared(
                r#"
            DROP TRIGGER IF EXISTS user_email_case_unique ON "user";
            DROP FUNCTION IF EXISTS user_email_case_unique();
            DROP INDEX IF EXISTS user_email_lower_idx;
            "#,
            )
            .await?;
        Ok(())
    }
}
