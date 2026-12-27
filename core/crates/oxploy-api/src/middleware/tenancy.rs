use axum::extract::{FromRequestParts, MatchedPath, RawPathParams, Request, State};
use axum::http::Method;
use axum::middleware::Next;
use axum::response::{IntoResponse, Response};
use oxploy_domain::permissions::Action;
use oxploy_infra::db::entities::{
    ai, application, automation_action, automation_procedure, automation_repo, automation_run,
    automation_schedule, automation_webhook, certificate, cloud_init_script, cloud_provider_token,
    compose, deployment, dns_provider, domain, network, notification, project, project_group,
    registry, resource_sync, server, ssh_key, vault_provider,
};
use sea_orm::{DatabaseConnection, EntityTrait};

use crate::error::ApiError;
use crate::extractors::{AuthUser, MaybeAuthUser};
use crate::state::AppState;
use crate::tenancy;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Resource {
    Application,
    Compose,
    Project,
    ProjectGroup,
    Domain,
    Deployment,
    Server,
    SshKey,
    Certificate,
    Registry,
    Ai,
    VaultProvider,
    Notification,
    Network,
    DnsProvider,
    Procedure,
    AutomationAction,
    Run,
    Schedule,
    Repo,
    Sync,
    Webhook,
    CloudToken,
    CloudScript,
}

fn resource_of(segments: &[&str]) -> Option<Resource> {
    let param_at = segments.iter().position(|segment| segment.starts_with('{'))?;
    let resource = match (segments.first().copied()?, param_at) {
        ("applications", 1) => Resource::Application,
        ("compose", 1) => Resource::Compose,
        ("projects", 1) => Resource::Project,
        ("project-groups", 1) => Resource::ProjectGroup,
        ("domains", 1) => Resource::Domain,
        ("deployments", 1) => Resource::Deployment,
        ("servers", 1) => Resource::Server,
        ("ssh-keys", 1) => Resource::SshKey,
        ("certificates", 1) => Resource::Certificate,
        ("registry", 1) => Resource::Registry,
        ("ai", 1) => Resource::Ai,
        ("vault-providers", 1) => Resource::VaultProvider,
        ("notifications", 1 | 2) => Resource::Notification,
        ("networks", 1) => Resource::Network,
        ("dns-providers", 1) => Resource::DnsProvider,
        ("cloud-providers", 2) if segments.get(1) == Some(&"tokens") => Resource::CloudToken,
        ("cloud-init-scripts", 1) => Resource::CloudScript,
        ("automation", 2) => match segments.get(1).copied()? {
            "procedures" => Resource::Procedure,
            "actions" => Resource::AutomationAction,
            "runs" => Resource::Run,
            "schedules" => Resource::Schedule,
            "repos" => Resource::Repo,
            "syncs" => Resource::Sync,
            "webhooks" => Resource::Webhook,
            _ => return None,
        },
        _ => return None,
    };
    Some(resource)
}

fn action_of(method: &Method, segments: &[&str]) -> Action {
    let last = segments.last().copied().unwrap_or_default();
    match *method {
        Method::GET | Method::HEAD => Action::Read,
        Method::DELETE if segments.len() == 2 => Action::Delete,
        Method::POST => match last {
            "detect-preset" | "validate" | "evaluate" => Action::Read,
            "deploy" | "stop" | "start" | "pause" | "unpause" | "redeploy" | "reload"
            | "restart" | "run" | "cancel-deployment" | "clean-queues" | "kill-build"
            | "mark-running" | "upload" | "wake" | "tick" | "preview-deploy" | "previews"
            | "kill" | "clear-deployments" => Action::Execute,
            _ => Action::Update,
        },
        _ => Action::Update,
    }
}

pub async fn automation_org(
    db: &DatabaseConnection,
    run: &automation_run::Model,
) -> Result<Option<String>, ApiError> {
    let org = if let Some(id) = &run.procedure_id {
        automation_procedure::Entity::find_by_id(id.clone())
            .one(db)
            .await?
            .and_then(|row| row.organization_id)
    } else if let Some(id) = &run.action_id {
        automation_action::Entity::find_by_id(id.clone())
            .one(db)
            .await?
            .and_then(|row| row.organization_id)
    } else if let Some(id) = &run.repo_id {
        automation_repo::Entity::find_by_id(id.clone())
            .one(db)
            .await?
            .and_then(|row| row.organization_id)
    } else if let Some(id) = &run.sync_id {
        resource_sync::Entity::find_by_id(id.clone())
            .one(db)
            .await?
            .and_then(|row| row.organization_id)
    } else {
        None
    };
    Ok(org)
}

macro_rules! owned_by {
    ($auth:expr, $db:expr, $entity:ident, $id:expr, $label:literal, $org:expr) => {
        if let Some(row) = $entity::Entity::find_by_id($id.to_owned()).one($db).await? {
            let org: fn($entity::Model) -> Option<String> = $org;
            tenancy::require_org($auth, org(row).as_deref(), $label)?;
        }
    };
}

