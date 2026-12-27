//! Routers an existing Traefik holds, and importing them (PRX-021).
//!
//! `GET /servers/{id}/proxy/discovery` lists the HTTP routers of a Traefik on
//! a server, read from its API inside the container. The Traefik is named by
//! its container: the one Oxploy made, or one that was already there, on a
//! server whose proxy is `none` or one Oxploy took over.
//!
//! `POST /servers/{id}/proxy/discovery/import` makes each chosen router a
//! domain row of an application or a compose on that server: one row per host
//! the router's rule matches, over HTTPS when it listens on `websecure`, with
//! the path prefix it matches. The row is created as `POST /domains` creates
//! one, so the routes of the application are written again at once.
//!
//! What a router carries that a domain row cannot is not imported: its
//! middlewares, a matcher a row cannot write, or an ACME resolver Oxploy does
//! not define. The listing says of each router whether it can be imported,
//! and why not.

#![allow(missing_docs)]

use std::collections::HashMap;

use axum::{
    Json,
    extract::{Path, Query, State},
};
use oxploy_domain::permissions::{Action, ResourceType};
use oxploy_infra::db::entities::domain;
use oxploy_infra::db::services::core::{find_application_by_id, find_compose_by_id};
use oxploy_jobs::proxy_ops::{self, TraefikRouter};
use oxploy_traefik::TRAEFIK_CONTAINER_NAME;
use oxploy_traefik::rules::route_of_rule;
use sea_orm::{ColumnTrait, EntityTrait, QueryFilter};
use serde::{Deserialize, Serialize};
use tracing::instrument;

use crate::error::ApiError;
use crate::extractors::AuthUser;
use crate::routers::domain::{CreateDomainRequest, DomainResponse, create_domain_row};
use crate::routers::proxy_ops::server_ref;
use crate::state::AppState;

/// The port the Traefik API listens on inside the container Oxploy makes.
const DEFAULT_API_PORT: u16 = 8080;

/// Which Traefik to read: its container on the server, and the port of its
/// API on the container's own loopback.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
#[derive(utoipa::IntoParams, utoipa::ToSchema)]
#[into_params(parameter_in = Query)]
pub struct DiscoveryQuery {
    /// The Traefik container. The one Oxploy makes when not set.
    #[serde(default)]
    pub container: Option<String>,
    /// The port of the Traefik API inside the container.
    #[serde(default)]
    pub port: Option<u16>,
}

impl DiscoveryQuery {
    fn container(&self) -> Result<String, ApiError> {
        let name = self.container.as_deref().unwrap_or(TRAEFIK_CONTAINER_NAME).trim();
        let valid = name
            .chars()
            .enumerate()
            .all(|(i, c)| c.is_ascii_alphanumeric() || (i > 0 && matches!(c, '_' | '.' | '-')));
        if name.is_empty() || !valid {
            return Err(ApiError::BadRequest(format!("'{name}' is not a container name")));
        }
        Ok(name.to_owned())
    }

    fn port(&self) -> u16 {
        self.port.unwrap_or(DEFAULT_API_PORT)
    }
}

/// One router of the Traefik API, with what a domain row would be made of
/// it.
#[derive(Debug, Serialize, utoipa::ToSchema)]
pub struct DiscoveredRouter {
    /// Its name in the dynamic configuration.
    pub name: String,
    /// The provider that defined it.
    pub provider: Option<String>,
    /// The rule a request has to match.
    pub rule: String,
    /// The entrypoints it listens on.
    pub entry_points: Vec<String>,
    /// The service it sends requests to.
    pub service: Option<String>,
    /// The middlewares it goes through. They are not imported.
    pub middlewares: Vec<String>,
    /// `enabled` or `disabled`.
    pub status: String,
    /// The ACME resolver it asks a certificate from, when it names one.
    pub cert_resolver: Option<String>,
    /// The hosts its rule matches, `*.example.com` for a wildcard.
    pub hosts: Vec<String>,
    /// Whether the domain would be served over HTTPS.
    pub https: bool,
    /// The path prefix the domain would answer.
    pub path: Option<String>,
    /// The entrypoint the domain would name, when the router listens on one
    /// that is neither `web` nor `websecure`.
    pub custom_entrypoint: Option<String>,
    /// The certificate type the domain would be stored with.
    pub certificate_type: String,
    /// Whether a domain row can be made from the router.
    pub importable: bool,
    /// Why not, when it cannot.
    pub reason: Option<String>,
    /// The domain rows that have one of its hosts already.
    pub managed_by_domain_ids: Vec<String>,
}

/// What `GET /servers/{id}/proxy/discovery` answers.
#[derive(Debug, Serialize, utoipa::ToSchema)]
pub struct DiscoveryResponse {
    /// The server that was asked; `null` for the local one.
    pub server_id: Option<String>,
    /// The Traefik container that was read.
    pub container: String,
    /// Every HTTP router it holds.
    pub routers: Vec<DiscoveredRouter>,
}

