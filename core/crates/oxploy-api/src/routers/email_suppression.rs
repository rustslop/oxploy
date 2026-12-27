//! SES delivery, bounce and complaint intake, and the suppression list of each
//! organization (P24, SVC-007).

#![allow(missing_docs)]

use axum::Json;
use axum::body::Bytes;
use axum::extract::{Path, State};
use axum::http::StatusCode;
use oxploy_domain::app_services as svc;
use oxploy_domain::permissions::{Action, ResourceType};
use oxploy_infra::db::entities::{
    app_email_event, app_email_message, app_service_settings, email_sns_receipt, email_suppression,
};
use sea_orm::sea_query::OnConflict;
use sea_orm::{
    ActiveModelTrait, ColumnTrait, EntityTrait, IntoActiveModel, QueryFilter, QueryOrder, Set,
    TryInsertResult,
};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use time::OffsetDateTime;
use tracing::instrument;
use ulid::Ulid;

use super::sns::{self, SnsMessage};
use crate::error::ApiError;
use crate::extractors::AuthUser;
use crate::state::AppState;

/// One address that is not sent to.
#[derive(Debug, Serialize, utoipa::ToSchema)]
pub struct SuppressionResponse {
    pub id: String,
    pub email: String,
    /// `bounce`, `complaint` or `manual`.
    pub reason: String,
    pub detail: String,
    pub created_at: String,
}

impl From<email_suppression::Model> for SuppressionResponse {
    fn from(row: email_suppression::Model) -> Self {
        Self {
            id: row.id,
            email: row.email,
            reason: row.reason,
            detail: row.detail,
            created_at: row.created_at.to_string(),
        }
    }
}

/// The suppression list of an organization.
#[derive(Debug, Serialize, utoipa::ToSchema)]
pub struct SuppressionsResponse {
    pub items: Vec<SuppressionResponse>,
}

#[derive(Debug, Deserialize, utoipa::ToSchema)]
#[serde(deny_unknown_fields)]
pub struct AddSuppressionBody {
    pub email: String,
    #[serde(default)]
    pub detail: String,
}

fn normalized(address: &str) -> String {
    let inner = address
        .rsplit_once('<')
        .and_then(|(_, rest)| rest.split_once('>'))
        .map_or(address, |(inner, _)| inner);
    inner.trim().to_lowercase()
}

/// The entry for `address` in the organization's list, if it has one.
pub(crate) async fn suppression_of(
    state: &AppState,
    organization_id: &str,
    address: &str,
) -> Result<Option<email_suppression::Model>, ApiError> {
    Ok(email_suppression::Entity::find()
        .filter(email_suppression::Column::OrganizationId.eq(organization_id))
        .filter(email_suppression::Column::Email.eq(normalized(address)))
        .one(&state.db)
        .await?)
}

async fn suppress(
    state: &AppState,
    organization_id: &str,
    address: &str,
    reason: &str,
    detail: String,
) -> Result<(), ApiError> {
    let row = email_suppression::ActiveModel {
        id: Set(Ulid::new().to_string()),
        organization_id: Set(organization_id.to_owned()),
        email: Set(normalized(address)),
        reason: Set(reason.to_owned()),
        detail: Set(detail),
        created_at: Set(OffsetDateTime::now_utc()),
    };
    email_suppression::Entity::insert(row)
        .on_conflict(
            OnConflict::columns([
                email_suppression::Column::OrganizationId,
                email_suppression::Column::Email,
            ])
            .do_nothing()
            .to_owned(),
        )
        .do_nothing()
        .exec(&state.db)
        .await?;
    Ok(())
}

