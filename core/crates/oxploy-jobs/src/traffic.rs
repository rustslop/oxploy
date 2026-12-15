//! Traffic analytics (OBS-019): the access log of the proxy of a server,
//! counted per resource into hourly and daily rows.
//!
//! Every [`COLLECT_CRON`] the [`TrafficCollector`] reads, on each server
//! whose analytics are on, what the proxy wrote to its access log since the
//! last read, through the [`ServerContext`] of that server (D-05): over SSH
//! for a remote server, from the disk of the panel's own host for `local`.
//! No agent is needed.
//!
//! A request is found its resource by the host it asked for, among the
//! domains of every application and compose. An hour is kept once it has
//! closed: all of its lines are read, counted and written, and the offset
//! into the log kept, in one transaction, so a panel killed in between
//! counts nothing twice and loses nothing. A closed hour whose rows are not
//! added up into the daily rows of its day yet is folded on each pass.
//!
//! How an address is kept is the server's [`IpMode`]: a keyed hash unless the
//! admin asks for another mode. Which address a visitor is, is the server's
//! trusted proxies (OBS-027), which [`set_trusted_proxies`] names in every
//! entry point of `traefik.yml`, or, on a server that routes through Caddy,
//! in the `servers` block of its Caddyfile, where Caddy itself resolves the
//! client's address (OBS-031): where the peer of a request is one of them,
//! the visitor is the address its `X-Forwarded-For` names, which the
//! `accessLog` block keeps; from any other peer the header is ignored. The
//! country of an address is looked up in the MaxMind database the user put
//! under `{data_dir}/geoip`, where there is one.
//!
//! Traefik writes one log for all it serves, which [`set_access_log`] turns
//! on in its static configuration. Caddy logs site by site (OBS-025): its
//! site files carry a `log` directive where the server's analytics are on
//! ([`crate::proxy_routes`]), and [`set_access_log`] writes them all again
//! with it or without it; the file is rolled by Caddy itself, and a log found
//! shorter than the offset was, is read from its start. A server with the
//! `none` proxy has no access log of Oxploy's, and nothing is read there.
//!
//! The switch of the request log (`POST /settings/requests/toggle`, OBS-026)
//! keeps the log of the host the panel runs on in for its own sake, under
//! either proxy: turning the analytics off leaves it where it is on, and the
//! sites of Caddy are written with their directive where it is (OBS-030).
//!
//! A switch of proxy makes the access log follow (OBS-029): where the
//! analytics of a server are on, [`follow_switch`] puts the log into the
//! configuration of the new proxy before its container starts and reads where
//! the log of that proxy ends, and [`keep_switch`] keeps that where the proxy
//! of the server is stored, in one transaction. The offset into a log is
//! moved only from where a pass read it ([`TrafficCollector`]), so a pass that
//! read one log while the server changed to another keeps nothing of it.
//! Where only the switch of the request log keeps the log of the host the
//! panel runs on in, a switch to Traefik puts its `accessLog` block in all the
//! same, and nothing is counted (OBS-034).
//!
//! The same switch takes the `accessLog` block Oxploy wrote out of the
//! `traefik.yml` of a server that leaves Traefik, where the switch of the
//! request log does not keep the log in (OBS-033): nothing counts that log
//! from then on, so no Traefik is to write it. [`follow_switch`] does it
//! before the container of the old proxy goes, and [`keep_switch`] keeps that
//! the block is gone. `access_log_added` says of that file alone: on a server
//! that routes through Caddy [`set_site_logs`] writes the sites and not
//! `traefik.yml`, so turning analytics on or off there leaves the flag as it
//! was saved, and the switch of the request log turned off there takes the
//! block of Oxploy's out of that file, as it does under Traefik, since
//! nothing keeps the log in from then on (OBS-037).
//!
//! The trusted proxies of a server follow the switch too (OBS-035): where it
//! names some, [`follow_switch`] writes them into the configuration of the new
//! proxy through [`set_trusted_proxies`] before its container starts, which
//! reads them there.
//!
//! Which proxies Oxploy wrote into the configuration of each proxy is kept
//! ([`WrittenProxies`], OBS-039): by `PUT /servers/{id}/traffic` for the proxy
//! the server routes through, and by [`keep_switch`] for the one it switches
//! to. Where the server names none and switches to a proxy whose configuration
//! still names a list, [`follow_switch`] takes it out through
//! [`set_trusted_proxies`] as the `PUT` does for an emptied list, so a proxy
//! the server comes back to takes `X-Forwarded-For` from what is saved and
//! from nothing else.
//!
//! The lines the proxy a server leaves wrote to the hour of a switch are
//! counted for it too (OBS-032): [`keep_left_log`] keeps, in the transaction
//! that stores the choice, where that log was left and the hour of the switch
//! ([`LeftLog`]), and the collector reads that log once more when that hour
//! has closed, writes what it counted, and only then forgets it. Until the
//! hour has closed those lines are in no row. A log is read to where the next
//! of its proxy is counted from, so a switch back to it counts no line twice.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, SystemTime};

use chrono::{DateTime, TimeDelta, Utc};
use oxploy_caddy::routes::ACCESS_LOG_FILE;
use oxploy_infra::db::entities::{domain, server, server_traffic, traffic_rollup};
use oxploy_infra::error::InfraError;
use oxploy_infra::process::ProcessExecutor;
use oxploy_infra::server::{FileApi, ServerContext};
use oxploy_monitoring::traffic::{
    Counters, Dimension, GeoIp, Grain, IpMode, Rollup, RollupRow, TrafficEvent, TrustedProxy,
    database_in, to_daily,
};
use oxploy_proxy::ProxyType;
use oxploy_traefik::TRAEFIK_CONTAINER_CONFIG_DIR;
use sea_orm::sea_query::{Expr, OnConflict, Query};
use sea_orm::{
    ColumnTrait, Condition, ConnectionTrait, DatabaseConnection, DbErr, EntityTrait, IdenStatic,
    QueryFilter, QuerySelect, Set, TransactionTrait,
};
use serde::{Deserialize, Serialize};
use tokio::sync::Mutex;
use tracing::{debug, instrument, warn};

use crate::{JobError, JobResult};

/// How often the access log of every server is read: once a minute.
pub const COLLECT_CRON: &str = "0 * * * * *";

/// The server that is the host the panel runs on, which has no row of
/// `server`.
pub const LOCAL_SERVER: &str = "local";

/// How much of the access log one read takes, in bytes.
const READ_CHUNK_BYTES: u64 = 16 * 1024 * 1024;

/// How many reads one pass gives a server, so one log that grew huge cannot
/// hold the pass for good.
const READS_PER_PASS: usize = 64;

/// Rows in one `INSERT`.
const INSERT_CHUNK: usize = 500;

/// How long one server gets in a pass.
const SERVER_TIMEOUT: Duration = Duration::from_secs(120);

/// How often rows past retention are pruned.
const PRUNE_EVERY: TimeDelta = TimeDelta::hours(1);

/// A resource traffic is counted for: an application or a compose.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Serialize)]
pub struct Target {
    /// `application` or `compose`.
    pub resource_type: String,
    /// The id of the resource.
    pub resource_id: String,
}

impl Target {
    /// An application.
    #[must_use]
    pub fn application(id: &str) -> Self {
        Self { resource_type: "application".to_owned(), resource_id: id.to_owned() }
    }

    /// A compose.
    #[must_use]
    pub fn compose(id: &str) -> Self {
        Self { resource_type: "compose".to_owned(), resource_id: id.to_owned() }
    }
}

/// The hosts of the domains of every application and compose, each with the
/// resource it serves.
#[derive(Debug, Default)]
pub struct Hosts {
    /// A host that is one name, as `app.example.com`.
    exact: BTreeMap<String, Target>,
    /// What a wildcard host ends with, as `.example.com` for
    /// `*.example.com`.
    wildcard: Vec<(String, Target)>,
}

impl Hosts {
    /// The resource a request for `host` is for; `None` for a host no
    /// domain of Oxploy names, as the panel's own or one of a preview.
    #[must_use]
    pub fn find(&self, host: &str) -> Option<&Target> {
        if let Some(found) = self.exact.get(host) {
            return Some(found);
        }
        self.wildcard
            .iter()
            .find(|(suffix, _)| host.len() > suffix.len() && host.ends_with(suffix.as_str()))
            .map(|(_, target)| target)
    }
}

/// Read the enabled domains, and which resource each serves.
///
/// # Errors
///
/// [`JobError::Database`] when the domains cannot be read.
#[instrument(skip_all)]
pub async fn load_hosts(db: &DatabaseConnection) -> Result<Hosts, JobError> {
    let mut hosts = Hosts::default();
    let domains = domain::Entity::find().filter(domain::Column::Enabled.eq(true)).all(db).await?;
    for domain in domains {
        let target = if let Some(application) = domain.application_id {
            Target::application(&application)
        } else if let Some(compose) = domain.compose_id {
            Target::compose(&compose)
        } else {
            continue;
        };
        let host = domain.host.trim().trim_end_matches('.').to_lowercase();
        match host.strip_prefix("*.") {
            Some(suffix) => hosts.wildcard.push((format!(".{suffix}"), target)),
            None => {
                hosts.exact.insert(host, target);
            }
        }
    }
    Ok(hosts)
}

/// Where the access log of Traefik is on a server, under its data dir.
#[must_use]
pub fn access_log_path(data_dir: &str) -> PathBuf {
    Path::new(data_dir).join("traefik").join("dynamic").join("access.log")
}

/// Where the access log of Caddy is on a server, under its data dir: the
/// file its sites write in the directory the container mounts at
/// `/etc/caddy`.
#[must_use]
pub fn caddy_access_log_path(data_dir: &str) -> PathBuf {
    Path::new(data_dir).join("caddy").join(ACCESS_LOG_FILE)
}

/// Where the access log of the proxy of a server is, under its data dir:
/// Caddy's where it routes through Caddy, else where Traefik would write
/// its, which a server routing through none never has.
#[must_use]
pub fn access_log_path_of(proxy_type: ProxyType, data_dir: &str) -> PathBuf {
    match proxy_type {
        ProxyType::Caddy => caddy_access_log_path(data_dir),
        ProxyType::Traefik | ProxyType::None => access_log_path(data_dir),
    }
}

/// Where the static configuration of Traefik is on a server, under its data
/// dir.
#[must_use]
pub fn traefik_config_path(data_dir: &str) -> PathBuf {
    Path::new(data_dir).join("traefik").join("traefik.yml")
}

/// Where the main Caddyfile of a server is, under its data dir.
#[must_use]
pub fn caddy_config_path(data_dir: &str) -> PathBuf {
    Path::new(data_dir).join(oxploy_caddy::MAIN_CADDYFILE)
}

/// Where the GeoIP database is looked for, under the data dir of the panel.
#[must_use]
pub fn geoip_dir(data_dir: &str) -> PathBuf {
    Path::new(data_dir).join("geoip")
}

/// The `accessLog` block Oxploy writes into `traefik.yml` when analytics are
/// turned on: JSON, one file under the directory the container already
/// mounts, and no header of the request, which carries cookies and tokens,
/// but `X-Forwarded-For`, which tells the visitor behind a trusted proxy
/// ([`TrustedProxy`]; OBS-027) and is written into a line as
/// `Request_X-Forwarded-For`.
fn access_log_block() -> serde_yaml::Value {
    serde_yaml::to_value(serde_json::json!({
        "filePath": format!("{TRAEFIK_CONTAINER_CONFIG_DIR}/dynamic/access.log"),
        "format": "json",
        "fields": { "headers": { "defaultMode": "drop", "names": { "X-Forwarded-For": "keep" } } },
    }))
    .unwrap_or(serde_yaml::Value::Null)
}

