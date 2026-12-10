//! A Cloudflare Tunnel made by Oxploy for a server (DNS-015, P09.S30).
//!
//! From a Cloudflare DNS provider (P09.S08) and an SSH hostname under one of
//! its zones, [`make`] creates through the Cloudflare API the tunnel named for
//! the server, or reuses the one of that name, routes the hostname to
//! `ssh://localhost:<port>`, and points a proxied `CNAME` at
//! `<tunnel id>.cfargotunnel.com`. The calls go to the base of the DNS
//! provider API ([`AppState::dns_api_base`]), so a stand-in can check what
//! was sent. The token of the provider does all of it: beside what its
//! records need, it needs `Account → Cloudflare Tunnel → Edit`, and the
//! answer says so where Cloudflare refuses for that.
//!
//! The record is tracked in `managed_dns_record`, with the server named, and
//! goes as a record nobody uses does: deleted at the provider while it is
//! still the one Oxploy made, left alone and only untracked once it was
//! changed by hand. [`delete_tunnel`] takes the tunnel away.

use std::future::Future;
use std::time::Duration;

use oxploy_domain::managed_dns::{
    ManagedDnsStatus, longest_covering, ownership_comment, same_content,
};
use oxploy_infra::db::entities::{dns_provider, dns_provider_zone, managed_dns_record, server};
use sea_orm::{
    ActiveModelTrait, ColumnTrait, DatabaseTransaction, DbErr, EntityTrait, QueryFilter, Set,
    TransactionTrait,
};
use tracing::{instrument, warn};

use super::refused;
use crate::error::ApiError;
use crate::routers::managed_dns::{
    Cloudflare, RemoteRecord, lock_host, remote_record, require_cloudflare_api, retire_record,
};
use crate::routers::panel_domain::reason;
use crate::state::AppState;

/// What a token needs at Cloudflare to manage tunnels.
const TUNNEL_PERMISSION: &str = "Account → Cloudflare Tunnel → Edit";

/// How often a tunnel is asked to go: Cloudflare keeps it while the connector
/// that stops is still connected to it.
const DELETE_ATTEMPTS: u32 = 5;

/// How long before a tunnel is asked to go again.
const DELETE_RETRY_WAIT: Duration = Duration::from_secs(2);

/// The name of the tunnel of a server at Cloudflare.
#[must_use]
pub(super) fn tunnel_name(server_id: &str) -> String {
    format!("oxploy-{server_id}")
}

/// What a tunnel was made to be for a server: its token for the connector,
/// and the record of its hostname, as tracked.
pub(super) struct Made {
    /// The id of the tunnel at Cloudflare.
    pub id: String,
    /// The account it is in.
    pub account_id: String,
    /// The token Cloudflare gives the connector of the tunnel.
    pub token: String,
    /// The record that points the hostname at the tunnel.
    pub record: managed_dns_record::Model,
}

impl std::fmt::Debug for Made {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Made")
            .field("id", &self.id)
            .field("account_id", &self.account_id)
            .field("token", &"<hidden>")
            .field("record", &self.record)
            .finish()
    }
}

/// Why Cloudflare did not do as asked: in its words, and saying what permission
/// a token lacks where it answered as it answers one that may not manage
/// tunnels.
fn refusal(status: u16, body: &serde_json::Value, what: &str) -> ApiError {
    let message = body
        .pointer("/errors/0/message")
        .and_then(serde_json::Value::as_str)
        .unwrap_or("it said nothing");
    let lacks_permission = status == 403 || message.eq_ignore_ascii_case("Authentication error");
    if lacks_permission {
        return ApiError::Upstream(format!(
            "the token of the DNS provider may not {what}, so it lacks the permission \
             {TUNNEL_PERMISSION}: give it that permission at Cloudflare (Cloudflare answered: \
             {message})"
        ));
    }
    ApiError::Upstream(format!("Cloudflare could not {what}: {message}"))
}

/// Whether an answer of the Cloudflare API says it succeeded.
fn succeeded(status: u16, body: &serde_json::Value) -> bool {
    (200..300).contains(&status)
        && body.pointer("/success").and_then(serde_json::Value::as_bool) == Some(true)
}