/// GET /email-suppressions
#[instrument(skip_all)]
#[utoipa::path(get, path = "/email-suppressions", operation_id = "email_suppressions_list", tag = "app-services", responses((status = 200, body = SuppressionsResponse)), security(("sessionCookie" = []), ("bearerAuth" = [])))]
pub async fn list_suppressions(
    auth: AuthUser,
    State(state): State<AppState>,
) -> Result<Json<SuppressionsResponse>, ApiError> {
    auth.require_permission(Action::Read, ResourceType::Settings)?;
    let organization = auth.resolve_organization_id(&state.db).await;
    let rows = email_suppression::Entity::find()
        .filter(email_suppression::Column::OrganizationId.eq(organization))
        .order_by_desc(email_suppression::Column::CreatedAt)
        .all(&state.db)
        .await?;
    Ok(Json(SuppressionsResponse { items: rows.into_iter().map(Into::into).collect() }))
}

/// POST /email-suppressions
#[instrument(skip_all)]
#[utoipa::path(post, path = "/email-suppressions", operation_id = "email_suppressions_add", tag = "app-services", request_body = AddSuppressionBody, responses((status = 200, body = SuppressionResponse)), security(("sessionCookie" = []), ("bearerAuth" = [])))]
pub async fn add_suppression(
    auth: AuthUser,
    State(state): State<AppState>,
    Json(body): Json<AddSuppressionBody>,
) -> Result<Json<SuppressionResponse>, ApiError> {
    auth.require_permission(Action::Update, ResourceType::Settings)?;
    let address = normalized(&body.email);
    if !svc::looks_like_email(&address) {
        return Err(crate::routers::field_validation_error("email", "invalid email".into()));
    }
    let organization = auth.resolve_organization_id(&state.db).await;
    suppress(&state, &organization, &address, "manual", body.detail).await?;
    let row = suppression_of(&state, &organization, &address)
        .await?
        .ok_or_else(|| ApiError::Internal("suppression entry was not stored".into()))?;
    Ok(Json(row.into()))
}

/// DELETE /email-suppressions/{id}
#[instrument(skip_all)]
#[utoipa::path(delete, path = "/email-suppressions/{id}", operation_id = "email_suppressions_remove", tag = "app-services", params(("id" = String, Path)), responses((status = 204), (status = 404)), security(("sessionCookie" = []), ("bearerAuth" = [])))]
pub async fn remove_suppression(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<StatusCode, ApiError> {
    auth.require_permission(Action::Update, ResourceType::Settings)?;
    let organization = auth.resolve_organization_id(&state.db).await;
    let removed = email_suppression::Entity::delete_many()
        .filter(email_suppression::Column::Id.eq(id))
        .filter(email_suppression::Column::OrganizationId.eq(organization))
        .exec(&state.db)
        .await?;
    if removed.rows_affected == 0 {
        return Err(ApiError::NotFound("suppression entry not found".into()));
    }
    Ok(StatusCode::NO_CONTENT)
}

async fn projects_of_topic(
    state: &AppState,
    topic_arn: &str,
) -> Result<Vec<app_service_settings::Model>, ApiError> {
    Ok(app_service_settings::Entity::find()
        .filter(app_service_settings::Column::SesSnsTopicArn.eq(topic_arn))
        .all(&state.db)
        .await?)
}

/// Receive an SNS delivery. Only messages signed by SNS for a topic that a
/// project names in its email settings are acted on.
#[instrument(skip_all)]
#[utoipa::path(post, path = "/app-services/v1/ses/notifications", operation_id = "app_services_ses_notification", tag = "app-services", request_body = Object, responses((status = 200), (status = 403)))]
pub async fn ses_notification(
    State(state): State<AppState>,
    body: Bytes,
) -> Result<StatusCode, ApiError> {
    let message: SnsMessage = serde_json::from_slice(&body)
        .map_err(|_| ApiError::BadRequest("not an SNS message".into()))?;
    let projects = projects_of_topic(&state, &message.topic_arn).await?;
    if message.topic_arn.is_empty() || projects.is_empty() {
        return Err(ApiError::Forbidden("this SNS topic is not configured".into()));
    }
    sns::verify(&state, &message).await?;
    match message.r#type.as_str() {
        "SubscriptionConfirmation" => sns::confirm(&state, &message).await?,
        "Notification" => record(&state, &projects, &message).await?,
        _ => {}
    }
    Ok(StatusCode::OK)
}