/// The proxies whose `X-Forwarded-For` is believed on a server (OBS-027), as
/// its settings name them; a name that is not an address or a network is
/// left out.
#[must_use]
pub fn trusted_proxies_of(setting: &server_traffic::Model) -> Vec<TrustedProxy> {
    setting.trusted_proxies.as_array().map_or_else(Vec::new, |names| {
        names.iter().filter_map(|name| name.as_str().and_then(TrustedProxy::parse)).collect()
    })
}

/// The `trustedIPs` an entry point of the static configuration names, where
/// every one of them is a proxy; `None` where it names none, or anything
/// else.
fn proxies_listed(value: &serde_yaml::Value) -> Option<Vec<TrustedProxy>> {
    let names = value.as_sequence()?;
    names.iter().map(|name| name.as_str().and_then(TrustedProxy::parse)).collect()
}

/// The text of the static configuration of Traefik with the proxies it takes
/// `X-Forwarded-For` from (OBS-027).
///
/// The configuration, as it was read from `path`, is given `trustedIPs` under
/// `forwardedHeaders` of every entry point. What is answered is the text to
/// write, `None` where nothing changes.
///
/// A list that is not empty is what every entry point names, in place of
/// what it named. An empty list takes `trustedIPs` out of an entry point only
/// where that is `previous`, what Oxploy wrote last: one the admin wrote by
/// hand is left as it is. Nothing else of an entry point is touched.
///
/// # Errors
///
/// [`InfraError`] when it does not parse, or names no entry point where a
/// list is to be written.
pub fn with_trusted_ips(
    path: &Path,
    config: &[u8],
    trusted: &[TrustedProxy],
    previous: &[TrustedProxy],
) -> Result<Option<Vec<u8>>, InfraError> {
    let mut root: serde_yaml::Value = serde_yaml::from_slice(config).map_err(|e| {
        InfraError::OperationFailed(format!("{} does not parse: {e}", path.display()))
    })?;
    let serde_yaml::Value::Mapping(map) = &mut root else {
        return Err(InfraError::OperationFailed(format!("{} is not a mapping", path.display())));
    };
    let key = serde_yaml::Value::String("entryPoints".to_owned());
    let Some(serde_yaml::Value::Mapping(points)) = map.get_mut(&key) else {
        return if trusted.is_empty() {
            Ok(None)
        } else {
            Err(InfraError::OperationFailed(format!(
                "{} names no entryPoints, so the proxies to take X-Forwarded-For from cannot be written there",
                path.display()
            )))
        };
    };
    let mut changed = false;
    let mut written = serde_yaml::Value::Null;
    for point in points.values_mut() {
        let serde_yaml::Value::Mapping(point) = point else {
            continue;
        };
        let headers_key = serde_yaml::Value::String("forwardedHeaders".to_owned());
        let trusted_key = serde_yaml::Value::String("trustedIPs".to_owned());
        let listed = point
            .get(&headers_key)
            .and_then(|headers| headers.get(&trusted_key))
            .and_then(proxies_listed);
        if trusted.is_empty() {
            if !previous.is_empty()
                && listed.as_deref() == Some(previous)
                && let Some(serde_yaml::Value::Mapping(headers)) = point.get_mut(&headers_key)
            {
                headers.remove(&trusted_key);
                changed = true;
                // An empty `forwardedHeaders` mapping is not a
                // config Traefik takes ("cannot be a standalone
                // element"): take the key out with its last entry.
                if headers.is_empty() {
                    point.remove(&headers_key);
                }
            }
            continue;
        }
        if listed.as_deref() == Some(trusted) {
            continue;
        }
        if written.is_null() {
            written = serde_yaml::Value::Sequence(
                trusted.iter().map(|proxy| serde_yaml::Value::String(proxy.to_string())).collect(),
            );
        }
        // A fresh entry point has no `forwardedHeaders` yet: the default
        // inserted must be a mapping, or the insert below silently does
        // nothing and no trusted IP is ever written.
        let headers = point
            .entry(headers_key)
            .or_insert_with(|| serde_yaml::Value::Mapping(serde_yaml::Mapping::new()));
        if let serde_yaml::Value::Mapping(headers) = headers {
            headers.insert(trusted_key, written.clone());
            changed = true;
        }
    }
    if !changed {
        return Ok(None);
    }
    let text = serde_yaml::to_string(&root).map_err(|e| {
        InfraError::OperationFailed(format!("{} could not be written: {e}", path.display()))
    })?;
    Ok(Some(text.into_bytes()))
}

/// What became of telling the proxy of a server its trusted proxies (OBS-027,
/// OBS-031).
#[derive(Debug, PartialEq, Eq)]
pub enum TrustedProxiesChange {
    /// The configuration named them already.
    Unchanged,
    /// The `traefik.yml` of Traefik was written, which it reads when it
    /// starts.
    Traefik,
    /// The main Caddyfile of Caddy was written. It held these bytes, which
    /// [`restore_caddyfile`] writes back where Caddy does not take it again.
    Caddy(Vec<u8>),
}

/// Name on a server the proxies its proxy takes `X-Forwarded-For` from
/// (OBS-027, OBS-031).
///
/// Traefik takes them from `forwardedHeaders.trustedIPs` of every entry point
/// of `traefik.yml`, through [`with_trusted_ips`]. Caddy takes them from
/// `trusted_proxies static ...` in the `servers` block of the global options
/// of its Caddyfile, through [`oxploy_caddy::with_trusted_proxies`], and
/// names the visitor in `client_ip` of its access log where the peer of a
/// request is one of them. Under either, a list that is not empty takes the
/// place of what the configuration named, and an emptied one takes out only
/// what Oxploy wrote last (`previous`, which [`WrittenProxies`] keeps),
/// leaving one the admin wrote.
///
/// Traefik reads its static configuration when it starts, so its container is
/// to be started again after a change; Caddy reads its Caddyfile again from a
/// reload, and where it does not take it, the file is to go back as it was.
/// [`reload_proxy`] does either. A server with the `none` proxy has no
/// configuration of Oxploy's, and nothing is written there.
///
/// # Errors
///
/// [`InfraError`] when the configuration cannot be read, does not parse,
/// names no entry point where a list is to be written, or cannot be written.
#[instrument(skip_all, fields(local = ctx.is_local(), proxy = %proxy_type, trusted = trusted.len()))]
pub async fn set_trusted_proxies(
    ctx: &ServerContext,
    proxy_type: ProxyType,
    data_dir: &str,
    trusted: &[TrustedProxy],
    previous: &[TrustedProxy],
) -> Result<TrustedProxiesChange, InfraError> {
    let data_dir = if ctx.is_local() { data_dir } else { "/etc/oxploy" };
    match proxy_type {
        ProxyType::Traefik => set_traefik_trusted_proxies(ctx, data_dir, trusted, previous).await,
        ProxyType::Caddy => set_caddy_trusted_proxies(ctx, data_dir, trusted, previous).await,
        ProxyType::None => Ok(TrustedProxiesChange::Unchanged),
    }
}

/// Name the trusted proxies in the `traefik.yml` of a server, through
/// [`with_trusted_ips`].
///
/// # Errors
///
/// [`InfraError`] when the configuration cannot be read, does not parse,
/// names no entry point where a list is to be written, or cannot be written.
async fn set_traefik_trusted_proxies(
    ctx: &ServerContext,
    data_dir: &str,
    trusted: &[TrustedProxy],
    previous: &[TrustedProxy],
) -> Result<TrustedProxiesChange, InfraError> {
    let path = traefik_config_path(data_dir);
    let bytes = ctx.files().read(&path).await.map_err(|e| {
        InfraError::OperationFailed(format!(
            "the static configuration of Traefik could not be read ({}): {e}",
            path.display()
        ))
    })?;
    let Some(text) = with_trusted_ips(&path, &bytes, trusted, previous)? else {
        return Ok(TrustedProxiesChange::Unchanged);
    };
    ctx.write_file_atomic(&path, &text).await?;
    Ok(TrustedProxiesChange::Traefik)
}

/// Name the trusted proxies in the main Caddyfile of a server that routes
/// through Caddy, through [`oxploy_caddy::with_trusted_proxies`].
///
/// # Errors
///
/// [`InfraError`] when the Caddyfile cannot be read, is not text, its global
/// options block does not close, or it cannot be written.
async fn set_caddy_trusted_proxies(
    ctx: &ServerContext,
    data_dir: &str,
    trusted: &[TrustedProxy],
    previous: &[TrustedProxy],
) -> Result<TrustedProxiesChange, InfraError> {
    let path = caddy_config_path(data_dir);
    let before = ctx.files().read(&path).await.map_err(|e| {
        InfraError::OperationFailed(format!(
            "the Caddyfile of Caddy could not be read ({}): {e}",
            path.display()
        ))
    })?;
    let existing = String::from_utf8(before.clone())
        .map_err(|e| InfraError::OperationFailed(format!("{} is not text: {e}", path.display())))?;
    let named =
        |proxies: &[TrustedProxy]| proxies.iter().map(ToString::to_string).collect::<Vec<_>>();
    let written = oxploy_caddy::with_trusted_proxies(&existing, &named(trusted), &named(previous))
        .map_err(|e| {
            InfraError::OperationFailed(format!("{} could not be written: {e}", path.display()))
        })?;
    let Some(written) = written else {
        return Ok(TrustedProxiesChange::Unchanged);
    };
    ctx.write_file_atomic(&path, written.as_bytes()).await?;
    Ok(TrustedProxiesChange::Caddy(before))
}

/// Write the main Caddyfile of a Caddy server back as it was (OBS-031).
///
/// For where Caddy did not take what was written into it: it keeps serving
/// what it last read, and is to read the same when it next starts.
///
/// # Errors
///
/// [`InfraError`] when the Caddyfile cannot be written.
#[instrument(skip_all, fields(local = ctx.is_local()))]
pub async fn restore_caddyfile(
    ctx: &ServerContext,
    data_dir: &str,
    before: &[u8],
) -> Result<(), InfraError> {
    ctx.write_file_atomic(&caddy_config_path(data_dir), before).await
}

/// What a switch of proxy wrote into the configuration of the new proxy
/// (OBS-039), which [`keep_switch`] keeps.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TrustedProxiesWritten {
    /// The proxy whose configuration was written.
    pub proxy: ProxyType,
    /// The proxies its configuration names now: those the server names, or
    /// none where those Oxploy wrote into it before were taken out.
    pub proxies: Vec<TrustedProxy>,
}

/// One record of `server_traffic.trusted_proxies_written`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Record {
    proxy: ProxyType,
    proxies: Vec<String>,
}

/// Which trusted proxies Oxploy wrote into the configuration of each proxy
/// of a server (OBS-039).
///
/// Kept as `server_traffic.trusted_proxies_written`: for each proxy that was
/// told a list, the proxies its configuration names as Oxploy wrote them
/// last, and none where Oxploy took them out.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct WrittenProxies(Vec<Record>);

impl WrittenProxies {
    /// What is kept for a server. A record that does not parse is left out,
    /// and goes when the rest is written.
    #[must_use]
    pub fn kept(setting: &server_traffic::Model) -> Self {
        Self(setting.trusted_proxies_written.as_array().map_or_else(Vec::new, |kept| {
            kept.iter().filter_map(|kept| serde_json::from_value(kept.clone()).ok()).collect()
        }))
    }