/// The `result` of a call the Cloudflare API succeeded, and the reason, in
/// Cloudflare's words, when it did not.
async fn answered(
    call: impl Future<Output = Result<(u16, serde_json::Value), ApiError>>,
    what: &str,
) -> Result<serde_json::Value, ApiError> {
    let (status, body) = call.await?;
    if succeeded(status, &body) {
        return Ok(body.pointer("/result").cloned().unwrap_or(serde_json::Value::Null));
    }
    Err(refusal(status, &body, what))
}

/// The zone of a DNS provider that `hostname` is under: the one with the
/// longest name among those a zone sync stored for it, as for a saved domain.
async fn zone_of(
    state: &AppState,
    provider_id: &str,
    provider_name: &str,
    hostname: &str,
) -> Result<dns_provider_zone::Model, ApiError> {
    let zones = dns_provider_zone::Entity::find()
        .filter(dns_provider_zone::Column::ProviderId.eq(provider_id))
        .all(&state.db)
        .await?;
    let longest: Vec<String> =
        longest_covering(zones.iter().map(|zone| zone.name.as_str()), hostname)
            .into_iter()
            .map(str::to_owned)
            .collect();
    zones.into_iter().find(|zone| longest.contains(&zone.name)).ok_or_else(|| {
        refused(
            "ssh_hostname",
            format!(
                "no zone of the DNS provider {provider_name} covers {hostname}: sync its zones \
                 (POST /dns-providers/{provider_id}/sync-zones) if one was added there since, or \
                 use a hostname under one of them"
            ),
        )
    })
}

/// The tunnel `name` in an account, with the token of its connector, created
/// where the account has none of that name. Says whether it was created, since
/// a call that fails after that must take it away again.
async fn find_or_create(
    api: &Cloudflare,
    account_id: &str,
    name: &str,
) -> Result<(String, String, bool), ApiError> {
    let path = format!("/accounts/{account_id}/cfd_tunnel");
    let listed = answered(
        api.call(reqwest::Method::GET, &path, &[("name", name), ("is_deleted", "false")], None),
        "list the tunnels of the account",
    )
    .await?;
    let existing = listed.as_array().and_then(|tunnels| {
        tunnels.iter().find_map(|tunnel| {
            let id = tunnel.get("id")?.as_str()?;
            (tunnel.get("name")?.as_str() == Some(name)).then(|| id.to_owned())
        })
    });
    if let Some(id) = existing {
        let token = token_of(api, account_id, &id).await?;
        return Ok((id, token, false));
    }
    let created = answered(
        api.call(
            reqwest::Method::POST,
            &path,
            &[],
            Some(&serde_json::json!({ "name": name, "config_src": "cloudflare" })),
        ),
        "create the tunnel",
    )
    .await?;
    let Some(id) = created.get("id").and_then(serde_json::Value::as_str) else {
        return Err(ApiError::Upstream(
            "Cloudflare created the tunnel and named no id for it".to_owned(),
        ));
    };
    let token = match created.get("token").and_then(serde_json::Value::as_str) {
        Some(token) if !token.is_empty() => token.to_owned(),
        _ => token_of(api, account_id, id).await?,
    };
    Ok((id.to_owned(), token, true))
}

/// The token Cloudflare gives the connector of a tunnel.
async fn token_of(api: &Cloudflare, account_id: &str, tunnel_id: &str) -> Result<String, ApiError> {
    let token = answered(
        api.call(
            reqwest::Method::GET,
            &format!("/accounts/{account_id}/cfd_tunnel/{tunnel_id}/token"),
            &[],
            None,
        ),
        "read the token of the tunnel",
    )
    .await?;
    token
        .as_str()
        .filter(|token| !token.is_empty())
        .map(str::to_owned)
        .ok_or_else(|| ApiError::Upstream("Cloudflare gave no token for the tunnel".to_owned()))
}

/// Route `hostname` to the server's SSH through the tunnel, and nothing else.
async fn route(
    api: &Cloudflare,
    account_id: &str,
    tunnel_id: &str,
    hostname: &str,
    port: i32,
) -> Result<(), ApiError> {
    let body = serde_json::json!({
        "config": { "ingress": [
            { "hostname": hostname, "service": format!("ssh://localhost:{port}") },
            { "service": "http_status:404" },
        ] },
    });
    answered(
        api.call(
            reqwest::Method::PUT,
            &format!("/accounts/{account_id}/cfd_tunnel/{tunnel_id}/configurations"),
            &[],
            Some(&body),
        ),
        "send the configuration of the tunnel",
    )
    .await?;
    Ok(())
}

