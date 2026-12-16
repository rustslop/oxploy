//! Mesh and federation tables (P21, MSH-001 to MSH-014).
//!
//! - server gains a transport ("ssh" default, or "agent" for the outbound
//!   agent transport of P21.S01), the agent connection time, its mesh
//!   address and public key, whether the mesh is on for it, and whether it
//!   enrolled as a worker (P21.S04).
//! - agent_onboarding_key and cluster_enrollment_token hold SHA-256 hashes
//!   of single-use credentials only; the plaintext is shown once.
//! - wireguard_mesh is the one panel-wide mesh row (listen port, enabled).
//! - federation_peer is a panel this one calls (its grant token is stored
//!   enc:-sealed where a data key is configured and never returned by the
//!   API); federation_grant is a grant this panel issued to a peer, hash
//!   only. federation_peer.snapshot caches the peer projects and stacks.
//! - service_placement, network_policy, app_scale_config and the two
//!   database_cluster tables hold the placement, policy, scale-to-zero and
//!   Postgres-cluster state of P21.S04 to S07.

use sea_orm_migration::prelude::*;

#[derive(DeriveMigrationName)]
pub struct Migration;

fn text(name: &str) -> ColumnDef {
    ColumnDef::new(Alias::new(name)).text().not_null().clone()
}

fn text_null(name: &str) -> ColumnDef {
    ColumnDef::new(Alias::new(name)).text().null().clone()
}

fn int(name: &str) -> ColumnDef {
    ColumnDef::new(Alias::new(name)).integer().not_null().default(0).clone()
}

fn int_null(name: &str) -> ColumnDef {
    ColumnDef::new(Alias::new(name)).integer().null().clone()
}

fn big(name: &str) -> ColumnDef {
    ColumnDef::new(Alias::new(name)).big_integer().not_null().default(0_i64).clone()
}

fn big_null(name: &str) -> ColumnDef {
    ColumnDef::new(Alias::new(name)).big_integer().null().clone()
}

fn boolean(name: &str) -> ColumnDef {
    ColumnDef::new(Alias::new(name)).boolean().not_null().default(false).clone()
}

fn id_column() -> ColumnDef {
    ColumnDef::new(Alias::new("id")).text().not_null().primary_key().clone()
}