    /// The proxies the configuration of `proxy_type` names as Oxploy wrote
    /// them last, which an emptied list takes out.
    ///
    /// What is kept for that proxy; where nothing is, what the server names
    /// (`saved`), since nothing was kept of what was written before this was.
    #[must_use]
    pub fn in_config(&self, proxy_type: ProxyType, saved: &[TrustedProxy]) -> Vec<TrustedProxy> {
        let Some(kept) = self.0.iter().find(|kept| kept.proxy == proxy_type) else {
            return saved.to_vec();
        };
        kept.proxies.iter().filter_map(|name| TrustedProxy::parse(name)).collect()
    }

    /// Keep that the configuration of the proxy of `written` names its
    /// proxies as Oxploy wrote them last: none where they were taken out.
    pub fn note(&mut self, written: &TrustedProxiesWritten) {
        let proxies = written.proxies.iter().map(ToString::to_string).collect();
        match self.0.iter_mut().find(|kept| kept.proxy == written.proxy) {
            Some(kept) => kept.proxies = proxies,
            None => self.0.push(Record { proxy: written.proxy, proxies }),
        }
    }

    /// As `server_traffic.trusted_proxies_written` keeps them.
    #[must_use]
    pub fn column(&self) -> serde_json::Value {
        serde_json::Value::Array(
            self.0
                .iter()
                .map(|kept| serde_json::to_value(kept).unwrap_or(serde_json::Value::Null))
                .collect(),
        )
    }
}

/// Turn the access log of Caddy on or off on a server (OBS-025).
///
/// Every site file is written again from the rows with a `log` directive in
/// each site, or without it, as the reconcile of a server writes them
/// ([`crate::proxy_reconcile::write_all`]), and the switch of the request log
/// of the host the panel runs on goes through it too (OBS-030). A site file
/// that belongs to no row is left as it is, as the reconcile leaves it, and
/// logs as it did. Every other is Oxploy's, so the directive in it is too,
/// and turning the log off takes it out of each.
///
/// # Errors
///
/// [`InfraError`] when the rows cannot be read or a file could not be
/// written: the sites written by then are as asked, and Caddy still serves
/// what it last read.
#[instrument(skip_all, fields(local = ctx.is_local(), enable))]
pub async fn set_site_logs(
    db: &DatabaseConnection,
    ctx: &ServerContext,
    data_dir: &str,
    enable: bool,
) -> Result<AccessLogChange, InfraError> {
    let proxy_type = crate::proxy_routes::proxy_type_for_server(db, ctx.server_id()).await;
    let written = crate::proxy_reconcile::write_all(db, ctx, proxy_type, data_dir, Some(enable))
        .await
        .map_err(|e| {
            InfraError::OperationFailed(format!(
                "the sites of Caddy could not be written again: {e}"
            ))
        })?;
    if written.failed > 0 {
        let failed: Vec<String> = written
            .routes
            .iter()
            .filter(|route| route.status == "failed")
            .map(|route| {
                format!("{} ({})", route.target, route.error.as_deref().unwrap_or_default())
            })
            .collect();
        return Err(InfraError::OperationFailed(format!(
            "the `log` directive could not be turned {} in every site: {}",
            if enable { "on" } else { "off" },
            failed.join("; ")
        )));
    }
    if enable {
        // Caddy creates its access log 0600 as its own user; where the
        // panel is another user it then cannot read the log it counts
        // (Permission denied on every access-logs read). Make the file
        // first, world-writable: Caddy appends to the file that is
        // there, and the panel and the collector can read it.
        let path = caddy_access_log_path(data_dir);
        let exists = ctx.files().exists(&path).await.unwrap_or(false);
        if !exists && let Err(e) = ctx.write_file_atomic_mode(&path, b"", 0o666).await {
            warn!(error = %e, path = %path.display(), "the access log of Caddy could not be pre-created; Caddy creates it as its own user and the panel may not read it");
        }
    }
    Ok(if enable { AccessLogChange::Added } else { AccessLogChange::Removed })
}

/// What became of the access log in the configuration of the proxy.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum AccessLogChange {
    /// Oxploy turned it on.
    Added,
    /// Oxploy turned it off.
    Removed,
    /// It was as asked already.
    Unchanged,
}

/// Turn the access log of the proxy of a server on or off in its
/// configuration.
///
/// Traefik writes one log for all it serves, in its static configuration.
/// Turning it on leaves an `accessLog` block that is there already, which
/// the admin configured, as it is. Turning it off takes the block out only
/// where Oxploy put it in (`added_by_oxploy`), never one of the admin's.
/// Caddy is [`set_site_logs`], which needs no `added_by_oxploy`: the
/// directive in its sites is Oxploy's.
///
/// Where the switch of the request log keeps the log of the server in
/// (OBS-026), turning it off takes nothing out under either proxy.
///
/// Traefik reads its static configuration when it starts, so the container
/// is to be started again after a change; [`reload_proxy`] does. A server
/// routing through none has no configuration of Oxploy's, so this is not
/// asked of it: `PUT /servers/{id}/traffic` turns its analytics off without
/// it (OBS-038), and [`set_trusted_proxies`] writes nothing there either.
///
/// # Errors
///
/// [`InfraError`] when the settings cannot be read, the configuration cannot
/// be read, does not parse or cannot be written. A server with no
/// `traefik.yml` has no proxy of Oxploy's, and nothing can be turned on
/// there.
#[instrument(skip_all, fields(local = ctx.is_local(), enable))]
pub async fn set_access_log(
    db: &DatabaseConnection,
    ctx: &ServerContext,
    proxy_type: ProxyType,
    data_dir: &str,
    enable: bool,
    added_by_oxploy: bool,
) -> Result<AccessLogChange, InfraError> {
    if proxy_type == ProxyType::Caddy {
        // Where the switch keeps the log in, the sites are as it wants them.
        if !enable && kept_by_switch(db, ctx.server_id()).await? {
            return Ok(AccessLogChange::Unchanged);
        }
        return set_site_logs(db, ctx, data_dir, enable).await;
    }
    let path = traefik_config_path(data_dir);
    let bytes = ctx.files().read(&path).await.map_err(|e| {
        InfraError::OperationFailed(format!(
            "the static configuration of Traefik could not be read ({}): {e}",
            path.display()
        ))
    })?;
    let mut root: serde_yaml::Value = serde_yaml::from_slice(&bytes).map_err(|e| {
        InfraError::OperationFailed(format!("{} does not parse: {e}", path.display()))
    })?;
    let serde_yaml::Value::Mapping(map) = &mut root else {
        return Err(InfraError::OperationFailed(format!("{} is not a mapping", path.display())));
    };
    let key = serde_yaml::Value::String("accessLog".to_owned());
    let change = if enable {
        if map.contains_key(&key) {
            AccessLogChange::Unchanged
        } else {
            map.insert(key, access_log_block());
            AccessLogChange::Added
        }
    } else if added_by_oxploy && map.remove(&key).is_some() {
        AccessLogChange::Removed
    } else {
        AccessLogChange::Unchanged
    };
    if change != AccessLogChange::Unchanged {
        let text = serde_yaml::to_string(&root).map_err(|e| {
            InfraError::OperationFailed(format!("{} could not be written: {e}", path.display()))
        })?;
        ctx.write_file_atomic(&path, text.as_bytes()).await?;
    }
    Ok(change)
}

/// Whether the static configuration of Traefik on a server has an
/// `accessLog` block, whoever wrote it: Traefik writes an access log only
/// with one, and it is the same test [`set_access_log`] makes.
///
/// # Errors
///
/// [`InfraError`] when the configuration cannot be read or does not parse.
/// The host the panel runs on with no `traefik.yml` has no Traefik of
/// Oxploy's, which is `Ok(false)`; a remote server that cannot be read is an
/// error, as it is for [`set_access_log`].
#[instrument(skip_all, fields(local = ctx.is_local()))]
pub async fn access_log_on(ctx: &ServerContext, data_dir: &str) -> Result<bool, InfraError> {
    let path = traefik_config_path(data_dir);
    let bytes = match ctx.files().read(&path).await {
        Ok(bytes) => bytes,
        Err(InfraError::Io(e)) if ctx.is_local() && e.kind() == std::io::ErrorKind::NotFound => {
            return Ok(false);
        }
        Err(e) => {
            return Err(InfraError::OperationFailed(format!(
                "the static configuration of Traefik could not be read ({}): {e}",
                path.display()
            )));
        }
    };
    has_access_log(&path, &bytes)
}

/// Whether the static configuration of Traefik, as it was read from `path`,
/// has an `accessLog` block, whoever wrote it.
///
/// # Errors
///
/// [`InfraError`] when it does not parse.
pub fn has_access_log(path: &Path, config: &[u8]) -> Result<bool, InfraError> {
    let root: serde_yaml::Value = serde_yaml::from_slice(config).map_err(|e| {
        InfraError::OperationFailed(format!("{} does not parse: {e}", path.display()))
    })?;
    let key = serde_yaml::Value::String("accessLog".to_owned());
    Ok(matches!(root, serde_yaml::Value::Mapping(ref map) if map.contains_key(&key)))
}

/// How a server is named in `server_traffic`: by its id, or `local` for the
/// host the panel runs on.
fn setting_key(server_id: Option<&str>) -> &str {
    server_id.unwrap_or(LOCAL_SERVER)
}

/// The settings saved for a server; `None` where it has none.
async fn setting_of(
    db: &DatabaseConnection,
    server_id: Option<&str>,
) -> JobResult<Option<server_traffic::Model>> {
    Ok(server_traffic::Entity::find_by_id(setting_key(server_id).to_owned()).one(db).await?)
}

/// Whether the switch of the request log keeps the access log of a server in
/// (OBS-026), which only the host the panel runs on has.
///
/// # Errors
///
/// [`InfraError`] when the settings of the server cannot be read.
async fn kept_by_switch(
    db: &DatabaseConnection,
    server_id: Option<&str>,
) -> Result<bool, InfraError> {
    setting_of(db, server_id)
        .await
        .map(|saved| saved.is_some_and(|saved| saved.request_log_on))
        .map_err(|e| {
            InfraError::OperationFailed(format!(
                "the traffic settings of the server could not be read: {e}"
            ))
        })
}

/// Whether a switch of proxy takes the `accessLog` block Oxploy wrote out of
/// the `traefik.yml` of a server (OBS-033).
///
/// So where the server leaves Traefik, a block of Oxploy's is kept to be
/// there, and the switch of the request log does not keep the log in under
/// either proxy (OBS-026): nothing counts that log from the switch on, so a
/// Traefik the server comes back to is not to write it, and one the admin
/// configured is not Oxploy's to take out.
fn takes_out(setting: &server_traffic::Model, left: ProxyType) -> bool {
    left == ProxyType::Traefik && setting.access_log_added && !setting.request_log_on
}

/// Whether a switch of proxy has a block of Oxploy's to take out of the
/// `traefik.yml` of a server as it leaves Traefik (OBS-033), from what is
/// saved for it.
///
/// For where the server is to be reached for that alone, as its analytics are
/// off: then nothing else brings the switch to its files.
pub async fn takes_out_access_log(
    db: &DatabaseConnection,
    server_id: Option<&str>,
    left: ProxyType,
) -> bool {
    left == ProxyType::Traefik
        && setting_of(db, server_id)
            .await
            .ok()
            .flatten()
            .is_some_and(|saved| takes_out(&saved, left))
}

