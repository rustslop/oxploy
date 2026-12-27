mod redact;
pub mod security;
pub mod target;

use std::sync::{Arc, Mutex, PoisonError};

pub use redact::{diff, from_body};

#[derive(Debug, Clone, Default)]
pub struct Actor {
    pub user_id: String,
    pub auth_method: &'static str,
    pub api_key_id: Option<String>,
    pub api_key_name: Option<String>,
    pub impersonator_id: Option<String>,
    pub role: Option<String>,
    pub organization_id: Option<String>,
}

#[derive(Debug, Clone, Default)]
pub struct Entry {
    pub organization_id: Option<String>,
    pub user_id: Option<String>,
    pub user_email: String,
    pub user_role: String,
    pub action: String,
    pub resource_type: String,
    pub resource_id: Option<String>,
    pub resource_name: Option<String>,
    pub metadata: Option<String>,
}

#[derive(Debug, Default)]
pub struct Trail {
    pub actor: Option<Actor>,
    pub entries: Vec<Entry>,
    pub claimed_email: Option<String>,
    pub signed_in: Option<String>,
    pub denied: bool,
}

tokio::task_local! {
    static TRAIL: Arc<Mutex<Trail>>;
}

pub async fn scope<F: Future>(trail: Arc<Mutex<Trail>>, future: F) -> F::Output {
    TRAIL.scope(trail, future).await
}

fn note<R>(change: impl FnOnce(&mut Trail) -> R) -> Option<R> {
    TRAIL.try_with(|trail| change(&mut trail.lock().unwrap_or_else(PoisonError::into_inner))).ok()
}

pub fn actor(actor: Actor) {
    note(|trail| trail.actor = Some(actor));
}

pub fn refine_actor(role: &str, organization_id: Option<String>, service_user: bool) {
    note(|trail| {
        if let Some(actor) = trail.actor.as_mut() {
            actor.role = Some(role.to_owned());
            actor.organization_id = organization_id;
            if service_user {
                actor.auth_method = "service_user";
            }
        }
    });
}

pub fn claim(email: &str) {
    let email = email.chars().take(255).collect();
    note(|trail| trail.claimed_email = Some(email));
}

pub fn signed_in(user_id: &str) {
    note(|trail| trail.signed_in = Some(user_id.to_owned()));
}

pub fn deny() {
    note(|trail| trail.denied = true);
}

pub fn defer(entry: Entry) -> Option<Entry> {
    let mut entry = Some(entry);
    note(|trail| trail.entries.extend(entry.take()));
    entry
}
