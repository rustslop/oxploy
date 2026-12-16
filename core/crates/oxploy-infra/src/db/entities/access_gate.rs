//! Access gates (P25.S03, EDG-005/EDG-006).
//!
//! A sign-in put in front of one application, by panel session (which
//! includes the panel's OIDC/SSO providers) or by Cloudflare Access JWT,
//! with an allow-list of emails and groups. One row per application.

use sea_orm::entity::prelude::*;

/// The access gate of an application.
#[derive(Clone, Debug, PartialEq, DeriveEntityModel)]
#[sea_orm(table_name = "access_gate")]
pub struct Model {
    #[sea_orm(primary_key, auto_increment = false)]
    /// The access gate id.
    pub access_gate_id: String,
    /// The application id.
    pub application_id: String,
    /// The enabled.
    pub enabled: bool,
    /// `panel` or `cloudflare_access`.
    pub mode: String,
    /// The panel SSO provider slug, for `panel` mode with an OIDC
    /// provider named: unauthenticated visitors are sent to its login.
    /// `None` sends them to the panel sign-in itself.
    pub provider_id: Option<String>,
    /// The Cloudflare team domain (`team.cloudflareaccess.com`), for
    /// `cloudflare_access` mode: its JWKS verifies the JWT.
    pub team_domain: Option<String>,
    /// The audience (`aud`) a valid Access JWT must carry, for
    /// `cloudflare_access` mode.
    pub audience: Option<String>,
    /// Allowed emails, or `*@domain` patterns. JSON array of strings.
    pub allow_emails: Json,
    /// Allowed group names. JSON array of strings.
    pub allow_groups: Json,
    /// The created at.
    pub created_at: String,
    /// The updated at.
    pub updated_at: String,
}

/// Relations of the entity.
#[derive(Copy, Clone, Debug, EnumIter, DeriveRelation)]
pub enum Relation {
    #[sea_orm(
        belongs_to = "super::application::Entity",
        from = "Column::ApplicationId",
        to = "super::application::Column::ApplicationId"
    )]
    /// The application the row belongs to.
    Application,
}

impl ActiveModelBehavior for ActiveModel {}
