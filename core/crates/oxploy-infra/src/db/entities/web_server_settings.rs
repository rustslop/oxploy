//! Maps to: dokploy/packages/server/src/db/schema/WebServerSettings.ts

#![allow(missing_docs, clippy::derive_partial_eq_without_eq)]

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
}

#[derive(Copy, Clone, Debug, EnumIter, DeriveRelation)]
pub enum Relation {}

impl ActiveModelBehavior for ActiveModel {}
