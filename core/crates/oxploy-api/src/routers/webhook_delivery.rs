//! The webhook delivery history (GIT-019, P10.S05).
//!
//! Every webhook the five public Git webhook routes of the API get is
//! recorded with the host that sent it, the event, the repository, the branch
//! and the commit it named, how Oxploy took it and what came of it. A
//! delivery Oxploy refused because no configured secret signed it is recorded
//! as well, so that a push which deployed nothing can be read about.
//!
//! A receiver is wrapped: [`Incoming::read`] takes from the headers and the
//! body what a row keeps, before anything is verified, and [`record`] writes
//! the row once the receiver has answered, from what it answered. Nothing of
//! the body is kept.
//!
//! The history is kept within a retention limit that is applied when a
//! delivery is recorded: nothing older than [`RETENTION_DAYS`] days stays,
//! and no more than the newest [`RETENTION_ROWS`].

use axum::Json;
use axum::extract::{Query, State};
use axum::http::HeaderMap;
use oxploy_domain::permissions::{Action, ResourceType};
use oxploy_infra::db::entities::enums::{WebhookDeliveryOutcome, WebhookDeliveryStatus};
use oxploy_infra::db::entities::webhook_delivery;
use oxploy_providers::webhook::{self, GitProvider, WebhookEvent};
use sea_orm::{
    ColumnTrait, Condition, DatabaseConnection, EntityTrait, PaginatorTrait, QueryFilter,
    QueryOrder, QuerySelect, TransactionTrait,
};
use serde::{Deserialize, Serialize};
use time::{Duration, OffsetDateTime};
use tracing::{instrument, warn};

use crate::error::ApiError;
use crate::extractors::AuthUser;
use crate::pagination::{PaginatedResponse, PaginationParams};
use crate::routers::git_provider::detail_of;
use crate::routers::manual_webhook::ManualWebhookHost;
use crate::state::AppState;

/// How long a delivery is kept.
const RETENTION_DAYS: i64 = 30;

/// How many deliveries are kept at most: the newest ones.
const RETENTION_ROWS: u64 = 1000;

/// The most of what a payload named that a row keeps, in characters.
const TEXT_MAX_CHARS: usize = 255;

/// The most of what Oxploy said of a delivery that a row keeps.
const MESSAGE_MAX_CHARS: usize = 500;

/// What a webhook names, read before its receiver verifies anything.
pub(crate) struct Incoming {
    /// Whether the receiver could take the delivery at all: it names an event
    /// the host sends, and a body that can be read.
    readable: bool,
    /// The host that sent it.
    provider: &'static str,
    /// The event, as the host named it.
    event: Option<String>,
    /// The repository, as `owner/repository`.
    repository: Option<String>,
    /// The branch pushed to.
    branch: Option<String>,
    /// The commit.
    commit_sha: Option<String>,
    /// The first line of the message of the commit.
    commit_message: Option<String>,
}

