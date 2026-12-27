use std::time::Duration;

use oxploy_infra::db::entities::{audit_log, member, organization};
use oxploy_notifications::{
    AlertKey, NotificationEvent, NotificationMessage, Severity, ThrottlePolicy, notify_firing,
};
use sea_orm::{
    ColumnTrait, DatabaseConnection, EntityTrait, PaginatorTrait, QueryFilter, QueryOrder,
};
use serde_json::Value;

const FAILED_SIGN_INS: u64 = 5;
const FAILED_WINDOW_MINUTES: i64 = 10;
const FAILED_COOLDOWN: Duration = Duration::from_mins(15);
const COOLDOWN: Duration = Duration::from_mins(5);

pub struct Observed<'a> {
    pub template: &'a [&'a str],
    pub path: &'a [&'a str],
    pub row: &'a audit_log::Model,
    pub body_role: Option<&'a str>,
}

struct Alert {
    kind: &'static str,
    subject: String,
    title: &'static str,
    detail: String,
}

pub async fn observe(db: &DatabaseConnection, seen: Observed<'_>) {
    let row = seen.row;
    let succeeded = row.outcome.as_deref() == Some("success");
    let actor = if row.user_email.is_empty() {
        row.user_id.clone().unwrap_or_else(|| "someone".to_owned())
    } else {
        row.user_email.clone()
    };
    let address = row.ip_address.clone().unwrap_or_else(|| "an unknown address".to_owned());
    let by = format!("by {actor} from {address}");
    let mut alerts = Vec::new();
    let mut add = |kind: &'static str, subject: String, title: &'static str, detail: String| {
        alerts.push(Alert { kind, subject, title, detail });
    };

    if succeeded && row.sign_in && new_address(db, row).await {
        add(
            "new_address",
            format!("{}:{address}", row.user_id.as_deref().unwrap_or_default()),
            "Sign-in from a new address",
            format!("{actor} signed in from {address}, which this account has not used before."),
        );
    }
    if !succeeded && row.action == "auth.login" && repeated_failures(db, row).await {
        add(
            "failed_sign_ins",
            "instance".to_owned(),
            "Repeated failed sign-ins",
            format!(
                "{FAILED_SIGN_INS} or more sign-ins failed in {FAILED_WINDOW_MINUTES} minutes, \
                 the last one for {actor} from {address}."
            ),
        );
    }
    if succeeded {
        let subject = row.resource_id.clone().or_else(|| row.user_id.clone()).unwrap_or_default();
        match seen.template {
            ["auth", "2fa", "disable"] => add(
                "second_factor_off",
                row.user_id.clone().unwrap_or_default(),
                "Second factor turned off",
                format!("A second factor was turned off {by}."),
            ),
            ["api-keys"]
            | ["organizations", _, "service-users", _, "api-keys"]
            | ["auth", "cli", "approve"]
                if row.action != "update" && row.action != "delete" =>
            {
                add(
                    "new_api_key",
                    row.user_id.clone().unwrap_or_default(),
                    "New API key",
                    format!("An API key was created {by}."),
                );
            }
            ["sso" | "scim", "providers", ..] | ["sso", "enforce"] | ["settings", "oauth", ..] => {
                add(
                    "sso_change",
                    subject.clone(),
                    "Single sign-on settings changed",
                    format!("Single sign-on settings were changed {by}."),
                );
            }
            ["admin", "users", target, "impersonate"] => add(
                "impersonation",
                seen.path.get(2).copied().unwrap_or(target).to_owned(),
                "Impersonation started",
                format!(
                    "{actor} started to act as user {} from {address}.",
                    seen.path.get(2).copied().unwrap_or_default()
                ),
            ),
            _ => {}
        }
        if matches!(seen.template.first(), Some(&"users" | &"organizations"))
            && let Some(role) = new_role(row, seen.body_role)
        {
            if matches!(role.as_str(), "admin" | "owner") {
                add(
                    "new_admin",
                    subject,
                    "New administrator",
                    format!("A user was made {role} {by}."),
                );
            } else {
                add(
                    "role_change",
                    subject,
                    "Role changed",
                    format!("A role was changed to {role} {by}."),
                );
            }
        }
    }

    if alerts.is_empty() {
        return;
    }
    let organizations = organizations_of(db, &seen).await;
    for alert in alerts {
        let cooldown = if alert.kind == "failed_sign_ins" { FAILED_COOLDOWN } else { COOLDOWN };
        let key = AlertKey::new(
            NotificationEvent::SecurityAlert,
            alert.kind,
            format!("{}:{}", organizations.join(","), alert.subject),
        );
        let mut message = NotificationMessage::new(alert.title, alert.detail)
            .severity(Severity::Warn)
            .field("event", NotificationEvent::SecurityAlert.as_str())
            .field("kind", alert.kind);
        message.organization_ids = Some(organizations.clone());
        notify_firing(db, &key, message, ThrottlePolicy::every(cooldown)).await;
    }
}

