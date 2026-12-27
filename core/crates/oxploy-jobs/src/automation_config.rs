//! Versioned TOML config-as-code (AUT-008, AUT-011; P20.S04) and the
//! apply half of the sync engine (AUT-005..007; P20.S05).
//!
//! A [`ResourceDocument`] names every resource type the panel knows by
//! a natural key. Export writes it with secrets as references only
//! ([`oxploy_domain::automation::redact_resource_fields`]); import
//! recreates what it can and leaves a secret field empty (recorded in
//! the report) when the document carries only its reference. An
//! upsert never overwrites a stored secret with a reference, and an
//! `env` value from a document is merged so a redacted line keeps the
//! stored secret value.
//!
//! Copy (AUT-011) is export-one + import-one under a new name with the
//! running state reset by creation: the copy is a fresh, idle resource
//! with no deployment, digest or token state of the source.

use std::collections::BTreeMap;

use oxploy_domain::automation::{
    ResourceDocument, ResourceEntry, dependency_rank, is_secret_field, is_secret_ref,
    redact_resource_fields,
};
use oxploy_infra::databases::Engine;
use oxploy_infra::db::entities::enums::{
    ApplicationStatus, BackupType, BuildType as InfraBuildType, CertificateType, ComposeType,
    DatabaseType, RegistryType, ScheduleType, ShellType, SourceType, SourceTypeCompose,
};
use oxploy_infra::db::entities::{
    application, backup, compose, custom_role, destination, domain, engine_database, environment,
    libsql, mariadb, mongo, mysql, organization, postgres, project, redis, registry, schedule,
    server, ssh_key, tag,
};
use oxploy_infra::db::services::core as core_svc;
use oxploy_infra::db::services::infra as infra_svc;
use sea_orm::{
    ActiveModelTrait, ColumnTrait, DatabaseConnection, DbErr, EntityTrait, QueryFilter, Set,
};
use serde::{Deserialize, Serialize};
use tracing::instrument;

/// Failure of a config operation.
#[derive(Debug, thiserror::Error)]
pub enum ConfigError {
    /// The named resource does not exist.
    #[error("{resource_type} not found: {id}")]
    NotFound {
        /// The type asked for.
        resource_type: String,
        /// The id asked for.
        id: String,
    },
    /// The type is not one the TOML format carries.
    #[error("unsupported resource type '{0}' for the TOML format")]
    Unsupported(String),
    /// The document itself is bad (version, TOML syntax).
    #[error("{0}")]
    Document(String),
    /// Database failure.
    #[error("database error: {0}")]
    Database(#[from] DbErr),
}

/// What an import/apply did, per resource.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct ApplyReport {
    /// `(type, natural key, id)` created.
    pub created: Vec<(String, String, String)>,
    /// `(type, natural key, id)` updated.
    pub updated: Vec<(String, String, String)>,
    /// Secret references that were skipped (no value applied), as
    /// `type/name/field`.
    pub secret_refs_skipped: Vec<String>,
    /// Per-resource failures; the rest of the document still applied.
    pub errors: Vec<String>,
}

/// Options for applying a document.
#[derive(Debug, Clone)]
pub struct ApplyOptions {
    /// Organization new top-level resources attach to when the
    /// document does not name one.
    pub organization_id: Option<String>,
    /// The user an organization created by the document is owned by.
    pub owner_user_id: String,
}

/// The resource types the TOML format carries.
pub const CONFIG_RESOURCE_TYPES: &[&str] = &[
    "organization",
    "project",
    "environment",
    "application",
    "compose",
    "postgres",
    "mysql",
    "mariadb",
    "mongo",
    "redis",
    "libsql",
    "keydb",
    "dragonfly",
    "clickhouse",
    "sqlite",
    "valkey",
    "postgis",
    "timescaledb",
    "rustfs",
    "cassandra",
    "scylla",
    "server",
    "registry",
    "destination",
    "ssh_key",
    "backup",
    "schedule",
    "domain",
    "custom_role",
    "tag",
];

fn fields() -> BTreeMap<String, serde_json::Value> {
    BTreeMap::new()
}

fn put(map: &mut BTreeMap<String, serde_json::Value>, key: &str, value: serde_json::Value) {
    // TOML has no null: an absent optional field is simply not written.
    if value.is_null() {
        return;
    }
    map.insert(key.to_owned(), value);
}

/// Strip nulls nested inside a field value, which TOML cannot write either.
fn strip_nulls(value: &mut serde_json::Value) {
    match value {
        serde_json::Value::Object(map) => {
            map.retain(|_, v| !v.is_null());
            for v in map.values_mut() {
                strip_nulls(v);
            }
        }
        serde_json::Value::Array(items) => {
            for item in items.iter_mut() {
                strip_nulls(item);
            }
        }
        _ => {}
    }
}

fn put_str(map: &mut BTreeMap<String, serde_json::Value>, key: &str, value: &Option<String>) {
    if let Some(v) = value {
        put(map, key, serde_json::Value::String(v.clone()));
    }
}

fn get_str<'a>(fields: &'a BTreeMap<String, serde_json::Value>, key: &str) -> Option<&'a str> {
    fields.get(key).and_then(serde_json::Value::as_str).filter(|s| !s.is_empty())
}

fn get_i64(fields: &BTreeMap<String, serde_json::Value>, key: &str) -> Option<i64> {
    fields.get(key).and_then(serde_json::Value::as_i64).or_else(|| {
        fields.get(key).and_then(serde_json::Value::as_str).and_then(|s| s.parse().ok())
    })
}

fn get_bool(fields: &BTreeMap<String, serde_json::Value>, key: &str) -> Option<bool> {
    fields.get(key).and_then(serde_json::Value::as_bool)
}

fn get_json(fields: &BTreeMap<String, serde_json::Value>, key: &str) -> Option<serde_json::Value> {
    fields.get(key).cloned().filter(|v| !v.is_null())
}

/// A non-secret string field: `None` when absent or a secret reference.
fn plain_str<'a>(fields: &'a BTreeMap<String, serde_json::Value>, key: &str) -> Option<&'a str> {
    let value = fields.get(key)?;
    if is_secret_ref(value) {
        return None;
    }
    value.as_str().filter(|s| !s.is_empty())
}

/// The natural key a slugified display name takes (`My App` -> `my-app`).
#[must_use]
pub fn slugify(name: &str) -> String {
    let slug: String = name
        .trim()
        .to_ascii_lowercase()
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() { c } else { '-' })
        .collect();
    let slug = slug.trim_matches('-');
    if slug.is_empty() { "resource".to_owned() } else { slug.to_owned() }
}

struct Lineage {
    organization_id: String,
    organization_name: String,
    project_name: String,
    environment_name: String,
}

async fn lineage(db: &DatabaseConnection, environment_id: &str) -> Result<Option<Lineage>, DbErr> {
    let Some(env) = environment::Entity::find_by_id(environment_id.to_owned()).one(db).await?
    else {
        return Ok(None);
    };
    let Some(project) = project::Entity::find_by_id(env.project_id.clone()).one(db).await? else {
        return Ok(None);
    };
    let Some(org) =
        organization::Entity::find_by_id(project.organization_id.clone()).one(db).await?
    else {
        return Ok(None);
    };
    Ok(Some(Lineage {
        organization_name: org
            .slug
            .clone()
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| org.name.clone()),
        organization_id: org.id,
        project_name: project.name,
        environment_name: env.name,
    }))
}

async fn server_name(db: &DatabaseConnection, server_id: &Option<String>) -> Option<String> {
    let id = server_id.as_deref().filter(|s| !s.is_empty() && *s != "local")?;
    server::Entity::find_by_id(id.to_owned()).one(db).await.ok().flatten().map(|s| s.name)
}

async fn org_name(db: &DatabaseConnection, organization_id: &str) -> Option<String> {
    organization::Entity::find_by_id(organization_id.to_owned())
        .one(db)
        .await
        .ok()
        .flatten()
        .map(|o| o.slug.filter(|s| !s.is_empty()).unwrap_or(o.name))
}

fn lineage_fields(map: &mut BTreeMap<String, serde_json::Value>, lineage: &Option<Lineage>) {
    if let Some(l) = lineage {
        put(map, "organization_name", serde_json::json!(l.organization_name));
        put(map, "project_name", serde_json::json!(l.project_name));
        put(map, "environment_name", serde_json::json!(l.environment_name));
    }
}

#[allow(clippy::too_many_arguments)]
fn db_common_fields(
    map: &mut BTreeMap<String, serde_json::Value>,
    name: &str,
    app_name: &str,
    description: &Option<String>,
    env: &Option<String>,
    docker_image: &str,
    command: &Option<String>,
    database_name: Option<&str>,
    database_user: Option<&str>,
    database_password: &str,
    external_port: Option<i32>,
    memory_limit: &Option<String>,
    cpu_limit: &Option<String>,
    memory_reservation: &Option<String>,
    cpu_reservation: &Option<String>,
    replicas: i32,
) {
    put(map, "name", serde_json::json!(name));
    put(map, "app_name", serde_json::json!(app_name));
    put_str(map, "description", description);
    put_str(map, "env", env);
    put(map, "docker_image", serde_json::json!(docker_image));
    put_str(map, "command", command);
    if let Some(v) = database_name {
        put(map, "database_name", serde_json::json!(v));
    }
    if let Some(v) = database_user {
        put(map, "database_user", serde_json::json!(v));
    }
    put(map, "database_password", serde_json::json!(database_password));
    if let Some(p) = external_port {
        put(map, "external_port", serde_json::json!(p));
    }
    put_str(map, "memory_limit", memory_limit);
    put_str(map, "cpu_limit", cpu_limit);
    put_str(map, "memory_reservation", memory_reservation);
    put_str(map, "cpu_reservation", cpu_reservation);
    put(map, "replicas", serde_json::json!(replicas));
}

fn finish(entry: &mut ResourceEntry) {
    redact_resource_fields(&entry.resource_type, &entry.name, &mut entry.fields);
    for value in entry.fields.values_mut() {
        strip_nulls(value);
    }
    entry.fields.retain(|_, v| !v.is_null());
}