/// What a switch of proxy comes to for the trusted proxies of a server
/// (OBS-035, OBS-039): what [`set_trusted_proxies`] is asked of the new one.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SwitchedProxies {
    /// The proxies the configuration of the new proxy is to name: those the
    /// server names, or none where those Oxploy wrote into it before are
    /// taken out.
    pub trusted: Vec<TrustedProxy>,
    /// The proxies that configuration names as Oxploy wrote them last, which
    /// an emptied list takes out.
    pub written: Vec<TrustedProxy>,
}

impl SwitchedProxies {
    /// From what is saved for a server; `None` where the configuration of
    /// `proxy_type` is not written, which is so for `none`.
    #[must_use]
    pub fn of(setting: &server_traffic::Model, proxy_type: ProxyType) -> Option<Self> {
        if proxy_type == ProxyType::None {
            return None;
        }
        let trusted = trusted_proxies_of(setting);
        let written = WrittenProxies::kept(setting).in_config(proxy_type, &trusted);
        if trusted.is_empty() && written.is_empty() {
            return None;
        }
        Some(Self { trusted, written })
    }

    /// The proxies the configuration of the new proxy names once they are
    /// written, to be kept for it.
    #[must_use]
    pub fn written_into(&self, proxy_type: ProxyType) -> TrustedProxiesWritten {
        TrustedProxiesWritten { proxy: proxy_type, proxies: self.trusted.clone() }
    }
}

/// Whether a switch of proxy comes to the trusted proxies in the
/// configuration of the new one (OBS-035, OBS-039), from what is saved for a
/// server.
///
/// Proxies to write where it names some, or ones Oxploy wrote there to take
/// out where it names none.
///
/// For where the server is to be reached for that alone, as its analytics are
/// off and there is no block of Oxploy's to take out of a `traefik.yml` it
/// leaves. A switch to `none` has no configuration to write them into.
pub async fn writes_trusted_proxies(
    db: &DatabaseConnection,
    server_id: Option<&str>,
    proxy_type: ProxyType,
) -> bool {
    setting_of(db, server_id)
        .await
        .ok()
        .flatten()
        .is_some_and(|saved| SwitchedProxies::of(&saved, proxy_type).is_some())
}

/// What a switch of proxy comes to for the access log of a server (OBS-029,
/// OBS-033), and for the trusted proxies in the configuration of the new proxy
/// (OBS-035, OBS-039).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SwitchedLog {
    /// How long the log of the new proxy is while none of it runs: where it
    /// is counted from; `None` where nothing is counted from the switch on,
    /// the analytics of the server being off.
    pub log_offset: Option<u64>,
    /// What the switch did to the `accessLog` block of `traefik.yml`: `Added`
    /// where the block was put in for a server that switches to Traefik,
    /// `Removed` where the block Oxploy wrote was taken out as the server
    /// left Traefik, and `Unchanged` where it did neither.
    pub change: AccessLogChange,
    /// The trusted proxies the switch wrote into the configuration of the new
    /// proxy: those it names now, or none where it took them out. `None` where
    /// the switch wrote none there.
    pub trusted_proxies: Option<TrustedProxiesWritten>,
}

/// Make the access log and the trusted proxies of a server follow a switch of
/// its proxy, before the container of the old one goes and that of the new
/// one starts (OBS-029, OBS-033, OBS-035, OBS-039).
///
/// `None` where the server has no settings, and where neither its analytics
/// are on, nor the switch of the request log keeps the log in with Traefik as
/// the new proxy, nor it leaves Traefik with a block of Oxploy's to take out
/// ([`takes_out_access_log`]), nor the trusted proxies come to the
/// configuration of the new proxy ([`writes_trusted_proxies`]).
///
/// Where the analytics of the server are on, the log of the new proxy is
/// counted, unless that is `none`, which has no access log of Oxploy's.
/// Traefik writes one log for all it serves and reads of its static
/// configuration only when it starts, so the `accessLog` block is put in
/// first, as [`set_access_log`] does when analytics are turned on, after the
/// first config of Traefik where the server never had one; the switch then
/// starts the container, which reads it. The block is put in the same way
/// where only the switch of the request log keeps the log in (OBS-034): the
/// host the panel runs on writes the log for its Requests and Access Logs
/// pages then, and nothing is counted, so no offset is read. Caddy is written
/// nothing here: the sites the switch writes carry their `log` directive from
/// the saved setting ([`crate::proxy_routes::access_log_on`]), as they do
/// when analytics are turned on.
///
/// The log of the new proxy is counted from its end, so nothing the other
/// proxy logged, nor the new one before, is counted: how long it is while
/// none of it runs is read first, since nothing appends to it until its
/// container starts, and the block is written last, so where anything fails
/// no access log was written into the configuration of the new proxy.
///
/// Where the server leaves Traefik and nothing keeps its log in
/// ([`takes_out`]), the `accessLog` block Oxploy wrote is taken out of
/// `traefik.yml` as [`set_access_log`] does when analytics are turned off:
/// nothing counts that log from the switch on, so no Traefik is to write it.
/// The Traefik that runs is not started again to learn it, since it goes; one
/// the server comes back to reads the file when it starts, and gets the block
/// again where the analytics are on.
///
/// Where the server names trusted proxies, they are written into the
/// configuration of the new proxy through [`set_trusted_proxies`]: the
/// `servers` block of its Caddyfile or the `forwardedHeaders.trustedIPs` of
/// its `traefik.yml` (OBS-035). The first config of the new proxy is written
/// first where the server never had one, so the file is there; the container
/// the switch then starts reads it, so nothing is asked to read the file
/// again. A list that is not empty takes the place of what the configuration
/// named, so none is needed of what Oxploy wrote there before. They are
/// written before the `accessLog` block: where that cannot be written, the
/// proxies are in the file of a proxy the server was not switched to, and say
/// what the setting says.
///
/// Where the server names none and the configuration of the new proxy names a
/// list as Oxploy wrote it ([`WrittenProxies`]), that list is taken out the
/// same way, as the `PUT` on the traffic of the server does for an emptied
/// list (OBS-039): the container the switch then starts reads it, so the
/// proxy takes `X-Forwarded-For` from what is saved, nothing, and from nothing
/// else. A list the admin wrote by hand is left as it is. What the new proxy
/// names now is kept by [`keep_switch`] with the choice.
///
/// What comes of the access log is kept by [`keep_switch`] too, where the
/// proxy of the server is stored.
///
/// # Errors
///
/// [`InfraError`] when the settings cannot be read, the server cannot be
/// asked, the first config of the new proxy cannot be written, the trusted
/// proxies cannot be written into its configuration or taken out of it, or
/// the static configuration of Traefik does not parse or cannot be written.
#[instrument(skip_all, fields(local = ctx.is_local(), left = %left, proxy = %proxy_type))]
pub async fn follow_switch(
    db: &DatabaseConnection,
    ctx: &ServerContext,
    server_id: Option<&str>,
    left: ProxyType,
    proxy_type: ProxyType,
    data_dir: &str,
) -> Result<Option<SwitchedLog>, InfraError> {
    let setting = setting_of(db, server_id).await.map_err(|e| {
        InfraError::OperationFailed(format!(
            "the traffic settings of the server could not be read: {e}"
        ))
    })?;
    let Some(setting) = setting else {
        return Ok(None);
    };
    let counted = setting.enabled && proxy_type != ProxyType::None;
    // Where the switch of the request log keeps the log in and nothing is
    // counted, Traefik gets its `accessLog` block all the same, for the pages
    // of the panel (OBS-034).
    let block_in = proxy_type == ProxyType::Traefik && (counted || setting.request_log_on);
    let taken_out = takes_out(&setting, left);
    let trusted = SwitchedProxies::of(&setting, proxy_type);
    if !counted && !block_in && !taken_out && trusted.is_none() {
        return Ok(None);
    }
    let mut switched =
        SwitchedLog { log_offset: None, change: AccessLogChange::Unchanged, trusted_proxies: None };
    if counted {
        switched.log_offset = Some(log_size(ctx, &access_log_path_of(proxy_type, data_dir)).await?);
    }
    if block_in || trusted.is_some() {
        let file = if proxy_type == ProxyType::Caddy { "Caddyfile" } else { "traefik.yml" };
        let into = [
            block_in.then_some("to turn its access log on in"),
            trusted.as_ref().map(|proxies| {
                if proxies.trusted.is_empty() {
                    "to take its trusted proxies out of"
                } else {
                    "to name its trusted proxies in"
                }
            }),
        ]
        .into_iter()
        .flatten()
        .collect::<Vec<_>>()
        .join(" and ");
        let proxy = crate::proxy_routes::proxy_of(proxy_type);
        crate::proxy_routes::write_initial_config(ctx, proxy.as_ref(), data_dir)
            .await
            .map_err(|e| {
                InfraError::OperationFailed(format!(
                    "the first config of {proxy_type} could not be written, so there is no {file} {into}: {e}"
                ))
            })?;
    }
    if let Some(trusted) = &trusted {
        set_trusted_proxies(ctx, proxy_type, data_dir, &trusted.trusted, &trusted.written).await?;
        switched.trusted_proxies = Some(trusted.written_into(proxy_type));
    }
    if block_in {
        switched.change = set_access_log(db, ctx, proxy_type, data_dir, true, false).await?;
    }
    if taken_out {
        switched.change =
            set_access_log(db, ctx, ProxyType::Traefik, data_dir, false, true).await?;
    }
    Ok(Some(switched))
}

/// Keep what a switch of proxy came to for the access log of a server
/// (OBS-029, OBS-033), and for the trusted proxies in the configuration of
/// the new proxy (OBS-039).
///
/// That is where the log of its new proxy is counted from, where anything is
/// counted from the switch on, whether the switch put the `accessLog` block
/// into `traefik.yml` or took out the one Oxploy wrote, and which trusted
/// proxies the configuration of the new proxy names as Oxploy wrote them last.
///
/// To be written in the transaction that stores the proxy the server routes
/// through now, as `POST /servers/{id}/proxy` does: the collector reads the
/// two apart, and where they disagree it reads one log from where the other
/// ended. It comes after [`keep_left_log`], which keeps where the log of the
/// proxy the server leaves was left before this moves the offset.
///
/// The trusted proxies are kept for the new proxy alone: what the row keeps
/// is read again under a lock, so a list written for another proxy since the
/// switch read it stays.
///
/// # Errors
///
/// [`DbErr`] when the row cannot be written, or the server has no settings
/// any more.
pub async fn keep_switch<C: ConnectionTrait>(
    db: &C,
    server_id: Option<&str>,
    switched: SwitchedLog,
) -> Result<(), DbErr> {
    let mut update = server_traffic::Entity::update_many()
        .col_expr(server_traffic::Column::UpdatedAt, Expr::current_timestamp().into());
    if let Some(log_offset) = switched.log_offset {
        update = update.col_expr(
            server_traffic::Column::LogOffset,
            Expr::value(i64::try_from(log_offset).unwrap_or(i64::MAX)),
        );
    }
    match switched.change {
        AccessLogChange::Added => {
            update = update.col_expr(server_traffic::Column::AccessLogAdded, true.into());
        }
        AccessLogChange::Removed => {
            update = update.col_expr(server_traffic::Column::AccessLogAdded, false.into());
        }
        AccessLogChange::Unchanged => {}
    }
    if let Some(written) = &switched.trusted_proxies {
        let saved = server_traffic::Entity::find_by_id(setting_key(server_id).to_owned())
            .lock_exclusive()
            .one(db)
            .await?;
        // Where the settings are gone, the update below says so.
        if let Some(saved) = saved {
            let mut kept = WrittenProxies::kept(&saved);
            kept.note(written);
            update = update.col_expr(
                server_traffic::Column::TrustedProxiesWritten,
                Expr::value(kept.column()),
            );
        }
    }
    let kept =
        update.filter(server_traffic::Column::ServerId.eq(setting_key(server_id))).exec(db).await?;
    if kept.rows_affected == 0 {
        return Err(DbErr::RecordNotFound(format!(
            "the server has no settings of traffic analytics any more ({})",
            setting_key(server_id)
        )));
    }
    Ok(())
}

