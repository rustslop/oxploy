//! Monitoring endpoints.

#![allow(missing_docs, clippy::missing_errors_doc, clippy::cast_precision_loss)]

use axum::{extract::State, Json};
use serde::Serialize;
use crate::error::ApiError;
use crate::extractors::AuthUser;
use crate::state::AppState;
use oxploy_domain::permissions::{Action, ResourceType};

#[derive(Debug, Serialize)]
pub struct HostStatsResponse {
    pub cpu_percent: f64,
    pub memory_percent: f64,
    pub disk_percent: f64,
    pub uptime_seconds: u64,
    pub total_memory_mb: u64,
    pub used_memory_mb: u64,
    pub total_disk_gb: f64,
    pub used_disk_gb: f64,
}

#[derive(Debug, Serialize)]
pub struct ContainerStatsResponse {
    pub container_id: String,
    pub name: String,
    pub cpu_percent: f64,
    pub memory_usage_mb: f64,
}

/// Get host system metrics.
pub async fn host_stats(
    auth: AuthUser,
    State(_state): State<AppState>,
) -> Result<Json<HostStatsResponse>, ApiError> {
    auth.require_permission(Action::Read, ResourceType::Settings)?;
    let metrics = oxploy_monitoring::metrics::collect_host()
        .map_err(|e| ApiError::Internal(e.to_string()))?;

    let mem_pct = if metrics.memory_total_bytes > 0 {
        (metrics.memory_used_bytes as f64 / metrics.memory_total_bytes as f64) * 100.0
    } else {
        0.0
    };
    let disk_pct = if metrics.disk_total_bytes > 0 {
        (metrics.disk_used_bytes as f64 / metrics.disk_total_bytes as f64) * 100.0
    } else {
        0.0
    };

    Ok(Json(HostStatsResponse {
        cpu_percent: metrics.cpu_percent,
        memory_percent: mem_pct,
        disk_percent: disk_pct,
        uptime_seconds: metrics.uptime_secs,
        total_memory_mb: metrics.memory_total_bytes / (1024 * 1024),
        used_memory_mb: metrics.memory_used_bytes / (1024 * 1024),
        total_disk_gb: metrics.disk_total_bytes as f64 / (1024.0 * 1024.0 * 1024.0),
        used_disk_gb: metrics.disk_used_bytes as f64 / (1024.0 * 1024.0 * 1024.0),
    }))
}
