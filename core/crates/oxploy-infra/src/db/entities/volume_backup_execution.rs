#![allow(missing_docs)]

use sea_orm::entity::prelude::*;

use super::enums::JobStatus;

#[derive(Clone, Debug, PartialEq, DeriveEntityModel)]
#[sea_orm(table_name = "volume_backup_execution")]
pub struct Model {
    #[sea_orm(primary_key, auto_increment = false)]
    pub job_id: String,
    pub volume_backup_id: String,
    pub deployment_id: Option<String>,
    pub status: JobStatus,
    pub size_bytes: Option<i64>,
    pub duration_ms: i64,
    pub file_key: Option<String>,
    pub error: Option<String>,
    pub created_at: TimeDateTimeWithTimeZone,
    pub started_at: Option<TimeDateTimeWithTimeZone>,
    pub finished_at: Option<TimeDateTimeWithTimeZone>,
}

pub type Relation = super::no_relation::NoRelation;

impl ActiveModelBehavior for ActiveModel {}