/// Where the access log of a proxy a server left at a switch was left
/// (OBS-032): to be read once more when the hour of the switch has closed.
///
/// Kept for a server in `server_traffic.left_logs`, in the order of the
/// switches, as [`keep_left_log`] puts them there.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LeftLog {
    /// The proxy that wrote the log.
    pub proxy: ProxyType,
    /// How many bytes of it were counted, or gone past, before the switch.
    pub offset: u64,
    /// The hour of the switch: the log is read once more once it has closed.
    pub hour: DateTime<Utc>,
}

impl LeftLog {
    /// The logs kept for a server. One that does not parse is left out, and
    /// goes when the rest is written.
    fn kept(setting: &server_traffic::Model) -> Vec<Self> {
        setting.left_logs.as_array().map_or_else(Vec::new, |logs| {
            logs.iter().filter_map(|log| serde_json::from_value(log.clone()).ok()).collect()
        })
    }

    /// Whether a log kept for a server has an hour that closed.
    fn any_due(setting: &server_traffic::Model, open_hour: DateTime<Utc>) -> bool {
        Self::kept(setting).iter().any(|log| log.hour < open_hour)
    }

    /// The logs kept for a server whose hour has closed, each with the byte
    /// what it counts ends at.
    ///
    /// A log is counted from where it was left to where the next of its proxy
    /// is counted from: the log a later switch of the same proxy left, or,
    /// where the server routes through that proxy again, where its log is
    /// counted from now. The log of a proxy the server left for good has
    /// nothing after it that is counted, so it is read to the end of what has
    /// closed.
    fn due(
        setting: &server_traffic::Model,
        proxy_type: ProxyType,
        open_hour: DateTime<Utc>,
    ) -> Vec<(Self, u64)> {
        let logs = Self::kept(setting);
        logs.iter()
            .enumerate()
            .filter(|(_, log)| log.hour < open_hour)
            .map(|(at, log)| {
                let end = logs[at + 1..].iter().find(|later| later.proxy == log.proxy).map_or_else(
                    || {
                        if log.proxy == proxy_type {
                            u64::try_from(setting.log_offset).unwrap_or(0)
                        } else {
                            u64::MAX
                        }
                    },
                    |later| later.offset,
                );
                (*log, end)
            })
            .collect()
    }

    /// This log, counted to `offset`: where a pass stopped before it was done.
    fn counted_to(self, offset: u64) -> Self {
        Self { offset, ..self }
    }

    /// The logs as `server_traffic.left_logs` keeps them.
    fn column(logs: &[Self]) -> serde_json::Value {
        serde_json::Value::Array(
            logs.iter()
                .map(|log| serde_json::to_value(log).unwrap_or(serde_json::Value::Null))
                .collect(),
        )
    }
}

/// Keep where the access log of the proxy a server leaves was left, to be
/// read once more when the hour of the switch has closed (OBS-032).
///
/// Nothing where the analytics of the server are off, where it has no
/// settings, or where it leaves `none`, which has no access log of Oxploy's:
/// a server that switches to `none` keeps one, since the log its proxy wrote
/// is still there to be read.
///
/// To be written in the transaction that stores the proxy the server routes
/// through now, as `POST /servers/{id}/proxy` does, and before [`keep_switch`]
/// moves the offset to the log of the new proxy. The row is locked and read
/// there, so the offset kept is the one the collector last kept: a pass that
/// counted the log since is written first, and its lines are not kept twice.
///
/// # Errors
///
/// [`DbErr`] when the row cannot be read or written.
#[instrument(skip_all, fields(server = setting_key(server_id), proxy = %left))]
pub async fn keep_left_log<C: ConnectionTrait>(
    db: &C,
    server_id: Option<&str>,
    left: ProxyType,
    switched_at: DateTime<Utc>,
) -> Result<(), DbErr> {
    if left == ProxyType::None {
        return Ok(());
    }
    let saved = server_traffic::Entity::find_by_id(setting_key(server_id).to_owned())
        .lock_exclusive()
        .one(db)
        .await?;
    // Where the analytics are off no log is counted, so none is left behind.
    let Some(saved) = saved.filter(|saved| saved.enabled) else {
        return Ok(());
    };
    let mut logs = LeftLog::kept(&saved);
    logs.push(LeftLog {
        proxy: left,
        offset: u64::try_from(saved.log_offset).unwrap_or(0),
        hour: Grain::Hourly.truncate(switched_at),
    });
    server_traffic::Entity::update_many()
        .col_expr(server_traffic::Column::LeftLogs, Expr::value(LeftLog::column(&logs)))
        .col_expr(server_traffic::Column::UpdatedAt, Expr::current_timestamp().into())
        .filter(server_traffic::Column::ServerId.eq(setting_key(server_id)))
        .exec(db)
        .await?;
    Ok(())
}

/// Make the running proxy of a server read its configuration again.
///
/// Traefik reads its static configuration when it starts, so its container
/// is started again. Caddy is asked to reload through its admin API, which
/// costs no connection.
///
/// # Errors
///
/// [`InfraError`] when the daemon refused, or Caddy did not take its files
/// again. A proxy that has no container there is not an error: it is not
/// running on that server, and reads the configuration when it next starts.
#[instrument(skip_all, fields(local = ctx.is_local(), proxy = %proxy_type))]
pub async fn reload_proxy(ctx: &ServerContext, proxy_type: ProxyType) -> Result<bool, InfraError> {
    match proxy_type {
        ProxyType::Traefik => {
            match ctx
                .docker()
                .restart_container(oxploy_traefik::TRAEFIK_CONTAINER_NAME, Some(10))
                .await
            {
                Ok(()) => Ok(true),
                Err(e) if crate::proxy_ops::is_no_container(&e) => Ok(false),
                Err(e) => Err(e),
            }
        }
        ProxyType::Caddy => {
            let run = ctx
                .docker()
                .exec_in_container(
                    crate::proxy_routes::proxy_of(proxy_type).container_name(),
                    "sh",
                    oxploy_caddy::routes::RELOAD_COMMAND,
                )
                .await;
            match run {
                Ok(run) if run.exit_code == 0 => Ok(true),
                Ok(run) => {
                    let said = if run.stderr.trim().is_empty() {
                        run.stdout.trim().to_owned()
                    } else {
                        run.stderr.trim().to_owned()
                    };
                    Err(InfraError::OperationFailed(format!(
                        "caddy reload ended with {} and Caddy still serves what it last read: {said}",
                        run.exit_code
                    )))
                }
                Err(e) if crate::proxy_ops::is_no_container(&e) => Ok(false),
                Err(e) => Err(e),
            }
        }
        ProxyType::None => Ok(false),
    }
}

/// A visitor's hash is keyed with the data key of the panel, where one is
/// configured.
fn data_key() -> Option<Vec<u8>> {
    let hex = std::env::var("OXPLOY_DATA_KEY").ok()?;
    oxploy_auth::parse_key(&hex).ok().filter(|key| !key.is_empty())
}

/// What one read of the access log comes to.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Collected {
    /// The rows to write, each with the resource it is for.
    pub rows: Vec<(Target, RollupRow)>,
    /// Where to read on from: after the last line that was taken.
    pub offset: u64,
}

/// How the proxy of a server writes its access log: each a JSON line, with
/// names of its own.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LogFormat {
    /// The log of Traefik.
    Traefik,
    /// The log of Caddy.
    Caddy,
}

impl LogFormat {
    /// The format the proxy writes; a server routing through none has none,
    /// and reads as one of Traefik.
    #[must_use]
    pub const fn of(proxy_type: ProxyType) -> Self {
        match proxy_type {
            ProxyType::Traefik | ProxyType::None => Self::Traefik,
            ProxyType::Caddy => Self::Caddy,
        }
    }

    /// The request one line tells of, in this format. Traefik's takes the
    /// visitor from `X-Forwarded-For` behind one of `trusted`; Caddy's
    /// already names it in `client_ip`.
    fn parse(self, line: &str, trusted: &[TrustedProxy]) -> Option<TrafficEvent> {
        match self {
            Self::Traefik => TrafficEvent::from_traefik_line(line, trusted),
            Self::Caddy => TrafficEvent::from_caddy_line(line),
        }
    }
}

/// How the lines of an access log are counted.
#[derive(Debug, Clone, Copy)]
pub struct LineReader<'a> {
    /// Which proxy wrote the log.
    pub format: LogFormat,
    /// The hour that is still open: a line of it, or after it, is left in
    /// the log until the hour has closed.
    pub open_hour: DateTime<Utc>,
    /// The first hour still kept: a line of before it counts nowhere.
    pub kept_from: DateTime<Utc>,
    /// Which resource serves which host.
    pub hosts: &'a Hosts,
    /// How an address is kept.
    pub ip_mode: IpMode,
    /// The key of a visitor's hash.
    pub pepper: Option<&'a [u8]>,
    /// The country database, where the user put one.
    pub geoip: Option<&'a GeoIp>,
    /// The proxies whose `X-Forwarded-For` the log is believed from
    /// (OBS-027).
    pub trusted_proxies: &'a [TrustedProxy],
    /// The byte what this read counts ends at, where another counts on from
    /// there: a line that ends past it is left to that one. The log of the
    /// proxy a server routes through is counted to its end.
    pub until: u64,
}

impl LineReader<'_> {
    /// Count the complete lines of `chunk`, which is what the log holds
    /// from its byte `start`.
    ///
    /// Lines are taken in order up to the first that was taken in the hour
    /// that is still open, or that tells of no time: nothing after it is
    /// taken this time, so an hour is written once, whole. A last line cut
    /// in two by the read is left for the next one. A request for a host no
    /// resource of Oxploy serves is gone past without being counted.
    #[must_use]
    pub fn read(&self, chunk: &[u8], start: u64) -> Collected {
        let mut rollups: BTreeMap<Target, Rollup> = BTreeMap::new();
        let mut taken = 0usize;
        let mut at = 0usize;
        while let Some(newline) = chunk[at..].iter().position(|byte| *byte == b'\n') {
            let end = at + newline + 1;
            // A line that ends past `until` is counted by the read that
            // starts there.
            if u64::try_from(end).unwrap_or(u64::MAX) > self.until.saturating_sub(start) {
                break;
            }
            let line = std::str::from_utf8(&chunk[at..at + newline]).unwrap_or_default();
            let Some(event) = self.format.parse(line, self.trusted_proxies) else {
                at = end;
                taken = end;
                continue;
            };
            if event.at >= self.open_hour {
                break;
            }
            at = end;
            if event.at < self.kept_from {
                taken = end;
                continue;
            }
            if let Some(target) = self.hosts.find(&event.host) {
                rollups.entry(target.clone()).or_default().add(
                    &event,
                    self.ip_mode,
                    self.pepper,
                    self.geoip,
                );
            }
            taken = end;
        }
        Collected {
            rows: rollups
                .into_iter()
                .flat_map(|(target, mut rollup)| {
                    rollup.take_rows().into_iter().map(move |row| (target.clone(), row))
                })
                .collect(),
            offset: start + u64::try_from(taken).unwrap_or(u64::MAX),
        }
    }
}