/// Point `hostname` at the tunnel and track the record for the server: made
/// where the host has no record, used where one already points at the tunnel,
/// and refused where the host has another record, which a `CNAME` cannot
/// stand beside. Answers the record with whether it was made.
async fn point(
    state: &AppState,
    api: &Cloudflare,
    zone: &dns_provider_zone::Model,
    server: &server::Model,
    hostname: &str,
    tunnel_id: &str,
) -> Result<(managed_dns_record::Model, bool), ApiError> {
    let txn = state.db.begin().await?;
    let pointed = point_inner(api, &txn, zone, server, hostname, tunnel_id).await;
    match pointed {
        Ok(pointed) => {
            txn.commit().await?;
            Ok(pointed)
        }
        Err(error) => {
            txn.rollback().await?;
            Err(error)
        }
    }
}

/// [`point`] under the lock on the host, which `txn` holds.
async fn point_inner(
    api: &Cloudflare,
    txn: &DatabaseTransaction,
    zone: &dns_provider_zone::Model,
    server: &server::Model,
    hostname: &str,
    tunnel_id: &str,
) -> Result<(managed_dns_record::Model, bool), ApiError> {
    lock_host(txn, hostname).await?;
    let target = format!("{tunnel_id}.cfargotunnel.com");
    let remote = api.records(&zone.provider_zone_id, hostname, None).await?;
    if let Some(pointing) = remote.iter().find(|record| same_content(&record.content, &target)) {
        let found = managed_dns_record::Entity::find()
            .filter(managed_dns_record::Column::ZoneId.eq(&zone.zone_id))
            .filter(managed_dns_record::Column::ProviderRecordId.eq(&pointing.id))
            .one(txn)
            .await?;
        // A record that still carries the comment naming its row is Oxploy's.
        let owned = found.as_ref().is_some_and(|row| {
            row.owned
                && row.server_id.as_deref() == Some(server.server_id.as_str())
                && pointing.comment.as_deref() == Some(ownership_comment(&row.record_id).as_str())
        });
        let row = match found {
            Some(found) => {
                let mut active: managed_dns_record::ActiveModel = found.into();
                active.record_type = Set(pointing.record_type.clone());
                active.name = Set(hostname.to_owned());
                active.content = Set(pointing.content.clone());
                active.owned = Set(owned);
                active.server_id = Set(Some(server.server_id.clone()));
                active.update(txn).await?
            }
            None => {
                tracked(pointing, &ulid::Ulid::new().to_string(), zone, server, false)
                    .insert(txn)
                    .await?
            }
        };
        return Ok((row, false));
    }
    if let Some(other) = remote.first() {
        return Err(ApiError::Conflict(format!(
            "{hostname} already has {} record(s); the first is a {} pointing at {}. They were left \
             alone: move or delete them before the tunnel takes the hostname",
            remote.len(),
            other.record_type,
            other.content
        )));
    }
    let record_id = ulid::Ulid::new().to_string();
    let created = answered(
        api.call(
            reqwest::Method::POST,
            &format!("/zones/{}/dns_records", zone.provider_zone_id),
            &[],
            Some(&serde_json::json!({
                "type": "CNAME",
                "name": hostname,
                "content": &target,
                "ttl": 1,
                "proxied": true,
                "comment": ownership_comment(&record_id),
            })),
        ),
        "create the record of the tunnel's hostname",
    )
    .await?;
    let created = remote_record(&created)
        .ok_or_else(|| ApiError::Upstream("Cloudflare created no record".to_owned()))?;
    let row = tracked(&created, &record_id, zone, server, true).insert(txn).await?;
    Ok((row, true))
}