/// Export one resource by type and id to its TOML entry (secrets already references).
#[instrument(skip(db), fields(resource_type, id))]
pub async fn export_entry(
    db: &DatabaseConnection,
    resource_type: &str,
    id: &str,
) -> Result<ResourceEntry, ConfigError> {
    let not_found =
        || ConfigError::NotFound { resource_type: resource_type.to_owned(), id: id.to_owned() };
    let entry = match resource_type {
        "organization" => {
            let m = organization::Entity::find_by_id(id.to_owned())
                .one(db)
                .await?
                .ok_or_else(not_found)?;
            let key = m.slug.clone().filter(|s| !s.is_empty()).unwrap_or_else(|| m.name.clone());
            let mut f = fields();
            put(&mut f, "name", serde_json::json!(m.name));
            put_str(&mut f, "slug", &m.slug);
            ResourceEntry {
                resource_type: resource_type.into(),
                name: key,
                id: Some(m.id.clone()),
                fields: f,
            }
        }
        "project" => {
            let m =
                project::Entity::find_by_id(id.to_owned()).one(db).await?.ok_or_else(not_found)?;
            let mut f = fields();
            put(&mut f, "name", serde_json::json!(m.name));
            put_str(&mut f, "description", &m.description);
            if !m.env.is_empty() {
                put(&mut f, "env", serde_json::json!(m.env));
            }
            if let Some(org) = org_name(db, &m.organization_id).await {
                put(&mut f, "organization_name", serde_json::json!(org));
            }
            ResourceEntry {
                resource_type: resource_type.into(),
                name: m.name.clone(),
                id: Some(m.project_id.clone()),
                fields: f,
            }
        }
        "environment" => {
            let m = environment::Entity::find_by_id(id.to_owned())
                .one(db)
                .await?
                .ok_or_else(not_found)?;
            let project = project::Entity::find_by_id(m.project_id.clone()).one(db).await?;
            let mut f = fields();
            put(&mut f, "name", serde_json::json!(m.name));
            put_str(&mut f, "description", &m.description);
            if !m.env.is_empty() {
                put(&mut f, "env", serde_json::json!(m.env));
            }
            put(&mut f, "is_default", serde_json::json!(m.is_default));
            if let Some(p) = &project {
                put(&mut f, "project_name", serde_json::json!(p.name));
                if let Some(org) = org_name(db, &p.organization_id).await {
                    put(&mut f, "organization_name", serde_json::json!(org));
                }
            }
            ResourceEntry {
                resource_type: resource_type.into(),
                name: m.name.clone(),
                id: Some(m.environment_id.clone()),
                fields: f,
            }
        }
        "application" => {
            let m = application::Entity::find_by_id(id.to_owned())
                .one(db)
                .await?
                .ok_or_else(not_found)?;
            let mut f = fields();
            put(&mut f, "name", serde_json::json!(m.name));
            put(&mut f, "app_name", serde_json::json!(m.app_name));
            put_str(&mut f, "description", &m.description);
            put_str(&mut f, "env", &m.env);
            put_str(&mut f, "build_secrets", &m.build_secrets);
            put(
                &mut f,
                "source_type",
                serde_json::json!(format!("{:?}", m.source_type).to_lowercase()),
            );
            put(
                &mut f,
                "build_type",
                serde_json::json!(format!("{:?}", m.build_type).to_lowercase()),
            );
            put_str(&mut f, "repository", &m.repository);
            put_str(&mut f, "owner", &m.owner);
            put_str(&mut f, "branch", &m.branch);
            put_str(&mut f, "build_path", &m.build_path);
            put_str(&mut f, "dockerfile", &m.dockerfile);
            put_str(&mut f, "docker_image", &m.docker_image);
            put_str(&mut f, "command", &m.command);
            put_str(&mut f, "build_args", &m.build_args);
            put_str(&mut f, "custom_git_url", &m.custom_git_url);
            put_str(&mut f, "custom_git_branch", &m.custom_git_branch);
            put_str(&mut f, "custom_git_build_path", &m.custom_git_build_path);
            put_str(&mut f, "memory_limit", &m.memory_limit);
            put_str(&mut f, "cpu_limit", &m.cpu_limit);
            put_str(&mut f, "memory_reservation", &m.memory_reservation);
            put_str(&mut f, "cpu_reservation", &m.cpu_reservation);
            put_str(&mut f, "publish_directory", &m.publish_directory);
            put(&mut f, "replicas", serde_json::json!(m.replicas));
            put(&mut f, "auto_deploy", serde_json::json!(m.auto_deploy));
            put(&mut f, "enable_submodules", serde_json::json!(m.enable_submodules));
            lineage_fields(&mut f, &lineage(db, &m.environment_id).await?);
            if let Some(s) = server_name(db, &m.server_id).await {
                put(&mut f, "server_name", serde_json::json!(s));
            }
            ResourceEntry {
                resource_type: resource_type.into(),
                name: m.app_name.clone(),
                id: Some(m.application_id.clone()),
                fields: f,
            }
        }
        "compose" => {
            let m =
                compose::Entity::find_by_id(id.to_owned()).one(db).await?.ok_or_else(not_found)?;
            let mut f = fields();
            put(&mut f, "name", serde_json::json!(m.name));
            put(&mut f, "app_name", serde_json::json!(m.app_name));
            put_str(&mut f, "description", &m.description);
            put_str(&mut f, "env", &m.env);
            put(&mut f, "compose_file", serde_json::json!(m.compose_file));
            put(
                &mut f,
                "source_type",
                serde_json::json!(format!("{:?}", m.source_type).to_lowercase()),
            );
            put(
                &mut f,
                "compose_type",
                serde_json::json!(format!("{:?}", m.compose_type).to_lowercase()),
            );
            put_str(&mut f, "repository", &m.repository);
            put_str(&mut f, "owner", &m.owner);
            put_str(&mut f, "branch", &m.branch);
            put_str(&mut f, "custom_git_url", &m.custom_git_url);
            put_str(&mut f, "custom_git_branch", &m.custom_git_branch);
            put(&mut f, "compose_path", serde_json::json!(m.compose_path));
            put(&mut f, "command", serde_json::json!(m.command));
            put(&mut f, "randomize", serde_json::json!(m.randomize));
            put(&mut f, "auto_deploy", serde_json::json!(m.auto_deploy));
            put(&mut f, "build_command", serde_json::json!(m.build_command));
            put(&mut f, "raw_mode", serde_json::json!(m.raw_mode));
            lineage_fields(&mut f, &lineage(db, &m.environment_id).await?);
            if let Some(s) = server_name(db, &m.server_id).await {
                put(&mut f, "server_name", serde_json::json!(s));
            }
            ResourceEntry {
                resource_type: resource_type.into(),
                name: m.app_name.clone(),
                id: Some(m.compose_id.clone()),
                fields: f,
            }
        }
        "postgres" => {
            let m =
                postgres::Entity::find_by_id(id.to_owned()).one(db).await?.ok_or_else(not_found)?;
            let mut f = fields();
            db_common_fields(
                &mut f,
                &m.name,
                &m.app_name,
                &m.description,
                &m.env,
                &m.docker_image,
                &m.command,
                Some(&m.database_name),
                Some(&m.database_user),
                &m.database_password,
                m.external_port,
                &m.memory_limit,
                &m.cpu_limit,
                &m.memory_reservation,
                &m.cpu_reservation,
                m.replicas,
            );
            lineage_fields(&mut f, &lineage(db, &m.environment_id).await?);
            if let Some(s) = server_name(db, &m.server_id).await {
                put(&mut f, "server_name", serde_json::json!(s));
            }
            ResourceEntry {
                resource_type: resource_type.into(),
                name: m.app_name.clone(),
                id: Some(m.postgres_id.clone()),
                fields: f,
            }
        }
        "mysql" => {
            let m =
                mysql::Entity::find_by_id(id.to_owned()).one(db).await?.ok_or_else(not_found)?;
            let mut f = fields();
            db_common_fields(
                &mut f,
                &m.name,
                &m.app_name,
                &m.description,
                &m.env,
                &m.docker_image,
                &m.command,
                Some(&m.database_name),
                Some(&m.database_user),
                &m.database_password,
                m.external_port,
                &m.memory_limit,
                &m.cpu_limit,
                &m.memory_reservation,
                &m.cpu_reservation,
                m.replicas,
            );
            put(&mut f, "database_root_password", serde_json::json!(m.database_root_password));
            lineage_fields(&mut f, &lineage(db, &m.environment_id).await?);
            if let Some(s) = server_name(db, &m.server_id).await {
                put(&mut f, "server_name", serde_json::json!(s));
            }
            ResourceEntry {
                resource_type: resource_type.into(),
                name: m.app_name.clone(),
                id: Some(m.mysql_id.clone()),
                fields: f,
            }
        }
        "mariadb" => {
            let m =
                mariadb::Entity::find_by_id(id.to_owned()).one(db).await?.ok_or_else(not_found)?;
            let mut f = fields();
            db_common_fields(
                &mut f,
                &m.name,
                &m.app_name,
                &m.description,
                &m.env,
                &m.docker_image,
                &m.command,
                Some(&m.database_name),
                Some(&m.database_user),
                &m.database_password,
                m.external_port,
                &m.memory_limit,
                &m.cpu_limit,
                &m.memory_reservation,
                &m.cpu_reservation,
                m.replicas,
            );
            put(&mut f, "database_root_password", serde_json::json!(m.database_root_password));
            lineage_fields(&mut f, &lineage(db, &m.environment_id).await?);
            if let Some(s) = server_name(db, &m.server_id).await {
                put(&mut f, "server_name", serde_json::json!(s));
            }
            ResourceEntry {
                resource_type: resource_type.into(),
                name: m.app_name.clone(),
                id: Some(m.mariadb_id.clone()),
                fields: f,
            }
        }
        "mongo" => {
            let m =
                mongo::Entity::find_by_id(id.to_owned()).one(db).await?.ok_or_else(not_found)?;
            let mut f = fields();
            db_common_fields(
                &mut f,
                &m.name,
                &m.app_name,
                &m.description,
                &m.env,
                &m.docker_image,
                &m.command,
                None,
                Some(&m.database_user),
                &m.database_password,
                m.external_port,
                &m.memory_limit,
                &m.cpu_limit,
                &m.memory_reservation,
                &m.cpu_reservation,
                m.replicas,
            );
            lineage_fields(&mut f, &lineage(db, &m.environment_id).await?);
            if let Some(s) = server_name(db, &m.server_id).await {
                put(&mut f, "server_name", serde_json::json!(s));
            }
            ResourceEntry {
                resource_type: resource_type.into(),
                name: m.app_name.clone(),
                id: Some(m.mongo_id.clone()),
                fields: f,
            }
        }
        "redis" => {
            let m =
                redis::Entity::find_by_id(id.to_owned()).one(db).await?.ok_or_else(not_found)?;
            let mut f = fields();
            db_common_fields(
                &mut f,
                &m.name,
                &m.app_name,
                &m.description,
                &m.env,
                &m.docker_image,
                &m.command,
                None,
                None,
                &m.database_password,
                m.external_port,
                &m.memory_limit,
                &m.cpu_limit,
                &m.memory_reservation,
                &m.cpu_reservation,
                m.replicas,
            );
            lineage_fields(&mut f, &lineage(db, &m.environment_id).await?);
            if let Some(s) = server_name(db, &m.server_id).await {
                put(&mut f, "server_name", serde_json::json!(s));
            }
            ResourceEntry {
                resource_type: resource_type.into(),
                name: m.app_name.clone(),
                id: Some(m.redis_id.clone()),
                fields: f,
            }
        }
        "libsql" => {
            let m =
                libsql::Entity::find_by_id(id.to_owned()).one(db).await?.ok_or_else(not_found)?;
            let mut f = fields();
            db_common_fields(
                &mut f,
                &m.name,
                &m.app_name,
                &m.description,
                &m.env,
                &m.docker_image,
                &m.command,
                None,
                Some(&m.database_user),
                &m.database_password,
                m.external_port,
                &m.memory_limit,
                &m.cpu_limit,
                &m.memory_reservation,
                &m.cpu_reservation,
                m.replicas,
            );
            lineage_fields(&mut f, &lineage(db, &m.environment_id).await?);
            if let Some(s) = server_name(db, &m.server_id).await {
                put(&mut f, "server_name", serde_json::json!(s));
            }
            ResourceEntry {
                resource_type: resource_type.into(),
                name: m.app_name.clone(),
                id: Some(m.libsql_id.clone()),
                fields: f,
            }
        }
        "server" => {
            let m =
                server::Entity::find_by_id(id.to_owned()).one(db).await?.ok_or_else(not_found)?;
            let mut f = fields();
            put(&mut f, "name", serde_json::json!(m.name));
            put_str(&mut f, "description", &m.description);
            put(&mut f, "ip_address", serde_json::json!(m.ip_address));
            put(&mut f, "port", serde_json::json!(m.port));
            put(&mut f, "username", serde_json::json!(m.username));
            put(&mut f, "app_name", serde_json::json!(m.app_name));
            put(
                &mut f,
                "server_type",
                serde_json::json!(format!("{:?}", m.server_type).to_lowercase()),
            );
            put(&mut f, "runtime_target", serde_json::json!(m.runtime_target));
            put(&mut f, "proxy_type", serde_json::json!(m.proxy_type));
            put(&mut f, "enable_docker_cleanup", serde_json::json!(m.enable_docker_cleanup));
            if let Some(org) = org_name(db, &m.organization_id).await {
                put(&mut f, "organization_name", serde_json::json!(org));
            }
            if let Some(key_id) = &m.ssh_key_id
                && let Ok(Some(k)) = ssh_key::Entity::find_by_id(key_id.clone()).one(db).await
            {
                put(&mut f, "ssh_key_name", serde_json::json!(k.name));
            }
            ResourceEntry {
                resource_type: resource_type.into(),
                name: m.name.clone(),
                id: Some(m.server_id.clone()),
                fields: f,
            }
        }
        "registry" => {
            let m =
                registry::Entity::find_by_id(id.to_owned()).one(db).await?.ok_or_else(not_found)?;
            let mut f = fields();
            put(&mut f, "name", serde_json::json!(m.registry_name));
            put_str(&mut f, "image_prefix", &m.image_prefix);
            put(&mut f, "username", serde_json::json!(m.username));
            put(&mut f, "password", serde_json::json!(m.password));
            put(&mut f, "registry_url", serde_json::json!(m.registry_url));
            put(&mut f, "registry_type", serde_json::json!(format!("{:?}", m.registry_type)));
            if let Some(org) = org_name(db, &m.organization_id).await {
                put(&mut f, "organization_name", serde_json::json!(org));
            }
            ResourceEntry {
                resource_type: resource_type.into(),
                name: m.registry_name.clone(),
                id: Some(m.registry_id.clone()),
                fields: f,
            }
        }
        "destination" => {
            let m = destination::Entity::find_by_id(id.to_owned())
                .one(db)
                .await?
                .ok_or_else(not_found)?;
            let mut f = fields();
            put(&mut f, "name", serde_json::json!(m.name));
            put_str(&mut f, "provider", &m.provider);
            put(&mut f, "access_key", serde_json::json!(m.access_key));
            put(&mut f, "secret_access_key", serde_json::json!(m.secret_access_key));
            put(&mut f, "bucket", serde_json::json!(m.bucket));
            put(&mut f, "region", serde_json::json!(m.region));
            put(&mut f, "endpoint", serde_json::json!(m.endpoint));
            if let Some(org) = org_name(db, &m.organization_id).await {
                put(&mut f, "organization_name", serde_json::json!(org));
            }
            ResourceEntry {
                resource_type: resource_type.into(),
                name: m.name.clone(),
                id: Some(m.destination_id.clone()),
                fields: f,
            }
        }
        "ssh_key" => {
            let m =
                ssh_key::Entity::find_by_id(id.to_owned()).one(db).await?.ok_or_else(not_found)?;
            let mut f = fields();
            put(&mut f, "name", serde_json::json!(m.name));
            put_str(&mut f, "description", &m.description);
            put(&mut f, "public_key", serde_json::json!(m.public_key));
            put(&mut f, "private_key", serde_json::json!(m.private_key));
            if let Some(org) = org_name(db, &m.organization_id).await {
                put(&mut f, "organization_name", serde_json::json!(org));
            }
            ResourceEntry {
                resource_type: resource_type.into(),
                name: m.name.clone(),
                id: Some(m.ssh_key_id.clone()),
                fields: f,
            }
        }
        "backup" => {
            let m =
                backup::Entity::find_by_id(id.to_owned()).one(db).await?.ok_or_else(not_found)?;
            let mut f = fields();
            put(&mut f, "app_name", serde_json::json!(m.app_name));
            put(&mut f, "schedule", serde_json::json!(m.schedule));
            put(&mut f, "database", serde_json::json!(m.database));
            put(&mut f, "prefix", serde_json::json!(m.prefix));
            put(
                &mut f,
                "backup_type",
                serde_json::json!(format!("{:?}", m.backup_type).to_lowercase()),
            );
            put(
                &mut f,
                "database_type",
                serde_json::json!(format!("{:?}", m.database_type).to_lowercase()),
            );
            put(&mut f, "enabled", serde_json::json!(m.enabled));
            put(&mut f, "keep_latest_count", serde_json::json!(m.keep_latest_count));
            put(&mut f, "wal_archiving", serde_json::json!(m.wal_archiving));
            put_str(&mut f, "service_name", &m.service_name);
            if let Ok(Some(d)) =
                destination::Entity::find_by_id(m.destination_id.clone()).one(db).await
            {
                put(&mut f, "destination_name", serde_json::json!(d.name));
            }
            ResourceEntry {
                resource_type: resource_type.into(),
                name: m.app_name.clone(),
                id: Some(m.backup_id.clone()),
                fields: f,
            }
        }
        "schedule" => {
            let m =
                schedule::Entity::find_by_id(id.to_owned()).one(db).await?.ok_or_else(not_found)?;
            let mut f = fields();
            put(&mut f, "name", serde_json::json!(m.name));
            put(&mut f, "cron_expression", serde_json::json!(m.cron_expression));
            put(&mut f, "command", serde_json::json!(m.command));
            put(
                &mut f,
                "shell_type",
                serde_json::json!(format!("{:?}", m.shell_type).to_lowercase()),
            );
            put(
                &mut f,
                "schedule_type",
                serde_json::json!(format!("{:?}", m.schedule_type).to_lowercase()),
            );
            put(&mut f, "enabled", serde_json::json!(m.enabled));
            let service_id = m
                .application_id
                .clone()
                .or_else(|| m.compose_id.clone())
                .or_else(|| m.server_id.clone())
                .unwrap_or_default();
            put(&mut f, "service_id", serde_json::json!(service_id));
            ResourceEntry {
                resource_type: resource_type.into(),
                name: m.name.clone(),
                id: Some(m.schedule_id),
                fields: f,
            }
        }
        "domain" => {
            let m =
                domain::Entity::find_by_id(id.to_owned()).one(db).await?.ok_or_else(not_found)?;
            let mut f = fields();
            put(&mut f, "host", serde_json::json!(m.host));
            put(&mut f, "https", serde_json::json!(m.https));
            if let Some(p) = m.port {
                put(&mut f, "port", serde_json::json!(p));
            }
            put_str(&mut f, "path", &m.path);
            put_str(&mut f, "service_name", &m.service_name);
            put(&mut f, "enabled", serde_json::json!(m.enabled));
            put(
                &mut f,
                "certificate_type",
                serde_json::json!(format!("{:?}", m.certificate_type).to_lowercase()),
            );
            if let Some(app_id) = &m.application_id
                && let Ok(Some(a)) = application::Entity::find_by_id(app_id.clone()).one(db).await
            {
                put(&mut f, "application_app_name", serde_json::json!(a.app_name));
            }
            if let Some(c_id) = &m.compose_id
                && let Ok(Some(c)) = compose::Entity::find_by_id(c_id.clone()).one(db).await
            {
                put(&mut f, "compose_app_name", serde_json::json!(c.app_name));
            }
            ResourceEntry {
                resource_type: resource_type.into(),
                name: m.host.clone(),
                id: Some(m.domain_id.clone()),
                fields: f,
            }
        }
        "custom_role" => {
            let m = custom_role::Entity::find_by_id(id.to_owned())
                .one(db)
                .await?
                .ok_or_else(not_found)?;
            let mut f = fields();
            put(&mut f, "name", serde_json::json!(m.name));
            put_str(&mut f, "description", &m.description);
            put(&mut f, "permissions", m.permissions.clone());
            if let Some(org) = org_name(db, &m.organization_id).await {
                put(&mut f, "organization_name", serde_json::json!(org));
            }
            ResourceEntry {
                resource_type: resource_type.into(),
                name: m.name.clone(),
                id: Some(m.id.clone()),
                fields: f,
            }
        }
        "tag" => {
            let m = tag::Entity::find_by_id(id.to_owned()).one(db).await?.ok_or_else(not_found)?;
            let mut f = fields();
            put(&mut f, "name", serde_json::json!(m.name));
            put_str(&mut f, "color", &m.color);
            if let Some(org) = org_name(db, &m.organization_id).await {
                put(&mut f, "organization_name", serde_json::json!(org));
            }
            ResourceEntry {
                resource_type: resource_type.into(),
                name: m.name.clone(),
                id: Some(m.tag_id.clone()),
                fields: f,
            }
        }
        other => {
            // Engine databases share one table, told apart by the engine slug.
            if Engine::parse(other).is_some_and(|e| {
                !matches!(
                    e,
                    Engine::Postgres
                        | Engine::Mysql
                        | Engine::Mariadb
                        | Engine::Mongo
                        | Engine::Redis
                        | Engine::Libsql
                )
            }) {
                let m = engine_database::Entity::find_by_id(id.to_owned())
                    .one(db)
                    .await?
                    .ok_or_else(not_found)?;
                let mut f = fields();
                db_common_fields(
                    &mut f,
                    &m.name,
                    &m.app_name,
                    &m.description,
                    &m.env,
                    &m.docker_image,
                    &m.command,
                    m.database_name.as_deref(),
                    m.database_user.as_deref(),
                    &m.database_password,
                    m.external_port,
                    &m.memory_limit,
                    &m.cpu_limit,
                    &m.memory_reservation,
                    &m.cpu_reservation,
                    1,
                );
                lineage_fields(&mut f, &lineage(db, &m.environment_id).await?);
                if let Some(s) = server_name(db, &m.server_id).await {
                    put(&mut f, "server_name", serde_json::json!(s));
                }
                ResourceEntry {
                    resource_type: m.engine.clone(),
                    name: m.app_name.clone(),
                    id: Some(m.engine_database_id.clone()),
                    fields: f,
                }
            } else {
                return Err(ConfigError::Unsupported(other.to_owned()));
            }
        }
    };
    let mut entry = entry;
    finish(&mut entry);
    Ok(entry)
}