fn addresses(list: Option<&Value>) -> Vec<String> {
    list.and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|r| r.as_str().or_else(|| r.get("emailAddress").and_then(Value::as_str)))
        .map(normalized)
        .collect()
}

async fn record(
    state: &AppState,
    projects: &[app_service_settings::Model],
    delivery: &SnsMessage,
) -> Result<(), ApiError> {
    let Ok(event) = serde_json::from_str::<Value>(&delivery.message) else {
        return Ok(());
    };
    let kind = event
        .get("notificationType")
        .or_else(|| event.get("eventType"))
        .and_then(Value::as_str)
        .unwrap_or_default();
    let Some(sent_id) = event.pointer("/mail/messageId").and_then(Value::as_str) else {
        return Ok(());
    };
    let project_ids = projects.iter().map(|p| p.project_id.clone());
    let Some(sent) = app_email_message::Entity::find()
        .filter(app_email_message::Column::ProviderMessageId.eq(sent_id))
        .filter(app_email_message::Column::ProjectId.is_in(project_ids))
        .one(&state.db)
        .await?
    else {
        return Ok(());
    };
    let Some(project) = projects.iter().find(|p| p.project_id == sent.project_id) else {
        return Ok(());
    };
    let recipient = normalized(&sent.to_email);
    let (event_kind, status, named, reason) = match kind {
        "Bounce" => {
            let permanent =
                event.pointer("/bounce/bounceType").and_then(Value::as_str) == Some("Permanent");
            (
                svc::EmailEventKind::Bounced,
                svc::EmailStatus::Bounced,
                addresses(event.pointer("/bounce/bouncedRecipients")),
                permanent.then_some("bounce"),
            )
        }
        "Complaint" => {
            let retracted =
                event.pointer("/complaint/complaintFeedbackType").and_then(Value::as_str)
                    == Some("not-spam");
            (
                svc::EmailEventKind::Complaint,
                svc::EmailStatus::Bounced,
                addresses(event.pointer("/complaint/complainedRecipients")),
                (!retracted).then_some("complaint"),
            )
        }
        "Delivery" => (
            svc::EmailEventKind::Delivered,
            svc::EmailStatus::Delivered,
            addresses(event.pointer("/delivery/recipients")),
            None,
        ),
        _ => return Ok(()),
    };
    if !named.contains(&recipient) {
        return Ok(());
    }
    let receipt = email_sns_receipt::ActiveModel {
        message_id: Set(delivery.message_id.clone()),
        received_at: Set(OffsetDateTime::now_utc()),
    };
    let fresh = email_sns_receipt::Entity::insert(receipt)
        .on_conflict(
            OnConflict::column(email_sns_receipt::Column::MessageId).do_nothing().to_owned(),
        )
        .do_nothing()
        .exec(&state.db)
        .await?;
    if !matches!(fresh, TryInsertResult::Inserted(_)) {
        return Ok(());
    }
    if let Some(reason) = reason {
        let detail = format!("reported by SES for message {}", sent.id);
        suppress(state, &project.organization_id, &recipient, reason, detail).await?;
    }
    app_email_event::ActiveModel {
        id: Set(Ulid::new().to_string()),
        project_id: Set(sent.project_id.clone()),
        message_id: Set(sent.id.clone()),
        kind: Set(event_kind.as_str().to_owned()),
        meta: Set(json!({"source": "ses", "notification": kind})),
        created_at: Set(OffsetDateTime::now_utc()),
    }
    .insert(&state.db)
    .await?;
    let bounced = sent.status == svc::EmailStatus::Bounced.as_str();
    if !(bounced && status == svc::EmailStatus::Delivered) {
        let mut active = sent.into_active_model();
        active.status = Set(status.as_str().to_owned());
        active.updated_at = Set(OffsetDateTime::now_utc());
        active.update(&state.db).await?;
    }
    Ok(())
}