/// Quote a path for a shell on the server, as
/// [`ServerContext::write_file_atomic`] does.
fn quote(text: &str) -> String {
    format!("'{}'", text.replace('\'', "'\\''"))
}

/// Read what the access log holds from its byte `offset`, up to
/// [`READ_CHUNK_BYTES`]: how long the file is, and those bytes. `None` where
/// the server has no access log.
///
/// # Errors
///
/// [`InfraError`] when the server cannot be asked, or answers with an error.
#[instrument(skip_all, fields(path = %path.display(), offset, local = ctx.is_local()))]
pub async fn read_log(
    ctx: &ServerContext,
    path: &Path,
    offset: u64,
) -> Result<Option<(u64, Vec<u8>)>, InfraError> {
    let file = quote(&path.to_string_lossy());
    let command = format!(
        "f={file}; if [ ! -f \"$f\" ]; then echo none; exit 0; fi; wc -c < \"$f\"; tail -c +{} \"$f\" | head -c {}",
        offset.saturating_add(1),
        READ_CHUNK_BYTES
    );
    let out = ctx.executor().exec(&command).await?;
    if out.exit_code != 0 {
        return Err(InfraError::OperationFailed(format!(
            "the access log could not be read (exit {}): {}",
            out.exit_code,
            out.stderr.trim()
        )));
    }
    let (first, rest) = out.stdout.split_once('\n').ok_or_else(|| {
        InfraError::OperationFailed("the length of the access log could not be read".to_owned())
    })?;
    if first.trim() == "none" {
        return Ok(None);
    }
    let size = first.trim().parse::<u64>().map_err(|_| {
        InfraError::OperationFailed(format!(
            "the length of the access log is not a number: {first}"
        ))
    })?;
    Ok(Some((size, rest.as_bytes().to_vec())))
}

/// How long the access log at `path` is on a server; `0` where there is
/// none.
///
/// # Errors
///
/// [`InfraError`] when the server cannot be asked, or answers with an error.
#[instrument(skip_all, fields(path = %path.display(), local = ctx.is_local()))]
pub async fn log_size(ctx: &ServerContext, path: &Path) -> Result<u64, InfraError> {
    let file = quote(&path.to_string_lossy());
    let command = format!("f={file}; if [ ! -f \"$f\" ]; then echo 0; exit 0; fi; wc -c < \"$f\"");
    let out = ctx.executor().exec(&command).await?;
    if out.exit_code != 0 {
        return Err(InfraError::OperationFailed(format!(
            "the length of the access log could not be read (exit {}): {}",
            out.exit_code,
            out.stderr.trim()
        )));
    }
    Ok(out.stdout.trim().parse::<u64>().unwrap_or(0))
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

/// An hourly row of a [`RollupRow`], as it is kept for a server.
fn model_of(server_key: &str, target: &Target, row: &RollupRow) -> traffic_rollup::ActiveModel {
    let counters = row.counters;
    traffic_rollup::ActiveModel {
        server_id: Set(server_key.to_owned()),
        resource_type: Set(target.resource_type.clone()),
        resource_id: Set(target.resource_id.clone()),
        grain: Set(Grain::Hourly.as_str().to_owned()),
        bucket: Set(time_of(row.bucket)),
        dimension: Set(row.dimension.as_str().to_owned()),
        value: Set(row.value.clone()),
        requests: Set(counters.requests),
        bytes_in: Set(counters.bytes_in),
        bytes_out: Set(counters.bytes_out),
        s2xx: Set(counters.s2xx),
        s3xx: Set(counters.s3xx),
        s4xx: Set(counters.s4xx),
        s5xx: Set(counters.s5xx),
        duration_ms_sum: Set(counters.duration_ms_sum),
        folded: Set(false),
        updated_at: Set(time::OffsetDateTime::now_utc()),
    }
}

/// A daily row of a [`RollupRow`], as it is kept for a server.
fn daily_model_of(
    server_key: &str,
    target: &Target,
    row: &RollupRow,
) -> traffic_rollup::ActiveModel {
    let counters = row.counters;
    traffic_rollup::ActiveModel {
        server_id: Set(server_key.to_owned()),
        resource_type: Set(target.resource_type.clone()),
        resource_id: Set(target.resource_id.clone()),
        grain: Set(Grain::Daily.as_str().to_owned()),
        bucket: Set(time_of(row.bucket)),
        dimension: Set(row.dimension.as_str().to_owned()),
        value: Set(row.value.clone()),
        requests: Set(counters.requests),
        bytes_in: Set(counters.bytes_in),
        bytes_out: Set(counters.bytes_out),
        s2xx: Set(counters.s2xx),
        s3xx: Set(counters.s3xx),
        s4xx: Set(counters.s4xx),
        s5xx: Set(counters.s5xx),
        duration_ms_sum: Set(counters.duration_ms_sum),
        folded: Set(true),
        updated_at: Set(time::OffsetDateTime::now_utc()),
    }
}

/// The row as the database keeps it, as a [`RollupRow`].
fn row_of(model: &traffic_rollup::Model) -> RollupRow {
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

/// Add to a row that is there, and make none where there is none already.
fn add_up() -> OnConflict {
    use traffic_rollup::Column as C;
    let mut conflict = OnConflict::columns([
        C::ServerId,
        C::ResourceType,
        C::ResourceId,
        C::Grain,
        C::Bucket,
        C::Dimension,
        C::Value,
    ]);
    for column in
        [C::Requests, C::BytesIn, C::BytesOut, C::S2xx, C::S3xx, C::S4xx, C::S5xx, C::DurationMsSum]
    {
        conflict.value(
            column,
            Expr::cust(format!("traffic_rollup.{}", column.as_str()))
                .add(Expr::cust(format!("EXCLUDED.{}", column.as_str()))),
        );
    }
    conflict.value(C::Folded, false).value(C::UpdatedAt, Expr::current_timestamp()).to_owned()
}

/// Add rows to those that are there for a server, and make none where there
/// is none already.
async fn add_rows<C: ConnectionTrait>(
    db: &C,
    server_key: &str,
    rows: &[(Target, RollupRow)],
) -> JobResult<()> {
    let models: Vec<traffic_rollup::ActiveModel> =
        rows.iter().map(|(target, row)| model_of(server_key, target, row)).collect();
    for chunk in models.chunks(INSERT_CHUNK) {
        traffic_rollup::Entity::insert_many(chunk.iter().cloned())
            .on_conflict(add_up())
            .exec(db)
            .await?;
    }
    Ok(())
}

/// Write what was read of a server: its rows, added to those that are
/// there, and the offset to read on from, in one transaction.
///
/// The offset moves only from where the pass read it, `setting.log_offset`:
/// one moved meanwhile is that of another log, as after a switch of proxy
/// ([`follow_switch`]), and what was read of the old one is not kept.
///
/// # Errors
///
/// [`JobError::Database`] when nothing could be written; the transaction is
/// then dropped, and the offset stays where it was, so the same lines are
/// read again. The same when the offset was moved meanwhile, or the settings
/// of the server are gone: nothing is written then.
#[instrument(skip_all, fields(server = setting.server_id, rows = read.rows.len(), offset = read.offset))]
async fn keep(
    db: &DatabaseConnection,
    setting: &server_traffic::Model,
    read: &Collected,
) -> JobResult<()> {
    let tx = db.begin().await?;
    add_rows(&tx, &setting.server_id, &read.rows).await?;
    let offset = i64::try_from(read.offset).unwrap_or(i64::MAX);
    let moved = server_traffic::Entity::update_many()
        .col_expr(server_traffic::Column::LogOffset, Expr::value(offset))
        .col_expr(server_traffic::Column::CollectedAt, Expr::current_timestamp().into())
        .col_expr(server_traffic::Column::UpdatedAt, Expr::current_timestamp().into())
        .filter(server_traffic::Column::ServerId.eq(setting.server_id.as_str()))
        .filter(server_traffic::Column::LogOffset.eq(setting.log_offset))
        .exec(&tx)
        .await?;
    if moved.rows_affected != 1 {
        return Err(JobError::Other(
            "the access log is counted from another place since this pass read it, as after a switch of proxy, or the settings of the server are gone; what was read is not kept"
                .to_owned(),
        ));
    }
    tx.commit().await?;
    Ok(())
}

/// What one pass read of a log a switch left behind (OBS-032).
#[derive(Debug)]
struct LeftRead {
    /// The log, as the pass read it kept.
    log: LeftLog,
    /// What is to be kept; `None` where nothing is.
    counted: Option<Collected>,
    /// Whether the log has nothing more to take this pass: it is forgotten
    /// then, and left from where the pass got to else.
    complete: bool,
}

/// Write what was read of a log a switch left behind (OBS-032), and forget
/// that log, in one transaction. Where the pass did not get to the end of
/// it, the log is left from where the pass got to instead, and read on from
/// there.
///
/// The row is locked and read again, and the log is found in what is kept by
/// what the pass read of it: a log a switch kept since stays, and where this
/// one is gone already, as where the analytics were turned off or on again,
/// nothing is written. As in [`keep`], where the offset of the server moved
/// since the pass read it, the server switched proxy since, and where each
/// log counts to was not what the pass took it to be: nothing is written
/// then. So this is to come before [`keep`], which moves that offset.
///
/// # Errors
///
/// [`JobError::Database`] when nothing could be written, the offset moved
/// meanwhile, or the settings of the server are gone; the transaction is then
/// dropped, the log stays kept, and it is read again next pass.
#[instrument(skip_all, fields(server = setting.server_id, rows = read.counted.as_ref().map_or(0, |counted| counted.rows.len()), offset = read.log.offset))]
async fn keep_left(
    db: &DatabaseConnection,
    setting: &server_traffic::Model,
    read: &LeftRead,
) -> JobResult<()> {
    let tx = db.begin().await?;
    let saved = server_traffic::Entity::find_by_id(setting.server_id.clone())
        .lock_exclusive()
        .one(&tx)
        .await?
        .ok_or_else(|| {
            JobError::Other(format!(
                "the settings of the server are gone ({}), so what was read of a log it left behind is not kept",
                setting.server_id
            ))
        })?;
    if saved.log_offset != setting.log_offset {
        return Err(JobError::Other(
            "the access log is counted from another place since this pass read it, as after a switch of proxy; what was read of a log it left behind is not kept"
                .to_owned(),
        ));
    }
    let mut logs = LeftLog::kept(&saved);
    let Some(at) = logs.iter().position(|log| *log == read.log) else {
        return Ok(());
    };
    if read.complete {
        logs.remove(at);
    } else {
        logs[at] = read
            .log
            .counted_to(read.counted.as_ref().map_or(read.log.offset, |counted| counted.offset));
    }
    if let Some(counted) = &read.counted {
        add_rows(&tx, &setting.server_id, &counted.rows).await?;
    }
    server_traffic::Entity::update_many()
        .col_expr(server_traffic::Column::LeftLogs, Expr::value(LeftLog::column(&logs)))
        .col_expr(server_traffic::Column::UpdatedAt, Expr::current_timestamp().into())
        .filter(server_traffic::Column::ServerId.eq(setting.server_id.as_str()))
        .exec(&tx)
        .await?;
    tx.commit().await?;
    Ok(())
}

/// What one pass holds for every server.
#[derive(Debug, Clone, Copy)]
struct Pass<'a> {
    /// The hour that is still open.
    open_hour: DateTime<Utc>,
    /// The first hour still kept.
    kept_from: DateTime<Utc>,
    /// The data dir, the same on every server as on the panel.
    data_dir: &'a str,
    /// Which resource serves which host.
    hosts: &'a Hosts,
    /// The key of a visitor's hash.
    pepper: Option<&'a [u8]>,
}

/// How the lines of an access log of a server are counted: as its settings
/// and the pass say, in the format of `format`, to the byte `until`.
fn reader_of<'a>(
    setting: &server_traffic::Model,
    pass: &Pass<'a>,
    geoip: Option<&'a GeoIp>,
    trusted_proxies: &'a [TrustedProxy],
    format: LogFormat,
    until: u64,
) -> LineReader<'a> {
    LineReader {
        format,
        open_hour: pass.open_hour,
        kept_from: pass.kept_from,
        hosts: pass.hosts,
        ip_mode: IpMode::parse(&setting.ip_mode).unwrap_or_default(),
        pepper: pass.pepper,
        geoip,
        trusted_proxies,
        until,
    }
}

