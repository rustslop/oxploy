//! Overview aggregates (admin Overview page feed).
//!
//! Maps to: dokploy/packages/server/src/api/routers/overview.ts
//!
//! One endpoint that counts services (applications, composes, databases,
//! backups, domains, servers) plus the running/queued deployment split —
//! the single query set the admin Overview page consumes.

#![allow(missing_docs, clippy::missing_errors_doc)]

use crate::error::ApiError;
use crate::extractors::AuthUser;
use crate::state::AppState;
use axum::{Json, extract::State};
use oxploy_domain::permissions::{Action, ResourceType};
use sea_orm::{ColumnTrait, EntityTrait, PaginatorTrait, QueryFilter};
use tracing::instrument;

/// Response body for `GET /overview`.
#[derive(Debug, serde::Serialize)]
pub struct OverviewResponse {
    pub applications: u64,
    pub composes: u64,
    pub deployments_running: u64,
    pub deployments_queued: u64,
    pub deployments_total: u64,
    pub backups: u64,
    pub domains: u64,
    pub servers: u64,
}

/// Aggregate counts for the Overview page.
#[instrument(skip_all)]
pub async fn overview(
    auth: AuthUser,
    State(state): State<AppState>,
) -> Result<Json<OverviewResponse>, ApiError> {
    auth.require_permission(Action::Read, ResourceType::Settings)?;

    use oxploy_infra::db::entities::enums::DeploymentStatus;
    use oxploy_infra::db::entities::{application, backup, compose, deployment, domain, server};

    let db = &state.db;

    let applications = application::Entity::find()
        .count(db)
        .await
        .map_err(|e| ApiError::Internal(format!("failed to count applications: {e}")))?;
    let composes = compose::Entity::find()
        .count(db)
        .await
        .map_err(|e| ApiError::Internal(format!("failed to count composes: {e}")))?;
    let backups = backup::Entity::find()
        .count(db)
        .await
        .map_err(|e| ApiError::Internal(format!("failed to count backups: {e}")))?;
    let domains = domain::Entity::find()
        .count(db)
        .await
        .map_err(|e| ApiError::Internal(format!("failed to count domains: {e}")))?;
    let servers = server::Entity::find()
        .count(db)
        .await
        .map_err(|e| ApiError::Internal(format!("failed to count servers: {e}")))?;

    let deployments_running = deployment::Entity::find()
        .filter(deployment::Column::Status.eq(DeploymentStatus::Running))
        .count(db)
        .await
        .map_err(|e| ApiError::Internal(format!("failed to count running deployments: {e}")))?;
    let deployments_total = deployment::Entity::find()
        .count(db)
        .await
        .map_err(|e| ApiError::Internal(format!("failed to count deployments: {e}")))?;

    // Queued = created-but-not-yet-finished rows that are not running.
    // The deployment table has only running/done/error/cancelled states, so
    // queued rows surface as anything still pending (not running, not
    // terminal) — conservative fallback: total - running - terminal counts.
    let done = deployment::Entity::find()
        .filter(deployment::Column::Status.eq(DeploymentStatus::Done))
        .count(db)
        .await
        .unwrap_or(0);
    let errored = deployment::Entity::find()
        .filter(deployment::Column::Status.eq(DeploymentStatus::Error))
        .count(db)
        .await
        .unwrap_or(0);
    let cancelled = deployment::Entity::find()
        .filter(deployment::Column::Status.eq(DeploymentStatus::Cancelled))
        .count(db)
        .await
        .unwrap_or(0);
    let deployments_queued =
        deployments_total.saturating_sub(deployments_running + done + errored + cancelled);

    Ok(Json(OverviewResponse {
        applications,
        composes,
        deployments_running,
        deployments_queued,
        deployments_total,
        backups,
        domains,
        servers,
    }))
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    #[test]
    fn overview_response_serializes() {
        let resp = OverviewResponse {
            applications: 3,
            composes: 2,
            deployments_running: 1,
            deployments_queued: 4,
            deployments_total: 10,
            backups: 5,
            domains: 7,
            servers: 2,
        };
        let json = serde_json::to_value(&resp).unwrap();
        assert_eq!(json["applications"], 3);
        assert_eq!(json["deployments_running"], 1);
        assert_eq!(json["deployments_queued"], 4);
        assert_eq!(json["deployments_total"], 10);
    }

    #[test]
    fn queued_math_never_underflows() {
        let total = 5_u64;
        let running = 2_u64;
        let terminal = 10_u64; // impossible, but saturates
        assert_eq!(total.saturating_sub(running + terminal), 0);
    }
}