fn in_org(lineage: &Option<Lineage>, organization_id: &Option<String>) -> bool {
    organization_id
        .as_ref()
        .is_none_or(|want| lineage.as_ref().is_some_and(|l| &l.organization_id == want))
}

/// Every resource (optionally scoped to one organization) as export entries, dependency-ordered.
#[instrument(skip(db))]
pub async fn export_all(
    db: &DatabaseConnection,
    organization_id: Option<&str>,
) -> Result<Vec<ResourceEntry>, ConfigError> {
    let org_filter: Option<String> = organization_id.map(str::to_owned);
    let mut out: Vec<ResourceEntry> = Vec::new();
    let push = |out: &mut Vec<ResourceEntry>, mut e: ResourceEntry| {
        finish(&mut e);
        out.push(e);
    };

    for m in organization::Entity::find().all(db).await? {
        if org_filter.as_deref().is_some_and(|want| want != m.id) {
            continue;
        }
        let key = m.slug.clone().filter(|s| !s.is_empty()).unwrap_or_else(|| m.name.clone());
        let mut f = fields();
        put(&mut f, "name", serde_json::json!(m.name));
        put_str(&mut f, "slug", &m.slug);
        push(
            &mut out,
            ResourceEntry {
                resource_type: "organization".into(),
                name: key,
                id: Some(m.id.clone()),
                fields: f,
            },
        );
    }
    for m in project::Entity::find().all(db).await? {
        if org_filter.as_ref().is_some_and(|want| want != &m.organization_id) {
            continue;
        }
        let mut f = fields();
        put(&mut f, "name", serde_json::json!(m.name));
        put_str(&mut f, "description", &m.description);
        if !m.env.is_empty() {
            put(&mut f, "env", serde_json::json!(m.env));
        }
        if let Some(org) = org_name(db, &m.organization_id).await {
            put(&mut f, "organization_name", serde_json::json!(org));
        }
        push(
            &mut out,
            ResourceEntry {
                resource_type: "project".into(),
                name: m.name.clone(),
                id: Some(m.project_id.clone()),
                fields: f,
            },
        );
    }
    for m in environment::Entity::find().all(db).await? {
        let lin = lineage(db, &m.environment_id).await?;
        if !in_org(&lin, &org_filter) {
            continue;
        }
        let mut f = fields();
        put(&mut f, "name", serde_json::json!(m.name));
        put_str(&mut f, "description", &m.description);
        if !m.env.is_empty() {
            put(&mut f, "env", serde_json::json!(m.env));
        }
        put(&mut f, "is_default", serde_json::json!(m.is_default));
        lineage_fields(&mut f, &lin);
        push(
            &mut out,
            ResourceEntry {
                resource_type: "environment".into(),
                name: m.name.clone(),
                id: Some(m.environment_id.clone()),
                fields: f,
            },
        );
    }
    // Services: applications and composes.
    for m in application::Entity::find().all(db).await? {
        let lin = lineage(db, &m.environment_id).await?;
        if !in_org(&lin, &org_filter) {
            continue;
        }
        push(&mut out, export_entry(db, "application", &m.application_id).await?);
    }
    for m in compose::Entity::find().all(db).await? {
        if !in_org(&lineage(db, &m.environment_id).await?, &org_filter) {
            continue;
        }
        push(&mut out, export_entry(db, "compose", &m.compose_id).await?);
    }
    for m in postgres::Entity::find().all(db).await? {
        if in_org(&lineage(db, &m.environment_id).await?, &org_filter) {
            push(&mut out, export_entry(db, "postgres", &m.postgres_id).await?);
        }
    }
    for m in mysql::Entity::find().all(db).await? {
        if in_org(&lineage(db, &m.environment_id).await?, &org_filter) {
            push(&mut out, export_entry(db, "mysql", &m.mysql_id).await?);
        }
    }
    for m in mariadb::Entity::find().all(db).await? {
        if in_org(&lineage(db, &m.environment_id).await?, &org_filter) {
            push(&mut out, export_entry(db, "mariadb", &m.mariadb_id).await?);
        }
    }
    for m in mongo::Entity::find().all(db).await? {
        if in_org(&lineage(db, &m.environment_id).await?, &org_filter) {
            push(&mut out, export_entry(db, "mongo", &m.mongo_id).await?);
        }
    }
    for m in redis::Entity::find().all(db).await? {
        if in_org(&lineage(db, &m.environment_id).await?, &org_filter) {
            push(&mut out, export_entry(db, "redis", &m.redis_id).await?);
        }
    }
    for m in libsql::Entity::find().all(db).await? {
        if in_org(&lineage(db, &m.environment_id).await?, &org_filter) {
            push(&mut out, export_entry(db, "libsql", &m.libsql_id).await?);
        }
    }
    for m in engine_database::Entity::find().all(db).await? {
        if in_org(&lineage(db, &m.environment_id).await?, &org_filter) {
            push(&mut out, export_entry(db, &m.engine, &m.engine_database_id).await?);
        }
    }
    for m in server::Entity::find().all(db).await? {
        if org_filter.as_ref().is_some_and(|want| want != &m.organization_id) {
            continue;
        }
        push(&mut out, export_entry(db, "server", &m.server_id).await?);
    }
    for m in registry::Entity::find().all(db).await? {
        if org_filter.as_ref().is_some_and(|want| want != &m.organization_id) {
            continue;
        }
        push(&mut out, export_entry(db, "registry", &m.registry_id).await?);
    }
    for m in destination::Entity::find().all(db).await? {
        if org_filter.as_ref().is_some_and(|want| want != &m.organization_id) {
            continue;
        }
        push(&mut out, export_entry(db, "destination", &m.destination_id).await?);
    }
    for m in ssh_key::Entity::find().all(db).await? {
        if org_filter.as_ref().is_some_and(|want| want != &m.organization_id) {
            continue;
        }
        push(&mut out, export_entry(db, "ssh_key", &m.ssh_key_id).await?);
    }
    for m in backup::Entity::find().all(db).await? {
        push(&mut out, export_entry(db, "backup", &m.backup_id).await?);
    }
    for m in schedule::Entity::find().all(db).await? {
        if org_filter
            .as_ref()
            .is_some_and(|want| m.organization_id.as_deref() != Some(want.as_str()))
        {
            continue;
        }
        push(&mut out, export_entry(db, "schedule", &m.schedule_id).await?);
    }
    for m in domain::Entity::find().all(db).await? {
        push(&mut out, export_entry(db, "domain", &m.domain_id).await?);
    }
    for m in custom_role::Entity::find().all(db).await? {
        if org_filter.as_ref().is_some_and(|want| want != &m.organization_id) {
            continue;
        }
        push(&mut out, export_entry(db, "custom_role", &m.id).await?);
    }
    for m in tag::Entity::find().all(db).await? {
        if org_filter.as_ref().is_some_and(|want| want != &m.organization_id) {
            continue;
        }
        push(&mut out, export_entry(db, "tag", &m.tag_id).await?);
    }
    out.sort_by_key(|e| dependency_rank(&e.resource_type));
    Ok(out)
}

