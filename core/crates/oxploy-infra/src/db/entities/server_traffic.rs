//! The `server_traffic` table: whether the access log of the proxy of a
//! server is counted, and how (OBS-019), and which proxies it takes the
//! forwarded address from (OBS-027).
//!
//! One row is a server; see the migration that creates the table and
//! `oxploy_jobs::traffic`.

#![allow(missing_docs)]

use sea_orm::entity::prelude::*;

/// The traffic analytics settings of a server.
#[derive(Clone, Debug, PartialEq, DeriveEntityModel)]
#[sea_orm(table_name = "server_traffic")]
pub struct Model {
    /// The server, as the API names it: `local` for the host the panel runs
    /// on, which has no row of `server`.
    #[sea_orm(primary_key, auto_increment = false, column_name = "server_id")]
    pub server_id: String,
    /// Whether the access log of the proxy is counted.
    pub enabled: bool,
    /// How a client address is kept: `hashed`, `full` or `off`.
    #[sea_orm(column_name = "ip_mode")]
    pub ip_mode: String,
    /// How many bytes of the access log the panel has read and kept.
    #[sea_orm(column_name = "log_offset")]
    pub log_offset: i64,
    /// Whether Oxploy added the access log to the proxy's configuration
    /// when analytics were turned on, so that turning them off takes it out
    /// again; one the admin had configured is left as it is.
    #[sea_orm(column_name = "access_log_added")]
    pub access_log_added: bool,
    /// Whether the access log is on by its own switch
    /// (`POST /settings/requests/toggle`, OBS-026), which only the host the
    /// panel runs on has: turning analytics off then leaves the log in.
    #[sea_orm(column_name = "request_log_on")]
    pub request_log_on: bool,
    /// A JSON array of the proxies whose `X-Forwarded-For` is believed
    /// (OBS-027): addresses and networks in the form `address/prefix`. Where
    /// the peer of a request is one of them the visitor is the address that
    /// was forwarded; from any other peer the header is ignored.
    #[sea_orm(column_name = "trusted_proxies")]
    pub trusted_proxies: Json,
    /// The logs a switch of proxy left behind (OBS-032), in the order of the
    /// switches: for each, the proxy that wrote it, how many bytes of it
    /// were counted before the switch, and the hour of the switch. Each is
    /// read once more when its hour has closed, and taken out then.
    #[sea_orm(column_name = "left_logs")]
    pub left_logs: Json,
    /// Which trusted proxies Oxploy wrote into the configuration of each proxy
    /// (OBS-039): a JSON array with, for each proxy that was told a list, the
    /// proxy and the proxies its configuration names as Oxploy wrote them
    /// last, none where Oxploy took them out.
    #[sea_orm(column_name = "trusted_proxies_written")]
    pub trusted_proxies_written: Json,
    /// When rows of this server were last written.
    #[sea_orm(column_name = "collected_at")]
    pub collected_at: Option<TimeDateTimeWithTimeZone>,
    /// When the row was made.
    #[sea_orm(column_name = "created_at")]
    pub created_at: TimeDateTimeWithTimeZone,
    /// When the row was last written.
    #[sea_orm(column_name = "updated_at")]
    pub updated_at: TimeDateTimeWithTimeZone,
}

/// This table is reached by the server it names, which it does not refer to:
/// `local` has no row.
pub type Relation = super::no_relation::NoRelation;

impl ActiveModelBehavior for ActiveModel {}
