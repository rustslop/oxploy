//! The `Relation` type of an entity whose table has no relations.
//!
//! SeaORM's scaffolding derives `RelationTrait` and `EnumIter` on a
//! `Relation` enum, which has no variants for such a table. Clippy 1.100
//! rejects an empty enum (`empty_enums`) and asks for a wrapper around the
//! never type instead. This is that wrapper, written once: it cannot be
//! built, so `def` is unreachable and `iter` yields nothing, as the derived
//! code did.

use std::convert::Infallible;

use sea_orm::entity::Iterable;
use sea_orm::entity::prelude::*;

/// The `Relation` of an entity that relates to no other entity.
#[derive(Debug)]
pub struct NoRelation(Infallible);

impl RelationTrait for NoRelation {
    fn def(&self) -> RelationDef {
        match self.0 {}
    }
}

impl Iterable for NoRelation {
    type Iterator = std::iter::Empty<Self>;

    fn iter() -> Self::Iterator {
        std::iter::empty()
    }
}

#[cfg(test)]
mod tests {
    use super::NoRelation;
    use crate::db::entities::{
        custom_notification, discord, email_notification, gotify, job, lark, mattermost, ntfy,
        pushover, resend, slack, teams, telegram, user, verification, web_server_settings,
    };
    use sea_orm::entity::Iterable;
    use sea_orm::entity::prelude::*;

    /// Does not compile unless `E`'s relation type is the uninhabited one.
    fn assert_has_no_relations<E: EntityTrait<Relation = NoRelation>>() {}

    #[test]
    fn tables_without_relations_use_the_uninhabited_relation_type() {
        assert_has_no_relations::<custom_notification::Entity>();
        assert_has_no_relations::<discord::Entity>();
        assert_has_no_relations::<email_notification::Entity>();
        assert_has_no_relations::<gotify::Entity>();
        assert_has_no_relations::<job::Entity>();
        assert_has_no_relations::<lark::Entity>();
        assert_has_no_relations::<mattermost::Entity>();
        assert_has_no_relations::<ntfy::Entity>();
        assert_has_no_relations::<pushover::Entity>();
        assert_has_no_relations::<resend::Entity>();
        assert_has_no_relations::<slack::Entity>();
        assert_has_no_relations::<teams::Entity>();
        assert_has_no_relations::<telegram::Entity>();
        assert_has_no_relations::<user::Entity>();
        assert_has_no_relations::<verification::Entity>();
        assert_has_no_relations::<web_server_settings::Entity>();
    }

    #[test]
    fn a_relation_less_entity_iterates_no_relations() {
        assert_eq!(<ntfy::Entity as EntityTrait>::Relation::iter().count(), 0);
        assert_eq!(NoRelation::iter().count(), 0);
    }
}