/// Serialise a document to TOML text.
pub fn document_to_toml(doc: &ResourceDocument) -> Result<String, ConfigError> {
    toml::to_string(doc)
        .map_err(|e| ConfigError::Document(format!("could not write the TOML document: {e}")))
}

/// Parse TOML text into a document, refusing another format version.
pub fn parse_document(text: &str) -> Result<ResourceDocument, ConfigError> {
    let doc: ResourceDocument = toml::from_str(text)
        .map_err(|e| ConfigError::Document(format!("invalid TOML document: {e}")))?;
    doc.check_version().map_err(ConfigError::Document)?;
    Ok(doc)
}

// ---------------------------------------------------------------------------
// Resolution helpers
// ---------------------------------------------------------------------------

async fn find_org_by_key(
    db: &DatabaseConnection,
    key: &str,
) -> Result<Option<organization::Model>, DbErr> {
    if let Some(m) = organization::Entity::find_by_id(key.to_owned()).one(db).await? {
        return Ok(Some(m));
    }
    let by_slug = organization::Entity::find()
        .filter(organization::Column::Slug.eq(key.to_owned()))
        .one(db)
        .await?;
    if by_slug.is_some() {
        return Ok(by_slug);
    }
    organization::Entity::find().filter(organization::Column::Name.eq(key.to_owned())).one(db).await
}

async fn resolve_org(
    db: &DatabaseConnection,
    fields: &BTreeMap<String, serde_json::Value>,
    opts: &ApplyOptions,
) -> Result<Option<organization::Model>, DbErr> {
    if let Some(key) = get_str(fields, "organization_name")
        && let Some(org) = find_org_by_key(db, key).await?
    {
        return Ok(Some(org));
    }
    if let Some(id) = &opts.organization_id {
        return organization::Entity::find_by_id(id.clone()).one(db).await;
    }
    Ok(organization::Entity::find().all(db).await?.into_iter().next())
}

async fn find_project_by_name(
    db: &DatabaseConnection,
    name: &str,
    organization_id: Option<&str>,
) -> Result<Option<project::Model>, DbErr> {
    let mut q = project::Entity::find().filter(project::Column::Name.eq(name.to_owned()));
    if let Some(org) = organization_id {
        q = q.filter(project::Column::OrganizationId.eq(org.to_owned()));
    }
    q.one(db).await
}

async fn find_environment(
    db: &DatabaseConnection,
    fields: &BTreeMap<String, serde_json::Value>,
    opts: &ApplyOptions,
) -> Result<Option<environment::Model>, DbErr> {
    let env_name = get_str(fields, "environment_name");
    let project_name = get_str(fields, "project_name");
    let org = resolve_org(db, fields, opts).await?;
    if let (Some(env_name), Some(project_name)) = (env_name, project_name) {
        let project =
            find_project_by_name(db, project_name, org.as_ref().map(|o| o.id.as_str())).await?;
        if let Some(p) = project {
            return environment::Entity::find()
                .filter(environment::Column::ProjectId.eq(p.project_id))
                .filter(environment::Column::Name.eq(env_name.to_owned()))
                .one(db)
                .await;
        }
    }
    // Fallbacks: an environment id written directly, else the first one.
    if let Some(id) = get_str(fields, "environment_id")
        && let Some(env) = environment::Entity::find_by_id(id.to_owned()).one(db).await?
    {
        return Ok(Some(env));
    }
    Ok(environment::Entity::find().all(db).await?.into_iter().next())
}

async fn resolve_server_id(
    db: &DatabaseConnection,
    fields: &BTreeMap<String, serde_json::Value>,
) -> Result<Option<String>, DbErr> {
    if let Some(name) = get_str(fields, "server_name") {
        let found =
            server::Entity::find().filter(server::Column::Name.eq(name.to_owned())).one(db).await?;
        return Ok(found.map(|s| s.server_id));
    }
    Ok(get_str(fields, "server_id").map(str::to_owned))
}

fn note_secrets(entry: &ResourceEntry, report: &mut ApplyReport) {
    for (field, value) in &entry.fields {
        if is_secret_ref(value) && is_secret_field(field) {
            report
                .secret_refs_skipped
                .push(format!("{}/{}/{field}", entry.resource_type, entry.name));
        }
    }
}

/// Merge an exported (partly redacted) env text over the stored one:
/// a line whose value is empty in the document keeps the stored value
/// for the same key, so applying an export never wipes a secret.
fn merge_env(existing: &Option<String>, desired: &str) -> String {
    let Some(existing) = existing.as_deref() else {
        return desired.to_owned();
    };
    let stored: std::collections::BTreeMap<&str, &str> = existing
        .lines()
        .filter_map(|line| line.split_once('='))
        .map(|(k, v)| (k.trim(), v))
        .collect();
    desired
        .lines()
        .map(|line| match line.split_once('=') {
            Some((key, "")) => stored
                .get(key.trim())
                .filter(|v| !v.is_empty())
                .map_or_else(|| line.to_owned(), |v| format!("{}={v}", key.trim())),
            _ => line.to_owned(),
        })
        .collect::<Vec<_>>()
        .join("\n")
}

// ---------------------------------------------------------------------------
// Apply (import / sync apply)
// ---------------------------------------------------------------------------

/// Apply a document: create what is missing and update what differs,
/// in dependency order. Secret references never overwrite a stored
/// secret; failures are collected per resource in the report.
#[allow(clippy::large_futures)]
#[instrument(skip(db, doc, opts), fields(resources = doc.resources.len()))]
pub async fn apply_document(
    db: &DatabaseConnection,
    doc: &ResourceDocument,
    opts: &ApplyOptions,
) -> ApplyReport {
    let mut report = ApplyReport::default();
    let mut resources = doc.resources.clone();
    resources.sort_by_key(|e| dependency_rank(&e.resource_type));
    for entry in &resources {
        note_secrets(entry, &mut report);
        match apply_entry(db, entry, opts).await {
            Ok((Some(id), created)) => {
                if created {
                    report.created.push((entry.resource_type.clone(), entry.name.clone(), id));
                } else {
                    report.updated.push((entry.resource_type.clone(), entry.name.clone(), id));
                }
            }
            Ok((None, _)) => {}
            Err(e) => report.errors.push(format!("{}/{}: {e}", entry.resource_type, entry.name)),
        }
    }
    report
}

#[allow(clippy::large_futures)]
async fn apply_entry(
    db: &DatabaseConnection,
    entry: &ResourceEntry,
    opts: &ApplyOptions,
) -> Result<(Option<String>, bool), ConfigError> {
    match entry.resource_type.as_str() {
        "organization" => apply_organization(db, entry, opts).await,
        "project" => apply_project(db, entry, opts).await,
        "environment" => apply_environment(db, entry, opts).await,
        "application" => apply_application(db, entry, opts).await,
        "compose" => apply_compose(db, entry, opts).await,
        "postgres" | "mysql" | "mariadb" | "mongo" | "redis" | "libsql" => {
            apply_dedicated_database(db, entry, opts).await
        }
        "server" => apply_server(db, entry, opts).await,
        "registry" => apply_registry(db, entry, opts).await,
        "destination" => apply_destination(db, entry, opts).await,
        "ssh_key" => apply_ssh_key(db, entry, opts).await,
        "backup" => apply_backup(db, entry, opts).await,
        "schedule" => apply_schedule(db, entry, opts).await,
        "domain" => apply_domain(db, entry, opts).await,
        "custom_role" => apply_custom_role(db, entry, opts).await,
        "tag" => apply_tag(db, entry, opts).await,
        other => {
            if Engine::parse(other).is_some() {
                apply_engine_database(db, entry, opts).await
            } else {
                Err(ConfigError::Unsupported(other.to_owned()))
            }
        }
    }
}

fn missing_parent(what: &str) -> ConfigError {
    ConfigError::Document(format!(
        "no {what} to attach this resource to; create it first or name it in the document"
    ))
}

async fn apply_organization(
    db: &DatabaseConnection,
    entry: &ResourceEntry,
    opts: &ApplyOptions,
) -> Result<(Option<String>, bool), ConfigError> {
    if let Some(existing) = find_org_by_key(db, &entry.name).await? {
        let mut active: organization::ActiveModel = existing.clone().into();
        if let Some(slug) = get_str(&entry.fields, "slug") {
            active.slug = Set(Some(slug.to_owned()));
        }
        if let Some(name) = get_str(&entry.fields, "name") {
            active.name = Set(name.to_owned());
        }
        active.update(db).await?;
        return Ok((Some(existing.id), false));
    }
    let name = get_str(&entry.fields, "name").unwrap_or(&entry.name).to_owned();
    let org = core_svc::create_organization(db, name, opts.owner_user_id.clone()).await?;
    let mut active: organization::ActiveModel = org.clone().into();
    if let Some(slug) = get_str(&entry.fields, "slug").or(Some(&entry.name)) {
        active.slug = Set(Some(slug.to_owned()));
    }
    active.update(db).await?;
    Ok((Some(org.id), true))
}

