//! The access controls of a terminal and its trace in the audit log
//! (SRV-020, P11.S06).
//!
//! A server says whether a terminal of the panel may open a shell on it and
//! which addresses the terminal may connect from. Both are read before a
//! terminal connection is upgraded, and again where the server of a
//! container is known only afterwards. The address is the one of the TCP
//! connection: `X-Forwarded-For` is whatever the client writes into it.
//!
//! The audit middleware never sees a WebSocket upgrade, so the terminal
//! writes its own entries to the audit log.

use std::net::IpAddr;

use oxploy_infra::db::entities::{audit_log, server};
use oxploy_infra::server::is_local_server_id;
use oxploy_infra::server::security::ip_allowed;
use sea_orm::{ActiveModelTrait, DatabaseConnection, DbErr, EntityTrait, Set};

use crate::extractors::AuthUser;

/// The most of a command the audit log keeps.
pub(crate) const AUDITED_COMMAND_CHARS: usize = 2000;

/// Why a terminal connection was not opened.
#[derive(Debug)]
pub(crate) enum Refusal {
    /// The terminal of the server is turned off.
    Disabled,
    /// The address the connection came from is not on the allow-list of the
    /// server.
    AddressNotAllowed(IpAddr),
    /// The server has an allow-list and the address of the connection is
    /// not known.
    AddressUnknown,
    /// The server's row could not be read, so its controls are not known.
    Database(DbErr),
}

impl Refusal {
    /// What the connection is told: in the `403` that refuses its upgrade,
    /// or in the close frame that ends it.
    pub(crate) fn message(&self) -> String {
        match self {
            Self::Disabled => "the terminal of this server is turned off".to_owned(),
            Self::AddressNotAllowed(ip) => {
                format!("{ip} is not on the allow-list of the terminal of this server")
            }
            Self::AddressUnknown => {
                "the terminal of this server has an allow-list and the address \
                                     of the connection is not known"
                    .to_owned()
            }
            Self::Database(e) => {
                format!("failed to read the terminal settings of the server: {e}")
            }
        }
    }
}

/// Returns whether a terminal may open on the server `server_id` for a
/// connection that came from `address`.
///
/// The local host has no row and so no controls. A row that cannot be read
/// stops the terminal, as nothing then says it may open, and so does an
/// allow-list that cannot be read.
pub(crate) async fn check(
    db: &DatabaseConnection,
    server_id: Option<&str>,
    address: Option<IpAddr>,
) -> Result<(), Refusal> {
    let Some(id) = server_id.filter(|id| !is_local_server_id(Some(*id))) else {
        return Ok(());
    };
    let Some(row) =
        server::Entity::find_by_id(id.to_owned()).one(db).await.map_err(Refusal::Database)?
    else {
        // No row names the server, so nothing is saved that holds the
        // connection back; the terminal itself says the server is missing.
        return Ok(());
    };
    if !row.terminal_enabled {
        return Err(Refusal::Disabled);
    }
    let Some(saved) = row.terminal_allowed_ips.as_ref() else {
        return Ok(());
    };
    let Ok(allow_list) = serde_json::from_value::<Vec<String>>(saved.clone()) else {
        // Nothing then says which addresses may connect, so none does.
        return Err(Refusal::Database(DbErr::Custom(
            "the allow-list of the terminal of this server cannot be read".to_owned(),
        )));
    };
    if allow_list.is_empty() {
        return Ok(());
    }
    match address {
        Some(ip) if ip_allowed(&allow_list, ip) => Ok(()),
        Some(ip) => Err(Refusal::AddressNotAllowed(ip)),
        None => Err(Refusal::AddressUnknown),
    }
}

/// [`check`] for a terminal `session`, with the refusal written to the
/// audit log and answered as `403`.
pub(crate) async fn check_and_audit(
    db: &DatabaseConnection,
    session: &Session,
) -> Result<(), crate::error::ApiError> {
    match check(db, session.named_server(), session.address()).await {
        Ok(()) => Ok(()),
        Err(refusal) => {
            note(audit(db, session, Event::Refused(&refusal)).await, "terminal.denied");
            Err(crate::error::ApiError::Forbidden(refusal.message()))
        }
    }
}

/// The allow-list of a server as it was saved, for the API to send back.
pub(crate) fn allowed_ips_of(row: &server::Model) -> Vec<String> {
    row.terminal_allowed_ips
        .as_ref()
        .and_then(|value| serde_json::from_value(value.clone()).ok())
        .unwrap_or_default()
}

/// What a terminal connection is, for the audit log.
#[derive(Debug)]
pub(crate) struct Session {
    /// The user whose connection it is.
    user_id: String,
    /// Their role in the organization.
    user_role: String,
    /// The organization the user is acting within.
    organization_id: Option<String>,
    /// The server the shell opens on: the one named, else the one of the
    /// container among the managed resources; the local host has none.
    server_id: Option<String>,
    /// The container the shell opens in, for a container terminal.
    container_id: Option<String>,
    /// The address the connection came from.
    address: Option<IpAddr>,
    /// The name of the terminal session this is about, where it is one
    /// (SRV-028).
    terminal: Option<String>,
}