/// The row that tracks a record carrying a server's SSH to its tunnel.
fn tracked(
    remote: &RemoteRecord,
    record_id: &str,
    zone: &dns_provider_zone::Model,
    server: &server::Model,
    owned: bool,
) -> managed_dns_record::ActiveModel {
    managed_dns_record::ActiveModel {
        record_id: Set(record_id.to_owned()),
        provider_id: Set(zone.provider_id.clone()),
        zone_id: Set(zone.zone_id.clone()),
        provider_record_id: Set(remote.id.clone()),
        record_type: Set(remote.record_type.clone()),
        name: Set(remote.name.clone()),
        content: Set(remote.content.clone()),
        owned: Set(owned),
        created_at: Set(chrono::Utc::now().to_rfc3339()),
        server_id: Set(Some(server.server_id.clone())),
    }
}

/// Make the tunnel of `server` at Cloudflare through the DNS provider
/// `provider_id`: the tunnel named for the server, routing `hostname` to the
/// server's SSH, and the record that points the hostname at it. The token of
/// the provider needs the Tunnel permission beside what a record needs.
#[instrument(skip_all, fields(server_id = %server.server_id, provider_id, hostname))]
pub(super) async fn make(
    state: &AppState,
    server: &server::Model,
    provider_id: &str,
    hostname: &str,
) -> Result<Made, ApiError> {
    let provider = dns_provider::Entity::find_by_id(provider_id)
        .one(&state.db)
        .await?
        .ok_or_else(|| ApiError::NotFound(format!("dns provider {provider_id} not found")))?;
    let api = Cloudflare::new(
        state.dns_api_base(),
        require_cloudflare_api(&provider, state.encryption_key.as_deref())?,
    )?;
    let zone = zone_of(state, provider_id, &provider.name, hostname).await?;
    let Some(account_id) = zone.account_id.clone() else {
        return Err(ApiError::Upstream(format!(
            "Cloudflare named no account for the zone {}; sync the zones of the DNS provider and \
             try again",
            zone.name
        )));
    };
    let name = tunnel_name(&server.server_id);
    let (tunnel_id, token, created) = find_or_create(&api, &account_id, &name).await?;
    let made = async {
        route(&api, &account_id, &tunnel_id, hostname, server.port).await?;
        let (record, _) = point(state, &api, &zone, server, hostname, &tunnel_id).await?;
        Ok::<_, ApiError>(Made {
            id: tunnel_id.clone(),
            account_id: account_id.clone(),
            token,
            record,
        })
    }
    .await;
    if let Err(error) = &made
        && created
    {
        // Nothing tracks the tunnel yet: one this call made would stay at Cloudflare.
        warn!(tunnel_id, error = %reason(error), "the tunnel just made is taken away again");
        let _ = api
            .call(
                reqwest::Method::DELETE,
                &format!("/accounts/{account_id}/cfd_tunnel/{tunnel_id}"),
                &[],
                None,
            )
            .await;
    }
    made
}

/// What became of the records that carried a server's SSH to its tunnel.
#[derive(Debug, Default)]
pub(super) struct Released {
    /// A sentence for each record that did not simply go.
    pub notes: Vec<String>,
    /// The records still tracked: the provider kept them.
    pub kept: Vec<managed_dns_record::Model>,
}

/// The records tracked for the tunnel of `server`.
pub(super) async fn records_of(
    state: &AppState,
    server_id: &str,
) -> Result<Vec<managed_dns_record::Model>, DbErr> {
    managed_dns_record::Entity::find()
        .filter(managed_dns_record::Column::ServerId.eq(server_id))
        .all(&state.db)
        .await
}