async fn apply_project(
    db: &DatabaseConnection,
    entry: &ResourceEntry,
    opts: &ApplyOptions,
) -> Result<(Option<String>, bool), ConfigError> {
    let org = resolve_org(db, &entry.fields, opts)
        .await?
        .ok_or_else(|| missing_parent("organization"))?;
    let name = get_str(&entry.fields, "name").unwrap_or(&entry.name).to_owned();
    if let Some(existing) = find_project_by_name(db, &name, Some(&org.id)).await? {
        let mut active: project::ActiveModel = existing.clone().into();
        if let Some(d) = get_str(&entry.fields, "description") {
            active.description = Set(Some(d.to_owned()));
        }
        if let Some(env) = plain_str(&entry.fields, "env") {
            active.env = Set(env.to_owned());
        }
        active.update(db).await?;
        return Ok((Some(existing.project_id), false));
    }
    let created = core_svc::create_project(db, name, org.id).await?;
    let mut active: project::ActiveModel = created.clone().into();
    if let Some(d) = get_str(&entry.fields, "description") {
        active.description = Set(Some(d.to_owned()));
    }
    if let Some(env) = plain_str(&entry.fields, "env") {
        active.env = Set(env.to_owned());
    }
    active.update(db).await?;
    Ok((Some(created.project_id), true))
}

async fn apply_environment(
    db: &DatabaseConnection,
    entry: &ResourceEntry,
    opts: &ApplyOptions,
) -> Result<(Option<String>, bool), ConfigError> {
    let org = resolve_org(db, &entry.fields, opts)
        .await?
        .ok_or_else(|| missing_parent("organization"))?;
    let project_name = get_str(&entry.fields, "project_name")
        .ok_or_else(|| ConfigError::Document("an environment entry needs project_name".into()))?;
    let project = find_project_by_name(db, project_name, Some(&org.id))
        .await?
        .ok_or_else(|| ConfigError::Document(format!("project '{project_name}' not found")))?;
    let name = get_str(&entry.fields, "name").unwrap_or(&entry.name).to_owned();
    let existing = environment::Entity::find()
        .filter(environment::Column::ProjectId.eq(project.project_id.clone()))
        .filter(environment::Column::Name.eq(name.clone()))
        .one(db)
        .await?;
    let (model, created) = match existing {
        Some(m) => (m, false),
        None => (core_svc::create_environment(db, name, project.project_id).await?, true),
    };
    let mut active: environment::ActiveModel = model.clone().into();
    if let Some(d) = get_str(&entry.fields, "description") {
        active.description = Set(Some(d.to_owned()));
    }
    if let Some(env) = plain_str(&entry.fields, "env") {
        active.env = Set(env.to_owned());
    }
    if let Some(is_default) = get_bool(&entry.fields, "is_default") {
        active.is_default = Set(is_default);
    }
    active.update(db).await?;
    Ok((Some(model.environment_id), created))
}

fn parse_source_type(raw: Option<&str>) -> SourceType {
    match raw.unwrap_or("github").to_ascii_lowercase().as_str() {
        "docker" => SourceType::Docker,
        "git" => SourceType::Git,
        "gitlab" => SourceType::Gitlab,
        "bitbucket" => SourceType::Bitbucket,
        "azure" => SourceType::Azure,
        "gitea" => SourceType::Gitea,
        "drop" => SourceType::Drop,
        "dockerfile" => SourceType::Dockerfile,
        _ => SourceType::Github,
    }
}

fn parse_build_type(raw: Option<&str>) -> InfraBuildType {
    match raw.unwrap_or("dockerfile").to_ascii_lowercase().as_str() {
        "heroku_buildpacks" => InfraBuildType::HerokuBuildpacks,
        "paketo_buildpacks" => InfraBuildType::PaketoBuildpacks,
        "nixpacks" => InfraBuildType::Nixpacks,
        "static" => InfraBuildType::Static,
        "railpack" => InfraBuildType::Railpack,
        _ => InfraBuildType::Dockerfile,
    }
}

async fn apply_application(
    db: &DatabaseConnection,
    entry: &ResourceEntry,
    opts: &ApplyOptions,
) -> Result<(Option<String>, bool), ConfigError> {
    let existing = application::Entity::find()
        .filter(application::Column::AppName.eq(entry.name.clone()))
        .one(db)
        .await?;
    let (model, created) = if let Some(m) = existing {
        (m, false)
    } else {
        let env = find_environment(db, &entry.fields, opts)
            .await?
            .ok_or_else(|| missing_parent("environment"))?;
        let display = get_str(&entry.fields, "name").unwrap_or(&entry.name).to_owned();
        (
            core_svc::create_application(db, display, entry.name.clone(), env.environment_id)
                .await?,
            true,
        )
    };
    let mut active: application::ActiveModel = model.clone().into();
    let f = &entry.fields;
    if let Some(v) = get_str(f, "name") {
        active.name = Set(v.to_owned());
    }
    if let Some(v) = get_str(f, "description") {
        active.description = Set(Some(v.to_owned()));
    }
    if let Some(v) = plain_str(f, "env") {
        active.env = Set(Some(merge_env(&model.env, v)));
    }
    if let Some(v) = plain_str(f, "build_secrets") {
        active.build_secrets = Set(Some(v.to_owned()));
    }
    if let Some(v) = get_str(f, "source_type") {
        active.source_type = Set(parse_source_type(Some(v)));
    }
    if let Some(v) = get_str(f, "build_type") {
        active.build_type = Set(parse_build_type(Some(v)));
    }
    if let Some(v) = get_str(f, "repository") {
        active.repository = Set(Some(v.to_owned()));
    }
    if let Some(v) = get_str(f, "owner") {
        active.owner = Set(Some(v.to_owned()));
    }
    if let Some(v) = get_str(f, "branch") {
        active.branch = Set(Some(v.to_owned()));
    }
    if let Some(v) = get_str(f, "build_path") {
        active.build_path = Set(Some(v.to_owned()));
    }
    if let Some(v) = get_str(f, "dockerfile") {
        active.dockerfile = Set(Some(v.to_owned()));
    }
    if let Some(v) = get_str(f, "docker_image") {
        active.docker_image = Set(Some(v.to_owned()));
    }
    if let Some(v) = get_str(f, "command") {
        active.command = Set(Some(v.to_owned()));
    }
    if let Some(v) = get_str(f, "build_args") {
        active.build_args = Set(Some(v.to_owned()));
    }
    if let Some(v) = get_str(f, "custom_git_url") {
        active.custom_git_url = Set(Some(v.to_owned()));
    }
    if let Some(v) = get_str(f, "custom_git_branch") {
        active.custom_git_branch = Set(Some(v.to_owned()));
    }
    if let Some(v) = get_str(f, "custom_git_build_path") {
        active.custom_git_build_path = Set(Some(v.to_owned()));
    }
    if let Some(v) = get_str(f, "memory_limit") {
        active.memory_limit = Set(Some(v.to_owned()));
    }
    if let Some(v) = get_str(f, "cpu_limit") {
        active.cpu_limit = Set(Some(v.to_owned()));
    }
    if let Some(v) = get_str(f, "memory_reservation") {
        active.memory_reservation = Set(Some(v.to_owned()));
    }
    if let Some(v) = get_str(f, "cpu_reservation") {
        active.cpu_reservation = Set(Some(v.to_owned()));
    }
    if let Some(v) = get_str(f, "publish_directory") {
        active.publish_directory = Set(Some(v.to_owned()));
    }
    if let Some(v) = get_i64(f, "replicas") {
        active.replicas = Set(i32::try_from(v).unwrap_or(1));
    }
    if let Some(v) = get_bool(f, "auto_deploy") {
        active.auto_deploy = Set(Some(v));
    }
    if let Some(v) = get_bool(f, "enable_submodules") {
        active.enable_submodules = Set(v);
    }
    if let Ok(Some(sid)) = resolve_server_id(db, f).await {
        active.server_id = Set(Some(sid));
    }
    if created {
        active.application_status = Set(ApplicationStatus::Idle);
    }
    let saved = core_svc::update_application(db, active).await?;
    Ok((Some(saved.application_id), created))
}

fn parse_compose_source(raw: Option<&str>) -> SourceTypeCompose {
    match raw.unwrap_or("raw").to_ascii_lowercase().as_str() {
        "git" => SourceTypeCompose::Git,
        "github" => SourceTypeCompose::Github,
        "gitlab" => SourceTypeCompose::Gitlab,
        "bitbucket" => SourceTypeCompose::Bitbucket,
        "azure" => SourceTypeCompose::Azure,
        "gitea" => SourceTypeCompose::Gitea,
        _ => SourceTypeCompose::Raw,
    }
}

async fn apply_compose(
    db: &DatabaseConnection,
    entry: &ResourceEntry,
    opts: &ApplyOptions,
) -> Result<(Option<String>, bool), ConfigError> {
    let existing = compose::Entity::find()
        .filter(compose::Column::AppName.eq(entry.name.clone()))
        .one(db)
        .await?;
    let (model, created) = if let Some(m) = existing {
        (m, false)
    } else {
        let env = find_environment(db, &entry.fields, opts)
            .await?
            .ok_or_else(|| missing_parent("environment"))?;
        let display = get_str(&entry.fields, "name").unwrap_or(&entry.name).to_owned();
        let compose_file =
            get_str(&entry.fields, "compose_file").unwrap_or("services: {}\n").to_owned();
        (
            core_svc::create_compose(
                db,
                display,
                entry.name.clone(),
                env.environment_id,
                compose_file,
                parse_compose_source(get_str(&entry.fields, "source_type")),
            )
            .await?,
            true,
        )
    };
    let mut active: compose::ActiveModel = model.clone().into();
    let f = &entry.fields;
    if let Some(v) = get_str(f, "name") {
        active.name = Set(v.to_owned());
    }
    if let Some(v) = get_str(f, "description") {
        active.description = Set(Some(v.to_owned()));
    }
    if let Some(v) = plain_str(f, "env") {
        active.env = Set(Some(merge_env(&model.env, v)));
    }
    if let Some(v) = get_str(f, "compose_file") {
        active.compose_file = Set(v.to_owned());
    }
    if let Some(v) = get_str(f, "source_type") {
        active.source_type = Set(parse_compose_source(Some(v)));
    }
    if let Some(v) = get_str(f, "compose_type") {
        active.compose_type = Set(match v.to_ascii_lowercase().as_str() {
            "stack" => ComposeType::Stack,
            _ => ComposeType::DockerCompose,
        });
    }
    if let Some(v) = get_str(f, "repository") {
        active.repository = Set(Some(v.to_owned()));
    }
    if let Some(v) = get_str(f, "owner") {
        active.owner = Set(Some(v.to_owned()));
    }
    if let Some(v) = get_str(f, "branch") {
        active.branch = Set(Some(v.to_owned()));
    }
    if let Some(v) = get_str(f, "custom_git_url") {
        active.custom_git_url = Set(Some(v.to_owned()));
    }
    if let Some(v) = get_str(f, "custom_git_branch") {
        active.custom_git_branch = Set(Some(v.to_owned()));
    }
    if let Some(v) = get_str(f, "compose_path") {
        active.compose_path = Set(v.to_owned());
    }
    if let Some(v) = get_str(f, "command") {
        active.command = Set(v.to_owned());
    }
    if let Some(v) = get_str(f, "build_command") {
        active.build_command = Set(v.to_owned());
    }
    if let Some(v) = get_bool(f, "randomize") {
        active.randomize = Set(v);
    }
    if let Some(v) = get_bool(f, "raw_mode") {
        active.raw_mode = Set(v);
    }
    if let Some(v) = get_bool(f, "auto_deploy") {
        active.auto_deploy = Set(Some(v));
    }
    if let Ok(Some(sid)) = resolve_server_id(db, f).await {
        active.server_id = Set(Some(sid));
    }
    if created {
        active.compose_status = Set(ApplicationStatus::Idle);
    }
    let saved = core_svc::update_compose(db, active).await?;
    Ok((Some(saved.compose_id), created))
}

