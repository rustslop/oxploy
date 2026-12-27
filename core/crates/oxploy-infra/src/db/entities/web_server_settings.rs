//! Maps to: dokploy/packages/server/src/db/schema/WebServerSettings.ts

#![allow(missing_docs)]

use sea_orm::entity::prelude::*;

use super::enums::CertificateType;

/// Global web server / platform settings (singleton row).
#[derive(Clone, Debug, PartialEq, DeriveEntityModel)]
#[sea_orm(table_name = "web_server_settings")]
pub struct Model {
    #[sea_orm(primary_key, auto_increment = false)]
    pub id: String,
    pub server_ip: Option<String>,
    pub certificate_type: CertificateType,
    /// The uploaded certificate the panel is served with, by the id of its
    /// row, when `certificate_type` is `custom` and it names one (DOM-021).
    /// Caddy serves an uploaded certificate only to a site that names it.
    pub certificate_id: Option<String>,
    pub https: bool,
    pub host: Option<String>,
    pub lets_encrypt_email: Option<String>,
    pub ssh_private_key: Option<String>,
    pub enable_docker_cleanup: bool,
    pub log_cleanup_cron: Option<String>,
    pub metrics_config: Option<Json>,
    pub whitelabeling_config: Option<Json>,
    pub cleanup_cache_applications: bool,
    pub cleanup_cache_on_previews: bool,
    pub cleanup_cache_on_compose: bool,
    pub created_at: Option<DateTime>,
    pub updated_at: DateTime,
    /// Restrict webhooks/settings to remote servers only (upstream 0167).
    #[sea_orm(column_name = "remoteServersOnly")]
    pub remote_servers_only: bool,
    /// Enforce SSO login (upstream 0168).
    #[sea_orm(column_name = "enforceSSO")]
    pub enforce_sso: bool,
    /// Concurrent build slots platform-wide (upstream 0172).
    #[sea_orm(column_name = "buildsConcurrency")]
    pub builds_concurrency: i32,
    /// Traefik dashboard enabled — persisted by POST /settings/toggle-dashboard.
    pub traefik_dashboard: bool,
    /// Instance timezone (IANA name) used by cron and display (PLT-019).
    /// NULL means UTC.
    pub instance_timezone: Option<String>,
    /// Global default maximum number of queued deployments per server (JOB-005).
    pub deployment_queue_limit: i32,
    /// Explicit admin opt-in allowing privileged custom Docker run options such
    /// as `--privileged`, `--device`, host namespaces, or dangerous capabilities
    /// (RUN-026, P04.S06).
    pub allow_privileged_container_options: bool,
    /// Restarts a resource may make on its own before the status poller stops
    /// it and tells the channels. `0` never stops it (RUN-033, P04.S08).
    pub max_restart_count: i32,
    /// Largest archive an application upload accepts, in MiB (SRC-006, P05.S04).
    pub max_upload_size_mb: i32,
    /// Number of rollback snapshots retained per application (APP-008, P05.S07).
    pub rollback_retention_count: i32,
    /// The reverse proxy the local host routes through (D-08, P09.S01). The
    /// local host has no row in `server`, so its choice lives here.
    pub proxy_type: String,
    /// The domain default URLs of the local host are generated under
    /// (DOM-013, P09.S05); `traefik.me` without one.
    pub wildcard_domain: Option<String>,
    /// Every address the proxy routes to the panel, its own domain first and
    /// the addresses it was reached at before after it (DOM-015, DOM-017).
    /// NULL where none was saved.
    #[sea_orm(column_name = "panel_domains")]
    pub panel_domains: Option<Json>,
    /// Whether public self-registration is enabled (IAM-026, P14.S03).
    pub is_registration_enabled: bool,
    /// Whether WebAuthn passkeys are enabled instance-wide (IAM-021, P14.S08).
    pub is_passkey_enabled: bool,
    /// Optional JSONB array of IPv4/IPv6 addresses or CIDR ranges allowed to
    /// authenticate with API tokens (IAM-029, P14.S04). `None` or empty allows
    /// all addresses.
    pub api_allowed_ips: Option<Json>,
    /// Whether a session must confirm with its password or a 2FA code again
    /// before a destructive request (IAM-035, P14.S11).
    pub is_step_up_required: bool,
    /// Whether the panel updates itself when a release is newer than the one
    /// running, inside the window `auto_update_window` names (PLT-004).
    pub is_auto_update_enabled: bool,
    /// The local clock window an update may start in, `HH:MM-HH:MM` in the
    /// instance timezone. `None` is `04:00-05:00` (PLT-004).
    pub auto_update_window: Option<String>,
    /// Whether the database is dumped before an update and put back when the
    /// update fails (BAK-018).
    pub is_backup_before_update_enabled: bool,
    /// Whether the MCP server exposes write tools. Off until an administrator
    /// turns it on, and a write then still needs the `write` scope of the
    /// token (PLT-017).
    pub is_mcp_write_enabled: bool,
    /// JSONB array of the origins a browser may write from next to the
    /// panel's own addresses (IAM-040, P14.S12). `None` or empty: none.
    pub trusted_origins: Option<Json>,
    /// Who must hold a second factor: `off`, `admins` or `everyone` (IAM-042).
    pub mfa_requirement: String,
}

/// This table relates to no other entity.
pub type Relation = super::no_relation::NoRelation;

impl ActiveModelBehavior for ActiveModel {}
