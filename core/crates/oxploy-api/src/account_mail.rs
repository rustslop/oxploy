use std::collections::BTreeMap;

use oxploy_infra::db::entities::{email_notification, notification, organization, resend, user};
use oxploy_notifications::channels::{EmailConfig, EmailSender, NotificationSender, ResendSender};
use oxploy_notifications::types::{NotificationMessage, Severity};
use sea_orm::{
    ColumnTrait, DatabaseConnection, DbErr, EntityTrait, PaginatorTrait, QueryFilter, QueryOrder,
};

use crate::state::AppState;

pub struct AccountMail<'a> {
    pub to: &'a str,
    pub title: &'a str,
    pub body: String,
    pub severity: Severity,
    pub url: Option<&'a str>,
    pub organization_id: Option<&'a str>,
}

enum Carrier {
    Smtp(email_notification::Model),
    Resend(resend::Model),
}

async fn trusted_carrier(
    db: &DatabaseConnection,
    organization_id: Option<&str>,
) -> Result<Option<Carrier>, DbErr> {
    let mut trusted: Vec<String> = organization_id.map(str::to_owned).into_iter().collect();
    for owned in organization::Entity::find()
        .order_by_asc(organization::Column::CreatedAt)
        .find_also_related(user::Entity)
        .all(db)
        .await?
    {
        if let (organization, Some(owner)) = owned
            && owner.role == "admin"
        {
            trusted.push(organization.id);
        }
    }
    for id in trusted {
        let channels = notification::Entity::find()
            .filter(notification::Column::OrganizationId.eq(id))
            .order_by_asc(notification::Column::CreatedAt)
            .all(db)
            .await?;
        for email_id in channels.iter().filter_map(|channel| channel.email_id.clone()) {
            if let Some(found) = email_notification::Entity::find_by_id(email_id).one(db).await? {
                return Ok(Some(Carrier::Smtp(found)));
            }
        }
        for resend_id in channels.into_iter().filter_map(|channel| channel.resend_id) {
            if let Some(found) = resend::Entity::find_by_id(resend_id).one(db).await? {
                return Ok(Some(Carrier::Resend(found)));
            }
        }
    }
    Ok(None)
}

async fn carrier(
    db: &DatabaseConnection,
    organization_id: Option<&str>,
) -> Result<Option<Carrier>, DbErr> {
    if organization::Entity::find().count(db).await? > 1 {
        return trusted_carrier(db, organization_id).await;
    }
    if let Some(found) = email_notification::Entity::find().one(db).await? {
        return Ok(Some(Carrier::Smtp(found)));
    }
    Ok(resend::Entity::find().one(db).await?.map(Carrier::Resend))
}

pub async fn send(state: &AppState, mail: AccountMail<'_>) -> Result<(), String> {
    let found = carrier(&state.db, mail.organization_id)
        .await
        .map_err(|e| format!("the email channels cannot be read: {e}"))?;
    let Some(found) = found else {
        tracing::warn!(
            title = mail.title,
            "not sent: no email channel of an organization that may carry account mail"
        );
        return Ok(());
    };
    let open = |sealed: &str| {
        crate::crypto::decrypt_value(state.encryption_key.as_deref(), sealed)
            .map_err(|e| format!("the credential of the email channel cannot be read: {e}"))
    };
    let message = NotificationMessage {
        title: mail.title.to_owned(),
        body: mail.body,
        severity: mail.severity,
        url: mail.url.map(str::to_owned),
        fields: BTreeMap::new(),
        ..Default::default()
    };
    let to_addresses = vec![mail.to.to_owned()];
    let sent = match found {
        Carrier::Smtp(config) => {
            EmailSender::new(EmailConfig {
                smtp_server: config.smtp_server,
                smtp_port: u16::try_from(config.smtp_port)
                    .map_err(|_| "smtp port out of range 0-65535".to_owned())?,
                username: config.username,
                password: open(&config.password)?,
                from_address: config.from_address,
                to_addresses,
            })
            .map_err(|e| format!("email sender: {e}"))?
            .send(&message)
            .await
        }
        Carrier::Resend(config) => {
            ResendSender::new(
                reqwest::Client::new(),
                open(&config.api_key)?,
                config.from_address,
                to_addresses,
            )
            .send(&message)
            .await
        }
    };
    sent.map_err(|e| format!("send: {e}"))?;
    tracing::info!(title = mail.title, "account email sent");
    Ok(())
}