fn generated_secret(prefix: &str) -> String {
    format!("{prefix}-{}", core_svc::generate_id())
}

async fn apply_dedicated_database(
    db: &DatabaseConnection,
    entry: &ResourceEntry,
    opts: &ApplyOptions,
) -> Result<(Option<String>, bool), ConfigError> {
    let engine = Engine::parse(&entry.resource_type)
        .ok_or_else(|| ConfigError::Unsupported(entry.resource_type.clone()))?;
    let f = &entry.fields;
    let password = plain_str(f, "database_password")
        .map_or_else(|| generated_secret("changed-on-first-deploy"), str::to_owned);
    let image = get_str(f, "docker_image").unwrap_or_else(|| engine.default_image()).to_owned();
    let display = get_str(f, "name").unwrap_or(&entry.name).to_owned();

    // Find existing by app_name in the engine's table.
    let existing_id: Option<String> = match engine {
        Engine::Postgres => postgres::Entity::find()
            .filter(postgres::Column::AppName.eq(entry.name.clone()))
            .one(db)
            .await?
            .map(|m| m.postgres_id),
        Engine::Mysql => mysql::Entity::find()
            .filter(mysql::Column::AppName.eq(entry.name.clone()))
            .one(db)
            .await?
            .map(|m| m.mysql_id),
        Engine::Mariadb => mariadb::Entity::find()
            .filter(mariadb::Column::AppName.eq(entry.name.clone()))
            .one(db)
            .await?
            .map(|m| m.mariadb_id),
        Engine::Mongo => mongo::Entity::find()
            .filter(mongo::Column::AppName.eq(entry.name.clone()))
            .one(db)
            .await?
            .map(|m| m.mongo_id),
        Engine::Redis => redis::Entity::find()
            .filter(redis::Column::AppName.eq(entry.name.clone()))
            .one(db)
            .await?
            .map(|m| m.redis_id),
        Engine::Libsql => libsql::Entity::find()
            .filter(libsql::Column::AppName.eq(entry.name.clone()))
            .one(db)
            .await?
            .map(|m| m.libsql_id),
        _ => None,
    };

    let (id, created) = if let Some(id) = existing_id {
        (id, false)
    } else {
        let env =
            find_environment(db, f, opts).await?.ok_or_else(|| missing_parent("environment"))?;
        let env_id = env.environment_id;
        let created_id = match engine {
            Engine::Postgres => {
                infra_svc::create_postgres(
                    db,
                    display.clone(),
                    entry.name.clone(),
                    get_str(f, "database_name").unwrap_or("app").to_owned(),
                    get_str(f, "database_user").unwrap_or("app").to_owned(),
                    password.clone(),
                    image.clone(),
                    env_id,
                )
                .await?
                .postgres_id
            }
            Engine::Mysql => {
                infra_svc::create_mysql(
                    db,
                    display.clone(),
                    entry.name.clone(),
                    get_str(f, "database_name").unwrap_or("app").to_owned(),
                    get_str(f, "database_user").unwrap_or("app").to_owned(),
                    password.clone(),
                    plain_str(f, "database_root_password")
                        .map_or_else(|| password.clone(), str::to_owned),
                    image.clone(),
                    env_id,
                )
                .await?
                .mysql_id
            }
            Engine::Mariadb => {
                infra_svc::create_mariadb(
                    db,
                    display.clone(),
                    entry.name.clone(),
                    get_str(f, "database_name").unwrap_or("app").to_owned(),
                    get_str(f, "database_user").unwrap_or("app").to_owned(),
                    password.clone(),
                    plain_str(f, "database_root_password")
                        .map_or_else(|| password.clone(), str::to_owned),
                    image.clone(),
                    env_id,
                )
                .await?
                .mariadb_id
            }
            Engine::Mongo => {
                infra_svc::create_mongo(
                    db,
                    display.clone(),
                    entry.name.clone(),
                    get_str(f, "database_user").unwrap_or("app").to_owned(),
                    password.clone(),
                    image.clone(),
                    env_id,
                )
                .await?
                .mongo_id
            }
            Engine::Redis => {
                infra_svc::create_redis(
                    db,
                    display.clone(),
                    entry.name.clone(),
                    password.clone(),
                    image.clone(),
                    env_id,
                )
                .await?
                .redis_id
            }
            Engine::Libsql => {
                infra_svc::create_libsql(
                    db,
                    display.clone(),
                    entry.name.clone(),
                    get_str(f, "database_user").unwrap_or("app").to_owned(),
                    password.clone(),
                    image.clone(),
                    env_id,
                )
                .await?
                .libsql_id
            }
            _ => return Err(ConfigError::Unsupported(entry.resource_type.clone())),
        };
        (created_id, true)
    };

    // Apply the carried fields onto the (new or existing) row.
    let server_id = resolve_server_id(db, f).await?;
    let apply_limits = |entry_fields: &BTreeMap<String, serde_json::Value>| {
        (
            get_str(entry_fields, "memory_limit").map(str::to_owned),
            get_str(entry_fields, "cpu_limit").map(str::to_owned),
            get_str(entry_fields, "memory_reservation").map(str::to_owned),
            get_str(entry_fields, "cpu_reservation").map(str::to_owned),
            get_i64(entry_fields, "external_port").and_then(|v| i32::try_from(v).ok()),
            get_str(entry_fields, "command").map(str::to_owned),
            get_str(entry_fields, "description").map(str::to_owned),
        )
    };
    let (mem, cpu, memr, cpur, ext_port, command, description) = apply_limits(f);
    match engine {
        Engine::Postgres => {
            let m = postgres::Entity::find_by_id(id.clone())
                .one(db)
                .await?
                .ok_or_else(|| ConfigError::Document("postgres vanished".into()))?;
            let mut a: postgres::ActiveModel = m.into();
            if let Some(v) = get_str(f, "name") {
                a.name = Set(v.to_owned());
            }
            if let Some(v) = plain_str(f, "env") {
                a.env = Set(Some(v.to_owned()));
            }
            if let Some(v) = description.clone() {
                a.description = Set(Some(v));
            }
            a.memory_limit = Set(mem);
            a.cpu_limit = Set(cpu);
            a.memory_reservation = Set(memr);
            a.cpu_reservation = Set(cpur);
            if ext_port.is_some() {
                a.external_port = Set(ext_port);
            }
            if command.is_some() {
                a.command = Set(command);
            }
            if server_id.is_some() {
                a.server_id = Set(server_id);
            }
            if created {
                a.application_status = Set(ApplicationStatus::Idle);
            }
            a.update(db).await?;
        }
        Engine::Mysql => {
            let m = mysql::Entity::find_by_id(id.clone())
                .one(db)
                .await?
                .ok_or_else(|| ConfigError::Document("mysql vanished".into()))?;
            let mut a: mysql::ActiveModel = m.into();
            if let Some(v) = get_str(f, "name") {
                a.name = Set(v.to_owned());
            }
            if let Some(v) = plain_str(f, "env") {
                a.env = Set(Some(v.to_owned()));
            }
            if let Some(v) = description.clone() {
                a.description = Set(Some(v));
            }
            a.memory_limit = Set(mem);
            a.cpu_limit = Set(cpu);
            a.memory_reservation = Set(memr);
            a.cpu_reservation = Set(cpur);
            if ext_port.is_some() {
                a.external_port = Set(ext_port);
            }
            if command.is_some() {
                a.command = Set(command);
            }
            if server_id.is_some() {
                a.server_id = Set(server_id);
            }
            if created {
                a.application_status = Set(ApplicationStatus::Idle);
            }
            a.update(db).await?;
        }
        Engine::Mariadb => {
            let m = mariadb::Entity::find_by_id(id.clone())
                .one(db)
                .await?
                .ok_or_else(|| ConfigError::Document("mariadb vanished".into()))?;
            let mut a: mariadb::ActiveModel = m.into();
            if let Some(v) = get_str(f, "name") {
                a.name = Set(v.to_owned());
            }
            if let Some(v) = plain_str(f, "env") {
                a.env = Set(Some(v.to_owned()));
            }
            if let Some(v) = description.clone() {
                a.description = Set(Some(v));
            }
            a.memory_limit = Set(mem);
            a.cpu_limit = Set(cpu);
            a.memory_reservation = Set(memr);
            a.cpu_reservation = Set(cpur);
            if ext_port.is_some() {
                a.external_port = Set(ext_port);
            }
            if command.is_some() {
                a.command = Set(command);
            }
            if server_id.is_some() {
                a.server_id = Set(server_id);
            }
            if created {
                a.application_status = Set(ApplicationStatus::Idle);
            }
            a.update(db).await?;
        }
        Engine::Mongo => {
            let m = mongo::Entity::find_by_id(id.clone())
                .one(db)
                .await?
                .ok_or_else(|| ConfigError::Document("mongo vanished".into()))?;
            let mut a: mongo::ActiveModel = m.into();
            if let Some(v) = get_str(f, "name") {
                a.name = Set(v.to_owned());
            }
            if let Some(v) = plain_str(f, "env") {
                a.env = Set(Some(v.to_owned()));
            }
            if let Some(v) = description.clone() {
                a.description = Set(Some(v));
            }
            a.memory_limit = Set(mem);
            a.cpu_limit = Set(cpu);
            a.memory_reservation = Set(memr);
            a.cpu_reservation = Set(cpur);
            if ext_port.is_some() {
                a.external_port = Set(ext_port);
            }
            if command.is_some() {
                a.command = Set(command);
            }
            if server_id.is_some() {
                a.server_id = Set(server_id);
            }
            if created {
                a.application_status = Set(ApplicationStatus::Idle);
            }
            a.update(db).await?;
        }
        Engine::Redis => {
            let m = redis::Entity::find_by_id(id.clone())
                .one(db)
                .await?
                .ok_or_else(|| ConfigError::Document("redis vanished".into()))?;
            let mut a: redis::ActiveModel = m.into();
            if let Some(v) = get_str(f, "name") {
                a.name = Set(v.to_owned());
            }
            if let Some(v) = plain_str(f, "env") {
                a.env = Set(Some(v.to_owned()));
            }
            if let Some(v) = description.clone() {
                a.description = Set(Some(v));
            }
            a.memory_limit = Set(mem);
            a.cpu_limit = Set(cpu);
            a.memory_reservation = Set(memr);
            a.cpu_reservation = Set(cpur);
            if ext_port.is_some() {
                a.external_port = Set(ext_port);
            }
            if command.is_some() {
                a.command = Set(command);
            }
            if server_id.is_some() {
                a.server_id = Set(server_id);
            }
            if created {
                a.application_status = Set(ApplicationStatus::Idle);
            }
            a.update(db).await?;
        }
        Engine::Libsql => {
            let m = libsql::Entity::find_by_id(id.clone())
                .one(db)
                .await?
                .ok_or_else(|| ConfigError::Document("libsql vanished".into()))?;
            let mut a: libsql::ActiveModel = m.into();
            if let Some(v) = get_str(f, "name") {
                a.name = Set(v.to_owned());
            }
            if let Some(v) = plain_str(f, "env") {
                a.env = Set(Some(v.to_owned()));
            }
            if let Some(v) = description.clone() {
                a.description = Set(Some(v));
            }
            a.memory_limit = Set(mem);
            a.cpu_limit = Set(cpu);
            a.memory_reservation = Set(memr);
            a.cpu_reservation = Set(cpur);
            if ext_port.is_some() {
                a.external_port = Set(ext_port);
            }
            if server_id.is_some() {
                a.server_id = Set(server_id);
            }
            if created {
                a.application_status = Set(ApplicationStatus::Idle);
            }
            a.update(db).await?;
        }
        _ => {}
    }
    Ok((Some(id), created))
}

