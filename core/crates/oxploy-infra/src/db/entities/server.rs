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
    #[sea_orm(column_name = "terminalEnabled")]
    pub terminal_enabled: bool,
    /// The addresses a terminal may connect from, each an address or a
    /// network; `None` and an empty list let every address in (SRV-020).
    #[sea_orm(column_name = "terminalAllowedIps")]
    pub terminal_allowed_ips: Option<Json>,
    /// The cloud provider that made the server, as
    /// `oxploy_cloud::CloudProvider::as_str` spells it; `None` for a server
    /// added by its address (CLD-002).
    #[sea_orm(column_name = "cloudProvider")]
    pub cloud_provider: Option<String>,
    /// The token of the provider the server is reached through.
    #[sea_orm(column_name = "cloudProviderTokenId")]
    pub cloud_provider_token_id: Option<String>,
    /// The server's id at the provider, once the provider said which it
    /// made; `None` before, and where the provider refused to.
    #[sea_orm(column_name = "cloudProviderServerId")]
    pub cloud_provider_server_id: Option<String>,
    /// The region the server was asked in.
    #[sea_orm(column_name = "cloudRegion")]
    pub cloud_region: Option<String>,
    /// The size it was asked with.
    #[sea_orm(column_name = "cloudSize")]
    pub cloud_size: Option<String>,
    /// The image it was asked from.
    #[sea_orm(column_name = "cloudImage")]
    pub cloud_image: Option<String>,
    /// The cloud-init script the server was made with (CLD-006); `None`
    /// where it was made with none, and once the script is deleted.
    #[sea_orm(column_name = "cloudInitScriptId")]
    pub cloud_init_script_id: Option<String>,
    /// Whether Oxploy finished making the server one of its own: `creating`,
    /// `provisioning`, `ready` or `failed`; `None` for a server that no
    /// provider made.
    #[sea_orm(column_name = "cloudProvisionStatus")]
    pub cloud_provision_status: Option<String>,
    /// Why making the server one of Oxploy's failed; `None` when it did not.
    #[sea_orm(column_name = "cloudProvisionError")]
    pub cloud_provision_error: Option<String>,
    /// What the provider last said of the server, as
    /// `oxploy_cloud::CloudServerStatus::as_str` spells it.
    #[sea_orm(column_name = "cloudStatus")]
    pub cloud_status: Option<String>,
    /// When the provider was last asked, in seconds since the epoch.
    #[sea_orm(column_name = "cloudStatusCheckedAt")]
    pub cloud_status_checked_at: Option<i64>,
    /// The SHA-256 of the token the metrics agent of this server pushes with,
    /// as hex; `None` while none is issued, and from a revoke on (OBS-008).
    #[sea_orm(column_name = "agentTokenHash")]
    pub agent_token_hash: Option<String>,
    /// When the token was issued, in seconds since the epoch.
    #[sea_orm(column_name = "agentTokenIssuedAt")]
    pub agent_token_issued_at: Option<i64>,
    /// The panel URL the agent was installed with, and the one an upgrade
    /// starts it again with; `None` before an install.
    #[sea_orm(column_name = "agentPanelUrl")]
    pub agent_panel_url: Option<String>,
    /// Seconds between two readings of the agent (OBS-007).
    #[sea_orm(column_name = "agentIntervalSecs")]
    pub agent_interval_secs: i32,
    /// When the agent last pushed a batch the panel took, in seconds since
    /// the epoch.
    #[sea_orm(column_name = "agentLastPushAt")]
    pub agent_last_push_at: Option<i64>,
    /// The version the agent named in its last batch.
    #[sea_orm(column_name = "agentVersion")]
    pub agent_version: Option<String>,
    /// The settings of the log drain of this server as one JSON object
    /// (`oxploy_infra::server::log_drain::LogDrain`), with its keys
    /// `enc:`-encrypted; `None` where none was saved (OBS-014, OBS-015,
    /// OBS-016, OBS-017).
    #[sea_orm(column_name = "logDrain")]
    pub log_drain: Option<Json>,
    /// The providers the telemetry collector of this server sends to, as a
    /// JSON array of the ids of `telemetry_provider` (OBS-018); `None` or
    /// empty where it sends to none.
    #[sea_orm(column_name = "telemetryProviderIds")]
    pub telemetry_provider_ids: Option<Json>,
    /// Transport reaching this server: ssh (D-04) or agent (P21.S01).
    pub transport: String,
    /// When the agent transport last connected, in seconds since the epoch.
    pub transport_connected_at: Option<i64>,
    /// WireGuard mesh address of this server (P21.S02).
    pub mesh_ip: Option<String>,
    /// WireGuard public key of this server the mesh knows (P21.S02).
    pub mesh_public_key: Option<String>,
    /// Whether the WireGuard mesh interface is up on this server (P21.S02).
    pub mesh_enabled: bool,
    /// Whether this server enrolled as a worker node (P21.S04).
    pub is_worker: bool,
    /// When this server enrolled as a worker.
    pub worker_enrolled_at: Option<i64>,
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
