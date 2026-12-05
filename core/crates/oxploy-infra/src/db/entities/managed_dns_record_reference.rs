//! One domain row that uses a managed DNS record (P09.S08). The record is
//! deleted at the provider when its last reference goes, and only when Oxploy
//! created it.

#![allow(missing_docs)]

use sea_orm::entity::prelude::*;

#[derive(Clone, Debug, PartialEq, DeriveEntityModel)]
#[sea_orm(table_name = "managed_dns_record_reference")]
pub struct Model {
    #[sea_orm(primary_key, auto_increment = false, column_name = "reference_id")]
    pub reference_id: String,
    #[sea_orm(column_name = "record_id")]
    pub record_id: String,
    #[sea_orm(column_name = "domain_id")]
    pub domain_id: String,
}

#[derive(Copy, Clone, Debug, EnumIter, DeriveRelation)]
pub enum Relation {
    #[sea_orm(
        belongs_to = "super::managed_dns_record::Entity",
        from = "Column::RecordId",
        to = "super::managed_dns_record::Column::RecordId"
    )]
    ManagedDnsRecord,
    #[sea_orm(
        belongs_to = "super::domain::Entity",
        from = "Column::DomainId",
        to = "super::domain::Column::DomainId"
    )]
    Domain,
}

impl Related<super::managed_dns_record::Entity> for Entity {
    fn to() -> RelationDef {
        Relation::ManagedDnsRecord.def()
    }
}

impl Related<super::domain::Entity> for Entity {
    fn to() -> RelationDef {
        Relation::Domain.def()
    }
}

impl ActiveModelBehavior for ActiveModel {}
