//! Traffic analytics (OBS-019; P12.S06): the access log of the proxy of a
//! server, counted per resource.
//!
//! A server is turned on with `PUT /servers/{id}/traffic`, which makes its
//! proxy write an access log and reads the new configuration again: Traefik
//! from a restart, Caddy from a reload, its sites being written again
//! (OBS-025); the panel reads that log every minute and keeps hourly rows,
//! added up into daily rows ([`oxploy_jobs::traffic`]). An application and a
//! compose answer what was counted of them.
//!
//! How a client address is kept is the server's `ip_mode`: `hashed`, a hash
//! keyed with the data key of the panel, unless the admin asks for `full` or
//! `off`. Which address a visitor is, is the server's `trusted_proxies`
//! (OBS-027): where the peer of a request is one of them, the visitor is the
//! address its `X-Forwarded-For` names, and from any other peer that header
//! is ignored. The country of an address needs the MaxMind database the user
//! puts under `{data_dir}/geoip`; the status says whether there is one.

use axum::Json;
use axum::extract::{Path, Query, State};
use chrono::{DateTime, TimeDelta, Utc};
use oxploy_domain::permissions::{Action, ResourceType};
use oxploy_infra::db::entities::server_traffic;
use oxploy_infra::db::services::core::{find_application_by_id, find_compose_by_id};
use oxploy_jobs::traffic::{
    AccessLogChange, LOCAL_SERVER, Target, TrustedProxiesChange, TrustedProxiesWritten,
    WrittenProxies, access_log_path_of, geoip_dir, log_size, reload_proxy, restore_caddyfile,
    set_access_log, set_site_logs, set_trusted_proxies, trusted_proxies_of,
};
use oxploy_monitoring::traffic::{
    Counters, DAILY_RETENTION_DAYS, Dimension, Grain, HOURLY_RETENTION_DAYS, IpMode, RollupRow,
    Summary, TrustedProxy, database_in, summarize,
};
use oxploy_proxy::ProxyType;
use sea_orm::{ActiveModelTrait, ColumnTrait, EntityTrait, NotSet, QueryFilter, Set};
use serde::{Deserialize, Serialize};
use tracing::instrument;

use crate::error::ApiError;
use crate::extractors::AuthUser;
use crate::routers::field_validation_error;
use crate::routers::proxy_ops::server_ref;
use crate::routers::proxy_sync;
use crate::state::AppState;

/// How many values each list of a resource's traffic answers, where none is
/// asked.
const DEFAULT_LIMIT: usize = 20;

/// The most a list answers.
const MAX_LIMIT: usize = 100;

/// How far back a range goes, where none is asked.
const DEFAULT_HOURLY_RANGE: TimeDelta = TimeDelta::hours(24);
/// How far back a daily range goes, where none is asked.
const DEFAULT_DAILY_RANGE: TimeDelta = TimeDelta::days(30);

/// The most trusted proxies a server names.
const MAX_TRUSTED_PROXIES: usize = 512;

/// How long rows are kept.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, utoipa::ToSchema)]
pub struct Retention {
    /// Days an hourly row is kept.
    pub hourly_days: i64,
    /// Days a daily row is kept.
    pub daily_days: i64,
}

/// Whether the country of an address can be looked up.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, utoipa::ToSchema)]
pub struct GeoIpStatus {
    /// Whether a database that reads is under the directory.
    pub available: bool,
    /// The file that is read, where there is one.
    pub file: Option<String>,
    /// Where the user puts the database, on the host of the panel: the
    /// GeoLite2 database of MaxMind, which Oxploy ships none of.
    pub directory: String,
}