impl Incoming {
    /// Read what a webhook of `host` names out of its headers and its body.
    ///
    /// Nothing is verified here and nothing is taken as true: every value
    /// comes from a payload anyone can send, so each is cut short with
    /// [`cut`]. What cannot be read is left out, and `readable` says whether
    /// the receiver can take the delivery at all, read as the receiver reads
    /// it.
    pub(crate) fn read(host: ManualWebhookHost, headers: &HeaderMap, body: &[u8]) -> Self {
        let header = |name: &str| {
            headers.get(name).and_then(|value| value.to_str().ok()).unwrap_or_default()
        };
        let json = serde_json::from_slice::<serde_json::Value>(body).ok();
        let event_of = |event: &str| (!event.is_empty()).then(|| cut(event, 64));
        let mut incoming = Self {
            readable: false,
            provider: host.name(),
            event: None,
            repository: None,
            branch: None,
            commit_sha: None,
            commit_message: None,
        };
        match host {
            ManualWebhookHost::Github => {
                let from_header = header("x-github-event");
                let Some(value) = json else {
                    incoming.event = event_of(from_header);
                    return incoming;
                };
                // As the receiver reads it: the body is an `{event, payload}`
                // envelope, or the payload itself with the header naming the
                // event.
                let envelope = matches!(
                    (value.get("event"), value.get("payload")),
                    (Some(event), Some(_)) if event.is_string()
                );
                let named = if envelope {
                    value.get("event").and_then(|event| event.as_str())
                } else {
                    None
                };
                incoming.event = event_of(from_header).or_else(|| named.map(str::to_owned));
                let Some(event) = incoming.event.as_deref() else {
                    return incoming;
                };
                incoming.readable = true;
                let payload =
                    if envelope { value.get("payload").unwrap_or(&value) } else { &value };
                let pull_request = event == "pull_request";
                github_like(&mut incoming, payload, pull_request);
            }
            ManualWebhookHost::Gitlab | ManualWebhookHost::Gitea | ManualWebhookHost::Bitbucket => {
                let (name, provider) = match host {
                    ManualWebhookHost::Gitlab => ("x-gitlab-event", GitProvider::Gitlab),
                    ManualWebhookHost::Gitea => ("x-gitea-event", GitProvider::Gitea),
                    _ => ("x-event-key", GitProvider::Bitbucket),
                };
                let mut event = header(name);
                // Gitea writes its event under the name of Gogs on older hosts.
                if event.is_empty() && host == ManualWebhookHost::Gitea {
                    event = header("x-gogs-event");
                }
                incoming.event = event_of(event);
                // GitLab and Gitea answer a ping before they read the body.
                if matches!(host, ManualWebhookHost::Gitlab | ManualWebhookHost::Gitea)
                    && (event.eq_ignore_ascii_case("ping")
                        || event.eq_ignore_ascii_case("ping hook"))
                {
                    incoming.readable = true;
                    return incoming;
                }
                let Ok(parsed) = parse_webhook_event(provider, headers, body) else {
                    return incoming;
                };
                incoming.readable = true;
                incoming.repository = kept(parsed.repository.as_str());
                incoming.branch = parsed.r#ref.as_deref().map(branch_of).filter(|b| !b.is_empty());
                incoming.commit_sha = parsed.commit_sha.as_deref().and_then(kept);
                incoming.commit_message =
                    kept(&webhook::push_commit_message(provider, &parsed.raw_body));
            }
            ManualWebhookHost::Azure => {
                let Some(value) = json else { return incoming };
                let named = value["eventType"].as_str().unwrap_or_default();
                incoming.event = event_of(named);
                incoming.readable = !named.is_empty();
                if let Some(push) = oxploy_providers::azure::parse_push(&value) {
                    incoming.repository = kept(&format!("{}/{}", push.project, push.repository));
                    if let Some(update) = push.updates.first() {
                        incoming.branch = kept(&update.branch);
                        incoming.commit_sha = kept(&update.new_commit);
                        incoming.commit_message = kept(&update.message);
                    }
                }
            }
            ManualWebhookHost::SoftServe => {
                let event = header("x-softserve-event");
                incoming.event = event_of(event);
                // The receiver answers any other event before it reads the body.
                if !event.eq_ignore_ascii_case("push") {
                    incoming.readable = true;
                    return incoming;
                }
                let Some(value) = json else { return incoming };
                incoming.readable = true;
                github_like(&mut incoming, &value, false);
                // What the receiver judges the push by is the message of its
                // first commit.
                let names = headers
                    .iter()
                    .filter_map(|(name, value)| {
                        Some((name.as_str().to_owned(), value.to_str().ok()?.to_owned()))
                    })
                    .collect::<std::collections::HashMap<String, String>>();
                if let Some(parsed) =
                    oxploy_providers::soft_serve::parse_soft_serve_headers(&names, &value)
                {
                    incoming.commit_message = kept(&parsed.commit_message);
                }
            }
        }
        incoming
    }
}

/// The host's own reading of a webhook body, with no secret checked: what
/// the receiver reads after a ping.
fn parse_webhook_event(
    provider: GitProvider,
    headers: &HeaderMap,
    body: &[u8],
) -> Result<WebhookEvent, oxploy_providers::ProviderError> {
    match provider {
        GitProvider::Gitlab => {
            oxploy_providers::GitLabClient::parse_webhook_payload(headers, body, None)
        }
        GitProvider::Gitea => {
            oxploy_providers::GiteaClient::parse_webhook_payload(headers, body, None)
        }
        _ => oxploy_providers::BitbucketClient::parse_webhook_payload(headers, body, None),
    }
}