impl Session {
    /// The terminal `auth` asks for from `address`, on `server_id` and in
    /// `container_id`.
    pub(crate) fn new(
        auth: &AuthUser,
        server_id: Option<String>,
        container_id: Option<String>,
        address: Option<IpAddr>,
    ) -> Self {
        Self {
            user_id: auth.user_id(),
            user_role: auth.member_role().to_string(),
            organization_id: auth.auth_context().organization_id.as_ref().map(ToString::to_string),
            server_id,
            container_id,
            address,
            terminal: None,
        }
    }

    /// The same terminal, about the session of the name `terminal`.
    pub(crate) fn named(mut self, terminal: Option<String>) -> Self {
        self.terminal = terminal.filter(|name| !name.is_empty());
        self
    }

    /// The server the terminal was asked for, when it was named.
    pub(crate) fn named_server(&self) -> Option<&str> {
        self.server_id.as_deref()
    }

    /// The address the connection came from, where it is known.
    pub(crate) fn address(&self) -> Option<IpAddr> {
        self.address
    }

    /// Note the server the shell opens on, for a container whose server
    /// was known only once it was found.
    pub(crate) fn on_server(&mut self, server_id: Option<&str>) {
        self.server_id = server_id.map(str::to_owned);
    }
}

/// What happened to a terminal connection.
pub(crate) enum Event<'a> {
    /// The shell opened.
    Connected,
    /// The shell closed.
    Disconnected {
        /// How long the shell was open.
        seconds: u64,
        /// Why it closed.
        reason: &'a str,
    },
    /// The connection was not opened.
    Refused(&'a Refusal),
    /// A command was run through the API (SRV-028).
    Executed {
        /// The command, as it was given.
        command: &'a str,
        /// How it ended: its exit code, `None` where it did not end in time.
        exit_code: Option<i32>,
        /// How long it took.
        seconds: u64,
        /// Whether the API stopped waiting before the command ended.
        timed_out: bool,
    },
}

impl Event<'_> {
    fn action(&self) -> &'static str {
        match self {
            Self::Connected => "terminal.connect",
            Self::Disconnected { .. } => "terminal.disconnect",
            Self::Refused(_) => "terminal.denied",
            Self::Executed { .. } => "terminal.execute",
        }
    }

    fn details(&self) -> serde_json::Value {
        match self {
            Self::Connected => serde_json::json!({}),
            Self::Disconnected { seconds, reason } => {
                serde_json::json!({ "duration_secs": seconds, "reason": reason })
            }
            Self::Executed { command, exit_code, seconds, timed_out } => serde_json::json!({
                "command": command.chars().take(AUDITED_COMMAND_CHARS).collect::<String>(),
                "exit_code": exit_code,
                "duration_secs": seconds,
                "timed_out": timed_out,
            }),
            Self::Refused(reason) => serde_json::json!({
                "reason": match reason {
                    Refusal::Disabled => "terminal disabled",
                    Refusal::AddressNotAllowed(_) => "address not allowed",
                    Refusal::AddressUnknown => "address not known",
                    Refusal::Database(_) => "settings not readable",
                },
            }),
        }
    }
}

/// Write what happened to a terminal to the audit log.
///
/// The connection events are noted on their own: [`note`] traces a failure
/// and nothing reaches the connection. The run of a command through the API
/// is held to more (SRV-028): its caller answers for a row that was not
/// written.
pub(crate) async fn audit(
    db: &DatabaseConnection,
    session: &Session,
    event: Event<'_>,
) -> Result<(), DbErr> {
    let action = event.action();
    let mut metadata = event.details();
    if let Some(container_id) = session.container_id.as_deref() {
        metadata["container_id"] = serde_json::json!(container_id);
    }
    if let Some(name) = session.terminal.as_deref() {
        metadata["terminal"] = serde_json::json!(name);
    }
    if let Some(address) = session.address {
        metadata["ip"] = serde_json::json!(address.to_string());
    }
    let row = audit_log::ActiveModel {
        id: Set(ulid::Ulid::new().to_string()),
        organization_id: Set(session.organization_id.clone()),
        user_id: Set(Some(session.user_id.clone())),
        user_email: Set(String::new()),
        user_role: Set(session.user_role.clone()),
        action: Set(action.to_owned()),
        resource_type: Set("Server".to_owned()),
        resource_id: Set(session.server_id.clone()),
        resource_name: Set(None),
        metadata: Set(Some(metadata.to_string())),
        ip_address: Set(session.address.map(|address| address.to_string())),
        outcome: Set(Some("success".to_owned())),
        created_at: Set(chrono::Utc::now().naive_utc()),
        ..Default::default()
    };
    row.insert(db).await.map(|_| ())
}

/// Trace a connection event the audit log did not take. Nothing reaches the
/// connection over it.
pub(crate) fn note(written: Result<(), DbErr>, action: &str) {
    if let Err(e) = written {
        tracing::warn!(error = %e, action, "failed to write audit-log row");
    }
}