#[async_trait::async_trait]
impl MigrationTrait for Migration {
    async fn up(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        manager
            .alter_table(
                Table::alter()
                    .table(Alias::new("server"))
                    .add_column(
                        ColumnDef::new(Alias::new("transport")).text().not_null().default("ssh"),
                    )
                    .add_column(big_null("transport_connected_at"))
                    .add_column(text_null("mesh_ip"))
                    .add_column(text_null("mesh_public_key"))
                    .add_column(boolean("mesh_enabled"))
                    .add_column(boolean("is_worker"))
                    .add_column(big_null("worker_enrolled_at"))
                    .to_owned(),
            )
            .await?;

        let tables: Vec<(&str, Vec<ColumnDef>)> = vec![
            (
                "agent_onboarding_key",
                vec![
                    id_column(),
                    text_null("server_id"),
                    text("token_hash"),
                    big("expires_at"),
                    big_null("used_at"),
                    big("created_at"),
                ],
            ),
            (
                "wireguard_mesh",
                vec![id_column(), int("listen_port"), boolean("enabled"), big("updated_at")],
            ),
            (
                "federation_peer",
                vec![
                    id_column(),
                    text("name"),
                    text("base_url"),
                    text("grant_token"),
                    ColumnDef::new(Alias::new("scopes")).json_binary().not_null().clone(),
                    big_null("last_sync_at"),
                    text_null("last_sync_error"),
                    ColumnDef::new(Alias::new("snapshot")).json_binary().null().clone(),
                    boolean("enabled"),
                    big("created_at"),
                    big("updated_at"),
                ],
            ),
            (
                "federation_grant",
                vec![
                    id_column(),
                    text("name"),
                    text("token_hash"),
                    ColumnDef::new(Alias::new("scopes")).json_binary().not_null().clone(),
                    boolean("revoked"),
                    big_null("last_used_at"),
                    big_null("expires_at"),
                    big("created_at"),
                    big("updated_at"),
                ],
            ),
            (
                "service_placement",
                vec![
                    id_column(),
                    text("application_id"),
                    text("service_name"),
                    ColumnDef::new(Alias::new("servers")).json_binary().not_null().clone(),
                    int("desired_replicas"),
                    text("strategy"),
                    big("created_at"),
                    big("updated_at"),
                ],
            ),
            (
                "cluster_enrollment_token",
                vec![
                    id_column(),
                    text("token_hash"),
                    text_null("server_id"),
                    big("expires_at"),
                    big_null("used_at"),
                    big("created_at"),
                ],
            ),
            (
                "network_policy",
                vec![
                    id_column(),
                    text("service"),
                    text_null("application_id"),
                    text_null("server_id"),
                    text("action"),
                    text("protocol"),
                    int_null("port"),
                    text_null("source"),
                    text_null("destination"),
                    boolean("enabled"),
                    big("created_at"),
                    big("updated_at"),
                ],
            ),
            (
                "app_scale_config",
                vec![
                    id_column(),
                    text("application_id"),
                    boolean("enabled"),
                    big("idle_timeout_secs"),
                    int("max_waiting"),
                    big("wake_timeout_secs"),
                    int("origin_port"),
                    boolean("edge_cache_enabled"),
                    big("cache_max_bytes"),
                    big("created_at"),
                    big("updated_at"),
                ],
            ),
            (
                "database_cluster",
                vec![
                    id_column(),
                    text("name"),
                    text("postgres_id"),
                    text("primary_database_id"),
                    text("failover_mode"),
                    boolean("auto_failover_enabled"),
                    text("status"),
                    big("created_at"),
                    big("updated_at"),
                ],
            ),
            (
                "database_cluster_member",
                vec![
                    id_column(),
                    text("cluster_id"),
                    text("database_id"),
                    text("server_id"),
                    text("role"),
                    boolean("reachable"),
                    big("replay_lag_bytes"),
                    big("created_at"),
                    big("updated_at"),
                ],
            ),
        ];

        for (table, columns) in tables {
            let mut create = Table::create().table(Alias::new(table)).to_owned();
            for column in columns {
                create.col(column);
            }
            manager.create_table(create).await?;
        }

        manager
            .create_index(
                Index::create()
                    .name("service_placement_application_idx")
                    .table(Alias::new("service_placement"))
                    .col(Alias::new("application_id"))
                    .unique()
                    .to_owned(),
            )
            .await?;
        manager
            .create_index(
                Index::create()
                    .name("app_scale_config_application_idx")
                    .table(Alias::new("app_scale_config"))
                    .col(Alias::new("application_id"))
                    .unique()
                    .to_owned(),
            )
            .await?;
        manager
            .create_index(
                Index::create()
                    .name("network_policy_service_idx")
                    .table(Alias::new("network_policy"))
                    .col(Alias::new("service"))
                    .to_owned(),
            )
            .await?;
        manager
            .create_index(
                Index::create()
                    .name("database_cluster_member_cluster_idx")
                    .table(Alias::new("database_cluster_member"))
                    .col(Alias::new("cluster_id"))
                    .to_owned(),
            )
            .await?;
        Ok(())
    }

    async fn down(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        for table in [
            "database_cluster_member",
            "database_cluster",
            "app_scale_config",
            "network_policy",
            "cluster_enrollment_token",
            "service_placement",
            "federation_grant",
            "federation_peer",
            "wireguard_mesh",
            "agent_onboarding_key",
        ] {
            manager.drop_table(Table::drop().table(Alias::new(table)).to_owned()).await?;
        }
        manager
            .alter_table(
                Table::alter()
                    .table(Alias::new("server"))
                    .drop_column(Alias::new("worker_enrolled_at"))
                    .drop_column(Alias::new("is_worker"))
                    .drop_column(Alias::new("mesh_enabled"))
                    .drop_column(Alias::new("mesh_public_key"))
                    .drop_column(Alias::new("mesh_ip"))
                    .drop_column(Alias::new("transport_connected_at"))
                    .drop_column(Alias::new("transport"))
                    .to_owned(),
            )
            .await
    }
}