async fn check(
    auth: &AuthUser,
    db: &DatabaseConnection,
    resource: Resource,
    id: &str,
    action: Action,
) -> Result<(), ApiError> {
    match resource {
        Resource::Application => {
            if application::Entity::find_by_id(id.to_owned()).one(db).await?.is_none() {
                return Ok(());
            }
            tenancy::require_application(auth, db, id, action).await
        }
        Resource::Compose => {
            if compose::Entity::find_by_id(id.to_owned()).one(db).await?.is_none() {
                return Ok(());
            }
            tenancy::require_compose(auth, db, id, action).await
        }
        Resource::Project => {
            if project::Entity::find_by_id(id.to_owned()).one(db).await?.is_none() {
                return Ok(());
            }
            tenancy::require_project(auth, db, id).await.map(|_| ())
        }
        Resource::ProjectGroup => {
            match project_group::Entity::find_by_id(id.to_owned()).one(db).await? {
                Some(row) => tenancy::require_project(auth, db, &row.project_id).await.map(|_| ()),
                None => Ok(()),
            }
        }
        Resource::Domain => match domain::Entity::find_by_id(id.to_owned()).one(db).await? {
            Some(row) => {
                check_owner(
                    auth,
                    db,
                    row.application_id.as_deref(),
                    row.compose_id.as_deref(),
                    action,
                )
                .await
            }
            None => Ok(()),
        },
        Resource::Deployment => {
            match deployment::Entity::find_by_id(id.to_owned()).one(db).await? {
                Some(row) => tenancy::require_deployment(auth, db, &row, action).await,
                None => Ok(()),
            }
        }
        Resource::Server => {
            let Some(id) = tenancy::named_server(Some(id)) else {
                return tenancy::require_operator(auth, db).await;
            };
            if server::Entity::find_by_id(id.to_owned()).one(db).await?.is_none() {
                return Ok(());
            }
            tenancy::require_server(auth, db, id).await
        }
        Resource::SshKey => {
            owned_by!(auth, db, ssh_key, id, "ssh key", |r| Some(r.organization_id));
            Ok(())
        }
        Resource::Certificate => {
            owned_by!(auth, db, certificate, id, "certificate", |r| Some(r.organization_id));
            Ok(())
        }
        Resource::Registry => {
            owned_by!(auth, db, registry, id, "registry", |r| Some(r.organization_id));
            Ok(())
        }
        Resource::Ai => {
            owned_by!(auth, db, ai, id, "AI setting", |r| Some(r.organization_id));
            Ok(())
        }
        Resource::VaultProvider => {
            owned_by!(auth, db, vault_provider, id, "vault provider", |r| Some(r.organization_id));
            Ok(())
        }
        Resource::Notification => {
            owned_by!(auth, db, notification, id, "notification", |r| Some(r.organization_id));
            Ok(())
        }
        Resource::Network => {
            owned_by!(auth, db, network, id, "network", |r| Some(r.organization_id));
            Ok(())
        }
        Resource::DnsProvider => {
            owned_by!(auth, db, dns_provider, id, "DNS provider", |r| Some(r.organization_id));
            Ok(())
        }
        Resource::Procedure => {
            owned_by!(auth, db, automation_procedure, id, "procedure", |r| r.organization_id);
            Ok(())
        }
        Resource::AutomationAction => {
            owned_by!(auth, db, automation_action, id, "action", |r| r.organization_id);
            Ok(())
        }
        Resource::Schedule => {
            owned_by!(auth, db, automation_schedule, id, "automation schedule", |r| r
                .organization_id);
            Ok(())
        }
        Resource::Repo => {
            owned_by!(auth, db, automation_repo, id, "repo", |r| r.organization_id);
            Ok(())
        }
        Resource::Sync => {
            owned_by!(auth, db, resource_sync, id, "sync", |r| r.organization_id);
            Ok(())
        }
        Resource::Webhook => {
            owned_by!(auth, db, automation_webhook, id, "webhook", |r| r.organization_id);
            Ok(())
        }
        Resource::CloudToken => {
            owned_by!(auth, db, cloud_provider_token, id, "cloud provider token", |r| Some(
                r.organization_id
            ));
            Ok(())
        }
        Resource::CloudScript => {
            owned_by!(auth, db, cloud_init_script, id, "cloud-init script", |r| Some(
                r.organization_id
            ));
            Ok(())
        }
        Resource::Run => match automation_run::Entity::find_by_id(id.to_owned()).one(db).await? {
            Some(row) => {
                tenancy::require_org(auth, automation_org(db, &row).await?.as_deref(), "run")
            }
            None => Ok(()),
        },
    }
}

async fn check_owner(
    auth: &AuthUser,
    db: &DatabaseConnection,
    application_id: Option<&str>,
    compose_id: Option<&str>,
    action: Action,
) -> Result<(), ApiError> {
    if let Some(id) = application_id {
        tenancy::require_application(auth, db, id, action).await
    } else if let Some(id) = compose_id {
        tenancy::require_compose(auth, db, id, action).await
    } else {
        Ok(())
    }
}

pub async fn tenancy_guard(State(state): State<AppState>, req: Request, next: Next) -> Response {
    let (mut parts, body) = req.into_parts();
    let Some(matched) = parts.extensions.get::<MatchedPath>().cloned() else {
        return next.run(Request::from_parts(parts, body)).await;
    };
    let path = matched.as_str();
    let segments: Vec<&str> = path
        .strip_prefix("/api/v1")
        .unwrap_or(path)
        .split('/')
        .filter(|segment| !segment.is_empty())
        .collect();
    let Some(resource) = resource_of(&segments) else {
        return next.run(Request::from_parts(parts, body)).await;
    };
    let id = RawPathParams::from_request_parts(&mut parts, &state)
        .await
        .ok()
        .and_then(|params| params.iter().next().map(|(_, value)| value.to_owned()));
    let auth = match MaybeAuthUser::from_request_parts(&mut parts, &state).await {
        Ok(MaybeAuthUser(auth)) => auth,
        Err(never) => match never {},
    };
    if let (Some(id), Some(auth)) = (id, auth) {
        let action = action_of(&parts.method, &segments);
        if let Err(error) = check(&auth, &state.db, resource, &id, action).await {
            crate::audit::deny();
            return error.into_response();
        }
    }
    next.run(Request::from_parts(parts, body)).await
}