/// The traffic analytics of a server.
#[derive(Debug, Serialize, utoipa::ToSchema)]
pub struct ServerTrafficResponse {
    /// The server; `None` for the host the panel runs on.
    pub server_id: Option<String>,
    /// Whether the access log of its proxy is counted.
    pub enabled: bool,
    /// How a client address is kept.
    pub ip_mode: IpMode,
    /// The proxies whose `X-Forwarded-For` is believed: where the peer of a
    /// request is one of them, the visitor is the address that was
    /// forwarded. Each is an address or a network in the form
    /// `address/prefix`; empty where the peer always is the visitor.
    pub trusted_proxies: Vec<String>,
    /// The proxy the server routes through, which writes the access log.
    pub proxy_type: ProxyType,
    /// Where the access log is on the server.
    pub access_log: String,
    /// Whether the `accessLog` block in the `traefik.yml` of the server is
    /// one Oxploy wrote, which turning analytics off takes out again.
    ///
    /// A switch away from Traefik takes it out too where the switch of the
    /// request log is off. The `log` directive of each site of Caddy is
    /// Oxploy's, and this says nothing of it: on a server that routes through
    /// Caddy it keeps what was saved for its `traefik.yml` (OBS-033).
    pub access_log_added_by_oxploy: bool,
    /// How many bytes of the access log the panel has read and kept.
    pub log_offset: i64,
    /// When rows of the server were last written.
    #[schema(value_type = Option<String>)]
    pub collected_at: Option<DateTime<Utc>>,
    /// Whether countries are looked up.
    pub geoip: GeoIpStatus,
    /// How long rows are kept.
    pub retention: Retention,
    /// Whether the proxy was started again to read its configuration;
    /// `None` when it was not asked to.
    pub proxy_restarted: Option<bool>,
    /// What did not go as asked.
    pub warning: Option<String>,
    /// What a request did.
    pub message: Option<String>,
}

/// The body of `PUT /servers/{id}/traffic`. A field left out keeps what is
/// saved.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
#[derive(utoipa::ToSchema)]
pub struct UpdateTrafficRequest {
    /// Whether to count the access log of the proxy.
    pub enabled: Option<bool>,
    /// How to keep a client address: `hashed`, `full` or `off`.
    pub ip_mode: Option<String>,
    /// The proxies whose `X-Forwarded-For` is believed (OBS-027): each an
    /// address, or a network in the form `address/prefix`, as `10.0.0.1` or
    /// `10.0.0.0/8`. An empty list trusts none, so the peer is the visitor.
    /// Written into Traefik's `forwardedHeaders.trustedIPs`, which starts
    /// again to read it, or into the `servers` block of Caddy's Caddyfile,
    /// which is read again from a reload (OBS-031). A switch of proxy writes
    /// them into the configuration of the new proxy before its container
    /// starts (OBS-035).
    pub trusted_proxies: Option<Vec<String>>,
}

/// The query of a resource's traffic.
#[derive(Debug, Default, Deserialize)]
#[serde(deny_unknown_fields)]
#[derive(utoipa::IntoParams, utoipa::ToSchema)]
#[into_params(parameter_in = Query)]
pub struct TrafficQuery {
    /// `hourly` (the default) or `daily`.
    pub grain: Option<String>,
    /// Where the range starts, RFC 3339; a day back by default.
    pub from: Option<String>,
    /// Where the range ends, RFC 3339, not in it; now by default.
    pub to: Option<String>,
    /// How many values each list answers, 20 at most by default and 100 at
    /// most.
    pub limit: Option<usize>,
}

/// What was counted of a resource.
#[derive(Debug, Serialize, utoipa::ToSchema)]
pub struct ResourceTrafficResponse {
    /// `application` or `compose`.
    pub resource_type: &'static str,
    /// The resource.
    pub resource_id: String,
    /// The server its rows are read for; `None` for the host the panel runs
    /// on.
    pub server_id: Option<String>,
    /// Whether analytics are on for that server: nothing is counted while
    /// they are not.
    pub analytics_enabled: bool,
    /// How a client address is kept, as the lists of visitors show it.
    pub ip_mode: IpMode,
    /// The width of a bucket.
    pub grain: Grain,
    /// Where the range starts.
    #[schema(value_type = String)]
    pub from: DateTime<Utc>,
    /// Where the range ends, not in it.
    #[schema(value_type = String)]
    pub to: DateTime<Utc>,
    /// How long rows are kept.
    pub retention: Retention,
    /// What the rows say.
    #[serde(flatten)]
    pub summary: Summary,
}

/// The settings saved for a server; `None` where none are.
async fn saved_of(
    state: &AppState,
    server_id: Option<&str>,
) -> Result<Option<server_traffic::Model>, ApiError> {
    let key = server_id.map_or(LOCAL_SERVER, |id| id);
    Ok(server_traffic::Entity::find_by_id(key.to_owned()).one(&state.db).await?)
}

