//! Instance variables (P15.S06, ENV-011).

use sea_orm::entity::prelude::*;

/// A variable of the whole instance, which a deploy puts in place of
/// `[[NAME]]` in the environment of an application and in the files of a
/// compose.
#[derive(Clone, Debug, PartialEq, DeriveEntityModel)]
#[sea_orm(table_name = "instance_variable")]
pub struct Model {
    /// Unique record ID.
    #[sea_orm(primary_key, auto_increment = false)]
    pub id: String,
    /// Variable name, which no other instance variable has.
    pub name: String,
    /// The value sealed with the data key (`enc:` and the ciphertext), or as
    /// it is when the panel has no key and the variable is not a secret.
    pub value: String,
    /// The value is a secret: the API never answers it and a deploy keeps it
    /// out of its log.
    pub is_secret: bool,
    /// When the record was made.
    pub created_at: DateTime,
    /// When the record was last changed.
    pub updated_at: DateTime,
}

/// This table relates to no other entity: it belongs to the instance.
pub type Relation = super::no_relation::NoRelation;

impl ActiveModelBehavior for ActiveModel {}