/// What a domain row is made of: read from one router.
struct Read {
    hosts: Vec<String>,
    https: bool,
    path: Option<String>,
    custom_entrypoint: Option<String>,
    certificate_type: &'static str,
}

/// Read the router as the domains it would become. `Err` says why it cannot.
fn read_router(router: &TraefikRouter) -> Result<Read, String> {
    if router.status != "enabled" {
        return Err("it is disabled in Traefik".to_owned());
    }
    let rule = route_of_rule(&router.rule);
    if let Some(reason) = rule.unsupported {
        return Err(reason);
    }
    if router.entry_points.is_empty() {
        return Err(
            "it names no entrypoint, so whether it serves HTTP or HTTPS is not known".to_owned()
        );
    }
    let others: Vec<&str> = router
        .entry_points
        .iter()
        .map(String::as_str)
        .filter(|entry| *entry != "web" && *entry != "websecure")
        .collect();
    let https = router.entry_points.iter().any(|entry| entry == "websecure");
    let custom_entrypoint = match (others.as_slice(), router.entry_points.len()) {
        ([], _) => None,
        ([one], 1) => Some((*one).to_owned()),
        _ => {
            return Err(format!(
                "it listens on several entrypoints ({}) that one domain cannot combine",
                router.entry_points.join(", ")
            ));
        }
    };
    // A router on plain HTTP asks no certificate, whatever it names.
    let certificate_type = match if https { router.cert_resolver.as_deref() } else { None } {
        None => "none",
        Some("letsencrypt") => "letsencrypt",
        Some(other) => {
            return Err(format!(
                "it asks a certificate from the ACME resolver '{other}', which Oxploy does not define"
            ));
        }
    };
    Ok(Read { hosts: rule.hosts, https, path: rule.path, custom_entrypoint, certificate_type })
}

/// The domain rows that already have one of these hosts.
async fn domains_with_hosts(
    db: &sea_orm::DatabaseConnection,
    hosts: &[String],
) -> Result<Vec<domain::Model>, ApiError> {
    if hosts.is_empty() {
        return Ok(Vec::new());
    }
    Ok(domain::Entity::find()
        .filter(domain::Column::Host.is_in(hosts.iter().map(String::as_str)))
        .all(db)
        .await?)
}

/// Describe each router, and say whether it can be imported.
async fn describe(
    db: &sea_orm::DatabaseConnection,
    server_id: Option<&str>,
    container: &str,
    routers: Vec<TraefikRouter>,
) -> Result<DiscoveryResponse, ApiError> {
    let read: Vec<(TraefikRouter, Result<Read, String>)> =
        routers.into_iter().map(|router| (router.clone(), read_router(&router))).collect();
    let mut hosts: Vec<String> = read
        .iter()
        .filter_map(|(_, found)| found.as_ref().ok())
        .flat_map(|f| f.hosts.clone())
        .collect();
    hosts.sort_unstable();
    hosts.dedup();
    let known = domains_with_hosts(db, &hosts).await?;
    Ok(DiscoveryResponse {
        server_id: server_id.map(str::to_owned),
        container: container.to_owned(),
        routers: read
            .into_iter()
            .map(|(router, found)| {
                let read = found.as_ref().ok();
                DiscoveredRouter {
                    managed_by_domain_ids: known
                        .iter()
                        .filter(|row| read.is_some_and(|r| r.hosts.contains(&row.host)))
                        .map(|row| row.domain_id.clone())
                        .collect(),
                    importable: found.is_ok(),
                    reason: found.as_ref().err().cloned(),
                    hosts: read.map_or_else(Vec::new, |r| r.hosts.clone()),
                    https: read.is_some_and(|r| r.https),
                    path: read.and_then(|r| r.path.clone()),
                    custom_entrypoint: read.and_then(|r| r.custom_entrypoint.clone()),
                    certificate_type: read
                        .map_or_else(|| "none".to_owned(), |r| r.certificate_type.to_owned()),
                    name: router.name,
                    provider: router.provider,
                    rule: router.rule,
                    entry_points: router.entry_points,
                    service: router.service,
                    middlewares: router.middlewares,
                    status: router.status,
                    cert_resolver: router.cert_resolver,
                }
            })
            .collect(),
    })
}

async fn list_routers(
    state: &AppState,
    server_id: Option<&str>,
    query: &DiscoveryQuery,
) -> Result<(String, Vec<TraefikRouter>), ApiError> {
    let container = query.container()?;
    let ctx = state.resolve_server(server_id).await?;
    let routers = proxy_ops::discover_routers(&ctx, &container, query.port()).await;
    ctx.close().await;
    let routers = routers.map_err(|e| {
        tracing::warn!(server_id = ?server_id, container = %container, error = %e, "the Traefik API could not be listed");
        ApiError::Upstream(format!(
            "the Traefik API of {container} did not answer: is the container running, and is its API on with api.insecure?"
        ))
    })?;
    Ok((container, routers))
}