/// Read what a body shaped like a GitHub push names, as GitHub and Soft
/// Serve send it. A pull request names its branch and commit under
/// `pull_request.head`, and `pull_request` says whether it is one.
fn github_like(incoming: &mut Incoming, payload: &serde_json::Value, pull_request: bool) {
    let text = |keys: &[&str]| {
        keys.iter().try_fold(payload, |value, key| value.get(key)).and_then(|value| value.as_str())
    };
    incoming.repository =
        text(&["repository", "full_name"]).or_else(|| text(&["repository", "name"])).and_then(kept);
    let branch = if pull_request {
        text(&["pull_request", "head", "ref"])
    } else {
        payload.get("ref").and_then(|value| value.as_str())
    };
    incoming.branch = branch.map(branch_of).filter(|branch| !branch.is_empty());
    incoming.commit_sha = if pull_request {
        text(&["pull_request", "head", "sha"])
    } else {
        payload.get("after").and_then(|value| value.as_str())
    }
    .and_then(kept);
    let message = webhook::push_commit_message(GitProvider::Github, payload);
    incoming.commit_message = kept(&message);
}

/// The branch a ref names: `refs/heads/main` is `main`, and a bare name is
/// itself.
fn branch_of(r#ref: &str) -> String {
    cut(r#ref.strip_prefix("refs/heads/").unwrap_or(r#ref), TEXT_MAX_CHARS)
}

/// A value of a payload as a row keeps it: empty for one that is empty or
/// made of control characters alone.
fn kept(value: &str) -> Option<String> {
    let kept = cut(value, TEXT_MAX_CHARS);
    (!kept.is_empty()).then_some(kept)
}

/// A value of an untrusted payload, cut to `max` characters with its control
/// characters dropped; for a message, its first line.
fn cut(value: &str, max: usize) -> String {
    value
        .split('\n')
        .next()
        .unwrap_or_default()
        .chars()
        .filter(|c| !c.is_control())
        .take(max)
        .collect()
}

/// How Oxploy took a delivery and what it did, read from what its receiver
/// answered.
struct Verdict {
    status: WebhookDeliveryStatus,
    status_code: i32,
    outcome: WebhookDeliveryOutcome,
    deployed: i32,
    message: Option<String>,
}

impl Verdict {
    /// The verdict on a delivery from the answer of its receiver. `readable`
    /// is [`Incoming::readable`].
    fn of(readable: bool, answer: &Result<Json<serde_json::Value>, ApiError>) -> Self {
        match answer {
            Ok(Json(value)) => {
                let count = value.get("count").and_then(|count| count.as_u64()).unwrap_or_default();
                Self {
                    status: WebhookDeliveryStatus::Success,
                    status_code: 200,
                    outcome: match value.get("status").and_then(|status| status.as_str()) {
                        Some("triggered") if count > 0 => WebhookDeliveryOutcome::Triggered,
                        Some("skipped") => WebhookDeliveryOutcome::Skipped,
                        Some("closed") => WebhookDeliveryOutcome::Closed,
                        Some("ok") => WebhookDeliveryOutcome::Pong,
                        _ => WebhookDeliveryOutcome::Ignored,
                    },
                    deployed: i32::try_from(count).unwrap_or(i32::MAX),
                    message: value
                        .get("message")
                        .and_then(|message| message.as_str())
                        .map(|message| cut(message, MESSAGE_MAX_CHARS))
                        .filter(|message| !message.is_empty()),
                }
            }
            Err(error) => Self {
                status_code: i32::from(status_of(error)),
                // A body the receiver could not read is what it refused.
                status: if readable {
                    match error {
                        // Refused because no configured secret signed it.
                        ApiError::Unauthorized
                        | ApiError::Unavailable(_)
                        | ApiError::BadRequest(_) => WebhookDeliveryStatus::Rejected,
                        _ => WebhookDeliveryStatus::Failed,
                    }
                } else {
                    WebhookDeliveryStatus::Invalid
                },
                outcome: WebhookDeliveryOutcome::None,
                deployed: 0,
                message: Some(match error {
                    // An internal detail reaches no client, and so no row.
                    ApiError::Internal(_) => {
                        "Oxploy failed while carrying the delivery out".to_owned()
                    }
                    error => cut(&detail_of(error), MESSAGE_MAX_CHARS),
                }),
            },
        }
    }
}

/// The status an [`ApiError`] answers with.
fn status_of(error: &ApiError) -> u16 {
    match error {
        ApiError::BadRequest(_) => 400,
        ApiError::Unauthorized => 401,
        ApiError::Forbidden(_) => 403,
        ApiError::NotFound(_) => 404,
        ApiError::Conflict(_) => 409,
        ApiError::PayloadTooLarge(_) => 413,
        ApiError::Validation { .. } => 422,
        ApiError::RateLimited | ApiError::TooManyRequests(_) => 429,
        ApiError::Internal(_) => 500,
        ApiError::Upstream(_) => 502,
        ApiError::Unavailable(_) => 503,
        ApiError::NotImplemented(_) => 501,
    }
}

/// Record a webhook delivery with what its receiver answered (GIT-019).
///
/// `incoming` is what [`Incoming::read`] took from it and `answer` what the
/// receiver answered, kept as it is. A row that cannot be written changes
/// nothing of the answer: it is logged and the delivery goes on.
pub(crate) async fn record(
    state: &AppState,
    incoming: Incoming,
    answer: &Result<Json<serde_json::Value>, ApiError>,
) {
    let verdict = Verdict::of(incoming.readable, answer);
    let row = webhook_delivery::ActiveModel {
        id: sea_orm::Set(oxploy_infra::db::services::core::generate_id()),
        provider: sea_orm::Set(incoming.provider.to_owned()),
        event: sea_orm::Set(incoming.event.unwrap_or_default()),
        repository: sea_orm::Set(incoming.repository),
        branch: sea_orm::Set(incoming.branch),
        commit_sha: sea_orm::Set(incoming.commit_sha),
        commit_message: sea_orm::Set(incoming.commit_message),
        status: sea_orm::Set(verdict.status),
        status_code: sea_orm::Set(verdict.status_code),
        outcome: sea_orm::Set(verdict.outcome),
        deployed: sea_orm::Set(verdict.deployed),
        message: sea_orm::Set(verdict.message),
        delivered_at: sea_orm::Set(OffsetDateTime::now_utc()),
    };
    if let Err(error) = keep_within_retention(&state.db, row).await {
        warn!(error = %error, "a webhook delivery was not recorded");
    }
}

/// Write `delivery`, then take away what the retention limit does not keep:
/// what is older than [`RETENTION_DAYS`], and all but the newest
/// [`RETENTION_ROWS`]. Both are written in one transaction, so a history is
/// never left with nothing in it.
async fn keep_within_retention(
    db: &DatabaseConnection,
    delivery: webhook_delivery::ActiveModel,
) -> Result<(), sea_orm::DbErr> {
    use sea_orm::ActiveModelTrait;

    let tx = db.begin().await?;
    delivery.insert(&tx).await?;

    let older_than = OffsetDateTime::now_utc() - Duration::days(RETENTION_DAYS);
    let mut past_limit = Condition::any().add(webhook_delivery::Column::DeliveredAt.lt(older_than));
    // The first delivery past the limit: it and every one older than it go.
    let first_past = webhook_delivery::Entity::find()
        .order_by_desc(webhook_delivery::Column::DeliveredAt)
        .order_by_desc(webhook_delivery::Column::Id)
        .offset(RETENTION_ROWS)
        .one(&tx)
        .await?;
    if let Some(first_past) = first_past {
        past_limit = past_limit.add(
            Condition::all()
                .add(webhook_delivery::Column::DeliveredAt.lte(first_past.delivered_at))
                .add(webhook_delivery::Column::Id.lte(first_past.id)),
        );
    }
    webhook_delivery::Entity::delete_many().filter(past_limit).exec(&tx).await?;
    tx.commit().await
}

/// The filters of `GET /webhook-deliveries`, all optional.
#[derive(Debug, Default, Deserialize, utoipa::IntoParams)]
#[into_params(parameter_in = Query)]
pub struct ListWebhookDeliveriesParams {
    /// Only the deliveries of one host: `github`, `gitlab`, `gitea`,
    /// `bitbucket` or `soft-serve`.
    pub provider: Option<String>,
    /// Only the deliveries taken one way: `success`, `rejected`, `invalid` or
    /// `failed`.
    #[param(value_type = Option<String>)]
    pub status: Option<WebhookDeliveryStatus>,
    /// Only the deliveries that came to one thing: `triggered`, `skipped`,
    /// `ignored`, `closed` or `pong`.
    #[param(value_type = Option<String>)]
    pub outcome: Option<WebhookDeliveryOutcome>,
    /// Only the deliveries that name one repository, as `owner/repository`.
    pub repository: Option<String>,
}

/// One delivery as `GET /webhook-deliveries` answers it.
#[derive(Debug, Serialize)]
pub struct WebhookDeliveryResponse {
    /// The delivery.
    pub id: String,
    /// The host that sent it.
    pub provider: String,
    /// The event, as the host named it.
    pub event: String,
    /// The repository, where the delivery named one.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub repository: Option<String>,
    /// The branch pushed to, where the delivery named one.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub branch: Option<String>,
    /// The commit, where the delivery named one.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub commit_sha: Option<String>,
    /// The first line of the message of the commit.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub commit_message: Option<String>,
    /// How Oxploy took it: `success`, `rejected`, `invalid` or `failed`.
    pub status: WebhookDeliveryStatus,
    /// The status Oxploy answered.
    pub status_code: i32,
    /// What it did: `triggered`, `skipped`, `ignored`, `closed`, `pong`, or
    /// `none` for one that was not carried out.
    pub outcome: WebhookDeliveryOutcome,
    /// How many deploys or previews it queued.
    pub deployed: i32,
    /// What Oxploy said of it.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub message: Option<String>,
    /// When it was recorded, as RFC 3339.
    pub delivered_at: String,
}

impl From<webhook_delivery::Model> for WebhookDeliveryResponse {
    fn from(row: webhook_delivery::Model) -> Self {
        Self {
            id: row.id,
            provider: row.provider,
            event: row.event,
            repository: row.repository,
            branch: row.branch,
            commit_sha: row.commit_sha,
            commit_message: row.commit_message,
            status: row.status,
            status_code: row.status_code,
            outcome: row.outcome,
            deployed: row.deployed,
            message: row.message,
            delivered_at: row
                .delivered_at
                .format(&time::format_description::well_known::Rfc3339)
                .unwrap_or_default(),
        }
    }
}

/// `GET /webhook-deliveries`: the webhook delivery history (GIT-019), the
/// newest first.
///
/// Every host's deliveries are in it, the ones Oxploy refused as well as the
/// ones it carried out. Each may be narrowed to one host, one status, one
/// outcome or one repository. Who may read a git provider may read what its
/// webhooks delivered.
#[instrument(skip_all)]
#[utoipa::path(
    get,
    path = "/webhook-deliveries",
    operation_id = "webhook_delivery_list_webhook_deliveries",
    tag = "webhook_delivery",
    params(PaginationParams, ListWebhookDeliveriesParams),
    responses((status = OK, body = Object)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn list_webhook_deliveries(
    auth: AuthUser,
    Query(params): Query<PaginationParams>,
    Query(filters): Query<ListWebhookDeliveriesParams>,
    State(state): State<AppState>,
) -> Result<Json<PaginatedResponse<WebhookDeliveryResponse>>, ApiError> {
    auth.require_permission(Action::Read, ResourceType::GitProvider)?;
    crate::tenancy::require_operator(&auth, &state.db).await?;
    let mut condition = Condition::all();
    if let Some(provider) = filters.provider.as_deref().filter(|p| !p.is_empty()) {
        condition = condition.add(webhook_delivery::Column::Provider.eq(provider));
    }
    if let Some(status) = filters.status {
        condition = condition.add(webhook_delivery::Column::Status.eq(status));
    }
    if let Some(outcome) = filters.outcome {
        condition = condition.add(webhook_delivery::Column::Outcome.eq(outcome));
    }
    if let Some(repository) = filters.repository.as_deref().filter(|r| !r.is_empty()) {
        condition = condition.add(webhook_delivery::Column::Repository.eq(repository));
    }
    let find = webhook_delivery::Entity::find().filter(condition);
    let total = find.clone().count(&state.db).await?;
    let rows = find
        .order_by_desc(webhook_delivery::Column::DeliveredAt)
        .order_by_desc(webhook_delivery::Column::Id)
        .offset(params.offset())
        .limit(params.limit())
        .all(&state.db)
        .await?;
    Ok(Json(PaginatedResponse::new(
        rows.into_iter().map(WebhookDeliveryResponse::from).collect(),
        &params,
        usize::try_from(total).unwrap_or(usize::MAX),
    )))
}