async fn apply_engine_database(
    db: &DatabaseConnection,
    entry: &ResourceEntry,
    opts: &ApplyOptions,
) -> Result<(Option<String>, bool), ConfigError> {
    let f = &entry.fields;
    let existing = engine_database::Entity::find()
        .filter(engine_database::Column::AppName.eq(entry.name.clone()))
        .one(db)
        .await?;
    let (model, created) = if let Some(m) = existing {
        (m, false)
    } else {
        let env =
            find_environment(db, f, opts).await?.ok_or_else(|| missing_parent("environment"))?;
        let engine = Engine::parse(&entry.resource_type)
            .ok_or_else(|| ConfigError::Unsupported(entry.resource_type.clone()))?;
        let password = plain_str(f, "database_password")
            .map_or_else(|| generated_secret("changed-on-first-deploy"), str::to_owned);
        let m = infra_svc::create_engine_database(
            db,
            engine.slug(),
            get_str(f, "name").unwrap_or(&entry.name).to_owned(),
            entry.name.clone(),
            get_str(f, "database_name").map(str::to_owned),
            get_str(f, "database_user").map(str::to_owned),
            password,
            get_str(f, "docker_image").unwrap_or_else(|| engine.default_image()).to_owned(),
            env.environment_id,
        )
        .await?;
        (m, true)
    };
    let mut a: engine_database::ActiveModel = model.clone().into();
    if let Some(v) = get_str(f, "name") {
        a.name = Set(v.to_owned());
    }
    if let Some(v) = get_str(f, "description") {
        a.description = Set(Some(v.to_owned()));
    }
    if let Some(v) = plain_str(f, "env") {
        a.env = Set(Some(v.to_owned()));
    }
    if let Some(v) = get_str(f, "docker_image") {
        a.docker_image = Set(v.to_owned());
    }
    if let Some(v) = get_str(f, "memory_limit") {
        a.memory_limit = Set(Some(v.to_owned()));
    }
    if let Some(v) = get_str(f, "cpu_limit") {
        a.cpu_limit = Set(Some(v.to_owned()));
    }
    if let Ok(Some(sid)) = resolve_server_id(db, f).await {
        a.server_id = Set(Some(sid));
    }
    if created {
        a.application_status = Set(ApplicationStatus::Idle);
    }
    a.update(db).await?;
    Ok((Some(model.engine_database_id), created))
}

async fn apply_server(
    db: &DatabaseConnection,
    entry: &ResourceEntry,
    opts: &ApplyOptions,
) -> Result<(Option<String>, bool), ConfigError> {
    let f = &entry.fields;
    let existing =
        server::Entity::find().filter(server::Column::Name.eq(entry.name.clone())).one(db).await?;
    let (model, created) = if let Some(m) = existing {
        (m, false)
    } else {
        let org = resolve_org(db, f, opts).await?.ok_or_else(|| missing_parent("organization"))?;
        let m = core_svc::create_server(
            db,
            entry.name.clone(),
            get_str(f, "ip_address").unwrap_or("").to_owned(),
            i32::try_from(get_i64(f, "port").unwrap_or(22)).unwrap_or(22),
            get_str(f, "username").unwrap_or("root").to_owned(),
            get_str(f, "app_name").unwrap_or(&entry.name).to_owned(),
            org.id,
        )
        .await?;
        (m, true)
    };
    let mut a: server::ActiveModel = model.clone().into();
    if let Some(v) = get_str(f, "description") {
        a.description = Set(Some(v.to_owned()));
    }
    if let Some(v) = get_str(f, "runtime_target") {
        a.runtime_target = Set(v.to_owned());
    }
    if let Some(v) = get_str(f, "proxy_type") {
        a.proxy_type = Set(v.to_owned());
    }
    if let Some(v) = get_bool(f, "enable_docker_cleanup") {
        a.enable_docker_cleanup = Set(v);
    }
    if let Some(key_name) = get_str(f, "ssh_key_name")
        && let Ok(Some(k)) = ssh_key::Entity::find()
            .filter(ssh_key::Column::Name.eq(key_name.to_owned()))
            .one(db)
            .await
    {
        a.ssh_key_id = Set(Some(k.ssh_key_id));
    }
    a.update(db).await?;
    Ok((Some(model.server_id), created))
}

async fn apply_registry(
    db: &DatabaseConnection,
    entry: &ResourceEntry,
    opts: &ApplyOptions,
) -> Result<(Option<String>, bool), ConfigError> {
    let f = &entry.fields;
    let existing = registry::Entity::find()
        .filter(registry::Column::RegistryName.eq(entry.name.clone()))
        .one(db)
        .await?;
    if let Some(m) = existing {
        let mut a: registry::ActiveModel = m.clone().into();
        if let Some(v) = plain_str(f, "password") {
            a.password = Set(v.to_owned());
        }
        if let Some(v) = get_str(f, "image_prefix") {
            a.image_prefix = Set(Some(v.to_owned()));
        }
        if let Some(v) = get_str(f, "registry_url") {
            a.registry_url = Set(v.to_owned());
        }
        a.update(db).await?;
        return Ok((Some(m.registry_id), false));
    }
    let org = resolve_org(db, f, opts).await?.ok_or_else(|| missing_parent("organization"))?;
    let m = infra_svc::create_registry(
        db,
        entry.name.clone(),
        get_str(f, "image_prefix").map(str::to_owned),
        get_str(f, "username").unwrap_or("").to_owned(),
        plain_str(f, "password").unwrap_or("").to_owned(),
        get_str(f, "registry_url").unwrap_or("").to_owned(),
        match get_str(f, "registry_type").unwrap_or("SelfHosted") {
            "Cloud" | "cloud" => RegistryType::Cloud,
            _ => RegistryType::SelfHosted,
        },
        org.id,
    )
    .await?;
    Ok((Some(m.registry_id), true))
}

async fn apply_destination(
    db: &DatabaseConnection,
    entry: &ResourceEntry,
    opts: &ApplyOptions,
) -> Result<(Option<String>, bool), ConfigError> {
    let f = &entry.fields;
    let existing = destination::Entity::find()
        .filter(destination::Column::Name.eq(entry.name.clone()))
        .one(db)
        .await?;
    if let Some(m) = existing {
        let mut a: destination::ActiveModel = m.clone().into();
        if let Some(v) = get_str(f, "bucket") {
            a.bucket = Set(v.to_owned());
        }
        if let Some(v) = get_str(f, "region") {
            a.region = Set(v.to_owned());
        }
        if let Some(v) = get_str(f, "endpoint") {
            a.endpoint = Set(v.to_owned());
        }
        a.update(db).await?;
        return Ok((Some(m.destination_id), false));
    }
    let org = resolve_org(db, f, opts).await?.ok_or_else(|| missing_parent("organization"))?;
    let m = infra_svc::create_destination(
        db,
        entry.name.clone(),
        plain_str(f, "access_key").unwrap_or("").to_owned(),
        plain_str(f, "secret_access_key").unwrap_or("").to_owned(),
        get_str(f, "bucket").unwrap_or("").to_owned(),
        get_str(f, "region").unwrap_or("").to_owned(),
        get_str(f, "endpoint").unwrap_or("").to_owned(),
        org.id,
    )
    .await?;
    Ok((Some(m.destination_id), true))
}

async fn apply_ssh_key(
    db: &DatabaseConnection,
    entry: &ResourceEntry,
    opts: &ApplyOptions,
) -> Result<(Option<String>, bool), ConfigError> {
    let f = &entry.fields;
    if let Some(m) =
        ssh_key::Entity::find().filter(ssh_key::Column::Name.eq(entry.name.clone())).one(db).await?
    {
        let mut a: ssh_key::ActiveModel = m.clone().into();
        if let Some(v) = get_str(f, "description") {
            a.description = Set(Some(v.to_owned()));
        }
        if let Some(v) = get_str(f, "public_key") {
            a.public_key = Set(v.to_owned());
        }
        a.update(db).await?;
        return Ok((Some(m.ssh_key_id), false));
    }
    let org = resolve_org(db, f, opts).await?.ok_or_else(|| missing_parent("organization"))?;
    let m = infra_svc::create_ssh_key(
        db,
        entry.name.clone(),
        plain_str(f, "private_key").unwrap_or("").to_owned(),
        get_str(f, "public_key").unwrap_or("").to_owned(),
        org.id,
    )
    .await?;
    Ok((Some(m.ssh_key_id), true))
}

async fn backup_named(
    db: &DatabaseConnection,
    entry: &ResourceEntry,
) -> Result<Option<backup::Model>, DbErr> {
    let mut rows = backup::Entity::find()
        .filter(backup::Column::AppName.eq(entry.name.clone()))
        .all(db)
        .await?;
    let f = &entry.fields;
    let found =
        rows.iter().position(|row| entry.id.as_deref() == Some(&row.backup_id)).or_else(|| {
            rows.iter().position(|row| {
                get_str(f, "schedule") == Some(&row.schedule)
                    && get_str(f, "database").unwrap_or("") == row.database
                    && get_str(f, "prefix").unwrap_or("") == row.prefix
            })
        });
    Ok(match found {
        Some(index) => Some(rows.swap_remove(index)),
        None if entry.id.is_none() && rows.len() == 1 => rows.pop(),
        None => None,
    })
}

async fn apply_backup(
    db: &DatabaseConnection,
    entry: &ResourceEntry,
    _opts: &ApplyOptions,
) -> Result<(Option<String>, bool), ConfigError> {
    let f = &entry.fields;
    if let Some(m) = backup_named(db, entry).await? {
        let mut a: backup::ActiveModel = m.clone().into();
        if let Some(v) = get_str(f, "schedule") {
            a.schedule = Set(v.to_owned());
        }
        if let Some(v) = get_str(f, "database") {
            a.database = Set(v.to_owned());
        }
        if let Some(v) = get_i64(f, "keep_latest_count") {
            a.keep_latest_count = Set(Some(i32::try_from(v).unwrap_or(0)));
        }
        if let Some(v) = get_bool(f, "wal_archiving") {
            a.wal_archiving = Set(v);
        }
        if let Some(v) = get_bool(f, "enabled") {
            a.enabled = Set(Some(v));
        }
        a.update(db).await?;
        return Ok((Some(m.backup_id), false));
    }
    let destination_id = match get_str(f, "destination_name") {
        Some(name) => destination::Entity::find()
            .filter(destination::Column::Name.eq(name.to_owned()))
            .one(db)
            .await?
            .map(|d| d.destination_id),
        None => None,
    }
    .or_else(|| get_str(f, "destination_id").map(str::to_owned))
    .ok_or_else(|| ConfigError::Document("a backup entry needs destination_name".into()))?;
    let parse_backup_type = |raw: Option<&str>| match raw.unwrap_or("database") {
        "compose" => BackupType::Compose,
        _ => BackupType::Database,
    };
    let parse_db_type = |raw: Option<&str>| match raw.unwrap_or("postgres") {
        "mysql" => DatabaseType::Mysql,
        "mariadb" => DatabaseType::Mariadb,
        "mongo" => DatabaseType::Mongo,
        "libsql" => DatabaseType::Libsql,
        "clickhouse" => DatabaseType::Clickhouse,
        _ => DatabaseType::Postgres,
    };
    let m = infra_svc::create_backup(
        db,
        entry.name.clone(),
        get_str(f, "schedule").unwrap_or("").to_owned(),
        get_str(f, "database").unwrap_or("").to_owned(),
        get_str(f, "prefix").unwrap_or("").to_owned(),
        destination_id,
        parse_backup_type(get_str(f, "backup_type")),
        parse_db_type(get_str(f, "database_type")),
    )
    .await?;
    Ok((Some(m.backup_id), true))
}