fn new_role(row: &audit_log::Model, body_role: Option<&str>) -> Option<String> {
    let changed = row.changes.as_ref().and_then(Value::as_array).and_then(|changes| {
        changes
            .iter()
            .find(|change| change["field"] == "role")
            .and_then(|change| change["new"].as_str())
    });
    let role = if row.action == "update" { changed } else { changed.or(body_role) };
    role.map(str::to_owned)
}

async fn new_address(db: &DatabaseConnection, row: &audit_log::Model) -> bool {
    let (Some(user), Some(address)) = (row.user_id.as_deref(), row.ip_address.as_deref()) else {
        return false;
    };
    let earlier = || {
        audit_log::Entity::find()
            .filter(audit_log::Column::UserId.eq(user))
            .filter(audit_log::Column::SignIn.eq(true))
            .filter(audit_log::Column::Id.ne(row.id.clone()))
    };
    let known = earlier().filter(audit_log::Column::IpAddress.eq(address)).count(db).await;
    matches!(known, Ok(0)) && earlier().count(db).await.is_ok_and(|count| count > 0)
}

async fn repeated_failures(db: &DatabaseConnection, row: &audit_log::Model) -> bool {
    let since = row.created_at - chrono::Duration::minutes(FAILED_WINDOW_MINUTES);
    let mut same = sea_orm::Condition::any();
    if let Some(address) = &row.ip_address {
        same = same.add(audit_log::Column::IpAddress.eq(address.clone()));
    }
    if !row.user_email.is_empty() {
        same = same.add(audit_log::Column::UserEmail.eq(row.user_email.clone()));
    }
    audit_log::Entity::find()
        .filter(audit_log::Column::Action.eq("auth.login"))
        .filter(audit_log::Column::Outcome.ne("success"))
        .filter(audit_log::Column::CreatedAt.gte(since))
        .filter(same)
        .count(db)
        .await
        .is_ok_and(|count| count >= FAILED_SIGN_INS)
}

async fn organizations_of(db: &DatabaseConnection, seen: &Observed<'_>) -> Vec<String> {
    let mut found: Vec<String> = Vec::new();
    if let ["organizations", _, ..] = seen.template
        && let Some(id) = seen.path.get(1)
    {
        found.push((*id).to_owned());
    } else if let Some(id) = &seen.row.organization_id {
        found.push(id.clone());
    } else if let Some(user) = &seen.row.user_id
        && let Ok(members) =
            member::Entity::find().filter(member::Column::UserId.eq(user)).all(db).await
    {
        found.extend(members.into_iter().map(|m| m.organization_id));
    }
    if found.is_empty()
        && let Ok(Some(first)) =
            organization::Entity::find().order_by_asc(organization::Column::CreatedAt).one(db).await
    {
        found.push(first.id);
    }
    found.sort();
    found.dedup();
    found
}