/// Delete the records that carry the SSH of `server` to its tunnel at the
/// provider, as a record nobody uses goes; `keep` names the one to leave, the
/// hostname the tunnel is enabled with again. What became of each is logged
/// and said in `notes`: a record is never a reason to refuse the request.
#[instrument(skip_all, fields(server_id = %server.server_id))]
pub(super) async fn release_records(
    state: &AppState,
    server: &server::Model,
    keep: Option<&str>,
) -> Released {
    let rows = match records_of(state, &server.server_id).await {
        Ok(rows) => rows,
        Err(error) => {
            warn!(error = %error, "the records of a tunnel could not be read; they were left as they are");
            return Released {
                notes: vec![format!(
                    "the records of the tunnel could not be read and were left as they are: {error}"
                )],
                kept: Vec::new(),
            };
        }
    };
    let mut released = Released::default();
    for row in rows.iter().filter(|row| Some(row.name.as_str()) != keep) {
        let host = row.name.as_str();
        let gone = async {
            let txn = state.db.begin().await?;
            lock_host(&txn, host).await?;
            match retire_record(state, &txn, row).await {
                Ok(status) => {
                    txn.commit().await?;
                    Ok(status)
                }
                Err(error) => {
                    txn.rollback().await?;
                    Err(error)
                }
            }
        }
        .await;
        match gone {
            Ok(ManagedDnsStatus::Deleted | ManagedDnsStatus::AlreadyGone) => {}
            Ok(ManagedDnsStatus::ChangedExternally) => released.notes.push(format!(
                "the record for {host} was changed at Cloudflare since Oxploy made it; it was \
                 left alone and is no longer tracked"
            )),
            Ok(_) => released.notes.push(format!("the record for {host} was left as it is")),
            Err(error) => {
                warn!(host, error = %reason(&error), "the record of a tunnel could not be deleted");
                released.kept.push(row.clone());
                released.notes.push(format!(
                    "the record for {host} could not be deleted and is still tracked: {}",
                    reason(&error)
                ));
            }
        }
    }
    released
}

/// What became of a tunnel at Cloudflare once it was asked to go.
#[derive(Debug)]
pub(super) enum Deleted {
    /// It is gone: deleted, or no longer there.
    Gone,
    /// It is still there, for the reason.
    Kept(String),
}

/// Delete the tunnel Oxploy made for `server` at Cloudflare, through the
/// token of the provider that made it. Its connections are let go of first,
/// which lets Cloudflare forget a connector that stopped already; one that is
/// still ending keeps the deletion failing for a while, so it is asked again.
#[instrument(skip_all, fields(server_id = %server.server_id))]
pub(super) async fn delete_tunnel(state: &AppState, server: &server::Model) -> Deleted {
    let name = tunnel_name(&server.server_id);
    let (Some(tunnel_id), Some(account_id), Some(provider_id)) = (
        server.cloudflare_tunnel_id.as_deref(),
        server.cloudflare_tunnel_account_id.as_deref(),
        server.cloudflare_tunnel_dns_provider_id.as_deref(),
    ) else {
        return Deleted::Kept(format!(
            "the tunnel {name} is at Cloudflare and this server no longer says where; delete it \
             there"
        ));
    };
    let by_hand =
        |what: String| Deleted::Kept(format!("{what}; delete the tunnel {name} in Cloudflare"));
    let provider = match dns_provider::Entity::find_by_id(provider_id).one(&state.db).await {
        Ok(Some(provider)) => provider,
        Ok(None) => {
            return by_hand("the DNS provider that made the tunnel no longer exists".to_owned());
        }
        Err(error) => return by_hand(format!("the DNS provider could not be read: {error}")),
    };
    let token = match require_cloudflare_api(&provider, state.encryption_key.as_deref()) {
        Ok(token) => token,
        Err(error) => return by_hand(reason(&error)),
    };
    let api = match Cloudflare::new(state.dns_api_base(), token) {
        Ok(api) => api,
        Err(error) => return by_hand(reason(&error)),
    };
    let path = format!("/accounts/{account_id}/cfd_tunnel/{tunnel_id}");
    let _ = api.call(reqwest::Method::DELETE, &format!("{path}/connections"), &[], None).await;
    for attempt in 1..=DELETE_ATTEMPTS {
        match api.call(reqwest::Method::DELETE, &path, &[], None).await {
            Ok((status, body)) if status == 404 || succeeded(status, &body) => {
                return Deleted::Gone;
            }
            Ok((status, body)) => {
                let refused = refusal(status, &body, "delete the tunnel");
                if status == 403 || attempt == DELETE_ATTEMPTS {
                    return Deleted::Kept(reason(&refused));
                }
            }
            Err(error) => return Deleted::Kept(reason(&error)),
        }
        tokio::time::sleep(DELETE_RETRY_WAIT).await;
    }
    Deleted::Kept(format!(
        "Cloudflare still has the tunnel {name}; disable again, or delete it there"
    ))
}