/// Read a log on a server from its byte `since` and count it, up to
/// [`READS_PER_PASS`] reads: what is to be kept, `None` where there is
/// nothing new to write, and whether the log has nothing more to take this
/// pass, which is so where a read took nothing, or there is no log.
///
/// # Errors
///
/// [`InfraError`] when the server cannot be asked, or answers with an error.
#[instrument(skip_all, fields(path = %path.display(), offset = since, local = ctx.is_local()))]
async fn count_log(
    ctx: &ServerContext,
    reader: &LineReader<'_>,
    path: &Path,
    since: u64,
) -> Result<(Option<Collected>, bool), InfraError> {
    let mut collected = Collected { rows: Vec::new(), offset: since };
    let mut complete = false;
    for _ in 0..READS_PER_PASS {
        let Some((size, chunk)) = read_log(ctx, path, collected.offset).await? else {
            complete = true;
            break;
        };
        if size < collected.offset {
            // The log was cut short, emptied, or rolled into another file, as
            // Caddy does: read it from its start.
            collected.offset = 0;
            continue;
        }
        let read = reader.read(&chunk, collected.offset);
        if read.offset == collected.offset {
            complete = true;
            break;
        }
        collected.rows.extend(read.rows);
        collected.offset = read.offset;
    }
    let kept = (!collected.rows.is_empty() || collected.offset != since).then_some(collected);
    Ok((kept, complete))
}

/// Read the access log of the proxy a server routes through from where it
/// was left, and count it: `None` where there is nothing new to write.
///
/// # Errors
///
/// [`InfraError`] when the server cannot be asked, or answers with an error.
async fn collect_on(
    ctx: &ServerContext,
    setting: &server_traffic::Model,
    pass: &Pass<'_>,
    geoip: Option<&GeoIp>,
    proxy_type: ProxyType,
) -> Result<Option<Collected>, InfraError> {
    let trusted = trusted_proxies_of(setting);
    let reader = reader_of(setting, pass, geoip, &trusted, LogFormat::of(proxy_type), u64::MAX);
    let path = access_log_path_of(proxy_type, pass.data_dir);
    let since = u64::try_from(setting.log_offset).unwrap_or(0);
    let (read, _) = count_log(ctx, &reader, &path, since).await?;
    Ok(read)
}

/// Read the logs a switch left behind on a server, each once its hour has
/// closed (OBS-032): what is to be kept of each.
///
/// They are read in the order of their switches, since where each counts to
/// is where the next of its proxy counts from. From the first that cannot be
/// read on they wait for the next pass; the log of the proxy the server
/// routes through now is read all the same.
async fn collect_left_on(
    ctx: &ServerContext,
    setting: &server_traffic::Model,
    pass: &Pass<'_>,
    geoip: Option<&GeoIp>,
    proxy_type: ProxyType,
) -> Vec<LeftRead> {
    let trusted = trusted_proxies_of(setting);
    let mut read = Vec::new();
    for (log, until) in LeftLog::due(setting, proxy_type, pass.open_hour) {
        let format = LogFormat::of(log.proxy);
        let reader = reader_of(setting, pass, geoip, &trusted, format, until);
        let path = access_log_path_of(log.proxy, pass.data_dir);
        let counted = count_log(ctx, &reader, &path, log.offset).await;
        match counted {
            Ok((counted, complete)) => read.push(LeftRead { log, counted, complete }),
            Err(e) => {
                warn!(server = %setting.server_id, error = %e, "traffic analytics: a log a switch left behind could not be read; it is read from the same place next pass, and the logs of the switches after it wait for that pass");
                break;
            }
        }
    }
    read
}

/// What one pass read on a server.
#[derive(Debug)]
struct ServerRead {
    /// Of the access log of the proxy the server routes through now, as
    /// [`collect_on`] answers; `Err` where it could not be read, so nothing
    /// of it is kept. A server routing through none has none.
    current: Result<Option<Collected>, InfraError>,
    /// Of the logs a switch left behind whose hour has closed (OBS-032).
    left: Vec<LeftRead>,
}

/// Reach a server through its [`ServerContext`], read the logs it has there
/// and close the context, whatever came of them.
///
/// # Errors
///
/// [`InfraError`] when the server cannot be reached.
async fn collect(
    db: &DatabaseConnection,
    server_id: Option<&str>,
    setting: &server_traffic::Model,
    pass: &Pass<'_>,
    geoip: Option<&GeoIp>,
    proxy_type: ProxyType,
) -> Result<ServerRead, InfraError> {
    let ctx = ServerContext::resolve(db, server_id).await?;
    let left = collect_left_on(&ctx, setting, pass, geoip, proxy_type).await;
    let current = if proxy_type == ProxyType::None {
        Ok(None)
    } else {
        collect_on(&ctx, setting, pass, geoip, proxy_type).await
    };
    ctx.close().await;
    Ok(ServerRead { current, left })
}

/// Add the hours that closed since the last pass into the daily rows of
/// their days.
///
/// The daily rows of a day are made again from every hour of it, so an hour
/// that gets a late line after it was folded is taken into account the next
/// time. Each day is redone in one transaction.
///
/// # Errors
///
/// [`JobError::Database`] when a day could not be read or written; the days
/// after it are left for the next pass.
#[instrument(skip_all)]
pub async fn fold_closed_days(db: &DatabaseConnection, open_hour: DateTime<Utc>) -> JobResult<u64> {
    use traffic_rollup::Column as C;
    let pending: Vec<traffic_rollup::Model> = traffic_rollup::Entity::find()
        .filter(C::Grain.eq(Grain::Hourly.as_str()))
        .filter(C::Folded.eq(false))
        .filter(C::Bucket.lt(time_of(open_hour)))
        .all(db)
        .await?;
    let mut days = BTreeSet::new();
    for row in pending {
        let target = Target { resource_type: row.resource_type, resource_id: row.resource_id };
        days.insert((row.server_id, target, Grain::Daily.truncate(chrono_of(row.bucket))));
    }
    let mut folded = 0u64;
    for (server_key, target, day) in days {
        let next = day + TimeDelta::days(1);
        let scope = Condition::all()
            .add(C::ServerId.eq(server_key.as_str()))
            .add(C::ResourceType.eq(target.resource_type.as_str()))
            .add(C::ResourceId.eq(target.resource_id.as_str()));
        let in_day =
            Condition::all().add(C::Bucket.gte(time_of(day))).add(C::Bucket.lt(time_of(next)));
        let hours_of_day =
            Condition::all().add(C::Grain.eq(Grain::Hourly.as_str())).add(in_day.clone());
        let tx = db.begin().await?;
        let hours = traffic_rollup::Entity::find()
            .filter(scope.clone())
            .filter(hours_of_day.clone())
            .all(&tx)
            .await?;
        if !hours.is_empty() {
            let daily = to_daily(hours.iter().map(row_of));
            traffic_rollup::Entity::delete_many()
                .filter(scope.clone())
                .filter(Condition::all().add(C::Grain.eq(Grain::Daily.as_str())).add(in_day))
                .exec(&tx)
                .await?;
            let models: Vec<traffic_rollup::ActiveModel> =
                daily.iter().map(|row| daily_model_of(&server_key, &target, row)).collect();
            for chunk in models.chunks(INSERT_CHUNK) {
                traffic_rollup::Entity::insert_many(chunk.iter().cloned()).exec(&tx).await?;
            }
        }
        traffic_rollup::Entity::update_many()
            .col_expr(C::Folded, true.into())
            .filter(scope)
            .filter(hours_of_day)
            .exec(&tx)
            .await?;
        tx.commit().await?;
        folded += 1;
    }
    Ok(folded)
}

/// The rows of the servers that are gone: a server is removed without its
/// rows, and `local` is never removed.
fn gone_servers<C>(column: C) -> Condition
where
    C: ColumnTrait + Copy,
{
    let mut select = Query::select();
    select.column(server::Column::ServerId).from(server::Entity);
    let ids = select.take();
    Condition::all().add(column.ne(LOCAL_SERVER)).add(column.not_in_subquery(ids))
}

/// Delete the rows past retention, and those of a server that is gone.
///
/// # Errors
///
/// [`JobError::Database`] when the rows could not be deleted.
#[instrument(skip_all)]
pub async fn prune(db: &DatabaseConnection, now: DateTime<Utc>) -> JobResult<u64> {
    use traffic_rollup::Column as C;
    let stale = Condition::any()
        .add(
            Condition::all()
                .add(C::Grain.eq(Grain::Hourly.as_str()))
                .add(C::Bucket.lt(time_of(Grain::Hourly.retained_from(now)))),
        )
        .add(
            Condition::all()
                .add(C::Grain.eq(Grain::Daily.as_str()))
                .add(C::Bucket.lt(time_of(Grain::Daily.retained_from(now)))),
        );
    let result = traffic_rollup::Entity::delete_many()
        .filter(Condition::any().add(stale).add(gone_servers(C::ServerId)))
        .exec(db)
        .await?;
    let settings = server_traffic::Entity::delete_many()
        .filter(gone_servers(server_traffic::Column::ServerId))
        .exec(db)
        .await?;
    Ok(result.rows_affected.saturating_add(settings.rows_affected))
}

/// The GeoIP database as the collector holds it, opened again where the
/// file changed.
#[derive(Debug, Default)]
struct GeoIpCache {
    /// What is open.
    open: Option<Arc<GeoIp>>,
    /// The file last found unreadable, and how it was then: said once, until
    /// it changes.
    failed: Option<(PathBuf, Option<SystemTime>)>,
}

impl GeoIpCache {
    /// The database under `dir`, where there is one that reads.
    fn current(&mut self, dir: &Path) -> Option<Arc<GeoIp>> {
        let path = database_in(dir)?;
        let modified = std::fs::metadata(&path).and_then(|meta| meta.modified()).ok();
        if let Some(open) = &self.open
            && open.path() == path.as_path()
            && open.modified() == modified
        {
            return Arc::clone(open).into();
        }
        if self.failed.as_ref().is_some_and(|failed| failed == &(path.clone(), modified)) {
            return None;
        }
        match GeoIp::open(&path) {
            Ok(geoip) => {
                self.failed = None;
                let geoip = Arc::new(geoip);
                self.open = Some(Arc::clone(&geoip));
                debug!(path = %path.display(), "traffic analytics: GeoIP database read");
                Some(geoip)
            }
            Err(e) => {
                warn!(error = %e, "traffic analytics: the GeoIP database cannot be read; countries are not looked up");
                self.failed = Some((path, modified));
                self.open = None;
                None
            }
        }
    }
}

