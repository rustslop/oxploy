//! One delivery of a webhook to Oxploy and what came of it (GIT-019,
//! P10.S05).

use sea_orm::entity::prelude::*;

use super::enums::{WebhookDeliveryOutcome, WebhookDeliveryStatus};

/// One delivery: what a Git host sent to a webhook route of the API, and
/// what Oxploy did with it.
#[derive(Clone, Debug, PartialEq, DeriveEntityModel)]
#[sea_orm(table_name = "webhook_delivery")]
pub struct Model {
    /// ULID, generated when the delivery is recorded.
    #[sea_orm(primary_key, auto_increment = false)]
    pub id: String,
    /// The host that sent it: `github`, `gitlab`, `gitea`, `bitbucket` or
    /// `soft-serve`.
    pub provider: String,
    /// The event, as the host named it in its header.
    pub event: String,
    /// The repository the delivery named, as `owner/repository`, where it
    /// named one.
    pub repository: Option<String>,
    /// The branch pushed to, where the delivery named one.
    pub branch: Option<String>,
    /// The commit the delivery named.
    pub commit_sha: Option<String>,
    /// The first line of the message of that commit.
    pub commit_message: Option<String>,
    /// How Oxploy took the delivery.
    pub status: WebhookDeliveryStatus,
    /// The status Oxploy answered.
    pub status_code: i32,
    /// What the delivery did.
    pub outcome: WebhookDeliveryOutcome,
    /// How many deploys or previews the delivery queued.
    pub deployed: i32,
    /// What Oxploy said of it, where it said something. It holds no
    /// credential and no internal detail.
    pub message: Option<String>,
    /// When the delivery was recorded.
    pub delivered_at: TimeDateTimeWithTimeZone,
}

/// This table relates to no other entity.
pub type Relation = super::no_relation::NoRelation;

impl ActiveModelBehavior for ActiveModel {}