/// A chrono instant as the database keeps time.
fn time_of(at: DateTime<Utc>) -> time::OffsetDateTime {
    let nanos =
        i128::from(at.timestamp()) * 1_000_000_000 + i128::from(at.timestamp_subsec_nanos());
    time::OffsetDateTime::from_unix_timestamp_nanos(nanos)
        .unwrap_or(time::OffsetDateTime::UNIX_EPOCH)
}

/// An instant of the database as chrono keeps time.
fn chrono_of(at: time::OffsetDateTime) -> DateTime<Utc> {
    DateTime::<Utc>::from_timestamp(at.unix_timestamp(), at.nanosecond()).unwrap_or_default()
}

/// The row as the database keeps it, as a [`RollupRow`].
fn row_of(model: &oxploy_infra::db::entities::traffic_rollup::Model) -> RollupRow {
    RollupRow {
        bucket: chrono_of(model.bucket),
        dimension: Dimension::parse(&model.dimension).unwrap_or(Dimension::Total),
        value: model.value.clone(),
        counters: Counters {
            requests: model.requests,
            bytes_in: model.bytes_in,
            bytes_out: model.bytes_out,
            s2xx: model.s2xx,
            s3xx: model.s3xx,
            s4xx: model.s4xx,
            s5xx: model.s5xx,
            duration_ms_sum: model.duration_ms_sum,
        },
    }
}

/// The GeoIP database the panel would read, from its own data dir.
fn geoip_status(state: &AppState) -> GeoIpStatus {
    let dir = geoip_dir(&state.config.data_dir);
    GeoIpStatus {
        available: database_in(&dir).is_some_and(|path| path.is_file()),
        file: database_in(&dir).map(|path| path.display().to_string()),
        directory: dir.display().to_string(),
    }
}

/// The answer for a server from its saved settings.
fn response_for(
    state: &AppState,
    server_id: Option<&str>,
    proxy_type: ProxyType,
    saved: Option<&server_traffic::Model>,
) -> ServerTrafficResponse {
    ServerTrafficResponse {
        server_id: server_id.map(str::to_owned),
        enabled: saved.is_some_and(|saved| saved.enabled),
        ip_mode: saved.map_or_else(IpMode::default, |saved| {
            IpMode::parse(&saved.ip_mode).unwrap_or_default()
        }),
        trusted_proxies: saved
            .map_or_default(trusted_proxies_of)
            .iter()
            .map(ToString::to_string)
            .collect(),
        proxy_type,
        access_log: access_log_path_of(proxy_type, &state.config.data_dir).display().to_string(),
        access_log_added_by_oxploy: saved.is_some_and(|saved| saved.access_log_added),
        log_offset: saved.map_or(0, |saved| saved.log_offset),
        collected_at: saved.and_then(|saved| saved.collected_at).map(chrono_of),
        geoip: geoip_status(state),
        retention: Retention {
            hourly_days: HOURLY_RETENTION_DAYS,
            daily_days: DAILY_RETENTION_DAYS,
        },
        proxy_restarted: None,
        warning: None,
        message: None,
    }
}

/// Add `text` to what did not go as asked.
fn warn(warning: &mut Option<String>, text: String) {
    *warning = Some(match warning.take() {
        Some(kept) => format!("{kept}; {text}"),
        None => text,
    });
}

/// The proxies the request names, as they are matched; each has to be an
/// address, or a network in the form `address/prefix`.
fn named_proxies(names: &[String]) -> Result<Vec<TrustedProxy>, ApiError> {
    if names.len() > MAX_TRUSTED_PROXIES {
        return Err(field_validation_error(
            "trusted_proxies",
            format!("at most {MAX_TRUSTED_PROXIES} proxies, {} named", names.len()),
        ));
    }
    names
        .iter()
        .map(|name| {
            TrustedProxy::parse(name).ok_or_else(|| {
                field_validation_error(
                    "trusted_proxies",
                    format!("'{name}' is not an address or a network in the form address/prefix, as 10.0.0.1 or 10.0.0.0/8"),
                )
            })
        })
        .collect()
}