async fn apply_schedule(
    db: &DatabaseConnection,
    entry: &ResourceEntry,
    _opts: &ApplyOptions,
) -> Result<(Option<String>, bool), ConfigError> {
    let f = &entry.fields;
    if let Some(m) = schedule::Entity::find()
        .filter(schedule::Column::Name.eq(entry.name.clone()))
        .one(db)
        .await?
    {
        let mut a: schedule::ActiveModel = m.clone().into();
        if let Some(v) = get_str(f, "cron_expression") {
            a.cron_expression = Set(v.to_owned());
        }
        if let Some(v) = get_str(f, "command") {
            a.command = Set(v.to_owned());
        }
        if let Some(v) = get_bool(f, "enabled") {
            a.enabled = Set(v);
        }
        a.update(db).await?;
        return Ok((Some(m.schedule_id), false));
    }
    let schedule_type = match get_str(f, "schedule_type").unwrap_or("application") {
        "compose" => ScheduleType::Compose,
        "server" => ScheduleType::Server,
        "local-server" | "localserver" => ScheduleType::LocalServer,
        _ => ScheduleType::Application,
    };
    let shell_type = match get_str(f, "shell_type").unwrap_or("bash") {
        "sh" => ShellType::Sh,
        _ => ShellType::Bash,
    };
    let m = core_svc::create_schedule(
        db,
        entry.name.clone(),
        get_str(f, "cron_expression").unwrap_or("").to_owned(),
        get_str(f, "command").unwrap_or("").to_owned(),
        shell_type,
        schedule_type,
        get_str(f, "service_id").unwrap_or("").to_owned(),
    )
    .await?;
    Ok((Some(m.schedule_id), true))
}

async fn apply_domain(
    db: &DatabaseConnection,
    entry: &ResourceEntry,
    opts: &ApplyOptions,
) -> Result<(Option<String>, bool), ConfigError> {
    let f = &entry.fields;
    let _ = opts;
    let (model, created) = if let Some(m) =
        domain::Entity::find().filter(domain::Column::Host.eq(entry.name.clone())).one(db).await?
    {
        (m, false)
    } else {
        let cert = match get_str(f, "certificate_type").unwrap_or("none") {
            "letsencrypt" => CertificateType::Letsencrypt,
            "custom" => CertificateType::Custom,
            _ => CertificateType::None,
        };
        (
            infra_svc::create_domain(
                db,
                entry.name.clone(),
                get_bool(f, "https").unwrap_or(false),
                cert,
            )
            .await?,
            true,
        )
    };
    let mut a: domain::ActiveModel = model.clone().into();
    if let Some(v) = get_i64(f, "port") {
        a.port = Set(Some(i32::try_from(v).unwrap_or(0)));
    }
    if let Some(v) = get_bool(f, "enabled") {
        a.enabled = Set(v);
    }
    if let Some(v) = get_str(f, "path") {
        a.path = Set(Some(v.to_owned()));
    }
    if let Some(v) = get_str(f, "service_name") {
        a.service_name = Set(Some(v.to_owned()));
    }
    if let Some(app_name) = get_str(f, "application_app_name")
        && let Ok(Some(app)) = application::Entity::find()
            .filter(application::Column::AppName.eq(app_name.to_owned()))
            .one(db)
            .await
    {
        a.application_id = Set(Some(app.application_id));
    }
    if let Some(app_name) = get_str(f, "compose_app_name")
        && let Ok(Some(c)) = compose::Entity::find()
            .filter(compose::Column::AppName.eq(app_name.to_owned()))
            .one(db)
            .await
    {
        a.compose_id = Set(Some(c.compose_id));
    }
    a.update(db).await?;
    Ok((Some(model.domain_id), created))
}

async fn apply_custom_role(
    db: &DatabaseConnection,
    entry: &ResourceEntry,
    opts: &ApplyOptions,
) -> Result<(Option<String>, bool), ConfigError> {
    let f = &entry.fields;
    let org = resolve_org(db, f, opts).await?.ok_or_else(|| missing_parent("organization"))?;
    if let Some(m) = custom_role::Entity::find()
        .filter(custom_role::Column::Name.eq(entry.name.clone()))
        .filter(custom_role::Column::OrganizationId.eq(org.id.clone()))
        .one(db)
        .await?
    {
        let mut a: custom_role::ActiveModel = m.clone().into();
        if let Some(v) = get_json(f, "permissions") {
            a.permissions = Set(v);
        }
        a.update(db).await?;
        return Ok((Some(m.id), false));
    }
    let permissions: Vec<String> =
        get_json(f, "permissions").and_then(|v| serde_json::from_value(v).ok()).unwrap_or_default();
    let m = core_svc::create_custom_role(
        db,
        entry.name.clone(),
        get_str(f, "description").map(str::to_owned),
        permissions,
        org.id,
    )
    .await?;
    Ok((Some(m.id), true))
}

async fn apply_tag(
    db: &DatabaseConnection,
    entry: &ResourceEntry,
    opts: &ApplyOptions,
) -> Result<(Option<String>, bool), ConfigError> {
    let f = &entry.fields;
    let org = resolve_org(db, f, opts).await?.ok_or_else(|| missing_parent("organization"))?;
    if let Some(m) = tag::Entity::find()
        .filter(tag::Column::Name.eq(entry.name.clone()))
        .filter(tag::Column::OrganizationId.eq(org.id.clone()))
        .one(db)
        .await?
    {
        let mut a: tag::ActiveModel = m.clone().into();
        if let Some(v) = get_str(f, "color") {
            a.color = Set(Some(v.to_owned()));
        }
        a.update(db).await?;
        return Ok((Some(m.tag_id), false));
    }
    let m = infra_svc::create_tag(
        db,
        entry.name.clone(),
        get_str(f, "color").map(str::to_owned),
        org.id,
    )
    .await?;
    Ok((Some(m.tag_id), true))
}

// ---------------------------------------------------------------------------
// Copy (AUT-011) and delete (sync)
// ---------------------------------------------------------------------------

/// Copy a resource under a new name. Returns `(new_id, new_name)`.
/// The copy is created fresh, so it starts idle with no running state.
#[instrument(skip(db))]
#[allow(clippy::large_futures)]
pub async fn copy_resource(
    db: &DatabaseConnection,
    resource_type: &str,
    id: &str,
    new_name: Option<&str>,
    opts: &ApplyOptions,
) -> Result<(String, String), ConfigError> {
    let mut entry = export_entry(db, resource_type, id).await?;
    let base = new_name.map_or_else(|| format!("{}-copy", entry.name), str::to_owned);
    // Make the natural key unique within the type.
    let mut candidate = base.clone();
    let mut n = 2u32;
    while entry_exists(db, &entry.resource_type, &candidate).await? {
        candidate = format!("{base}-{n}");
        n += 1;
    }
    entry.name = candidate.clone();
    entry.id = None;
    if let Some(name_field) = entry.fields.get_mut("name") {
        *name_field = serde_json::Value::String(candidate.clone());
    }
    if let Some(app_name) = entry.fields.get_mut("app_name")
        && app_name.as_str().is_some()
    {
        *app_name = serde_json::Value::String(candidate.clone());
    }
    let (new_id, _) = apply_entry(db, &entry, opts).await?;
    let new_id = new_id.ok_or_else(|| ConfigError::Document("the copy was not created".into()))?;
    Ok((new_id, candidate))
}

async fn entry_exists(
    db: &DatabaseConnection,
    resource_type: &str,
    name: &str,
) -> Result<bool, DbErr> {
    let found = match resource_type {
        "application" => application::Entity::find()
            .filter(application::Column::AppName.eq(name.to_owned()))
            .one(db)
            .await?
            .is_some(),
        "compose" => compose::Entity::find()
            .filter(compose::Column::AppName.eq(name.to_owned()))
            .one(db)
            .await?
            .is_some(),
        "postgres" => postgres::Entity::find()
            .filter(postgres::Column::AppName.eq(name.to_owned()))
            .one(db)
            .await?
            .is_some(),
        "mysql" => mysql::Entity::find()
            .filter(mysql::Column::AppName.eq(name.to_owned()))
            .one(db)
            .await?
            .is_some(),
        "mariadb" => mariadb::Entity::find()
            .filter(mariadb::Column::AppName.eq(name.to_owned()))
            .one(db)
            .await?
            .is_some(),
        "mongo" => mongo::Entity::find()
            .filter(mongo::Column::AppName.eq(name.to_owned()))
            .one(db)
            .await?
            .is_some(),
        "redis" => redis::Entity::find()
            .filter(redis::Column::AppName.eq(name.to_owned()))
            .one(db)
            .await?
            .is_some(),
        "libsql" => libsql::Entity::find()
            .filter(libsql::Column::AppName.eq(name.to_owned()))
            .one(db)
            .await?
            .is_some(),
        "server" => server::Entity::find()
            .filter(server::Column::Name.eq(name.to_owned()))
            .one(db)
            .await?
            .is_some(),
        "registry" => registry::Entity::find()
            .filter(registry::Column::RegistryName.eq(name.to_owned()))
            .one(db)
            .await?
            .is_some(),
        "destination" => destination::Entity::find()
            .filter(destination::Column::Name.eq(name.to_owned()))
            .one(db)
            .await?
            .is_some(),
        "ssh_key" => ssh_key::Entity::find()
            .filter(ssh_key::Column::Name.eq(name.to_owned()))
            .one(db)
            .await?
            .is_some(),
        "project" => project::Entity::find()
            .filter(project::Column::Name.eq(name.to_owned()))
            .one(db)
            .await?
            .is_some(),
        "environment" => environment::Entity::find()
            .filter(environment::Column::Name.eq(name.to_owned()))
            .one(db)
            .await?
            .is_some(),
        "organization" => find_org_by_key(db, name).await?.is_some(),
        "backup" => backup::Entity::find()
            .filter(backup::Column::AppName.eq(name.to_owned()))
            .one(db)
            .await?
            .is_some(),
        "schedule" => schedule::Entity::find()
            .filter(schedule::Column::Name.eq(name.to_owned()))
            .one(db)
            .await?
            .is_some(),
        "domain" => domain::Entity::find()
            .filter(domain::Column::Host.eq(name.to_owned()))
            .one(db)
            .await?
            .is_some(),
        "custom_role" => custom_role::Entity::find()
            .filter(custom_role::Column::Name.eq(name.to_owned()))
            .one(db)
            .await?
            .is_some(),
        "tag" => tag::Entity::find()
            .filter(tag::Column::Name.eq(name.to_owned()))
            .one(db)
            .await?
            .is_some(),
        other => {
            if Engine::parse(other).is_some() {
                engine_database::Entity::find()
                    .filter(engine_database::Column::AppName.eq(name.to_owned()))
                    .one(db)
                    .await?
                    .is_some()
            } else {
                false
            }
        }
    };
    Ok(found)
}

/// Delete one resource by type and id (the sync engine's delete step).
#[instrument(skip(db), fields(resource_type, id))]
pub async fn delete_resource(
    db: &DatabaseConnection,
    resource_type: &str,
    id: &str,
) -> Result<(), ConfigError> {
    match resource_type {
        "organization" => {
            organization::Entity::delete_by_id(id.to_owned()).exec(db).await?;
        }
        "project" => {
            core_svc::delete_project(db, id).await?;
        }
        "environment" => {
            environment::Entity::delete_by_id(id.to_owned()).exec(db).await?;
        }
        "application" => {
            core_svc::delete_application(db, id).await?;
        }
        "compose" => {
            core_svc::delete_compose(db, id).await?;
        }
        "postgres" => {
            infra_svc::delete_postgres(db, id).await?;
        }
        "mysql" => {
            infra_svc::delete_mysql(db, id).await?;
        }
        "mariadb" => {
            infra_svc::delete_mariadb(db, id).await?;
        }
        "mongo" => {
            infra_svc::delete_mongo(db, id).await?;
        }
        "redis" => {
            infra_svc::delete_redis(db, id).await?;
        }
        "libsql" => {
            infra_svc::delete_libsql(db, id).await?;
        }
        "server" => {
            core_svc::delete_server(db, id).await?;
        }
        "registry" => {
            infra_svc::delete_registry(db, id).await?;
        }
        "destination" => {
            infra_svc::delete_destination(db, id).await?;
        }
        "ssh_key" => {
            infra_svc::delete_ssh_key(db, id).await?;
        }
        "backup" => {
            infra_svc::delete_backup(db, id).await?;
        }
        "schedule" => {
            infra_svc::delete_schedule(db, id).await?;
        }
        "domain" => {
            infra_svc::delete_domain(db, id).await?;
        }
        "custom_role" => {
            core_svc::delete_custom_role(db, id).await?;
        }
        "tag" => {
            infra_svc::delete_tag(db, id).await?;
        }
        other => {
            if Engine::parse(other).is_some() {
                infra_svc::delete_engine_database(db, id).await?;
            } else {
                return Err(ConfigError::Unsupported(other.to_owned()));
            }
        }
    }
    Ok(())
}
