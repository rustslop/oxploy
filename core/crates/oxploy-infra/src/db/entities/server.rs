//! Maps to: dokploy/packages/server/src/db/schema/Server.ts

#![allow(missing_docs)]

use super::enums::{ServerStatus, ServerTypeEnum};
use sea_orm::entity::prelude::*;

/// Remote server model.
#[derive(Clone, Debug, PartialEq, DeriveEntityModel)]
#[sea_orm(table_name = "server")]
pub struct Model {
    /// Unique server ID.
    #[sea_orm(primary_key, auto_increment = false, column_name = "serverId")]
    pub server_id: String,
    /// Human-readable server name.
    pub name: String,
    /// Server description.
    pub description: Option<String>,
    /// Server IP address or hostname.
    pub ip_address: String,
    /// SSH port.
    pub port: i32,
    /// SSH username.
    pub username: String,
    /// Application name on the server.
    pub app_name: String,
    /// Whether automatic Docker cleanup is enabled.
    pub enable_docker_cleanup: bool,
    /// Creation timestamp (stored as text in Dokploy).
    pub created_at: String,
    #[sea_orm(column_name = "updatedAt")]
    pub updated_at: String,
    /// Organization this server belongs to.
    pub organization_id: String,
    /// Server status (active/inactive).
    pub server_status: ServerStatus,
    /// Server type (deploy/build).
    pub server_type: ServerTypeEnum,
    /// SSH command.
    pub command: String,
    /// Associated SSH key ID.
    pub ssh_key_id: Option<String>,
    /// Metrics configuration (JSON object).
    pub metrics_config: Json,
    /// Concurrent build slots allowed on this server (upstream 0172).
    #[sea_orm(column_name = "buildsConcurrency")]
    pub builds_concurrency: i32,
    /// Maximum number of queued deployments allowed on this server (JOB-005).
    pub deployment_queue_limit: i32,
    /// Optional SSH jump/bastion server ID through which connections to this server are tunneled (EXE-014).
    pub jump_server_id: Option<String>,
    /// Container runtime target for this server: `"swarm"` (default) or `"standalone"` (D-07, RUN-022).
    pub runtime_target: String,
    /// Whether the Sysbox OCI runtime (`sysbox-runc`) is installed on this server (RUN-030).
    pub sysbox_installed: bool,
    /// The reverse proxy this server routes through: `"traefik"`, `"caddy"`
    /// or `"none"` for bring your own (D-08, P09.S01).
    pub proxy_type: String,
    /// The domain default URLs of this server are generated under, as
    /// `{name}.{wildcard_domain}`; `traefik.me` without one (DOM-013, P09.S05).
    pub wildcard_domain: Option<String>,
    /// The token the `cloudflared` connector of this server runs with, stored
    /// `enc:`-encrypted; `None` while the tunnel is disabled (DNS-008).
    pub cloudflare_tunnel_token: Option<String>,
    /// The public hostname of the Cloudflare Tunnel that carries this server's
    /// SSH. Where it is set, SSH to the server goes through `cloudflared
    /// access` and not to `ip_address` directly (DNS-008).
    pub cloudflare_tunnel_ssh_hostname: Option<String>,
    /// The id at Cloudflare of the tunnel Oxploy made for this server through
    /// a DNS provider, and the account it is in (DNS-015): `disable` deletes
    /// it there. `None` while the tunnel is disabled, and for a tunnel whose
    /// token was given by hand.
    pub cloudflare_tunnel_id: Option<String>,
    /// The Cloudflare account the tunnel `cloudflare_tunnel_id` names is in.
    pub cloudflare_tunnel_account_id: Option<String>,
    /// The DNS provider whose token made the tunnel, and whose zone carries
    /// its record.
    pub cloudflare_tunnel_dns_provider_id: Option<String>,
    /// What the last check of the updates waiting found (SRV-010), as the
    /// answer of `GET /servers/{id}/security/updates` sends it; `None` before
    /// the first check that succeeded.
    pub patch_check_result: Option<Json>,
    /// Why the last check of the updates waiting failed; `None` when it did not.
    pub patch_check_error: Option<String>,
    /// When the updates waiting were last checked, in seconds since the epoch.
    pub patch_checked_at: Option<i64>,
    /// Whether a terminal of the panel may open a shell on this server
    /// (SRV-020).
    pub terminal_enabled: bool,
    /// The addresses a terminal may connect from, each an address or a
    /// network; `None` and an empty list let every address in (SRV-020).
    pub terminal_allowed_ips: Option<Json>,
}

#[derive(Copy, Clone, Debug, EnumIter, DeriveRelation)]
pub enum Relation {
    #[sea_orm(
        belongs_to = "super::organization::Entity",
        from = "Column::OrganizationId",
        to = "super::organization::Column::Id"
    )]
    Organization,
    #[sea_orm(
        belongs_to = "super::ssh_key::Entity",
        from = "Column::SshKeyId",
        to = "super::ssh_key::Column::SshKeyId"
    )]
    SshKey,
}

impl Related<super::organization::Entity> for Entity {
    fn to() -> RelationDef {
        Relation::Organization.def()
    }
}

impl Related<super::ssh_key::Entity> for Entity {
    fn to() -> RelationDef {
        Relation::SshKey.def()
    }
}

impl ActiveModelBehavior for ActiveModel {}