/// `GET /servers/{id}/traffic`: whether the access log of the proxy is
/// counted, how an address is kept, how far the log was read, and whether
/// countries are looked up.
#[instrument(skip_all, fields(server_id = %id))]
#[utoipa::path(
    get,
    path = "/servers/{id}/traffic",
    operation_id = "traffic_server_status",
    tag = "traffic",
    params(("id" = String, Path)),
    responses((status = OK, body = ServerTrafficResponse)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn server_status(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<ServerTrafficResponse>, ApiError> {
    auth.require_permission(Action::Read, ResourceType::Server)?;
    let server_id = server_ref(&state, &id).await?;
    let proxy_type = proxy_sync::server_proxy_type(&state.db, server_id.as_deref()).await?;
    let saved = saved_of(&state, server_id.as_deref()).await?;
    Ok(Json(response_for(&state, server_id.as_deref(), proxy_type, saved.as_ref())))
}

/// `PUT /servers/{id}/traffic`: turn analytics on or off, say how to keep a
/// client address, and name the proxies whose `X-Forwarded-For` is believed
/// (OBS-027).
///
/// Turning analytics on makes the proxy write an access log, and makes it
/// read its configuration again to start so; the log is counted from where
/// it is then. Turning them off takes the log out of the configuration where
/// Oxploy put it in, and has that read again; where the server cannot be
/// reached for that, analytics are off all the same and `warning` says so.
/// On a server that routes through Caddy only its sites are written again:
/// `access_log_added` keeps saying what is in its `traefik.yml` (OBS-033).
/// One that routes through `none` has no configuration of Oxploy's: turning
/// analytics off there reaches it for nothing, writes nothing and starts no
/// proxy again, and the rest of the request is saved as asked (OBS-038).
/// Either forgets the logs a switch of proxy left behind (OBS-032), since
/// nothing of before is counted from then on.
///
/// `trusted_proxies` is written into `forwardedHeaders.trustedIPs` of every
/// entry point of Traefik's `traefik.yml`, and Traefik is started again to
/// read it; on a server that routes through Caddy it is written into the
/// `servers` block of its Caddyfile, which is read again from a reload, and
/// where Caddy does not take it, the Caddyfile is written back as it was
/// (OBS-031). Where the server cannot be reached, a list that is not empty is
/// not saved, as the log is not turned on; an emptied one is, and the header
/// is ignored from then on.
///
/// Which proxies Oxploy wrote into the configuration of each proxy is kept in
/// `server_traffic.trusted_proxies_written` (OBS-039): here the list the proxy
/// the server routes through was told, or nothing where it was emptied, so
/// that a switch back to that proxy, where the server names none by then,
/// takes out what it was told. Where the server cannot be reached, what it
/// was told is kept, since it still names it.
///
/// An emptied list that equals what is saved is written all the same where
/// what is kept says the configuration of the proxy the server routes through
/// names a list (OBS-040): sent again after the server could not be reached,
/// the `PUT` has the proxy told as the first meant to, and answers no warning
/// where that came to be.
///
/// Where the access log and the trusted proxies both change, the proxy reads
/// its configuration again after each, and `proxy_restarted` says what came of
/// the last, the one after the proxies were written. A failed start of Traefik
/// is a `warning`, which stands only where no later start succeeds, since a
/// successful one has Traefik read all that was written by then (OBS-036,
/// OBS-042).
/// After an emptied list was taken out of `traefik.yml`, that `warning` says
/// that Traefik keeps taking `X-Forwarded-For` from those named before until
/// it starts again; after a list that is not empty, that it takes them from it
/// when it next starts (OBS-041).
#[instrument(skip_all, fields(server_id = %id))]
#[utoipa::path(
    put,
    path = "/servers/{id}/traffic",
    operation_id = "traffic_update_server",
    tag = "traffic",
    params(("id" = String, Path)),
    request_body = UpdateTrafficRequest,
    responses((status = OK, body = ServerTrafficResponse)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn update_server(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
    Json(body): Json<UpdateTrafficRequest>,
) -> Result<Json<ServerTrafficResponse>, ApiError> {
    auth.require_permission(Action::Update, ResourceType::Server)?;
    let server_id = server_ref(&state, &id).await?;
    let proxy_type = proxy_sync::server_proxy_type(&state.db, server_id.as_deref()).await?;
    let saved = saved_of(&state, server_id.as_deref()).await?;
    let enabled = body.enabled.unwrap_or_else(|| saved.as_ref().is_some_and(|saved| saved.enabled));
    let ip_mode = match body.ip_mode.as_deref() {
        Some(name) => IpMode::parse(name).ok_or_else(|| {
            field_validation_error("ip_mode", format!("unknown mode '{name}': hashed, full or off"))
        })?,
        None => saved.as_ref().map_or_else(IpMode::default, |saved| {
            IpMode::parse(&saved.ip_mode).unwrap_or_default()
        }),
    };
    if enabled && proxy_type == ProxyType::None {
        return Err(field_validation_error(
            "enabled",
            "this server routes through none: Oxploy writes no proxy configuration here, so there is no access log to count".to_owned(),
        ));
    }
    // The proxies named replace those saved; where the body names none, what
    // is saved is kept.
    let saved_trusted = saved.as_ref().map_or_default(trusted_proxies_of);
    // Which proxies Oxploy wrote into the configuration of each proxy
    // (OBS-039). For the proxy the server routes through, where nothing is
    // kept, what is saved: nothing was kept of what was written before.
    let mut kept = saved.as_ref().map_or_else(WrittenProxies::default, WrittenProxies::kept);
    let in_config = kept.in_config(proxy_type, &saved_trusted);
    let mut proxies_written = false;
    let trusted_proxies = match &body.trusted_proxies {
        Some(names) => named_proxies(names)?,
        None => saved_trusted.clone(),
    };
    if body.trusted_proxies.is_some()
        && trusted_proxies != saved_trusted
        && !trusted_proxies.is_empty()
    {
        match proxy_type {
            ProxyType::None => {
                return Err(field_validation_error(
                    "trusted_proxies",
                    "this server routes through none: Oxploy writes no proxy configuration here"
                        .to_owned(),
                ));
            }
            ProxyType::Traefik | ProxyType::Caddy => {}
        }
    }

    let was_enabled = saved.as_ref().is_some_and(|saved| saved.enabled);
    let mut added_by_oxploy = saved.as_ref().is_some_and(|saved| saved.access_log_added);
    // The switch of the request log (`POST /settings/requests/toggle`) keeps
    // the log in where it is on (OBS-026).
    let kept_by_switch = !enabled && saved.as_ref().is_some_and(|saved| saved.request_log_on);
    let mut log_offset = saved.as_ref().map_or(0, |saved| saved.log_offset);
    let mut restarted = None;
    let mut warning = None;
    // The warning of a start that failed. It stands only where the proxy is
    // not started again after it: a later start has it read all that was
    // written by then (OBS-036).
    let mut failed_start = None;
    let mut message = None;
    // Only turning off comes here: turning on is refused above. A server
    // routing through none has no configuration of Oxploy's, so it is not
    // reached for a `traefik.yml` it may never have had, nothing is written
    // and no proxy is started again (OBS-038).
    if enabled != was_enabled && proxy_type == ProxyType::None {
        message = Some(
            "Traffic analytics are off: this server routes through none, which has no configuration of Oxploy's, so no proxy was asked for its configuration and no access log is counted"
                .to_owned(),
        );
    } else if enabled != was_enabled {
        let reached = state.resolve_server(server_id.as_deref()).await;
        match reached {
            Ok(ctx) => {
                let written = set_access_log(
                    &state.db,
                    &ctx,
                    proxy_type,
                    &state.config.data_dir,
                    enabled,
                    added_by_oxploy && !kept_by_switch,
                )
                .await;
                let restart = match &written {
                    Ok(AccessLogChange::Unchanged) => Ok(false),
                    _ => reload_proxy(&ctx, proxy_type).await,
                };
                let size = if enabled {
                    log_size(&ctx, &access_log_path_of(proxy_type, &state.config.data_dir))
                        .await
                        .ok()
                } else {
                    None
                };
                // Caddy keeps serving what it read when it refuses a file, but
                // would read the refused one when it next starts: the sites
                // are written back as they were, with the directive where the
                // analytics were on or the switch keeps the log in, and
                // nothing is turned on.
                if let (Ok(_), Err(e)) = (&written, &restart)
                    && proxy_type == ProxyType::Caddy
                {
                    let was_logged =
                        was_enabled || saved.as_ref().is_some_and(|saved| saved.request_log_on);
                    let restored =
                        set_site_logs(&state.db, &ctx, &state.config.data_dir, was_logged).await;
                    ctx.close().await;
                    return Err(ApiError::Upstream(match restored {
                        Ok(_) => format!(
                            "Caddy did not take its site files again, so they were written back as they were and the access log was not turned {}: {e}",
                            if enabled { "on" } else { "off" }
                        ),
                        Err(restored) => format!(
                            "Caddy did not take its site files again ({e}), and they could not be written back as they were either: {restored}"
                        ),
                    }));
                }
                ctx.close().await;
                let written = written.map_err(|e| {
                    ApiError::Upstream(format!(
                        "the access log of the proxy could not be turned {} on this server: {e}",
                        if enabled { "on" } else { "off" }
                    ))
                })?;
                restarted = Some(match restart {
                    Ok(restarted) => restarted,
                    Err(e) => {
                        failed_start = Some(format!(
                            "the configuration is saved, but the proxy could not be started again, so it reads it when it next starts: {e}"
                        ));
                        false
                    }
                });
                // Under Caddy the sites were written again, and
                // `traefik.yml` was not touched: `access_log_added` keeps
                // saying whether the block Oxploy wrote is in that file,
                // which a switch or the toggle takes out (OBS-033).
                if proxy_type != ProxyType::Caddy {
                    match written {
                        AccessLogChange::Added => added_by_oxploy = true,
                        AccessLogChange::Removed => added_by_oxploy = false,
                        AccessLogChange::Unchanged => {}
                    }
                }
                if enabled {
                    log_offset = i64::try_from(size.unwrap_or(0)).unwrap_or(i64::MAX);
                    message = Some(
                        "Traffic analytics are on: the access log of this server is counted from now on".to_owned(),
                    );
                } else {
                    message = Some(
                        "Traffic analytics are off: the access log of this server is not counted"
                            .to_owned(),
                    );
                }
            }
            Err(e) if !enabled => warn(
                &mut warning,
                format!(
                    "analytics are off, but the access log of the proxy could not be taken out, since the server could not be reached: {e}"
                ),
            ),
            Err(e) => {
                return Err(ApiError::Upstream(format!(
                    "the server could not be reached, so the access log of its proxy was not turned on: {e}"
                )));
            }
        }
    }
    // An emptied list that equals what is saved is written all the same where
    // what is kept says the configuration of this proxy names a list
    // (OBS-040): sent again after the server could not be reached, the `PUT`
    // has the proxy told, as the first meant to.
    //
    // A server routing through none has no configuration of Oxploy's, so a
    // list emptied there is saved alone.
    if body.trusted_proxies.is_some()
        && (trusted_proxies != saved_trusted
            || (trusted_proxies.is_empty() && !in_config.is_empty()))
        && proxy_type != ProxyType::None
    {
        match state.resolve_server(server_id.as_deref()).await {
            Ok(ctx) => {
                let written = set_trusted_proxies(
                    &ctx,
                    proxy_type,
                    &state.config.data_dir,
                    &trusted_proxies,
                    &in_config,
                )
                .await;
                let restart = match &written {
                    Ok(TrustedProxiesChange::Unchanged) => Ok(false),
                    _ => reload_proxy(&ctx, proxy_type).await,
                };
                // Caddy keeps serving what it read when it does not take its
                // Caddyfile again, but would read it when it next starts: the
                // Caddyfile is written back as it was, and Caddy is told
                // nothing.
                if let (Ok(TrustedProxiesChange::Caddy(before)), Err(e)) = (&written, &restart) {
                    let restored = restore_caddyfile(&ctx, &state.config.data_dir, before).await;
                    ctx.close().await;
                    return Err(ApiError::Upstream(match restored {
                        Ok(()) => format!(
                            "Caddy did not take its Caddyfile again, so it was written back as it was and Caddy was not told the trusted proxies: {e}"
                        ),
                        Err(restored) => format!(
                            "Caddy did not take its Caddyfile again ({e}), and the Caddyfile could not be written back as it was either: {restored}"
                        ),
                    }));
                }
                ctx.close().await;
                let written = written.map_err(|e| {
                    ApiError::Upstream(format!(
                        "the proxies to take X-Forwarded-For from could not be written into the configuration of {proxy_type} on this server: {e}"
                    ))
                })?;
                // The configuration of this proxy names the list as asked
                // now, or nothing of Oxploy's where it was emptied (OBS-039).
                kept.note(&TrustedProxiesWritten {
                    proxy: proxy_type,
                    proxies: trusted_proxies.clone(),
                });
                proxies_written = true;
                // This start came after the proxies were written, so what came
                // of it is answered over what came of the one for the access
                // log: a failed one leaves Traefik taking `X-Forwarded-For`
                // from the proxies named before, and a successful one had it
                // read the access log's change too (OBS-036).
                if written != TrustedProxiesChange::Unchanged {
                    restarted = Some(match restart {
                        // Where this start restarted the proxy, it read the
                        // change of the access log too, so the warning of the
                        // start that failed before it is not given (OBS-042).
                        // Where no container is there, nothing was started
                        // again, and that warning stands.
                        Ok(restarted) => {
                            if restarted {
                                failed_start = None;
                            }
                            restarted
                        }
                        Err(e) => {
                            if let Some(before) = failed_start.take() {
                                warn(&mut warning, before);
                            }
                            // An emptied list was taken out of `traefik.yml`,
                            // which the Traefik that runs has not read: it
                            // keeps taking the header from those named before
                            // until it starts again (OBS-041).
                            let said = if trusted_proxies.is_empty() {
                                "no proxy is trusted now, but Traefik could not be started again, so it keeps taking X-Forwarded-For from those named before until it starts again"
                            } else {
                                "the trusted proxies are saved, but Traefik could not be started again, so it takes X-Forwarded-For from them when it next starts"
                            };
                            warn(&mut warning, format!("{said}: {e}"));
                            false
                        }
                    });
                }
            }
            // Nothing is believed from the header while the list is empty, so
            // the proxy keeping the proxies it was told is harmless. What it
            // was told is kept, since its configuration still names it: a
            // switch back to this proxy takes it out (OBS-039), and a `PUT`
            // that sends the emptied list again has it told (OBS-040). Where
            // nothing was kept for this proxy yet, what would have been taken
            // out is kept, since that is what its configuration names.
            Err(e) if trusted_proxies.is_empty() => {
                kept.note(&TrustedProxiesWritten { proxy: proxy_type, proxies: in_config.clone() });
                proxies_written = true;
                warn(
                    &mut warning,
                    format!(
                        "no proxy is trusted now, but {proxy_type} still takes X-Forwarded-For from those named before, since the server could not be reached: {e}"
                    ),
                );
            }
            Err(e) => {
                return Err(ApiError::Upstream(format!(
                    "the server could not be reached, so its proxy was not told the trusted proxies: {e}"
                )));
            }
        }
    }

    if let Some(text) = failed_start {
        warn(&mut warning, text);
    }

    let traffic_model = server_traffic::ActiveModel {
        server_id: Set(server_id.as_deref().map_or_else(|| LOCAL_SERVER.to_owned(), str::to_owned)),
        enabled: Set(enabled),
        ip_mode: Set(ip_mode.as_str().to_owned()),
        trusted_proxies: body.trusted_proxies.as_ref().map_or(NotSet, |_| {
            Set(serde_json::Value::Array(
                trusted_proxies
                    .iter()
                    .map(|proxy| serde_json::Value::String(proxy.to_string()))
                    .collect(),
            ))
        }),
        // Which proxies the configuration of each proxy names as Oxploy wrote
        // them last, where this request wrote any (OBS-039).
        trusted_proxies_written: if proxies_written { Set(kept.column()) } else { NotSet },
        log_offset: Set(log_offset),
        access_log_added: Set(added_by_oxploy),
        // Turning the analytics on or off counts the log from now on, or not
        // any more: the logs a switch left behind (OBS-032) go with what came
        // before.
        left_logs: if enabled == was_enabled {
            NotSet
        } else {
            Set(serde_json::Value::Array(Vec::new()))
        },
        ..Default::default()
    };
    // A first PUT for this server makes the row; `save` alone would update
    // a row that is not there and answer 500.
    if saved.is_some() {
        traffic_model.save(&state.db).await?;
    } else {
        traffic_model.insert(&state.db).await?;
    }
    let saved = saved_of(&state, server_id.as_deref()).await?;
    let mut response = response_for(&state, server_id.as_deref(), proxy_type, saved.as_ref());
    response.proxy_restarted = restarted;
    response.warning = warning;
    response.message = message;
    Ok(Json(response))
}

/// What a resource's traffic is answered for.
async fn resource_traffic(
    state: &AppState,
    target: Target,
    server_id: Option<String>,
    query: TrafficQuery,
) -> Result<Json<ResourceTrafficResponse>, ApiError> {
    let grain = match query.grain.as_deref() {
        None | Some("hourly") => Grain::Hourly,
        Some("daily") => Grain::Daily,
        Some(other) => {
            return Err(field_validation_error(
                "grain",
                format!("unknown grain '{other}': hourly or daily"),
            ));
        }
    };
    let now = Utc::now();
    let default_from = now
        - match grain {
            Grain::Hourly => DEFAULT_HOURLY_RANGE,
            Grain::Daily => DEFAULT_DAILY_RANGE,
        };
    let parse = |field: &str, text: &Option<String>, fallback: DateTime<Utc>| {
        text.as_deref().map_or(Ok(fallback), |text| {
            DateTime::parse_from_rfc3339(text)
                .map(|at| at.with_timezone(&Utc))
                .map_err(|e| field_validation_error(field, format!("not an RFC 3339 time: {e}")))
        })
    };
    let from = parse("from", &query.from, default_from)?;
    let to = parse("to", &query.to, now)?;
    if to <= from {
        return Err(field_validation_error("to", "'to' has to be after 'from'".to_owned()));
    }
    let limit = query.limit.unwrap_or(DEFAULT_LIMIT).clamp(1, MAX_LIMIT);

    use oxploy_infra::db::entities::traffic_rollup::Column as C;
    let models = oxploy_infra::db::entities::traffic_rollup::Entity::find()
        .filter(C::ResourceType.eq(target.resource_type.as_str()))
        .filter(C::ResourceId.eq(target.resource_id.as_str()))
        .filter(C::Grain.eq(grain.as_str()))
        .filter(C::Bucket.gte(time_of(from)))
        .filter(C::Bucket.lt(time_of(to)))
        .all(&state.db)
        .await?;
    let rows: Vec<RollupRow> = models.iter().map(row_of).collect();
    let saved = saved_of(state, server_id.as_deref()).await?;
    let ip_mode = saved
        .as_ref()
        .map_or_else(IpMode::default, |saved| IpMode::parse(&saved.ip_mode).unwrap_or_default());
    Ok(Json(ResourceTrafficResponse {
        resource_type: match target.resource_type.as_str() {
            "compose" => "compose",
            _ => "application",
        },
        resource_id: target.resource_id,
        server_id,
        analytics_enabled: saved.as_ref().is_some_and(|saved| saved.enabled),
        ip_mode,
        grain,
        from,
        to,
        retention: Retention {
            hourly_days: HOURLY_RETENTION_DAYS,
            daily_days: DAILY_RETENTION_DAYS,
        },
        summary: summarize(&rows, limit),
    }))
}

/// `GET /applications/{id}/traffic`: what was counted of an application's
/// requests.
#[instrument(skip_all, fields(application_id = %id))]
#[utoipa::path(
    get,
    path = "/applications/{id}/traffic",
    operation_id = "traffic_application_traffic",
    tag = "traffic",
    params(("id" = String, Path), TrafficQuery),
    responses((status = OK, body = ResourceTrafficResponse)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn application_traffic(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
    Query(query): Query<TrafficQuery>,
) -> Result<Json<ResourceTrafficResponse>, ApiError> {
    auth.require_permission(Action::Read, ResourceType::Application)?;
    let application = find_application_by_id(&state.db, &id)
        .await?
        .ok_or_else(|| ApiError::NotFound(format!("application {id} not found")))?;
    resource_traffic(
        &state,
        Target::application(&application.application_id),
        application.server_id,
        query,
    )
    .await
}

/// `GET /compose/{id}/traffic`: what was counted of a compose's requests.
#[instrument(skip_all, fields(compose_id = %id))]
#[utoipa::path(
    get,
    path = "/compose/{id}/traffic",
    operation_id = "traffic_compose_traffic",
    tag = "traffic",
    params(("id" = String, Path), TrafficQuery),
    responses((status = OK, body = ResourceTrafficResponse)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn compose_traffic(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
    Query(query): Query<TrafficQuery>,
) -> Result<Json<ResourceTrafficResponse>, ApiError> {
    auth.require_permission(Action::Read, ResourceType::Compose)?;
    let compose = find_compose_by_id(&state.db, &id)
        .await?
        .ok_or_else(|| ApiError::NotFound(format!("compose {id} not found")))?;
    resource_traffic(&state, Target::compose(&compose.compose_id), compose.server_id, query).await
}
