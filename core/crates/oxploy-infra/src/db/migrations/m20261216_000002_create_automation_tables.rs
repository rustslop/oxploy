//! The automation tables of P20: procedures, scripted actions, runs,
//! automation schedules, repo resources, resource syncs and signed
//! automation webhooks (AUT-001..AUT-011).
//!
//! No foreign keys to the resources they name: a procedure may name a
//! resource by a batch pattern, and a deleted target must surface as a
//! failed run rather than a blocked delete. Timestamps are
//! `timestamptz` with database defaults, as the newer tables are.

use sea_orm_migration::prelude::*;

#[derive(DeriveMigrationName)]
pub struct Migration;

async fn create(
    manager: &SchemaManager<'_>,
    table: Alias,
    columns: Vec<ColumnDef>,
) -> Result<(), DbErr> {
    let mut t = Table::create();
    t.table(table.clone());
    for c in columns {
        t.col(c);
    }
    manager.create_table(t.to_owned()).await
}

fn col(name: &str) -> ColumnDef {
    ColumnDef::new(Alias::new(name))
}

fn text_col(name: &str) -> ColumnDef {
    let mut d = col(name);
    d.text();
    d
}

fn text_nn(name: &str) -> ColumnDef {
    let mut d = col(name);
    d.text();
    d.not_null();
    d
}

fn id_col() -> ColumnDef {
    let mut d = col("id");
    d.text();
    d.not_null();
    d.primary_key();
    d
}

fn text_nn_default(name: &str, default: &str) -> ColumnDef {
    let mut d = text_nn(name);
    d.default(default);
    d
}

fn bool_nn(name: &str, default: bool) -> ColumnDef {
    let mut d = col(name);
    d.boolean();
    d.not_null();
    d.default(default);
    d
}

fn int_nn(name: &str, default: i32) -> ColumnDef {
    let mut d = col(name);
    d.integer();
    d.not_null();
    d.default(default);
    d
}

fn ts_nn(name: &str) -> ColumnDef {
    let mut d = col(name);
    d.timestamp_with_time_zone();
    d.not_null();
    d.default(Expr::current_timestamp());
    d
}

fn ts_opt(name: &str) -> ColumnDef {
    let mut d = col(name);
    d.timestamp_with_time_zone();
    d
}

fn json_nn(name: &str, default: &str) -> ColumnDef {
    let mut d = col(name);
    d.json_binary();
    d.not_null();
    d.default(default);
    d
}

fn json_opt(name: &str) -> ColumnDef {
    let mut d = col(name);
    d.json_binary();
    d
}

#[async_trait::async_trait]
impl MigrationTrait for Migration {
    async fn up(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        create(
            manager,
            Alias::new("automation_procedure"),
            vec![
                id_col(),
                text_col("organization_id"),
                text_nn("name"),
                text_col("description"),
                json_nn("stages", "[]"),
                bool_nn("enabled", true),
                ts_nn("created_at"),
                ts_nn("updated_at"),
            ],
        )
        .await?;

        create(
            manager,
            Alias::new("automation_action"),
            vec![
                id_col(),
                text_col("organization_id"),
                text_nn("owner_user_id"),
                text_nn("name"),
                text_col("description"),
                text_nn_default("runtime", "python"),
                text_nn("script"),
                text_col("image"),
                int_nn("timeout_secs", 300),
                text_col("memory_limit"),
                text_col("cpu_limit"),
                bool_nn("enabled", true),
                ts_nn("created_at"),
                ts_nn("updated_at"),
            ],
        )
        .await?;

        create(
            manager,
            Alias::new("automation_run"),
            vec![
                id_col(),
                text_nn("kind"),
                text_col("procedure_id"),
                text_col("action_id"),
                text_col("repo_id"),
                text_col("sync_id"),
                text_col("job_id"),
                text_nn_default("status", "queued"),
                json_opt("stage_results"),
                text_col("output"),
                text_col("error"),
                text_col("actor_user_id"),
                ts_opt("started_at"),
                ts_opt("finished_at"),
                ts_nn("created_at"),
            ],
        )
        .await?;

        create(
            manager,
            Alias::new("automation_schedule"),
            vec![
                id_col(),
                text_col("organization_id"),
                text_nn("name"),
                text_nn("target_type"),
                text_nn("target_id"),
                text_nn("expression"),
                text_nn("cron_expression"),
                text_col("timezone"),
                bool_nn("enabled", true),
                ts_opt("last_run_at"),
                text_col("created_by_user_id"),
                ts_nn("created_at"),
                ts_nn("updated_at"),
            ],
        )
        .await?;

        create(
            manager,
            Alias::new("automation_repo"),
            vec![
                id_col(),
                text_col("organization_id"),
                text_nn("name"),
                text_col("server_id"),
                text_nn("git_url"),
                text_col("branch"),
                text_col("repo_path"),
                text_nn("script"),
                bool_nn("enabled", true),
                ts_opt("last_run_at"),
                ts_nn("created_at"),
                ts_nn("updated_at"),
            ],
        )
        .await?;

        create(
            manager,
            Alias::new("resource_sync"),
            vec![
                id_col(),
                text_col("organization_id"),
                text_nn("name"),
                text_nn_default("source_type", "ui"),
                text_col("git_url"),
                text_col("branch"),
                text_col("repo_path"),
                text_col("server_id"),
                text_col("toml_text"),
                bool_nn("auto_apply", false),
                bool_nn("delete_enabled", false),
                json_opt("pending_diff"),
                ts_opt("last_applied_at"),
                ts_nn("created_at"),
                ts_nn("updated_at"),
            ],
        )
        .await?;

        create(
            manager,
            Alias::new("automation_webhook"),
            vec![
                id_col(),
                text_col("organization_id"),
                text_nn("name"),
                text_nn("target_type"),
                text_nn("target_id"),
                text_nn("secret_encrypted"),
                text_col("branch_filter"),
                bool_nn("enabled", true),
                ts_nn("created_at"),
                ts_nn("updated_at"),
            ],
        )
        .await?;

        manager
            .create_index(
                Index::create()
                    .name("idx_automation_run_kind_created")
                    .table(Alias::new("automation_run"))
                    .col(Alias::new("kind"))
                    .col(Alias::new("created_at"))
                    .to_owned(),
            )
            .await?;
        manager
            .create_index(
                Index::create()
                    .name("idx_automation_schedule_target")
                    .table(Alias::new("automation_schedule"))
                    .col(Alias::new("target_type"))
                    .col(Alias::new("target_id"))
                    .to_owned(),
            )
            .await
    }

    async fn down(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        for table in [
            "automation_webhook",
            "resource_sync",
            "automation_repo",
            "automation_schedule",
            "automation_run",
            "automation_action",
            "automation_procedure",
        ] {
            manager.drop_table(Table::drop().table(Alias::new(table)).to_owned()).await?;
        }
        Ok(())
    }
}