/// `GET /servers/{id}/proxy/discovery`: the HTTP routers of a Traefik on a
/// server.
#[instrument(skip_all, fields(server_id = %id))]
#[utoipa::path(
    get,
    path = "/servers/{id}/proxy/discovery",
    operation_id = "proxy_discovery_discover_routers",
    tag = "proxy_discovery",
    params(("id" = String, Path), DiscoveryQuery),
    responses((status = OK, body = DiscoveryResponse)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn discover_routers(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
    Query(query): Query<DiscoveryQuery>,
) -> Result<Json<DiscoveryResponse>, ApiError> {
    auth.require_permission(Action::Read, ResourceType::Server)?;
    crate::tenancy::require_host(&auth, &state.db, Some(&id)).await?;
    let server_id = server_ref(&state, &id).await?;
    let (container, routers) = list_routers(&state, server_id.as_deref(), &query).await?;
    Ok(Json(describe(&state.db, server_id.as_deref(), &container, routers).await?))
}

/// One router to import.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
#[derive(utoipa::ToSchema)]
pub struct ImportRouter {
    /// The router, by its name in the discovery listing.
    pub name: String,
    /// The compose service the domain routes to, for a domain of a compose.
    pub service_name: Option<String>,
}

/// Request body for importing routers.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
#[derive(utoipa::ToSchema)]
pub struct ImportRoutersRequest {
    /// The application the domains belong to.
    pub application_id: Option<String>,
    /// The compose the domains belong to.
    pub compose_id: Option<String>,
    /// The routers to import.
    pub routers: Vec<ImportRouter>,
    /// The Traefik container they were listed from. The one Oxploy makes when
    /// not set.
    #[serde(default)]
    pub container: Option<String>,
    /// The port of the Traefik API inside that container.
    #[serde(default)]
    pub port: Option<u16>,
    /// Must be `true`: the hosts of each router are added to the live routes
    /// of the application at once.
    pub confirm: bool,
}

/// A router whose hosts became domain rows.
#[derive(Debug, Serialize, utoipa::ToSchema)]
pub struct ImportedRouter {
    /// The router.
    pub router: String,
    /// The domain rows it became.
    pub domains: Vec<DomainResponse>,
    /// The middlewares it went through, which stay where they are defined:
    /// they are not imported.
    pub middlewares: Vec<String>,
}

/// A router that was not imported.
#[derive(Debug, Serialize, utoipa::ToSchema)]
pub struct SkippedRouter {
    /// The router.
    pub router: String,
    /// Why it was not imported.
    pub reason: String,
}

/// What `POST /servers/{id}/proxy/discovery/import` answers.
#[derive(Debug, Serialize, utoipa::ToSchema)]
pub struct ImportRoutersResponse {
    /// The routers that became domain rows.
    pub imported: Vec<ImportedRouter>,
    /// The routers that were left alone, each with the reason.
    pub skipped: Vec<SkippedRouter>,
    /// What the import does not do.
    pub note: &'static str,
}

const IMPORT_NOTE: &str = "Each imported router still exists in the Traefik it was read from: remove it there, or it keeps answering the same hosts. The middlewares of a router are not imported: set basic auth and redirects on the application.";

/// Why a domain row was not saved, in words the client may read. An internal
/// error keeps its detail to the log.
fn reason_of(error: &ApiError) -> String {
    match error {
        ApiError::BadRequest(reason)
        | ApiError::Forbidden(reason)
        | ApiError::NotFound(reason)
        | ApiError::Conflict(reason)
        | ApiError::Upstream(reason)
        | ApiError::Unavailable(reason)
        | ApiError::NotImplemented(reason) => reason.clone(),
        ApiError::Validation { fields } => {
            fields.values().flatten().cloned().collect::<Vec<String>>().join(", ")
        }
        _ => "it could not be saved".to_owned(),
    }
}

/// `POST /servers/{id}/proxy/discovery/import`: make each chosen router of a
/// Traefik on a server a domain row of an application or a compose there.
///
/// The routers are read again from the Traefik API, so the listing the admin
/// chose from is not trusted: a router that is gone, that cannot be imported
/// or whose host is a domain already is skipped, with the reason, and the
/// others are imported.
#[instrument(skip_all, fields(server_id = %id))]
#[utoipa::path(
    post,
    path = "/servers/{id}/proxy/discovery/import",
    operation_id = "proxy_discovery_import_routers",
    tag = "proxy_discovery",
    params(("id" = String, Path)),
    request_body = ImportRoutersRequest,
    responses((status = OK, body = ImportRoutersResponse)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn import_routers(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
    Json(body): Json<ImportRoutersRequest>,
) -> Result<Json<ImportRoutersResponse>, ApiError> {
    auth.require_permission(Action::Create, ResourceType::Domain)?;
    if let Some(id) = body.application_id.as_deref() {
        crate::routers::ownership::application(&auth, &state.db, id, Action::Update).await?;
    }
    if let Some(id) = body.compose_id.as_deref() {
        crate::routers::ownership::compose(&auth, &state.db, id, Action::Update).await?;
    }
    if !body.confirm {
        return Err(ApiError::BadRequest(
            "confirm must be true: importing routers adds their hosts to the live routes of the application at once".to_owned(),
        ));
    }
    if body.application_id.is_none() && body.compose_id.is_none() {
        return Err(ApiError::BadRequest("applicationId or composeId is required".to_owned()));
    }
    if body.routers.is_empty() {
        return Err(ApiError::BadRequest(
            "routers is required: name the routers to import".to_owned(),
        ));
    }
    let server_id = server_ref(&state, &id).await?;
    let on_this_server = |owner: Option<&str>, what: &str| -> Result<(), ApiError> {
        if owner == server_id.as_deref() {
            return Ok(());
        }
        Err(ApiError::Validation {
            fields: HashMap::from([(
                what.to_owned(),
                vec![format!(
                    "the {what} is on another server: a route found on this one cannot be attached to it"
                )],
            )]),
        })
    };
    if let Some(application_id) = &body.application_id {
        let app = find_application_by_id(&state.db, application_id)
            .await?
            .ok_or_else(|| ApiError::NotFound(format!("application {application_id} not found")))?;
        on_this_server(app.server_id.as_deref(), "application_id")?;
    }
    if let Some(compose_id) = &body.compose_id {
        let compose = find_compose_by_id(&state.db, compose_id)
            .await?
            .ok_or_else(|| ApiError::NotFound(format!("compose {compose_id} not found")))?;
        on_this_server(compose.server_id.as_deref(), "compose_id")?;
    }

    let query = DiscoveryQuery { container: body.container.clone(), port: body.port };
    let (_, routers) = list_routers(&state, server_id.as_deref(), &query).await?;
    let mut response =
        ImportRoutersResponse { imported: Vec::new(), skipped: Vec::new(), note: IMPORT_NOTE };
    for chosen in &body.routers {
        let skip = |reason: String| SkippedRouter { router: chosen.name.clone(), reason };
        let Some(router) = routers.iter().find(|router| router.name == chosen.name) else {
            response
                .skipped
                .push(skip("there is no router of this name in the Traefik".to_owned()));
            continue;
        };
        let read = match read_router(router) {
            Ok(read) => read,
            Err(reason) => {
                response.skipped.push(skip(reason));
                continue;
            }
        };
        let taken: Vec<String> = domains_with_hosts(&state.db, &read.hosts)
            .await?
            .into_iter()
            .map(|row| row.host)
            .collect();
        if !taken.is_empty() {
            response.skipped.push(skip(format!(
                "{} already a domain of Oxploy ({})",
                if taken.len() == 1 { "its host is" } else { "its hosts are" },
                taken.join(", ")
            )));
            continue;
        }
        let mut domains = Vec::new();
        for host in &read.hosts {
            let request = CreateDomainRequest {
                host: host.clone(),
                https: read.https,
                port: None,
                path: read.path.clone(),
                certificate_type: read.certificate_type.to_owned(),
                certificate_id: None,
                application_id: body.application_id.clone(),
                compose_id: body.compose_id.clone(),
                service_name: chosen.service_name.clone().filter(|s| !s.trim().is_empty()),
                custom_entrypoint: read.custom_entrypoint.clone(),
                internal_path: None,
                strip_path: false,
                middlewares: Vec::new(),
                custom_cert_resolver: None,
                enabled: true,
                preview_deployment_id: None,
                forward_auth_enabled: false,
            };
            match create_domain_row(&state, request).await {
                Ok(domain) => domains.push(domain),
                Err(error) => {
                    // A host of the same router may have been saved already:
                    // it stands, and the answer names both.
                    tracing::warn!(router = %router.name, host = %host, error = ?error, "a discovered router could not be imported");
                    response.skipped.push(SkippedRouter {
                        router: chosen.name.clone(),
                        reason: format!("{host} was not imported: {}", reason_of(&error)),
                    });
                    break;
                }
            }
        }
        if domains.is_empty() {
            continue;
        }
        response.imported.push(ImportedRouter {
            router: router.name.clone(),
            domains,
            middlewares: router.middlewares.clone(),
        });
    }
    tracing::info!(
        imported = response.imported.len(),
        skipped = response.skipped.len(),
        "routers of a Traefik were imported as domains"
    );
    Ok(Json(response))
}