/// Reads the access log of every server whose analytics are on, and keeps
/// what it counted.
#[derive(Debug)]
pub struct TrafficCollector {
    /// Set while a pass runs.
    running: AtomicBool,
    /// The GeoIP database.
    geoip: Mutex<GeoIpCache>,
    /// When rows past retention were last pruned.
    pruned_at: Mutex<Option<DateTime<Utc>>>,
}

impl Default for TrafficCollector {
    fn default() -> Self {
        Self {
            running: AtomicBool::new(false),
            geoip: Mutex::new(GeoIpCache::default()),
            pruned_at: Mutex::new(None),
        }
    }
}

impl TrafficCollector {
    /// A collector with nothing read yet.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Read the access log of every server once.
    ///
    /// A server that cannot be reached, or whose log cannot be read, is said
    /// of in the log and left for the next pass: its offset stays, so
    /// nothing of it is lost.
    pub async fn run_pass(&self, db: &DatabaseConnection, data_dir: &str) {
        struct Release<'a>(&'a AtomicBool);
        impl Drop for Release<'_> {
            fn drop(&mut self) {
                self.0.store(false, Ordering::SeqCst);
            }
        }
        if self.running.swap(true, Ordering::SeqCst) {
            warn!("traffic analytics: the pass before has not finished, skipping");
            return;
        }
        let _release = Release(&self.running);

        let now = Utc::now();
        let settings = match server_traffic::Entity::find()
            .filter(server_traffic::Column::Enabled.eq(true))
            .all(db)
            .await
        {
            Ok(settings) => settings,
            Err(e) => {
                warn!(error = %e, "traffic analytics: the settings of the servers could not be read");
                return;
            }
        };
        let hosts = match load_hosts(db).await {
            Ok(hosts) => Some(hosts),
            Err(e) => {
                warn!(error = %e, "traffic analytics: the domains could not be read, so nothing was counted this pass");
                None
            }
        };
        let pepper = data_key();
        let geoip = self.geoip.lock().await.current(&geoip_dir(data_dir));
        let pass = hosts.as_ref().map(|hosts| Pass {
            open_hour: Grain::Hourly.truncate(now),
            kept_from: Grain::Hourly.retained_from(now),
            data_dir,
            hosts,
            pepper: pepper.as_deref(),
        });
        if let Some(pass) = &pass {
            for setting in settings {
                let key = setting.server_id.clone();
                let server_id = (key != LOCAL_SERVER).then_some(key.as_str());
                let proxy_type = crate::proxy_routes::proxy_type_for_server(db, server_id).await;
                if proxy_type == ProxyType::None && !LeftLog::any_due(&setting, pass.open_hour) {
                    debug!(server = %key, "traffic analytics: this server routes through no proxy of Oxploy's, so there is no access log to read");
                    continue;
                }
                let read = tokio::time::timeout(
                    SERVER_TIMEOUT,
                    collect(db, server_id, &setting, pass, geoip.as_deref(), proxy_type),
                )
                .await;
                let read = match read {
                    Ok(Ok(read)) => read,
                    Ok(Err(e)) => {
                        warn!(server = %key, error = %e, "traffic analytics: the access log could not be read; it is read on from the same place next pass");
                        continue;
                    }
                    Err(_) => {
                        warn!(server = %key, secs = SERVER_TIMEOUT.as_secs(), "traffic analytics: the server did not answer in time");
                        continue;
                    }
                };
                // The logs a switch left behind are kept first: `keep_left`
                // is to find the offset where the pass read it, which `keep`
                // moves.
                for left in &read.left {
                    if let Err(e) = keep_left(db, &setting, left).await {
                        warn!(server = %key, error = %e, "traffic analytics: what was read of a log a switch left behind could not be kept; it is read again next pass");
                    }
                }
                match read.current {
                    Ok(Some(read)) => {
                        if let Err(e) = keep(db, &setting, &read).await {
                            warn!(server = %key, error = %e, "traffic analytics: what was read could not be kept; it is read again next pass");
                        }
                    }
                    Ok(None) => {}
                    Err(e) => {
                        warn!(server = %key, error = %e, "traffic analytics: the access log could not be read; it is read on from the same place next pass");
                    }
                }
            }
        }
        if let Err(e) = fold_closed_days(db, Grain::Hourly.truncate(now)).await {
            warn!(error = %e, "traffic analytics: closed hours could not be added up into days this pass");
        }
        let due = self.pruned_at.lock().await.is_none_or(|at| now - at > PRUNE_EVERY);
        if due {
            match prune(db, now).await {
                Ok(rows) => {
                    *self.pruned_at.lock().await = Some(now);
                    debug!(rows, "traffic analytics: rows past retention pruned");
                }
                Err(e) => {
                    warn!(error = %e, "traffic analytics: rows past retention could not be pruned");
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use oxploy_test_support::skip_without_database;
    use sea_orm::ActiveModelTrait;

    fn at(text: &str) -> DateTime<Utc> {
        match DateTime::parse_from_rfc3339(text) {
            Ok(parsed) => parsed.with_timezone(&Utc),
            Err(error) => {
                assert!(false, "unparsable test time {text}: {error}");
                DateTime::<Utc>::UNIX_EPOCH
            }
        }
    }

    fn total_row(bucket: DateTime<Utc>, requests: i64) -> RollupRow {
        RollupRow {
            bucket,
            dimension: Dimension::Total,
            value: String::new(),
            counters: Counters { requests, s2xx: requests, ..Counters::default() },
        }
    }

    async fn stored(
        db: &DatabaseConnection,
    ) -> Vec<oxploy_infra::db::entities::traffic_rollup::Model> {
        match traffic_rollup::Entity::find().all(db).await {
            Ok(rows) => rows,
            Err(error) => {
                assert!(false, "the rollup rows: {error:?}");
                Vec::new()
            }
        }
    }

    #[tokio::test]
    async fn traffic_db_upsert_adds_a_second_read_of_one_hour_to_the_first() {
        if skip_without_database().await {
            return;
        }
        let db = oxploy_test_support::db::create_test_db_core().await;
        let target = Target::application("traffic-it-app");
        let bucket = at("2026-12-01T10:00:00Z");
        let first = add_rows(&db, LOCAL_SERVER, &[(target.clone(), total_row(bucket, 2))]).await;
        assert!(first.is_ok(), "the first read: {first:?}");
        let second = add_rows(&db, LOCAL_SERVER, &[(target, total_row(bucket, 3))]).await;
        assert!(second.is_ok(), "the second read: {second:?}");
        let rows = stored(&db).await;
        assert_eq!(rows.len(), 1, "one row for the hour: {rows:?}");
        assert_eq!(rows[0].requests, 5);
        assert_eq!(rows[0].s2xx, 5);
    }

    #[tokio::test]
    async fn traffic_db_a_day_folds_once_and_prune_drops_what_is_past_retention() {
        if skip_without_database().await {
            return;
        }
        let db = oxploy_test_support::db::create_test_db_core().await;
        let target = Target::application("traffic-it-app");
        let hours = add_rows(
            &db,
            LOCAL_SERVER,
            &[
                (target.clone(), total_row(at("2026-12-01T10:00:00Z"), 2)),
                (target.clone(), total_row(at("2026-12-01T11:00:00Z"), 3)),
            ],
        )
        .await;
        assert!(hours.is_ok(), "the hours of the day: {hours:?}");

        let folded_result = fold_closed_days(&db, at("2026-12-02T00:00:00Z")).await;
        assert!(folded_result.is_ok(), "the closed day folds: {folded_result:?}");
        let folded = folded_result.unwrap_or(0);
        assert_eq!(folded, 1);
        let daily: Vec<_> = stored(&db)
            .await
            .into_iter()
            .filter(|row| row.grain == "daily" && row.dimension == "total")
            .collect();
        assert_eq!(daily.len(), 1, "one daily total: {daily:?}");
        assert_eq!(daily[0].requests, 5);

        let folded_again_result = fold_closed_days(&db, at("2026-12-02T00:00:00Z")).await;
        assert!(folded_again_result.is_ok(), "the day folds again: {folded_again_result:?}");
        let folded_again = folded_again_result.unwrap_or(0);
        assert_eq!(folded_again, 0, "a folded day is not folded twice");
        let daily_again: Vec<_> =
            stored(&db).await.into_iter().filter(|row| row.grain == "daily").collect();
        assert_eq!(daily_again.len(), 1);
        assert_eq!(daily_again[0].requests, 5);

        let old_hour = add_rows(
            &db,
            LOCAL_SERVER,
            &[(target.clone(), total_row(at("2026-01-01T10:00:00Z"), 7))],
        )
        .await;
        assert!(old_hour.is_ok(), "the old hour: {old_hour:?}");
        let old_daily = traffic_rollup::ActiveModel {
            server_id: Set(LOCAL_SERVER.to_owned()),
            resource_type: Set(target.resource_type.clone()),
            resource_id: Set(target.resource_id.clone()),
            grain: Set(Grain::Daily.as_str().to_owned()),
            bucket: Set(time_of(at("2025-01-01T00:00:00Z"))),
            dimension: Set(Dimension::Total.as_str().to_owned()),
            value: Set(String::new()),
            requests: Set(9),
            bytes_in: Set(0),
            bytes_out: Set(0),
            s2xx: Set(9),
            s3xx: Set(0),
            s4xx: Set(0),
            s5xx: Set(0),
            duration_ms_sum: Set(0),
            folded: Set(true),
            updated_at: Set(time::OffsetDateTime::now_utc()),
        };
        let inserted = old_daily.insert(&db).await;
        assert!(inserted.is_ok(), "the old day: {inserted:?}");

        let pruned = prune(&db, at("2026-12-11T12:00:00Z")).await;
        assert!(pruned.is_ok(), "the prune: {pruned:?}");
        let kept = stored(&db).await;
        assert!(
            kept.iter().all(|row| row.requests != 7 && row.requests != 9),
            "what is past retention is gone: {kept:?}"
        );
        assert!(kept.iter().any(|row| row.grain == "daily" && row.requests == 5));
    }

    #[test]
    fn traffic_removing_the_last_trusted_ip_takes_forwarded_headers_out() {
        let config = b"entryPoints:\n  web:\n    address: ':80'\n    forwardedHeaders:\n      trustedIPs: [\"10.55.0.1\"]\n";
        let written = match TrustedProxy::parse("10.55.0.1") {
            Some(proxy) => {
                match with_trusted_ips(Path::new("traefik.yml"), config, &[], &[proxy]) {
                    Ok(Some(written)) => written,
                    Ok(None) => {
                        assert!(false, "something changed");
                        Vec::new()
                    }
                    Err(error) => {
                        assert!(false, "the config rewrites: {error:?}");
                        Vec::new()
                    }
                }
            }
            None => {
                assert!(false, "a proxy");
                Vec::new()
            }
        };
        let text = match String::from_utf8(written) {
            Ok(text) => text,
            Err(error) => {
                assert!(false, "utf8: {error}");
                String::new()
            }
        };
        assert!(!text.contains("forwardedHeaders"), "{text}");
        assert!(!text.contains("10.55.0.1"), "{text}");
    }
}
