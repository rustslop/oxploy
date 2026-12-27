//! Infrastructure CRUD services: registry, ssh_key, destination, backup,
//! certificate, domain, git_provider, notification, tag, project_tag.
//!
//! Each function wraps a SeaORM active-model operation with tracing spans.

#![allow(missing_docs, clippy::too_many_arguments, clippy::wildcard_imports)]

use sea_orm::PaginatorTrait;
use sea_orm::*;
use tracing::instrument;

use crate::db::entities::enums::{
    ApplicationStatus, BackupType, CertificateType, DatabaseType, GitProviderType, MountType,
    NotificationType, ProtocolType, PublishModeType, RegistryType, ScheduleType, ServiceType,
    ShellType, SqldNode,
};
use crate::db::entities::{
    ai, azure_devops, backup, bitbucket, certificate, custom_notification, deployment, destination,
    discord, domain, email_notification, engine_database, git_provider, gitea, github, gitlab,
    gotify, lark, libsql, mariadb, mattermost, mongo, mount, mysql, notification, ntfy,
    organization, patch, port, postgres, preview_deployment, project_tag, pushover, redirect,
    redis, registry, resend, resource_transfer, rollback, schedule, security, server_registry,
    slack, ssh_key, tag, teams, telegram, volume_backup, web_server_settings,
};

fn generate_id() -> String {
    ulid::Ulid::new().to_string()
}

fn now_rfc3339() -> String {
    chrono::Utc::now().to_rfc3339()
}

/// Paginated query result.
#[derive(Debug)]
pub struct PaginatedResult<T> {
    /// Items on the current page.
    pub data: Vec<T>,
    /// Total item count across all pages.
    pub total: u64,
}

/// The rows before a 1-based page, held within what the database accepts as an offset.
#[must_use]
pub fn page_offset(page: u64, per_page: u64) -> u64 {
    page.saturating_sub(1).saturating_mul(per_page).min(i64::MAX.unsigned_abs())
}

/// Apply pagination to a SeaORM query. Returns page items + total count.
#[instrument(skip_all)]
pub async fn paginate<E: EntityTrait>(
    db: &DatabaseConnection,
    page: u64,
    per_page: u64,
) -> Result<PaginatedResult<E::Model>, DbErr> {
    let total: u64 = E::find()
        .into_json()
        .count(db)
        .await
        .map_err(|e| DbErr::Custom(format!("count failed: {e}")))?;
    let data = E::find().offset(page_offset(page, per_page)).limit(per_page).all(db).await?;
    Ok(PaginatedResult { data, total })
}

// ===========================================================================
// Registry
// ===========================================================================

#[instrument(skip_all, fields(registry_name = %name))]
pub async fn create_registry(
    db: &DatabaseConnection,
    name: String,
    image_prefix: Option<String>,
    username: String,
    password: String,
    registry_url: String,
    registry_type: RegistryType,
    organization_id: String,
) -> Result<registry::Model, DbErr> {
    let model = registry::ActiveModel {
        registry_id: Set(generate_id()),
        registry_name: Set(name),
        image_prefix: Set(image_prefix),
        username: Set(username),
        password: Set(password),
        registry_url: Set(registry_url),
        created_at: Set(now_rfc3339()),
        registry_type: Set(registry_type),
        organization_id: Set(organization_id),
    };
    model.insert(db).await
}

#[instrument(skip(db), fields(registry_id = %id))]
pub async fn find_registry_by_id(
    db: &DatabaseConnection,
    id: &str,
) -> Result<Option<registry::Model>, DbErr> {
    registry::Entity::find_by_id(id).one(db).await
}

#[instrument(skip(db), fields(org_id = %org_id))]
pub async fn find_registries_by_organization(
    db: &DatabaseConnection,
    org_id: &str,
) -> Result<Vec<registry::Model>, DbErr> {
    registry::Entity::find().filter(registry::Column::OrganizationId.eq(org_id)).all(db).await
}

/// List all registries (unfiltered).
#[instrument(skip(db))]
pub async fn find_all_registries(db: &DatabaseConnection) -> Result<Vec<registry::Model>, DbErr> {
    registry::Entity::find().all(db).await
}

#[instrument(skip(db), fields(registry_id = %id))]
pub async fn delete_registry(db: &DatabaseConnection, id: &str) -> Result<DeleteResult, DbErr> {
    registry::Entity::delete_by_id(id).exec(db).await
}

/// The registries attached to a server (SRV-023): a deploy on the server
/// logs into each of them.
#[instrument(skip(db), fields(server_id = %server_id))]
pub async fn find_registries_of_server(
    db: &DatabaseConnection,
    server_id: &str,
) -> Result<Vec<registry::Model>, DbErr> {
    registry::Entity::find()
        .join(JoinType::InnerJoin, registry::Relation::ServerRegistries.def())
        .filter(server_registry::Column::ServerId.eq(server_id))
        .all(db)
        .await
}

/// Attach exactly the registries `registry_ids` names to a server (SRV-023).
///
/// One transaction takes away the registries attached before that are not
/// named and adds the ones named, so the server is never left with none by
/// a failure halfway.
#[instrument(skip(db, registry_ids), fields(server_id = %server_id, count = registry_ids.len()))]
pub async fn replace_server_registries(
    db: &DatabaseConnection,
    server_id: &str,
    registry_ids: &[String],
) -> Result<(), DbErr> {
    let txn = db.begin().await?;
    server_registry::Entity::delete_many()
        .filter(server_registry::Column::ServerId.eq(server_id))
        .exec(&txn)
        .await?;
    for registry_id in registry_ids {
        server_registry::ActiveModel {
            server_id: Set(server_id.to_owned()),
            registry_id: Set(registry_id.clone()),
            created_at: Set(now_rfc3339()),
        }
        .insert(&txn)
        .await?;
    }
    txn.commit().await
}

// ===========================================================================
// SSH Key
// ===========================================================================

#[instrument(skip_all, fields(key_name = %name))]
pub async fn create_ssh_key(
    db: &DatabaseConnection,
    name: String,
    private_key: String,
    public_key: String,
    organization_id: String,
) -> Result<ssh_key::Model, DbErr> {
    let model = ssh_key::ActiveModel {
        ssh_key_id: Set(generate_id()),
        private_key: Set(private_key),
        public_key: Set(public_key),
        name: Set(name),
        description: Set(None),
        created_at: Set(now_rfc3339()),
        last_used_at: Set(None),
        organization_id: Set(organization_id),
    };
    model.insert(db).await
}

fn decrypt_stored_ssh_key(value: &str) -> Result<String, DbErr> {
    let Some(ciphertext) = value.strip_prefix("enc:") else {
        return Ok(value.to_owned());
    };
    let hex = std::env::var("OXPLOY_DATA_KEY").unwrap_or_default();
    if hex.is_empty() {
        return Err(DbErr::Custom(
            "OXPLOY_DATA_KEY is not set; cannot decrypt stored SSH private key".to_owned(),
        ));
    }
    let key = oxploy_auth::parse_key(&hex)
        .map_err(|e| DbErr::Custom(format!("invalid OXPLOY_DATA_KEY: {e}")))?;
    oxploy_auth::decrypt(&key, ciphertext)
        .map_err(|e| DbErr::Custom(format!("failed to decrypt SSH private key: {e}")))
}

#[instrument(skip(db), fields(ssh_key_id = %id))]
pub async fn find_ssh_key_by_id(
    db: &DatabaseConnection,
    id: &str,
) -> Result<Option<ssh_key::Model>, DbErr> {
    let Some(mut model) = ssh_key::Entity::find_by_id(id).one(db).await? else {
        return Ok(None);
    };
    model.private_key = decrypt_stored_ssh_key(&model.private_key)?;
    Ok(Some(model))
}

#[instrument(skip(db), fields(org_id = %org_id))]
pub async fn find_ssh_keys_by_organization(
    db: &DatabaseConnection,
    org_id: &str,
) -> Result<Vec<ssh_key::Model>, DbErr> {
    ssh_key::Entity::find().filter(ssh_key::Column::OrganizationId.eq(org_id)).all(db).await
}

#[instrument(skip(db))]
pub async fn find_all_ssh_keys(db: &DatabaseConnection) -> Result<Vec<ssh_key::Model>, DbErr> {
    ssh_key::Entity::find().all(db).await
}

#[instrument(skip(db), fields(ssh_key_id = %id))]
pub async fn delete_ssh_key(db: &DatabaseConnection, id: &str) -> Result<DeleteResult, DbErr> {
    ssh_key::Entity::delete_by_id(id).exec(db).await
}

// ===========================================================================
// Destination (S3 backup target)
// ===========================================================================

#[instrument(skip_all, fields(dest_name = %name))]
pub async fn create_destination(
    db: &DatabaseConnection,
    name: String,
    access_key: String,
    secret_access_key: String,
    bucket: String,
    region: String,
    endpoint: String,
    organization_id: String,
) -> Result<destination::Model, DbErr> {
    let model = destination::ActiveModel {
        destination_id: Set(generate_id()),
        name: Set(name),
        provider: Set(None),
        access_key: Set(access_key),
        secret_access_key: Set(secret_access_key),
        bucket: Set(bucket),
        region: Set(region),
        endpoint: Set(endpoint),
        additional_flags: Set(None),
        organization_id: Set(organization_id),
        created_at: Set(chrono::Utc::now().naive_utc()),
        is_usable: Set(true),
        unusable_since: Set(None),
        last_error: Set(None),
        last_checked_at: Set(None),
        alert_sent_at: Set(None),
    };
    model.insert(db).await
}

#[instrument(skip(db), fields(destination_id = %id))]
pub async fn find_destination_by_id(
    db: &DatabaseConnection,
    id: &str,
) -> Result<Option<destination::Model>, DbErr> {
    destination::Entity::find_by_id(id).one(db).await
}

#[instrument(skip(db), fields(org_id = %org_id))]
pub async fn find_destinations_by_organization(
    db: &DatabaseConnection,
    org_id: &str,
) -> Result<Vec<destination::Model>, DbErr> {
    destination::Entity::find().filter(destination::Column::OrganizationId.eq(org_id)).all(db).await
}

/// List all destinations (unfiltered).
#[instrument(skip(db))]
pub async fn find_all_destinations(
    db: &DatabaseConnection,
) -> Result<Vec<destination::Model>, DbErr> {
    destination::Entity::find().all(db).await
}

#[instrument(skip(db), fields(destination_id = %id))]
pub async fn delete_destination(db: &DatabaseConnection, id: &str) -> Result<DeleteResult, DbErr> {
    destination::Entity::delete_by_id(id).exec(db).await
}

// ===========================================================================
// Backup
// ===========================================================================

#[instrument(skip(db), fields(backup_app = %app_name))]
pub async fn create_backup(
    db: &DatabaseConnection,
    app_name: String,
    schedule: String,
    database: String,
    prefix: String,
    destination_id: String,
    backup_type: BackupType,
    database_type: DatabaseType,
) -> Result<backup::Model, DbErr> {
    let model = backup::ActiveModel {
        backup_id: Set(generate_id()),
        app_name: Set(app_name),
        schedule: Set(schedule),
        enabled: Set(Some(true)),
        database: Set(database),
        prefix: Set(prefix),
        service_name: Set(None),
        destination_id: Set(destination_id),
        keep_latest_count: Set(None),
        backup_type: Set(backup_type),
        database_type: Set(database_type),
        compose_id: Set(None),
        postgres_id: Set(None),
        mariadb_id: Set(None),
        mysql_id: Set(None),
        mongo_id: Set(None),
        libsql_id: Set(None),
        engine_database_id: Set(None),
        service_database_id: Set(None),
        user_id: Set(None),
        metadata: Set(None),
        include_encryption_key: Set(false),
        wal_archiving: Set(false),
        replica_destination_id: Set(None),
        compression_cpu_percentage: Set(None),
        created_at: NotSet,
        last_success_at: Set(None),
        missing_alert_sent_at: Set(None),
    };
    model.insert(db).await
}

#[instrument(skip(db), fields(backup_id = %id))]
pub async fn find_backup_by_id(
    db: &DatabaseConnection,
    id: &str,
) -> Result<Option<backup::Model>, DbErr> {
    backup::Entity::find_by_id(id).one(db).await
}

/// List all backups (unfiltered).
#[instrument(skip(db))]
pub async fn find_all_backups(db: &DatabaseConnection) -> Result<Vec<backup::Model>, DbErr> {
    backup::Entity::find().all(db).await
}

#[instrument(skip(db), fields(dest_id = %dest_id))]
pub async fn find_backups_by_destination(
    db: &DatabaseConnection,
    dest_id: &str,
) -> Result<Vec<backup::Model>, DbErr> {
    backup::Entity::find().filter(backup::Column::DestinationId.eq(dest_id)).all(db).await
}

#[instrument(skip(db), fields(backup_id = %id))]
pub async fn delete_backup(db: &DatabaseConnection, id: &str) -> Result<DeleteResult, DbErr> {
    backup::Entity::delete_by_id(id).exec(db).await
}

// ===========================================================================
// Certificate
// ===========================================================================

#[instrument(skip_all, fields(cert_name = %name))]
pub async fn create_certificate(
    db: &DatabaseConnection,
    certificate_id: String,
    name: String,
    certificate_data: String,
    private_key: String,
    certificate_path: String,
    organization_id: String,
    server_id: Option<String>,
) -> Result<certificate::Model, DbErr> {
    let model = certificate::ActiveModel {
        certificate_id: Set(certificate_id),
        name: Set(name),
        certificate_data: Set(certificate_data),
        private_key: Set(private_key),
        certificate_path: Set(certificate_path),
        auto_renew: Set(None),
        organization_id: Set(organization_id),
        server_id: Set(server_id),
    };
    model.insert(db).await
}

#[instrument(skip(db), fields(cert_id = %id))]
pub async fn find_certificate_by_id(
    db: &DatabaseConnection,
    id: &str,
) -> Result<Option<certificate::Model>, DbErr> {
    certificate::Entity::find_by_id(id).one(db).await
}

#[instrument(skip(db), fields(org_id = %org_id))]
pub async fn find_certificates_by_organization(
    db: &DatabaseConnection,
    org_id: &str,
) -> Result<Vec<certificate::Model>, DbErr> {
    certificate::Entity::find().filter(certificate::Column::OrganizationId.eq(org_id)).all(db).await
}

#[instrument(skip(db))]
pub async fn find_all_certificates(
    db: &DatabaseConnection,
) -> Result<Vec<certificate::Model>, DbErr> {
    certificate::Entity::find().all(db).await
}

#[instrument(skip(db), fields(cert_id = %id))]
pub async fn delete_certificate(db: &DatabaseConnection, id: &str) -> Result<DeleteResult, DbErr> {
    certificate::Entity::delete_by_id(id).exec(db).await
}

// ===========================================================================
// Domain
// ===========================================================================

#[instrument(skip(db), fields(host = %host))]
pub async fn create_domain(
    db: &DatabaseConnection,
    host: String,
    https: bool,
    certificate_type: CertificateType,
) -> Result<domain::Model, DbErr> {
    let model = domain::ActiveModel {
        domain_id: Set(generate_id()),
        host: Set(host),
        https: Set(https),
        port: Set(None),
        custom_entrypoint: Set(None),
        path: Set(None),
        service_name: Set(None),
        domain_type: Set(None),
        unique_config_key: Set(None),
        created_at: Set(now_rfc3339()),
        compose_id: Set(None),
        custom_cert_resolver: Set(None),
        application_id: Set(None),
        preview_deployment_id: Set(None),
        certificate_type: Set(certificate_type),
        internal_path: Set(None),
        strip_path: Set(false),
        middlewares: Set(None),
        enabled: Set(true),
        forward_auth_enabled: Set(false),
        is_primary: Set(false),
        certificate_id: Set(None),
        delivery_profile: Set("direct".to_owned()),
        delivery_connector: Set(None),
        delivery_upstream: Set(None),
    };
    model.insert(db).await
}

#[instrument(skip(db), fields(domain_id = %id))]
pub async fn find_domain_by_id(
    db: &DatabaseConnection,
    id: &str,
) -> Result<Option<domain::Model>, DbErr> {
    domain::Entity::find_by_id(id).one(db).await
}

#[instrument(skip(db), fields(app_id = %app_id))]
pub async fn find_domains_by_application(
    db: &DatabaseConnection,
    app_id: &str,
) -> Result<Vec<domain::Model>, DbErr> {
    domain::Entity::find().filter(domain::Column::ApplicationId.eq(app_id)).all(db).await
}

#[instrument(skip(db))]
pub async fn find_all_domains(db: &DatabaseConnection) -> Result<Vec<domain::Model>, DbErr> {
    domain::Entity::find().all(db).await
}

#[instrument(skip(db), fields(domain_id = %id))]
pub async fn delete_domain(db: &DatabaseConnection, id: &str) -> Result<DeleteResult, DbErr> {
    domain::Entity::delete_by_id(id).exec(db).await
}

// ===========================================================================
// Git Provider
// ===========================================================================

#[instrument(skip(db), fields(provider_name = %name))]
pub async fn create_git_provider(
    db: &DatabaseConnection,
    name: String,
    provider_type: GitProviderType,
    organization_id: String,
    user_id: String,
) -> Result<git_provider::Model, DbErr> {
    let model = git_provider::ActiveModel {
        git_provider_id: Set(generate_id()),
        name: Set(name),
        provider_type: Set(provider_type),
        created_at: Set(now_rfc3339()),
        organization_id: Set(organization_id),
        user_id: Set(user_id),
        shared_with_organization: Set(false),
        broken_reason: Set(None),
        broken_at: Set(None),
    };
    model.insert(db).await
}

#[instrument(skip(db), fields(provider_id = %id))]
pub async fn find_git_provider_by_id(
    db: &DatabaseConnection,
    id: &str,
) -> Result<Option<git_provider::Model>, DbErr> {
    git_provider::Entity::find_by_id(id).one(db).await
}

#[instrument(skip(db), fields(org_id = %org_id))]
pub async fn find_git_providers_by_organization(
    db: &DatabaseConnection,
    org_id: &str,
) -> Result<Vec<git_provider::Model>, DbErr> {
    git_provider::Entity::find()
        .filter(git_provider::Column::OrganizationId.eq(org_id))
        .all(db)
        .await
}

/// List all git providers (unfiltered).
#[instrument(skip(db))]
pub async fn find_all_git_providers(
    db: &DatabaseConnection,
) -> Result<Vec<git_provider::Model>, DbErr> {
    git_provider::Entity::find().all(db).await
}

/// What deleting a git provider took away with it (GIT-028).
#[derive(Debug)]
pub struct GitProviderDeletion {
    /// How many accounts went with the provider: one for each host it held
    /// one with.
    pub accounts: u64,
}

/// Delete a git provider with every account that names it (GIT-028).
///
/// Run it in a transaction the caller commits. The provider's row is locked
/// first, as the account routes lock it to make an account: a request that
/// makes an account through them at the same time is held apart from this
/// one, so either its account is finished first and goes with the provider,
/// or it finds no provider. Without the lock the account could be stored
/// between the two deletes and outlive the provider.
///
/// The four account tables have no foreign key to `git_provider`, and a
/// provider may still hold an account of another host from before the change
/// of its kind was refused under an account, so every account naming the
/// provider goes, whatever its host. The applications and composes that name
/// an account keep naming it. `None` when there is no such provider.
#[instrument(skip(db), fields(provider_id = %id))]
pub async fn delete_git_provider<C: ConnectionTrait>(
    db: &C,
    id: &str,
) -> Result<Option<GitProviderDeletion>, DbErr> {
    if git_provider::Entity::find_by_id(id).lock_exclusive().one(db).await?.is_none() {
        return Ok(None);
    }
    let mut accounts = 0;
    for gone in [
        github::Entity::delete_many().filter(github::Column::GitProviderId.eq(id)).exec(db).await?,
        gitlab::Entity::delete_many().filter(gitlab::Column::GitProviderId.eq(id)).exec(db).await?,
        gitea::Entity::delete_many().filter(gitea::Column::GitProviderId.eq(id)).exec(db).await?,
        bitbucket::Entity::delete_many()
            .filter(bitbucket::Column::GitProviderId.eq(id))
            .exec(db)
            .await?,
        azure_devops::Entity::delete_many()
            .filter(azure_devops::Column::GitProviderId.eq(id))
            .exec(db)
            .await?,
    ] {
        accounts += gone.rows_affected;
    }
    git_provider::Entity::delete_by_id(id).exec(db).await?;
    Ok(Some(GitProviderDeletion { accounts }))
}

// ===========================================================================
// Notification
// ===========================================================================

#[instrument(skip(db), fields(notification_name = %name))]
pub async fn create_notification(
    db: &DatabaseConnection,
    name: String,
    notification_type: NotificationType,
    organization_id: String,
) -> Result<notification::Model, DbErr> {
    let model = notification::ActiveModel {
        notification_id: Set(generate_id()),
        name: Set(name),
        app_deploy: Set(true),
        app_build_error: Set(true),
        database_backup: Set(true),
        volume_backup: Set(true),
        server_restart: Set(true),
        server_backup: Set(true),
        docker_cleanup: Set(true),
        server_threshold: Set(true),
        container_status_changed: Set(true),
        restart_limit_reached: Set(true),
        image_update_available: Set(false),
        server_updates_pending: Set(false),
        cloud_provision_failed: Set(false),
        app_unhealthy: Set(false),
        proxy_outdated: Set(false),
        proxy_down: Set(false),
        backup_failed: Set(false),
        server_unreachable: Set(false),
        high_disk_usage: Set(false),
        certificate_expiring: Set(false),
        api_token_expiring: Set(false),
        scheduled_task: Set(false),
        swarm_unhealthy: Set(false),
        version_mismatch: Set(false),
        weekly_digest: Set(false),
        observability_alarm: Set(false),
        security_alert: Set(false),
        project_ids: Set(None),
        notification_type: Set(notification_type),
        created_at: Set(now_rfc3339()),
        updated_at: Set(now_rfc3339()),
        slack_id: Set(None),
        telegram_id: Set(None),
        discord_id: Set(None),
        email_id: Set(None),
        resend_id: Set(None),
        gotify_id: Set(None),
        ntfy_id: Set(None),
        mattermost_id: Set(None),
        custom_id: Set(None),
        lark_id: Set(None),
        pushover_id: Set(None),
        teams_id: Set(None),
        organization_id: Set(organization_id),
    };
    model.insert(db).await
}

#[instrument(skip(db), fields(notification_id = %id))]
pub async fn find_notification_by_id(
    db: &DatabaseConnection,
    id: &str,
) -> Result<Option<notification::Model>, DbErr> {
    notification::Entity::find_by_id(id).one(db).await
}

/// List all notifications (unfiltered).
#[instrument(skip(db))]
pub async fn find_all_notifications(
    db: &DatabaseConnection,
) -> Result<Vec<notification::Model>, DbErr> {
    notification::Entity::find().all(db).await
}

/// Update a notification by primary key.
#[instrument(skip(db, active))]
pub async fn update_notification(
    db: &DatabaseConnection,
    active: notification::ActiveModel,
) -> Result<notification::Model, DbErr> {
    active.update(db).await
}

#[instrument(skip(db), fields(org_id = %org_id))]
pub async fn find_notifications_by_organization(
    db: &DatabaseConnection,
    org_id: &str,
) -> Result<Vec<notification::Model>, DbErr> {
    notification::Entity::find()
        .filter(notification::Column::OrganizationId.eq(org_id))
        .all(db)
        .await
}

#[instrument(skip(db), fields(notification_id = %id))]
pub async fn delete_notification(db: &DatabaseConnection, id: &str) -> Result<DeleteResult, DbErr> {
    notification::Entity::delete_by_id(id).exec(db).await
}

// ===========================================================================
// Mount
// ===========================================================================

#[instrument(skip_all, fields(service_type = ?service_type))]
pub async fn create_mount(
    db: &DatabaseConnection,
    mount_type: MountType,
    service_type: ServiceType,
    mount_path: String,
    application_id: Option<String>,
    compose_id: Option<String>,
    host_path: Option<String>,
    volume_name: Option<String>,
    file_path: Option<String>,
    content: Option<String>,
) -> Result<mount::Model, DbErr> {
    let model = mount::ActiveModel {
        mount_id: Set(generate_id()),
        mount_type: Set(mount_type),
        host_path: Set(host_path),
        volume_name: Set(volume_name),
        file_path: Set(file_path),
        content: Set(content),
        service_type: Set(service_type),
        mount_path: Set(mount_path),
        application_id: Set(application_id),
        compose_id: Set(compose_id),
        libsql_id: Set(None),
        mariadb_id: Set(None),
        mongo_id: Set(None),
        mysql_id: Set(None),
        postgres_id: Set(None),
        redis_id: Set(None),
        engine_database_id: Set(None),
        share_with_previews: Set(false),
    };
    model.insert(db).await
}

#[instrument(skip(db), fields(mount_id = %id))]
pub async fn find_mount_by_id(
    db: &DatabaseConnection,
    id: &str,
) -> Result<Option<mount::Model>, DbErr> {
    mount::Entity::find_by_id(id).one(db).await
}

#[instrument(skip(db), fields(app_id = %app_id))]
pub async fn find_mounts_by_application(
    db: &DatabaseConnection,
    app_id: &str,
) -> Result<Vec<mount::Model>, DbErr> {
    mount::Entity::find().filter(mount::Column::ApplicationId.eq(app_id)).all(db).await
}

/// Input for creating a mount attached to any supported service type.
#[derive(Debug, Clone)]
pub struct MountCreateInput {
    pub mount_type: MountType,
    pub service_type: ServiceType,
    pub mount_path: String,
    pub application_id: Option<String>,
    pub compose_id: Option<String>,
    pub postgres_id: Option<String>,
    pub mysql_id: Option<String>,
    pub mariadb_id: Option<String>,
    pub mongo_id: Option<String>,
    pub redis_id: Option<String>,
    pub libsql_id: Option<String>,
    /// The database in `engine_database` the mount is for.
    pub engine_database_id: Option<String>,
    pub host_path: Option<String>,
    pub volume_name: Option<String>,
    pub file_path: Option<String>,
    pub content: Option<String>,
    pub share_with_previews: bool,
}

#[instrument(skip(db, input), fields(service_type = ?input.service_type))]
pub async fn create_mount_for_service(
    db: &DatabaseConnection,
    input: MountCreateInput,
) -> Result<mount::Model, DbErr> {
    let model = mount::ActiveModel {
        mount_id: Set(generate_id()),
        mount_type: Set(input.mount_type),
        host_path: Set(input.host_path),
        volume_name: Set(input.volume_name),
        file_path: Set(input.file_path),
        content: Set(input.content),
        service_type: Set(input.service_type),
        mount_path: Set(input.mount_path),
        application_id: Set(input.application_id),
        compose_id: Set(input.compose_id),
        libsql_id: Set(input.libsql_id),
        mariadb_id: Set(input.mariadb_id),
        mongo_id: Set(input.mongo_id),
        mysql_id: Set(input.mysql_id),
        postgres_id: Set(input.postgres_id),
        redis_id: Set(input.redis_id),
        engine_database_id: Set(input.engine_database_id),
        share_with_previews: Set(input.share_with_previews),
    };
    model.insert(db).await
}

#[instrument(skip(db), fields(service_type = ?service_type, service_id = %service_id))]
pub async fn find_mounts_by_service(
    db: &DatabaseConnection,
    service_type: ServiceType,
    service_id: &str,
) -> Result<Vec<mount::Model>, DbErr> {
    let col = match service_type {
        ServiceType::Application => mount::Column::ApplicationId,
        ServiceType::Compose => mount::Column::ComposeId,
        ServiceType::Postgres => mount::Column::PostgresId,
        ServiceType::Mysql => mount::Column::MysqlId,
        ServiceType::Mariadb => mount::Column::MariadbId,
        ServiceType::Mongo => mount::Column::MongoId,
        ServiceType::Redis => mount::Column::RedisId,
        ServiceType::Libsql => mount::Column::LibsqlId,
        ServiceType::EngineDatabase => mount::Column::EngineDatabaseId,
    };
    mount::Entity::find().filter(col.eq(service_id)).all(db).await
}

#[instrument(skip(db), fields(app_id = %app_id))]
pub async fn find_named_mounts_by_application(
    db: &DatabaseConnection,
    app_id: &str,
) -> Result<Vec<mount::Model>, DbErr> {
    mount::Entity::find()
        .filter(mount::Column::ApplicationId.eq(app_id))
        .filter(mount::Column::MountType.eq(MountType::Volume))
        .all(db)
        .await
}

#[instrument(skip(db), fields(mount_id = %id))]
pub async fn delete_mount(db: &DatabaseConnection, id: &str) -> Result<DeleteResult, DbErr> {
    mount::Entity::delete_by_id(id).exec(db).await
}

// ===========================================================================
// Port
// ===========================================================================

#[instrument(skip(db), fields(app_id = %application_id))]
pub async fn create_port(
    db: &DatabaseConnection,
    published_port: i32,
    target_port: i32,
    protocol: ProtocolType,
    publish_mode: PublishModeType,
    application_id: String,
) -> Result<port::Model, DbErr> {
    let model = port::ActiveModel {
        port_id: Set(generate_id()),
        published_port: Set(published_port),
        publish_mode: Set(publish_mode),
        target_port: Set(target_port),
        protocol: Set(protocol),
        application_id: Set(application_id),
    };
    model.insert(db).await
}

#[instrument(skip(db), fields(port_id = %id))]
pub async fn find_port_by_id(
    db: &DatabaseConnection,
    id: &str,
) -> Result<Option<port::Model>, DbErr> {
    port::Entity::find_by_id(id).one(db).await
}

#[instrument(skip(db), fields(app_id = %app_id))]
pub async fn find_ports_by_application(
    db: &DatabaseConnection,
    app_id: &str,
) -> Result<Vec<port::Model>, DbErr> {
    port::Entity::find().filter(port::Column::ApplicationId.eq(app_id)).all(db).await
}

#[instrument(skip(db), fields(port_id = %id))]
pub async fn delete_port(db: &DatabaseConnection, id: &str) -> Result<DeleteResult, DbErr> {
    port::Entity::delete_by_id(id).exec(db).await
}

// ===========================================================================
// Security (basic auth)
// ===========================================================================

#[instrument(skip(db, password), fields(app_id = %application_id))]
pub async fn create_security(
    db: &DatabaseConnection,
    username: String,
    password: String,
    application_id: String,
) -> Result<security::Model, DbErr> {
    let model = security::ActiveModel {
        security_id: Set(generate_id()),
        username: Set(username),
        password: Set(password),
        created_at: Set(now_rfc3339()),
        application_id: Set(application_id),
    };
    model.insert(db).await
}

#[instrument(skip(db), fields(security_id = %id))]
pub async fn find_security_by_id(
    db: &DatabaseConnection,
    id: &str,
) -> Result<Option<security::Model>, DbErr> {
    security::Entity::find_by_id(id).one(db).await
}

#[instrument(skip(db), fields(app_id = %app_id))]
pub async fn find_securities_by_application(
    db: &DatabaseConnection,
    app_id: &str,
) -> Result<Vec<security::Model>, DbErr> {
    security::Entity::find().filter(security::Column::ApplicationId.eq(app_id)).all(db).await
}

#[instrument(skip(db), fields(security_id = %id))]
pub async fn delete_security(db: &DatabaseConnection, id: &str) -> Result<DeleteResult, DbErr> {
    security::Entity::delete_by_id(id).exec(db).await
}

// ===========================================================================
// Redirect
// ===========================================================================

#[instrument(skip(db), fields(app_id = %application_id))]
pub async fn create_redirect(
    db: &DatabaseConnection,
    regex: String,
    replacement: String,
    permanent: bool,
    application_id: String,
) -> Result<redirect::Model, DbErr> {
    let model = redirect::ActiveModel {
        redirect_id: Set(generate_id()),
        regex: Set(regex),
        replacement: Set(replacement),
        permanent: Set(permanent),
        unique_config_key: Set(None),
        created_at: Set(now_rfc3339()),
        application_id: Set(application_id),
    };
    model.insert(db).await
}

#[instrument(skip(db), fields(redirect_id = %id))]
pub async fn find_redirect_by_id(
    db: &DatabaseConnection,
    id: &str,
) -> Result<Option<redirect::Model>, DbErr> {
    redirect::Entity::find_by_id(id).one(db).await
}

#[instrument(skip(db), fields(app_id = %app_id))]
pub async fn find_redirects_by_application(
    db: &DatabaseConnection,
    app_id: &str,
) -> Result<Vec<redirect::Model>, DbErr> {
    redirect::Entity::find().filter(redirect::Column::ApplicationId.eq(app_id)).all(db).await
}

#[instrument(skip(db), fields(redirect_id = %id))]
pub async fn delete_redirect(db: &DatabaseConnection, id: &str) -> Result<DeleteResult, DbErr> {
    redirect::Entity::delete_by_id(id).exec(db).await
}

// ===========================================================================
// Rollback
// ===========================================================================

#[instrument(skip(db), fields(deployment_id = %deployment_id))]
pub async fn create_rollback(
    db: &DatabaseConnection,
    deployment_id: String,
    version: Option<i32>,
    image: Option<String>,
    full_context: Option<serde_json::Value>,
) -> Result<rollback::Model, DbErr> {
    create_rollback_in(db, deployment_id, version, image, full_context).await
}

#[instrument(skip(db), fields(deployment_id = %deployment_id))]
pub async fn create_rollback_in<C: ConnectionTrait>(
    db: &C,
    deployment_id: String,
    version: Option<i32>,
    image: Option<String>,
    full_context: Option<serde_json::Value>,
) -> Result<rollback::Model, DbErr> {
    let model = rollback::ActiveModel {
        rollback_id: Set(generate_id()),
        deployment_id: Set(deployment_id),
        version: Set(version),
        image: Set(image),
        created_at: Set(now_rfc3339()),
        full_context: Set(full_context),
    };
    model.insert(db).await
}

#[instrument(skip(db), fields(rollback_id = %id))]
pub async fn find_rollback_by_id(
    db: &DatabaseConnection,
    id: &str,
) -> Result<Option<rollback::Model>, DbErr> {
    rollback::Entity::find_by_id(id).one(db).await
}

#[instrument(skip(db), fields(deployment_id = %deployment_id))]
pub async fn find_rollbacks_by_deployment(
    db: &DatabaseConnection,
    deployment_id: &str,
) -> Result<Vec<rollback::Model>, DbErr> {
    rollback::Entity::find()
        .filter(rollback::Column::DeploymentId.eq(deployment_id))
        .order_by_desc(rollback::Column::Version)
        .order_by_desc(rollback::Column::CreatedAt)
        .order_by_desc(rollback::Column::RollbackId)
        .all(db)
        .await
}

/// List all rollback snapshots for an application, newest first.
#[instrument(skip(db), fields(application_id = %application_id))]
pub async fn find_rollbacks_by_application<C: ConnectionTrait>(
    db: &C,
    application_id: &str,
) -> Result<Vec<rollback::Model>, DbErr> {
    rollback::Entity::find()
        .inner_join(deployment::Entity)
        .filter(deployment::Column::ApplicationId.eq(application_id))
        .order_by_desc(rollback::Column::Version)
        .order_by_desc(rollback::Column::CreatedAt)
        .order_by_desc(rollback::Column::RollbackId)
        .all(db)
        .await
}

/// Return every non-empty image reference currently retained by a rollback row.
#[instrument(skip(db))]
pub async fn find_all_rollback_images<C: ConnectionTrait>(db: &C) -> Result<Vec<String>, DbErr> {
    let rows =
        rollback::Entity::find().filter(rollback::Column::Image.is_not_null()).all(db).await?;
    Ok(rows
        .into_iter()
        .filter_map(|row| row.image)
        .map(|image| image.trim().to_owned())
        .filter(|image| !image.is_empty())
        .collect())
}

/// Link a deployment row to the rollback snapshot recorded for it.
#[instrument(skip(db), fields(deployment_id = %deployment_id, rollback_id = %rollback_id))]
pub async fn set_deployment_rollback_ref<C: ConnectionTrait>(
    db: &C,
    deployment_id: &str,
    rollback_id: &str,
) -> Result<(), DbErr> {
    deployment::Entity::update_many()
        .col_expr(
            deployment::Column::RollbackId,
            sea_query::Expr::value(Some(rollback_id.to_owned())),
        )
        .filter(deployment::Column::DeploymentId.eq(deployment_id))
        .exec(db)
        .await?;
    Ok(())
}

/// Clear any `deployment.rollbackId` references pointing at `rollback_id`.
#[instrument(skip(db), fields(rollback_id = %rollback_id))]
pub async fn clear_deployment_rollback_ref<C: ConnectionTrait>(
    db: &C,
    rollback_id: &str,
) -> Result<(), DbErr> {
    deployment::Entity::update_many()
        .col_expr(deployment::Column::RollbackId, sea_query::Expr::value(Option::<String>::None))
        .filter(deployment::Column::RollbackId.eq(rollback_id))
        .exec(db)
        .await?;
    Ok(())
}

/// List all rollbacks (unfiltered).
#[instrument(skip(db))]
pub async fn find_all_rollbacks(db: &DatabaseConnection) -> Result<Vec<rollback::Model>, DbErr> {
    rollback::Entity::find().all(db).await
}

#[instrument(skip(db), fields(rollback_id = %id))]
pub async fn delete_rollback(db: &DatabaseConnection, id: &str) -> Result<DeleteResult, DbErr> {
    delete_rollback_in(db, id).await
}

#[instrument(skip(db), fields(rollback_id = %id))]
pub async fn delete_rollback_in<C: ConnectionTrait>(
    db: &C,
    id: &str,
) -> Result<DeleteResult, DbErr> {
    rollback::Entity::delete_by_id(id).exec(db).await
}

// ===========================================================================
// Volume Backup
// ===========================================================================

#[instrument(skip(db), fields(vol_name = %volume_name))]
pub async fn create_volume_backup(
    db: &DatabaseConnection,
    name: String,
    volume_name: String,
    prefix: String,
    service_type: ServiceType,
    app_name: String,
    cron_expression: String,
    turn_off: bool,
    destination_id: String,
    application_id: Option<String>,
) -> Result<volume_backup::Model, DbErr> {
    let model = volume_backup::ActiveModel {
        volume_backup_id: Set(generate_id()),
        name: Set(name),
        volume_name: Set(volume_name),
        prefix: Set(prefix),
        service_type: Set(service_type),
        app_name: Set(app_name),
        service_name: Set(None),
        turn_off: Set(turn_off),
        cron_expression: Set(cron_expression),
        keep_latest_count: Set(None),
        enabled: Set(Some(true)),
        application_id: Set(application_id),
        postgres_id: Set(None),
        mariadb_id: Set(None),
        mongo_id: Set(None),
        mysql_id: Set(None),
        redis_id: Set(None),
        libsql_id: Set(None),
        compose_id: Set(None),
        created_at: Set(now_rfc3339()),
        destination_id: Set(destination_id),
        replica_destination_id: Set(None),
        last_success_at: Set(None),
        missing_alert_sent_at: Set(None),
    };
    model.insert(db).await
}

#[instrument(skip(db), fields(volume_backup_id = %id))]
pub async fn find_volume_backup_by_id(
    db: &DatabaseConnection,
    id: &str,
) -> Result<Option<volume_backup::Model>, DbErr> {
    volume_backup::Entity::find_by_id(id).one(db).await
}

#[instrument(skip(db), fields(app_id = %app_id))]
pub async fn find_volume_backups_by_application(
    db: &DatabaseConnection,
    app_id: &str,
) -> Result<Vec<volume_backup::Model>, DbErr> {
    volume_backup::Entity::find()
        .filter(volume_backup::Column::ApplicationId.eq(app_id))
        .all(db)
        .await
}

#[instrument(skip(db), fields(volume_backup_id = %id))]
pub async fn delete_volume_backup(
    db: &DatabaseConnection,
    id: &str,
) -> Result<DeleteResult, DbErr> {
    volume_backup::Entity::delete_by_id(id).exec(db).await
}

// ===========================================================================
// Preview Deployment
// ===========================================================================

#[instrument(skip_all, fields(branch = %branch))]
pub async fn create_preview_deployment<C: ConnectionTrait>(
    db: &C,
    branch: String,
    pull_request_id: String,
    pull_request_number: String,
    pull_request_url: String,
    pull_request_title: String,
    pull_request_comment_id: String,
    app_name: String,
    application_id: String,
) -> Result<preview_deployment::Model, DbErr> {
    let model = preview_deployment::ActiveModel {
        preview_deployment_id: Set(generate_id()),
        branch: Set(branch),
        pull_request_id: Set(pull_request_id),
        pull_request_number: Set(pull_request_number),
        pull_request_url: Set(pull_request_url),
        pull_request_title: Set(pull_request_title),
        pull_request_comment_id: Set(pull_request_comment_id),
        preview_status: Set(ApplicationStatus::Idle),
        app_name: Set(app_name),
        application_id: Set(application_id),
        domain_id: Set(None),
        created_at: Set(now_rfc3339()),
        expires_at: Set(None),
        docker_tag: Set(None),
    };
    model.insert(db).await
}

/// Bring the preview of the pull request `pull_request_number` of the
/// application `application_id` to a new deploy, making it where the
/// application has none (P05.S17, PRV-011).
///
/// An application that keeps a preview of that pull request keeps its row, under
/// the id and the name it has: its branch is written again, its title too where
/// `pull_request_title` gives one, and its status goes back to `Idle`. So a
/// pull request pushed to again never asks for a second row under the name the
/// first one has, which the table refuses (`app_name` is unique). An
/// application that has none gets a new row, as [`create_preview_deployment`]
/// makes one, under `app_name`, with no comment id. What a kept row says of the
/// pull request besides its branch and its title is left as it is.
///
/// A caller that gives a transaction gets the write inside it.
#[instrument(skip_all, fields(application_id = %application_id, pull_request_number = %pull_request_number))]
pub async fn upsert_preview_deployment<C: ConnectionTrait>(
    db: &C,
    branch: String,
    pull_request_id: String,
    pull_request_number: String,
    pull_request_url: String,
    pull_request_title: Option<String>,
    app_name: String,
    application_id: String,
) -> Result<preview_deployment::Model, DbErr> {
    let existing = preview_deployment::Entity::find()
        .filter(preview_deployment::Column::ApplicationId.eq(application_id.as_str()))
        .filter(preview_deployment::Column::PullRequestNumber.eq(pull_request_number.as_str()))
        .one(db)
        .await?;
    let Some(existing) = existing else {
        return create_preview_deployment(
            db,
            branch,
            pull_request_id,
            pull_request_number,
            pull_request_url,
            pull_request_title.unwrap_or_default(),
            String::new(),
            app_name,
            application_id,
        )
        .await;
    };
    let mut active: preview_deployment::ActiveModel = existing.into();
    active.branch = Set(branch);
    if let Some(title) = pull_request_title {
        active.pull_request_title = Set(title);
    }
    active.preview_status = Set(ApplicationStatus::Idle);
    active.update(db).await
}

/// Bring the preview of `branch`, or of the image tag `docker_tag`, that no
/// pull request made to a new deploy, making it where there is none.
#[instrument(skip(db), fields(application_id = %application_id))]
pub async fn upsert_ref_preview<C: ConnectionTrait>(
    db: &C,
    application_id: &str,
    branch: &str,
    docker_tag: Option<&str>,
    app_name: String,
) -> Result<preview_deployment::Model, DbErr> {
    let mut query = preview_deployment::Entity::find()
        .filter(preview_deployment::Column::ApplicationId.eq(application_id))
        .filter(preview_deployment::Column::PullRequestNumber.eq(""))
        .filter(preview_deployment::Column::Branch.eq(branch));
    query = match docker_tag {
        Some(tag) => query.filter(preview_deployment::Column::DockerTag.eq(tag)),
        None => query.filter(preview_deployment::Column::DockerTag.is_null()),
    };
    if let Some(existing) = query.one(db).await? {
        let mut active: preview_deployment::ActiveModel = existing.into();
        active.preview_status = Set(ApplicationStatus::Idle);
        return active.update(db).await;
    }
    let model = preview_deployment::ActiveModel {
        preview_deployment_id: Set(generate_id()),
        branch: Set(branch.to_owned()),
        pull_request_id: Set(String::new()),
        pull_request_number: Set(String::new()),
        pull_request_url: Set(String::new()),
        pull_request_title: Set(docker_tag.unwrap_or(branch).to_owned()),
        pull_request_comment_id: Set(String::new()),
        preview_status: Set(ApplicationStatus::Idle),
        app_name: Set(app_name),
        application_id: Set(application_id.to_owned()),
        domain_id: Set(None),
        created_at: Set(now_rfc3339()),
        expires_at: Set(None),
        docker_tag: Set(docker_tag.map(str::to_owned)),
    };
    model.insert(db).await
}

#[instrument(skip(db), fields(preview_deployment_id = %id))]
pub async fn find_preview_deployment_by_id(
    db: &DatabaseConnection,
    id: &str,
) -> Result<Option<preview_deployment::Model>, DbErr> {
    preview_deployment::Entity::find_by_id(id).one(db).await
}

#[instrument(skip(db), fields(app_id = %app_id))]
pub async fn find_preview_deployments_by_application(
    db: &DatabaseConnection,
    app_id: &str,
) -> Result<Vec<preview_deployment::Model>, DbErr> {
    preview_deployment::Entity::find()
        .filter(preview_deployment::Column::ApplicationId.eq(app_id))
        .all(db)
        .await
}

/// List all preview deployments (unfiltered).
#[instrument(skip(db))]
pub async fn find_all_preview_deployments(
    db: &DatabaseConnection,
) -> Result<Vec<preview_deployment::Model>, DbErr> {
    preview_deployment::Entity::find().all(db).await
}

#[instrument(skip(db), fields(preview_deployment_id = %id))]
pub async fn delete_preview_deployment(
    db: &DatabaseConnection,
    id: &str,
) -> Result<DeleteResult, DbErr> {
    preview_deployment::Entity::delete_by_id(id).exec(db).await
}

// ===========================================================================
// Patch
// ===========================================================================

#[instrument(skip_all, fields(file_path = %file_path))]
pub async fn create_patch(
    db: &DatabaseConnection,
    patch_type: crate::db::entities::enums::PatchType,
    file_path: String,
    content: String,
    enabled: bool,
    application_id: Option<String>,
    compose_id: Option<String>,
) -> Result<patch::Model, DbErr> {
    let model = patch::ActiveModel {
        patch_id: Set(generate_id()),
        patch_type: Set(patch_type),
        file_path: Set(file_path),
        enabled: Set(enabled),
        content: Set(content),
        created_at: Set(now_rfc3339()),
        updated_at: Set(None),
        application_id: Set(application_id),
        compose_id: Set(compose_id),
    };
    model.insert(db).await
}

#[instrument(skip(db), fields(patch_id = %id))]
pub async fn find_patch_by_id(
    db: &DatabaseConnection,
    id: &str,
) -> Result<Option<patch::Model>, DbErr> {
    patch::Entity::find_by_id(id).one(db).await
}

#[instrument(skip(db), fields(app_id = %app_id))]
pub async fn find_patches_by_application(
    db: &DatabaseConnection,
    app_id: &str,
) -> Result<Vec<patch::Model>, DbErr> {
    patch::Entity::find()
        .filter(patch::Column::ApplicationId.eq(app_id))
        .order_by_asc(patch::Column::FilePath)
        .all(db)
        .await
}

#[instrument(skip(db), fields(compose_id = %compose_id))]
pub async fn find_patches_by_compose(
    db: &DatabaseConnection,
    compose_id: &str,
) -> Result<Vec<patch::Model>, DbErr> {
    patch::Entity::find()
        .filter(patch::Column::ComposeId.eq(compose_id))
        .order_by_asc(patch::Column::FilePath)
        .all(db)
        .await
}

#[instrument(skip(db), fields(entity_id = %entity_id, is_compose, file_path = %file_path))]
pub async fn find_patch_by_entity_and_file_path(
    db: &DatabaseConnection,
    entity_id: &str,
    is_compose: bool,
    file_path: &str,
) -> Result<Option<patch::Model>, DbErr> {
    let col = if is_compose { patch::Column::ComposeId } else { patch::Column::ApplicationId };
    patch::Entity::find()
        .filter(col.eq(entity_id))
        .filter(patch::Column::FilePath.eq(file_path))
        .one(db)
        .await
}

/// List all patches (unfiltered).
#[instrument(skip(db))]
pub async fn find_all_patches(db: &DatabaseConnection) -> Result<Vec<patch::Model>, DbErr> {
    patch::Entity::find().all(db).await
}

/// Update a patch by primary key.
#[instrument(skip(db, active))]
pub async fn update_patch(
    db: &DatabaseConnection,
    active: patch::ActiveModel,
) -> Result<patch::Model, DbErr> {
    active.update(db).await
}

#[instrument(skip(db), fields(patch_id = %id))]
pub async fn delete_patch(db: &DatabaseConnection, id: &str) -> Result<DeleteResult, DbErr> {
    patch::Entity::delete_by_id(id).exec(db).await
}

// ===========================================================================
// Schedule
// ===========================================================================

#[instrument(skip_all, fields(schedule_name = %name))]
pub async fn create_schedule(
    db: &DatabaseConnection,
    name: String,
    cron_expression: String,
    app_name: String,
    shell_type: ShellType,
    schedule_type: ScheduleType,
    command: String,
    enabled: bool,
    application_id: Option<String>,
    compose_id: Option<String>,
    server_id: Option<String>,
) -> Result<schedule::Model, DbErr> {
    let model = schedule::ActiveModel {
        schedule_id: Set(generate_id()),
        name: Set(name),
        description: Set(None),
        cron_expression: Set(cron_expression),
        app_name: Set(app_name),
        service_name: Set(None),
        shell_type: Set(shell_type),
        schedule_type: Set(schedule_type),
        command: Set(command),
        script: Set(None),
        application_id: Set(application_id),
        compose_id: Set(compose_id),
        server_id: Set(server_id),
        organization_id: Set(None),
        enabled: Set(enabled),
        timezone: Set(None),
        created_at: Set(now_rfc3339()),
        updated_at: Set(now_rfc3339()),
    };
    model.insert(db).await
}

#[instrument(skip(db), fields(schedule_id = %id))]
pub async fn find_schedule_by_id(
    db: &DatabaseConnection,
    id: &str,
) -> Result<Option<schedule::Model>, DbErr> {
    schedule::Entity::find_by_id(id).one(db).await
}

#[instrument(skip(db), fields(app_id = %app_id))]
pub async fn find_schedules_by_application(
    db: &DatabaseConnection,
    app_id: &str,
) -> Result<Vec<schedule::Model>, DbErr> {
    schedule::Entity::find().filter(schedule::Column::ApplicationId.eq(app_id)).all(db).await
}

#[instrument(skip(db), fields(schedule_id = %id))]
pub async fn delete_schedule(db: &DatabaseConnection, id: &str) -> Result<DeleteResult, DbErr> {
    schedule::Entity::delete_by_id(id).exec(db).await
}

// ===========================================================================
// Web Server Settings (Traefik global config)
// ===========================================================================

#[instrument(skip(db))]
pub async fn create_web_server_settings(
    db: &DatabaseConnection,
    certificate_type: CertificateType,
    https: bool,
    enable_docker_cleanup: bool,
    cleanup_cache_applications: bool,
    cleanup_cache_on_previews: bool,
    cleanup_cache_on_compose: bool,
) -> Result<web_server_settings::Model, DbErr> {
    let model = web_server_settings::ActiveModel {
        id: Set(generate_id()),
        server_ip: Set(None),
        certificate_type: Set(certificate_type),
        certificate_id: Set(None),
        https: Set(https),
        host: Set(None),
        lets_encrypt_email: Set(None),
        ssh_private_key: Set(None),
        enable_docker_cleanup: Set(enable_docker_cleanup),
        log_cleanup_cron: Set(None),
        metrics_config: Set(None),
        whitelabeling_config: Set(None),
        cleanup_cache_applications: Set(cleanup_cache_applications),
        cleanup_cache_on_previews: Set(cleanup_cache_on_previews),
        cleanup_cache_on_compose: Set(cleanup_cache_on_compose),
        created_at: Set(None),
        updated_at: Set(chrono::Utc::now().naive_utc()),
        remote_servers_only: Set(false),
        enforce_sso: Set(false),
        builds_concurrency: Set(1),
        traefik_dashboard: Set(false),
        instance_timezone: Set(None),
        deployment_queue_limit: Set(25),
        allow_privileged_container_options: Set(false),
        max_restart_count: Set(oxploy_domain::status::DEFAULT_MAX_RESTART_COUNT),
        max_upload_size_mb: Set(crate::upload::DEFAULT_MAX_UPLOAD_SIZE_MB),
        rollback_retention_count: Set(oxploy_domain::rollback::DEFAULT_ROLLBACK_RETENTION_COUNT),
        proxy_type: Set(oxploy_domain::constants::DEFAULT_PROXY_TYPE.to_owned()),
        wildcard_domain: Set(None),
        panel_domains: Set(None),
        is_registration_enabled: Set(true),
        is_passkey_enabled: Set(true),
        api_allowed_ips: Set(None),
        is_step_up_required: Set(false),
        is_auto_update_enabled: Set(false),
        auto_update_window: Set(None),
        is_backup_before_update_enabled: Set(true),
        is_mcp_write_enabled: Set(false),
        trusted_origins: Set(None),
        mfa_requirement: Set("off".to_owned()),
    };
    model.insert(db).await
}

#[instrument(skip(db), fields(settings_id = %id))]
pub async fn find_web_server_settings_by_id(
    db: &DatabaseConnection,
    id: &str,
) -> Result<Option<web_server_settings::Model>, DbErr> {
    web_server_settings::Entity::find_by_id(id).one(db).await
}

#[instrument(skip(db))]
pub async fn find_all_web_server_settings(
    db: &DatabaseConnection,
) -> Result<Vec<web_server_settings::Model>, DbErr> {
    web_server_settings::Entity::find().all(db).await
}

#[instrument(skip(db, active))]
pub async fn update_web_server_settings(
    db: &DatabaseConnection,
    active: web_server_settings::ActiveModel,
) -> Result<web_server_settings::Model, DbErr> {
    active.update(db).await
}

// ===========================================================================
// Postgres
// ===========================================================================

#[instrument(skip_all, fields(postgres_name = %name))]
pub async fn create_postgres(
    db: &DatabaseConnection,
    name: String,
    app_name: String,
    database_name: String,
    database_user: String,
    database_password: String,
    docker_image: String,
    environment_id: String,
) -> Result<postgres::Model, DbErr> {
    let model = postgres::ActiveModel {
        postgres_id: Set(generate_id()),
        name: Set(name),
        app_name: Set(app_name),
        database_name: Set(database_name),
        database_user: Set(database_user),
        database_password: Set(database_password),
        description: Set(None),
        docker_image: Set(docker_image),
        command: Set(None),
        args: Set(None),
        env: Set(None),
        config: Set(None),
        init_scripts: Set(None),
        enable_ssl: Set(false),
        ssl_mode: Set("verify-full".to_owned()),
        memory_reservation: Set(None),
        external_port: Set(None),
        memory_limit: Set(None),
        cpu_reservation: Set(None),
        cpu_limit: Set(None),
        application_status: Set(ApplicationStatus::Idle),
        health_check_swarm: Set(None),
        restart_policy_swarm: Set(None),
        placement_swarm: Set(None),
        update_config_swarm: Set(None),
        rollback_config_swarm: Set(None),
        mode_swarm: Set(None),
        labels_swarm: Set(None),
        network_swarm: Set(None),
        stop_grace_period_swarm: Set(None),
        endpoint_spec_swarm: Set(None),
        ulimits_swarm: Set(None),
        replicas: Set(1),
        created_at: Set(now_rfc3339()),
        environment_id: Set(environment_id),
        server_id: Set(None),
        network_id: Set(None),
        network_ids: Set(None),
        detach_default_network: Set(false),
    };
    model.insert(db).await
}

#[instrument(skip(db), fields(postgres_id = %id))]
pub async fn find_postgres_by_id(
    db: &DatabaseConnection,
    id: &str,
) -> Result<Option<postgres::Model>, DbErr> {
    postgres::Entity::find_by_id(id).one(db).await
}

#[instrument(skip(db))]
pub async fn find_all_postgres(db: &DatabaseConnection) -> Result<Vec<postgres::Model>, DbErr> {
    postgres::Entity::find().all(db).await
}

#[instrument(skip(db), fields(postgres_id = %id))]
pub async fn delete_postgres(db: &DatabaseConnection, id: &str) -> Result<DeleteResult, DbErr> {
    super::core::delete_service_dependencies(db, "postgres", id).await?;
    postgres::Entity::delete_by_id(id).exec(db).await
}

#[instrument(skip(db), fields(postgres_id = %id))]
pub async fn update_postgres_status(
    db: &DatabaseConnection,
    id: &str,
    status: ApplicationStatus,
) -> Result<postgres::Model, DbErr> {
    let existing = postgres::Entity::find_by_id(id)
        .one(db)
        .await?
        .ok_or_else(|| DbErr::RecordNotFound(format!("postgres {id} not found")))?;
    let mut active: postgres::ActiveModel = existing.into();
    active.application_status = Set(status);
    active.update(db).await
}

#[instrument(skip_all, fields(postgres_id = %id))]
pub async fn update_postgres_env(
    db: &DatabaseConnection,
    id: &str,
    env: Option<String>,
) -> Result<postgres::Model, DbErr> {
    let existing = postgres::Entity::find_by_id(id)
        .one(db)
        .await?
        .ok_or_else(|| DbErr::RecordNotFound(format!("postgres {id} not found")))?;
    let mut active: postgres::ActiveModel = existing.into();
    active.env = Set(env);
    active.update(db).await
}

#[instrument(skip(db), fields(postgres_id = %id))]
pub async fn update_postgres_external_port(
    db: &DatabaseConnection,
    id: &str,
    external_port: Option<i32>,
) -> Result<postgres::Model, DbErr> {
    let existing = postgres::Entity::find_by_id(id)
        .one(db)
        .await?
        .ok_or_else(|| DbErr::RecordNotFound(format!("postgres {id} not found")))?;
    let mut active: postgres::ActiveModel = existing.into();
    active.external_port = Set(external_port);
    active.update(db).await
}

// ===========================================================================
// MySQL
// ===========================================================================

#[instrument(skip_all, fields(mysql_name = %name))]
pub async fn create_mysql(
    db: &DatabaseConnection,
    name: String,
    app_name: String,
    database_name: String,
    database_user: String,
    database_password: String,
    database_root_password: String,
    docker_image: String,
    environment_id: String,
) -> Result<mysql::Model, DbErr> {
    let model = mysql::ActiveModel {
        mysql_id: Set(generate_id()),
        name: Set(name),
        app_name: Set(app_name),
        database_name: Set(database_name),
        database_user: Set(database_user),
        database_password: Set(database_password),
        database_root_password: Set(database_root_password),
        description: Set(None),
        docker_image: Set(docker_image),
        command: Set(None),
        args: Set(None),
        env: Set(None),
        config: Set(None),
        init_scripts: Set(None),
        enable_ssl: Set(false),
        ssl_mode: Set("verify-full".to_owned()),
        memory_reservation: Set(None),
        external_port: Set(None),
        memory_limit: Set(None),
        cpu_reservation: Set(None),
        cpu_limit: Set(None),
        application_status: Set(ApplicationStatus::Idle),
        health_check_swarm: Set(None),
        restart_policy_swarm: Set(None),
        placement_swarm: Set(None),
        update_config_swarm: Set(None),
        rollback_config_swarm: Set(None),
        mode_swarm: Set(None),
        labels_swarm: Set(None),
        network_swarm: Set(None),
        stop_grace_period_swarm: Set(None),
        endpoint_spec_swarm: Set(None),
        ulimits_swarm: Set(None),
        replicas: Set(1),
        created_at: Set(now_rfc3339()),
        environment_id: Set(environment_id),
        server_id: Set(None),
        network_id: Set(None),
        network_ids: Set(None),
        detach_default_network: Set(false),
    };
    model.insert(db).await
}

#[instrument(skip(db), fields(mysql_id = %id))]
pub async fn find_mysql_by_id(
    db: &DatabaseConnection,
    id: &str,
) -> Result<Option<mysql::Model>, DbErr> {
    mysql::Entity::find_by_id(id).one(db).await
}

#[instrument(skip(db))]
pub async fn find_all_mysql(db: &DatabaseConnection) -> Result<Vec<mysql::Model>, DbErr> {
    mysql::Entity::find().all(db).await
}

#[instrument(skip(db), fields(mysql_id = %id))]
pub async fn delete_mysql(db: &DatabaseConnection, id: &str) -> Result<DeleteResult, DbErr> {
    super::core::delete_service_dependencies(db, "mysql", id).await?;
    mysql::Entity::delete_by_id(id).exec(db).await
}

#[instrument(skip(db), fields(mysql_id = %id))]
pub async fn update_mysql_status(
    db: &DatabaseConnection,
    id: &str,
    status: ApplicationStatus,
) -> Result<mysql::Model, DbErr> {
    let existing = mysql::Entity::find_by_id(id)
        .one(db)
        .await?
        .ok_or_else(|| DbErr::RecordNotFound(format!("mysql {id} not found")))?;
    let mut active: mysql::ActiveModel = existing.into();
    active.application_status = Set(status);
    active.update(db).await
}

#[instrument(skip_all, fields(mysql_id = %id))]
pub async fn update_mysql_env(
    db: &DatabaseConnection,
    id: &str,
    env: Option<String>,
) -> Result<mysql::Model, DbErr> {
    let existing = mysql::Entity::find_by_id(id)
        .one(db)
        .await?
        .ok_or_else(|| DbErr::RecordNotFound(format!("mysql {id} not found")))?;
    let mut active: mysql::ActiveModel = existing.into();
    active.env = Set(env);
    active.update(db).await
}

#[instrument(skip(db), fields(mysql_id = %id))]
pub async fn update_mysql_external_port(
    db: &DatabaseConnection,
    id: &str,
    external_port: Option<i32>,
) -> Result<mysql::Model, DbErr> {
    let existing = mysql::Entity::find_by_id(id)
        .one(db)
        .await?
        .ok_or_else(|| DbErr::RecordNotFound(format!("mysql {id} not found")))?;
    let mut active: mysql::ActiveModel = existing.into();
    active.external_port = Set(external_port);
    active.update(db).await
}

// ===========================================================================
// MariaDB
// ===========================================================================

#[instrument(skip_all, fields(mariadb_name = %name))]
pub async fn create_mariadb(
    db: &DatabaseConnection,
    name: String,
    app_name: String,
    database_name: String,
    database_user: String,
    database_password: String,
    database_root_password: String,
    docker_image: String,
    environment_id: String,
) -> Result<mariadb::Model, DbErr> {
    let model = mariadb::ActiveModel {
        mariadb_id: Set(generate_id()),
        name: Set(name),
        app_name: Set(app_name),
        database_name: Set(database_name),
        database_user: Set(database_user),
        database_password: Set(database_password),
        database_root_password: Set(database_root_password),
        description: Set(None),
        docker_image: Set(docker_image),
        command: Set(None),
        args: Set(None),
        env: Set(None),
        config: Set(None),
        init_scripts: Set(None),
        enable_ssl: Set(false),
        ssl_mode: Set("verify-full".to_owned()),
        memory_reservation: Set(None),
        external_port: Set(None),
        memory_limit: Set(None),
        cpu_reservation: Set(None),
        cpu_limit: Set(None),
        application_status: Set(ApplicationStatus::Idle),
        health_check_swarm: Set(None),
        restart_policy_swarm: Set(None),
        placement_swarm: Set(None),
        update_config_swarm: Set(None),
        rollback_config_swarm: Set(None),
        mode_swarm: Set(None),
        labels_swarm: Set(None),
        network_swarm: Set(None),
        stop_grace_period_swarm: Set(None),
        endpoint_spec_swarm: Set(None),
        ulimits_swarm: Set(None),
        replicas: Set(1),
        created_at: Set(now_rfc3339()),
        environment_id: Set(environment_id),
        server_id: Set(None),
        network_id: Set(None),
        network_ids: Set(None),
        detach_default_network: Set(false),
    };
    model.insert(db).await
}

#[instrument(skip(db), fields(mariadb_id = %id))]
pub async fn find_mariadb_by_id(
    db: &DatabaseConnection,
    id: &str,
) -> Result<Option<mariadb::Model>, DbErr> {
    mariadb::Entity::find_by_id(id).one(db).await
}

#[instrument(skip(db))]
pub async fn find_all_mariadb(db: &DatabaseConnection) -> Result<Vec<mariadb::Model>, DbErr> {
    mariadb::Entity::find().all(db).await
}

#[instrument(skip(db), fields(mariadb_id = %id))]
pub async fn delete_mariadb(db: &DatabaseConnection, id: &str) -> Result<DeleteResult, DbErr> {
    super::core::delete_service_dependencies(db, "mariadb", id).await?;
    mariadb::Entity::delete_by_id(id).exec(db).await
}

#[instrument(skip(db), fields(mariadb_id = %id))]
pub async fn update_mariadb_status(
    db: &DatabaseConnection,
    id: &str,
    status: ApplicationStatus,
) -> Result<mariadb::Model, DbErr> {
    let existing = mariadb::Entity::find_by_id(id)
        .one(db)
        .await?
        .ok_or_else(|| DbErr::RecordNotFound(format!("mariadb {id} not found")))?;
    let mut active: mariadb::ActiveModel = existing.into();
    active.application_status = Set(status);
    active.update(db).await
}

#[instrument(skip_all, fields(mariadb_id = %id))]
pub async fn update_mariadb_env(
    db: &DatabaseConnection,
    id: &str,
    env: Option<String>,
) -> Result<mariadb::Model, DbErr> {
    let existing = mariadb::Entity::find_by_id(id)
        .one(db)
        .await?
        .ok_or_else(|| DbErr::RecordNotFound(format!("mariadb {id} not found")))?;
    let mut active: mariadb::ActiveModel = existing.into();
    active.env = Set(env);
    active.update(db).await
}

#[instrument(skip(db), fields(mariadb_id = %id))]
pub async fn update_mariadb_external_port(
    db: &DatabaseConnection,
    id: &str,
    external_port: Option<i32>,
) -> Result<mariadb::Model, DbErr> {
    let existing = mariadb::Entity::find_by_id(id)
        .one(db)
        .await?
        .ok_or_else(|| DbErr::RecordNotFound(format!("mariadb {id} not found")))?;
    let mut active: mariadb::ActiveModel = existing.into();
    active.external_port = Set(external_port);
    active.update(db).await
}

// ===========================================================================
// MongoDB
// ===========================================================================

#[instrument(skip_all, fields(mongo_name = %name))]
pub async fn create_mongo(
    db: &DatabaseConnection,
    name: String,
    app_name: String,
    database_user: String,
    database_password: String,
    docker_image: String,
    environment_id: String,
) -> Result<mongo::Model, DbErr> {
    let model = mongo::ActiveModel {
        mongo_id: Set(generate_id()),
        name: Set(name),
        app_name: Set(app_name),
        database_user: Set(database_user),
        database_password: Set(database_password),
        description: Set(None),
        docker_image: Set(docker_image),
        command: Set(None),
        args: Set(None),
        env: Set(None),
        config: Set(None),
        init_scripts: Set(None),
        enable_ssl: Set(false),
        ssl_mode: Set("verify-full".to_owned()),
        memory_reservation: Set(None),
        external_port: Set(None),
        memory_limit: Set(None),
        cpu_reservation: Set(None),
        cpu_limit: Set(None),
        application_status: Set(ApplicationStatus::Idle),
        health_check_swarm: Set(None),
        restart_policy_swarm: Set(None),
        placement_swarm: Set(None),
        update_config_swarm: Set(None),
        rollback_config_swarm: Set(None),
        mode_swarm: Set(None),
        labels_swarm: Set(None),
        network_swarm: Set(None),
        stop_grace_period_swarm: Set(None),
        endpoint_spec_swarm: Set(None),
        ulimits_swarm: Set(None),
        replicas: Set(1),
        replica_sets: Set(None),
        created_at: Set(now_rfc3339()),
        environment_id: Set(environment_id),
        server_id: Set(None),
        network_id: Set(None),
        network_ids: Set(None),
        detach_default_network: Set(false),
    };
    model.insert(db).await
}

#[instrument(skip(db), fields(mongo_id = %id))]
pub async fn find_mongo_by_id(
    db: &DatabaseConnection,
    id: &str,
) -> Result<Option<mongo::Model>, DbErr> {
    mongo::Entity::find_by_id(id).one(db).await
}

#[instrument(skip(db))]
pub async fn find_all_mongo(db: &DatabaseConnection) -> Result<Vec<mongo::Model>, DbErr> {
    mongo::Entity::find().all(db).await
}

#[instrument(skip(db), fields(mongo_id = %id))]
pub async fn delete_mongo(db: &DatabaseConnection, id: &str) -> Result<DeleteResult, DbErr> {
    super::core::delete_service_dependencies(db, "mongo", id).await?;
    mongo::Entity::delete_by_id(id).exec(db).await
}

#[instrument(skip(db), fields(mongo_id = %id))]
pub async fn update_mongo_status(
    db: &DatabaseConnection,
    id: &str,
    status: ApplicationStatus,
) -> Result<mongo::Model, DbErr> {
    let existing = mongo::Entity::find_by_id(id)
        .one(db)
        .await?
        .ok_or_else(|| DbErr::RecordNotFound(format!("mongo {id} not found")))?;
    let mut active: mongo::ActiveModel = existing.into();
    active.application_status = Set(status);
    active.update(db).await
}

#[instrument(skip_all, fields(mongo_id = %id))]
pub async fn update_mongo_env(
    db: &DatabaseConnection,
    id: &str,
    env: Option<String>,
) -> Result<mongo::Model, DbErr> {
    let existing = mongo::Entity::find_by_id(id)
        .one(db)
        .await?
        .ok_or_else(|| DbErr::RecordNotFound(format!("mongo {id} not found")))?;
    let mut active: mongo::ActiveModel = existing.into();
    active.env = Set(env);
    active.update(db).await
}

#[instrument(skip(db), fields(mongo_id = %id))]
pub async fn update_mongo_external_port(
    db: &DatabaseConnection,
    id: &str,
    external_port: Option<i32>,
) -> Result<mongo::Model, DbErr> {
    let existing = mongo::Entity::find_by_id(id)
        .one(db)
        .await?
        .ok_or_else(|| DbErr::RecordNotFound(format!("mongo {id} not found")))?;
    let mut active: mongo::ActiveModel = existing.into();
    active.external_port = Set(external_port);
    active.update(db).await
}

// ===========================================================================
// Redis
// ===========================================================================

#[instrument(skip_all, fields(redis_name = %name))]
pub async fn create_redis(
    db: &DatabaseConnection,
    name: String,
    app_name: String,
    database_password: String,
    docker_image: String,
    environment_id: String,
) -> Result<redis::Model, DbErr> {
    let model = redis::ActiveModel {
        redis_id: Set(generate_id()),
        name: Set(name),
        app_name: Set(app_name),
        database_password: Set(database_password),
        description: Set(None),
        docker_image: Set(docker_image),
        command: Set(None),
        args: Set(None),
        env: Set(None),
        config: Set(None),
        init_scripts: Set(None),
        enable_ssl: Set(false),
        ssl_mode: Set("verify-full".to_owned()),
        memory_reservation: Set(None),
        external_port: Set(None),
        memory_limit: Set(None),
        cpu_reservation: Set(None),
        cpu_limit: Set(None),
        application_status: Set(ApplicationStatus::Idle),
        health_check_swarm: Set(None),
        restart_policy_swarm: Set(None),
        placement_swarm: Set(None),
        update_config_swarm: Set(None),
        rollback_config_swarm: Set(None),
        mode_swarm: Set(None),
        labels_swarm: Set(None),
        network_swarm: Set(None),
        stop_grace_period_swarm: Set(None),
        endpoint_spec_swarm: Set(None),
        ulimits_swarm: Set(None),
        replicas: Set(1),
        created_at: Set(now_rfc3339()),
        environment_id: Set(environment_id),
        server_id: Set(None),
        network_id: Set(None),
        network_ids: Set(None),
        detach_default_network: Set(false),
    };
    model.insert(db).await
}

#[instrument(skip(db), fields(redis_id = %id))]
pub async fn find_redis_by_id(
    db: &DatabaseConnection,
    id: &str,
) -> Result<Option<redis::Model>, DbErr> {
    redis::Entity::find_by_id(id).one(db).await
}

#[instrument(skip(db))]
pub async fn find_all_redis(db: &DatabaseConnection) -> Result<Vec<redis::Model>, DbErr> {
    redis::Entity::find().all(db).await
}

#[instrument(skip(db), fields(redis_id = %id))]
pub async fn delete_redis(db: &DatabaseConnection, id: &str) -> Result<DeleteResult, DbErr> {
    super::core::delete_service_dependencies(db, "redis", id).await?;
    redis::Entity::delete_by_id(id).exec(db).await
}

#[instrument(skip(db), fields(redis_id = %id))]
pub async fn update_redis_status(
    db: &DatabaseConnection,
    id: &str,
    status: ApplicationStatus,
) -> Result<redis::Model, DbErr> {
    let existing = redis::Entity::find_by_id(id)
        .one(db)
        .await?
        .ok_or_else(|| DbErr::RecordNotFound(format!("redis {id} not found")))?;
    let mut active: redis::ActiveModel = existing.into();
    active.application_status = Set(status);
    active.update(db).await
}

#[instrument(skip_all, fields(redis_id = %id))]
pub async fn update_redis_env(
    db: &DatabaseConnection,
    id: &str,
    env: Option<String>,
) -> Result<redis::Model, DbErr> {
    let existing = redis::Entity::find_by_id(id)
        .one(db)
        .await?
        .ok_or_else(|| DbErr::RecordNotFound(format!("redis {id} not found")))?;
    let mut active: redis::ActiveModel = existing.into();
    active.env = Set(env);
    active.update(db).await
}

#[instrument(skip(db), fields(redis_id = %id))]
pub async fn update_redis_external_port(
    db: &DatabaseConnection,
    id: &str,
    external_port: Option<i32>,
) -> Result<redis::Model, DbErr> {
    let existing = redis::Entity::find_by_id(id)
        .one(db)
        .await?
        .ok_or_else(|| DbErr::RecordNotFound(format!("redis {id} not found")))?;
    let mut active: redis::ActiveModel = existing.into();
    active.external_port = Set(external_port);
    active.update(db).await
}

// ===========================================================================
// LibSQL
// ===========================================================================

#[instrument(skip_all, fields(libsql_name = %name))]
pub async fn create_libsql(
    db: &DatabaseConnection,
    name: String,
    app_name: String,
    database_user: String,
    database_password: String,
    docker_image: String,
    environment_id: String,
) -> Result<libsql::Model, DbErr> {
    let model = libsql::ActiveModel {
        libsql_id: Set(generate_id()),
        name: Set(name),
        app_name: Set(app_name),
        database_user: Set(database_user),
        database_password: Set(database_password),
        sqld_node: Set(SqldNode::Primary),
        sqld_primary_url: Set(None),
        enable_namespaces: Set(false),
        docker_image: Set(docker_image),
        command: Set(None),
        env: Set(None),
        config: Set(None),
        init_scripts: Set(None),
        enable_ssl: Set(false),
        ssl_mode: Set("verify-full".to_owned()),
        memory_reservation: Set(None),
        external_port: Set(None),
        memory_limit: Set(None),
        cpu_reservation: Set(None),
        cpu_limit: Set(None),
        external_grpc_port: Set(None),
        external_admin_port: Set(None),
        application_status: Set(ApplicationStatus::Idle),
        health_check_swarm: Set(None),
        restart_policy_swarm: Set(None),
        placement_swarm: Set(None),
        update_config_swarm: Set(None),
        rollback_config_swarm: Set(None),
        mode_swarm: Set(None),
        labels_swarm: Set(None),
        network_swarm: Set(None),
        stop_grace_period_swarm: Set(None),
        endpoint_spec_swarm: Set(None),
        ulimits_swarm: Set(None),
        replicas: Set(1),
        created_at: Set(now_rfc3339()),
        environment_id: Set(environment_id),
        server_id: Set(None),
        network_id: Set(None),
        network_ids: Set(None),
        detach_default_network: Set(false),
        description: Set(None),
    };
    model.insert(db).await
}

#[instrument(skip(db), fields(libsql_id = %id))]
pub async fn find_libsql_by_id(
    db: &DatabaseConnection,
    id: &str,
) -> Result<Option<libsql::Model>, DbErr> {
    libsql::Entity::find_by_id(id).one(db).await
}

#[instrument(skip(db))]
pub async fn find_all_libsql(db: &DatabaseConnection) -> Result<Vec<libsql::Model>, DbErr> {
    libsql::Entity::find().all(db).await
}

#[instrument(skip(db), fields(libsql_id = %id))]
pub async fn delete_libsql(db: &DatabaseConnection, id: &str) -> Result<DeleteResult, DbErr> {
    super::core::delete_service_dependencies(db, "libsql", id).await?;
    libsql::Entity::delete_by_id(id).exec(db).await
}

#[instrument(skip(db), fields(libsql_id = %id))]
pub async fn update_libsql_status(
    db: &DatabaseConnection,
    id: &str,
    status: ApplicationStatus,
) -> Result<libsql::Model, DbErr> {
    let existing = libsql::Entity::find_by_id(id)
        .one(db)
        .await?
        .ok_or_else(|| DbErr::RecordNotFound(format!("libsql {id} not found")))?;
    let mut active: libsql::ActiveModel = existing.into();
    active.application_status = Set(status);
    active.update(db).await
}

#[instrument(skip_all, fields(libsql_id = %id))]
pub async fn update_libsql_env(
    db: &DatabaseConnection,
    id: &str,
    env: Option<String>,
) -> Result<libsql::Model, DbErr> {
    let existing = libsql::Entity::find_by_id(id)
        .one(db)
        .await?
        .ok_or_else(|| DbErr::RecordNotFound(format!("libsql {id} not found")))?;
    let mut active: libsql::ActiveModel = existing.into();
    active.env = Set(env);
    active.update(db).await
}

#[instrument(skip(db), fields(libsql_id = %id))]
pub async fn update_libsql_external_port(
    db: &DatabaseConnection,
    id: &str,
    external_port: Option<i32>,
) -> Result<libsql::Model, DbErr> {
    let existing = libsql::Entity::find_by_id(id)
        .one(db)
        .await?
        .ok_or_else(|| DbErr::RecordNotFound(format!("libsql {id} not found")))?;
    let mut active: libsql::ActiveModel = existing.into();
    active.external_port = Set(external_port);
    active.update(db).await
}

// ===========================================================================
// Engine database: KeyDB, Dragonfly, ClickHouse and SQLite (P07.S02)
// ===========================================================================

#[instrument(skip(db), fields(engine = %engine, engine_database_name = %name))]
pub async fn create_engine_database(
    db: &DatabaseConnection,
    engine: &str,
    name: String,
    app_name: String,
    database_name: Option<String>,
    database_user: Option<String>,
    // The already-encrypted password, as the six dedicated stores receive it.
    password: String,
    docker_image: String,
    environment_id: String,
) -> Result<engine_database::Model, DbErr> {
    let model = engine_database::ActiveModel {
        engine_database_id: Set(generate_id()),
        engine: Set(engine.to_owned()),
        name: Set(name),
        app_name: Set(app_name),
        database_name: Set(database_name),
        database_user: Set(database_user),
        database_password: Set(password),
        description: Set(None),
        docker_image: Set(docker_image),
        command: Set(None),
        args: Set(None),
        env: Set(None),
        config: Set(None),
        init_scripts: Set(None),
        enable_ssl: Set(false),
        ssl_mode: Set("verify-full".to_owned()),
        memory_reservation: Set(None),
        external_port: Set(None),
        memory_limit: Set(None),
        cpu_reservation: Set(None),
        cpu_limit: Set(None),
        application_status: Set(ApplicationStatus::Idle),
        created_at: Set(now_rfc3339()),
        environment_id: Set(environment_id),
        server_id: Set(None),
        network_id: Set(None),
    };
    model.insert(db).await
}

#[instrument(skip(db), fields(engine_database_id = %id))]
pub async fn find_engine_database_by_id(
    db: &DatabaseConnection,
    id: &str,
) -> Result<Option<engine_database::Model>, DbErr> {
    engine_database::Entity::find_by_id(id).one(db).await
}

/// Every database of one engine, in no particular order.
#[instrument(skip(db), fields(engine = %engine))]
pub async fn find_engine_databases(
    db: &DatabaseConnection,
    engine: &str,
) -> Result<Vec<engine_database::Model>, DbErr> {
    engine_database::Entity::find().filter(engine_database::Column::Engine.eq(engine)).all(db).await
}

/// One page of the databases of one engine, and how many there are.
#[instrument(skip(db), fields(engine = %engine))]
pub async fn page_engine_databases(
    db: &DatabaseConnection,
    engine: &str,
    page: u64,
    per_page: u64,
) -> Result<PaginatedResult<engine_database::Model>, DbErr> {
    use sea_orm::{ColumnTrait, PaginatorTrait, QueryFilter, QueryOrder};
    let query =
        || engine_database::Entity::find().filter(engine_database::Column::Engine.eq(engine));
    let total = query().count(db).await?;
    let data = query()
        .order_by_asc(engine_database::Column::CreatedAt)
        .offset(page_offset(page, per_page))
        .limit(per_page)
        .all(db)
        .await?;
    Ok(PaginatedResult { data, total })
}

#[instrument(skip(db), fields(engine_database_id = %id))]
pub async fn delete_engine_database(
    db: &DatabaseConnection,
    id: &str,
) -> Result<DeleteResult, DbErr> {
    engine_database::Entity::delete_by_id(id).exec(db).await
}

// ===========================================================================
// AI Provider Configuration
// ===========================================================================

/// Create a new AI provider configuration.
#[instrument(skip_all, fields(ai_name = %name, org_id = %organization_id))]
pub async fn create_ai(
    db: &DatabaseConnection,
    name: String,
    api_url: String,
    api_key: String,
    model: String,
    is_enabled: bool,
    organization_id: String,
) -> Result<ai::Model, DbErr> {
    let model = ai::ActiveModel {
        ai_id: Set(generate_id()),
        name: Set(name),
        api_url: Set(api_url),
        api_key: Set(api_key),
        model: Set(model),
        is_enabled: Set(is_enabled),
        organization_id: Set(organization_id),
        created_at: Set(now_rfc3339()),
    };
    model.insert(db).await
}

/// Find an AI provider configuration by its primary key.
#[instrument(skip(db), fields(ai_id = %id))]
pub async fn find_ai_by_id(db: &DatabaseConnection, id: &str) -> Result<Option<ai::Model>, DbErr> {
    ai::Entity::find_by_id(id.to_owned()).one(db).await
}

/// List all AI provider configurations belonging to an organization.
#[instrument(skip(db), fields(org_id = %org_id))]
pub async fn find_ais_by_organization(
    db: &DatabaseConnection,
    org_id: &str,
) -> Result<Vec<ai::Model>, DbErr> {
    ai::Entity::find().filter(ai::Column::OrganizationId.eq(org_id)).all(db).await
}

/// List all AI provider configurations (unfiltered).
#[instrument(skip(db))]
pub async fn find_all_ais(db: &DatabaseConnection) -> Result<Vec<ai::Model>, DbErr> {
    ai::Entity::find().all(db).await
}

/// Update an AI provider configuration by primary key.
///
/// Only fields wrapped in `Some(..)` are changed; `None` means "leave as-is".
#[instrument(skip_all, fields(ai_id = %id))]
pub async fn update_ai(
    db: &DatabaseConnection,
    id: &str,
    name: Option<String>,
    api_url: Option<String>,
    api_key: Option<String>,
    model: Option<String>,
    is_enabled: Option<bool>,
) -> Result<ai::Model, DbErr> {
    let existing = ai::Entity::find_by_id(id.to_owned())
        .one(db)
        .await?
        .ok_or_else(|| DbErr::RecordNotFound(format!("ai {id} not found")))?;

    let mut active: ai::ActiveModel = existing.into();

    if let Some(val) = name {
        active.name = Set(val);
    }
    if let Some(val) = api_url {
        active.api_url = Set(val);
    }
    if let Some(val) = api_key {
        active.api_key = Set(val);
    }
    if let Some(val) = model {
        active.model = Set(val);
    }
    if let Some(val) = is_enabled {
        active.is_enabled = Set(val);
    }

    active.update(db).await
}

/// Delete an AI provider configuration by its primary key.
#[instrument(skip(db), fields(ai_id = %id))]
pub async fn delete_ai(db: &DatabaseConnection, id: &str) -> Result<DeleteResult, DbErr> {
    ai::Entity::delete_by_id(id.to_owned()).exec(db).await
}

/// A custom AI provider endpoint an organization allows (PLT-016).
///
/// Stored as the `ai_providers` array inside `organization.metadata`, like
/// Dokploy's `aiProviders`. A non-empty list restricts which `api_url` an
/// AI configuration may use.
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct AiCustomProvider {
    /// Display name of the provider.
    pub name: String,
    /// OpenAI-compatible base URL.
    pub api_url: String,
}

/// Key for the provider list inside `organization.metadata`.
const AI_PROVIDERS_METADATA_KEY: &str = "ai_providers";

/// Normalize a provider URL for comparison: trim whitespace and trailing
/// slashes, so `http://h/v1` and `http://h/v1/` are the same endpoint
/// (Dokploy `normalizeApiUrl`).
#[must_use]
pub fn normalize_ai_api_url(url: &str) -> String {
    url.trim().trim_end_matches('/').to_owned()
}

/// Read an organization's custom AI providers.
///
/// A missing organization — or missing/invalid metadata — yields an empty
/// list, matching upstream `getCustomAiProviders`.
#[instrument(skip(db), fields(org_id = %org_id))]
pub async fn find_ai_custom_providers(
    db: &DatabaseConnection,
    org_id: &str,
) -> Result<Vec<AiCustomProvider>, DbErr> {
    let Some(org) = organization::Entity::find_by_id(org_id.to_owned()).one(db).await? else {
        return Ok(Vec::new());
    };
    Ok(ai_custom_providers_from_metadata(org.metadata.as_deref()))
}

/// Replace an organization's custom AI provider list (upstream
/// `saveCustomAiProviders`). Other metadata keys are preserved.
///
/// The read-modify-write of the `metadata` JSON blob runs inside a
/// transaction that holds the row with `SELECT ... FOR UPDATE`, so a
/// concurrent writer of another metadata key (or another save of this list)
/// is serialized against us instead of being clobbered by a whole-column
/// overwrite. Metadata that is present but neither empty nor a JSON object
/// is refused rather than silently reset to `{}` — the read path stays
/// tolerant, the write path must not destroy bytes it could not read.
#[instrument(skip(db, providers), fields(org_id = %org_id, count = providers.len()))]
pub async fn save_ai_custom_providers(
    db: &DatabaseConnection,
    org_id: &str,
    providers: &[AiCustomProvider],
) -> Result<Vec<AiCustomProvider>, DbErr> {
    let txn = db.begin().await?;
    let org = organization::Entity::find_by_id(org_id.to_owned())
        .lock_exclusive()
        .one(&txn)
        .await?
        .ok_or_else(|| DbErr::RecordNotFound(format!("organization {org_id} not found")))?;

    let mut metadata: serde_json::Map<String, serde_json::Value> = match org.metadata.as_deref() {
        None | Some("") => serde_json::Map::new(),
        Some(raw) => match serde_json::from_str::<serde_json::Value>(raw) {
            Ok(serde_json::Value::Object(map)) => map,
            Ok(_) | Err(_) => {
                return Err(DbErr::Json(format!(
                    "organization {org_id} metadata is not a JSON object; refusing to overwrite it"
                )));
            }
        },
    };
    metadata.insert(
        AI_PROVIDERS_METADATA_KEY.to_owned(),
        serde_json::to_value(providers).map_err(|e| DbErr::Json(e.to_string()))?,
    );
    let metadata_json = serde_json::to_string(&metadata).map_err(|e| DbErr::Json(e.to_string()))?;

    let mut active: organization::ActiveModel = org.into();
    active.metadata = Set(Some(metadata_json));
    active.update(&txn).await?;
    txn.commit().await?;
    Ok(providers.to_vec())
}

/// Parse the provider list out of an `organization.metadata` JSON string.
fn ai_custom_providers_from_metadata(metadata: Option<&str>) -> Vec<AiCustomProvider> {
    let Some(raw) = metadata else { return Vec::new() };
    let Ok(serde_json::Value::Object(map)) = serde_json::from_str::<serde_json::Value>(raw) else {
        return Vec::new();
    };
    serde_json::from_value(
        map.get(AI_PROVIDERS_METADATA_KEY).cloned().unwrap_or(serde_json::Value::Null),
    )
    .unwrap_or_default()
}

// ===========================================================================
// Tag
// ===========================================================================

#[instrument(skip(db), fields(tag_name = %name))]
pub async fn create_tag(
    db: &DatabaseConnection,
    name: String,
    color: Option<String>,
    organization_id: String,
) -> Result<tag::Model, DbErr> {
    let model = tag::ActiveModel {
        tag_id: Set(generate_id()),
        name: Set(name),
        color: Set(color),
        created_at: Set(now_rfc3339()),
        organization_id: Set(organization_id),
    };
    model.insert(db).await
}

#[instrument(skip(db), fields(tag_id = %id))]
pub async fn find_tag_by_id(
    db: &DatabaseConnection,
    id: &str,
) -> Result<Option<tag::Model>, DbErr> {
    tag::Entity::find_by_id(id).one(db).await
}

#[instrument(skip(db), fields(org_id = %org_id))]
pub async fn find_tags_by_organization(
    db: &DatabaseConnection,
    org_id: &str,
) -> Result<Vec<tag::Model>, DbErr> {
    tag::Entity::find().filter(tag::Column::OrganizationId.eq(org_id)).all(db).await
}

/// List all tags (unfiltered).
#[instrument(skip(db))]
pub async fn find_all_tags(db: &DatabaseConnection) -> Result<Vec<tag::Model>, DbErr> {
    tag::Entity::find().all(db).await
}

#[instrument(skip(db), fields(tag_id = %id))]
pub async fn delete_tag(db: &DatabaseConnection, id: &str) -> Result<DeleteResult, DbErr> {
    tag::Entity::delete_by_id(id).exec(db).await
}

// ===========================================================================
// Project Tag (join table)
// ===========================================================================

#[instrument(skip(db), fields(project_id = %project_id, tag_id = %tag_id))]
pub async fn assign_tag_to_project(
    db: &DatabaseConnection,
    project_id: String,
    tag_id: String,
) -> Result<project_tag::Model, DbErr> {
    let model = project_tag::ActiveModel {
        id: Set(generate_id()),
        project_id: Set(project_id),
        tag_id: Set(tag_id),
    };
    model.insert(db).await
}

#[instrument(skip(db), fields(project_id = %project_id, tag_id = %tag_id))]
pub async fn unassign_tag_from_project(
    db: &DatabaseConnection,
    project_id: &str,
    tag_id: &str,
) -> Result<DeleteResult, DbErr> {
    project_tag::Entity::delete_many()
        .filter(project_tag::Column::ProjectId.eq(project_id))
        .filter(project_tag::Column::TagId.eq(tag_id))
        .exec(db)
        .await
}

#[instrument(skip(db), fields(project_id = %project_id))]
pub async fn find_tags_by_project(
    db: &DatabaseConnection,
    project_id: &str,
) -> Result<Vec<tag::Model>, DbErr> {
    project_tag::Entity::find()
        .filter(project_tag::Column::ProjectId.eq(project_id))
        .find_also_related(tag::Entity)
        .all(db)
        .await
        .map(|pairs| pairs.into_iter().filter_map(|(_, tag_opt)| tag_opt).collect())
}

#[instrument(skip(db), fields(tag_id = %tag_id))]
pub async fn find_projects_by_tag(
    db: &DatabaseConnection,
    tag_id: &str,
) -> Result<Vec<project_tag::Model>, DbErr> {
    project_tag::Entity::find().filter(project_tag::Column::TagId.eq(tag_id)).all(db).await
}

// ===========================================================================
// Notification channel entities
// ===========================================================================

// ---- Slack ----

#[instrument(skip_all)]
pub async fn create_slack(
    db: &DatabaseConnection,
    webhook_url: String,
    channel: Option<String>,
) -> Result<slack::Model, DbErr> {
    let model = slack::ActiveModel {
        slack_id: Set(generate_id()),
        webhook_url: Set(webhook_url),
        channel: Set(channel),
    };
    model.insert(db).await
}

#[instrument(skip_all, fields(slack_id = %id))]
pub async fn update_slack(
    db: &DatabaseConnection,
    id: String,
    webhook_url: String,
    channel: Option<String>,
) -> Result<slack::Model, DbErr> {
    let existing = slack::Entity::find_by_id(&id)
        .one(db)
        .await?
        .ok_or_else(|| DbErr::RecordNotFound(format!("slack {id} not found")))?;
    let mut active: slack::ActiveModel = existing.into();
    active.webhook_url = Set(webhook_url);
    active.channel = Set(channel);
    active.update(db).await
}

// ---- Telegram ----

#[instrument(skip_all)]
pub async fn create_telegram(
    db: &DatabaseConnection,
    bot_token: String,
    chat_id: String,
    message_thread_id: Option<String>,
    event_thread_ids: Option<serde_json::Value>,
) -> Result<telegram::Model, DbErr> {
    let model = telegram::ActiveModel {
        telegram_id: Set(generate_id()),
        bot_token: Set(bot_token),
        chat_id: Set(chat_id),
        message_thread_id: Set(message_thread_id),
        event_thread_ids: Set(event_thread_ids),
    };
    model.insert(db).await
}

#[instrument(skip_all, fields(telegram_id = %id))]
pub async fn update_telegram(
    db: &DatabaseConnection,
    id: String,
    bot_token: String,
    chat_id: String,
    message_thread_id: Option<String>,
    event_thread_ids: sea_orm::ActiveValue<Option<serde_json::Value>>,
) -> Result<telegram::Model, DbErr> {
    let existing = telegram::Entity::find_by_id(&id)
        .one(db)
        .await?
        .ok_or_else(|| DbErr::RecordNotFound(format!("telegram {id} not found")))?;
    let mut active: telegram::ActiveModel = existing.into();
    active.bot_token = Set(bot_token);
    active.chat_id = Set(chat_id);
    active.message_thread_id = Set(message_thread_id);
    active.event_thread_ids = event_thread_ids;
    active.update(db).await
}

// ---- Discord ----

#[instrument(skip_all)]
pub async fn create_discord(
    db: &DatabaseConnection,
    webhook_url: String,
    decoration: Option<bool>,
) -> Result<discord::Model, DbErr> {
    let model = discord::ActiveModel {
        discord_id: Set(generate_id()),
        webhook_url: Set(webhook_url),
        decoration: Set(decoration),
    };
    model.insert(db).await
}

#[instrument(skip_all, fields(discord_id = %id))]
pub async fn update_discord(
    db: &DatabaseConnection,
    id: String,
    webhook_url: String,
    decoration: Option<bool>,
) -> Result<discord::Model, DbErr> {
    let existing = discord::Entity::find_by_id(&id)
        .one(db)
        .await?
        .ok_or_else(|| DbErr::RecordNotFound(format!("discord {id} not found")))?;
    let mut active: discord::ActiveModel = existing.into();
    active.webhook_url = Set(webhook_url);
    active.decoration = Set(decoration);
    active.update(db).await
}

// ---- Email (SMTP) ----

#[instrument(skip_all)]
pub async fn create_email(
    db: &DatabaseConnection,
    smtp_server: String,
    smtp_port: i32,
    username: String,
    password: String,
    from_address: String,
    to_addresses: serde_json::Value,
) -> Result<email_notification::Model, DbErr> {
    let model = email_notification::ActiveModel {
        email_id: Set(generate_id()),
        smtp_server: Set(smtp_server),
        smtp_port: Set(smtp_port),
        username: Set(username),
        password: Set(password),
        from_address: Set(from_address),
        to_addresses: Set(to_addresses),
    };
    model.insert(db).await
}

#[instrument(skip_all, fields(email_id = %id))]
pub async fn update_email(
    db: &DatabaseConnection,
    id: String,
    smtp_server: String,
    smtp_port: i32,
    username: String,
    password: String,
    from_address: String,
    to_addresses: serde_json::Value,
) -> Result<email_notification::Model, DbErr> {
    let existing = email_notification::Entity::find_by_id(&id)
        .one(db)
        .await?
        .ok_or_else(|| DbErr::RecordNotFound(format!("email {id} not found")))?;
    let mut active: email_notification::ActiveModel = existing.into();
    active.smtp_server = Set(smtp_server);
    active.smtp_port = Set(smtp_port);
    active.username = Set(username);
    active.password = Set(password);
    active.from_address = Set(from_address);
    active.to_addresses = Set(to_addresses);
    active.update(db).await
}

// ---- Resend ----

#[instrument(skip_all)]
pub async fn create_resend(
    db: &DatabaseConnection,
    api_key: String,
    from_address: String,
    to_addresses: serde_json::Value,
) -> Result<resend::Model, DbErr> {
    let model = resend::ActiveModel {
        resend_id: Set(generate_id()),
        api_key: Set(api_key),
        from_address: Set(from_address),
        to_addresses: Set(to_addresses),
    };
    model.insert(db).await
}

#[instrument(skip_all, fields(resend_id = %id))]
pub async fn update_resend(
    db: &DatabaseConnection,
    id: String,
    api_key: String,
    from_address: String,
    to_addresses: serde_json::Value,
) -> Result<resend::Model, DbErr> {
    let existing = resend::Entity::find_by_id(&id)
        .one(db)
        .await?
        .ok_or_else(|| DbErr::RecordNotFound(format!("resend {id} not found")))?;
    let mut active: resend::ActiveModel = existing.into();
    active.api_key = Set(api_key);
    active.from_address = Set(from_address);
    active.to_addresses = Set(to_addresses);
    active.update(db).await
}

// ---- Gotify ----

#[instrument(skip_all)]
pub async fn create_gotify(
    db: &DatabaseConnection,
    server_url: String,
    app_token: String,
    priority: i32,
    decoration: Option<bool>,
) -> Result<gotify::Model, DbErr> {
    let model = gotify::ActiveModel {
        gotify_id: Set(generate_id()),
        server_url: Set(server_url),
        app_token: Set(app_token),
        priority: Set(priority),
        decoration: Set(decoration),
    };
    model.insert(db).await
}

#[instrument(skip_all, fields(gotify_id = %id))]
pub async fn update_gotify(
    db: &DatabaseConnection,
    id: String,
    server_url: String,
    app_token: String,
    priority: i32,
    decoration: Option<bool>,
) -> Result<gotify::Model, DbErr> {
    let existing = gotify::Entity::find_by_id(&id)
        .one(db)
        .await?
        .ok_or_else(|| DbErr::RecordNotFound(format!("gotify {id} not found")))?;
    let mut active: gotify::ActiveModel = existing.into();
    active.server_url = Set(server_url);
    active.app_token = Set(app_token);
    active.priority = Set(priority);
    active.decoration = Set(decoration);
    active.update(db).await
}

// ---- Ntfy ----

#[instrument(skip_all)]
pub async fn create_ntfy(
    db: &DatabaseConnection,
    server_url: String,
    topic: String,
    access_token: Option<String>,
    priority: i32,
) -> Result<ntfy::Model, DbErr> {
    let model = ntfy::ActiveModel {
        ntfy_id: Set(generate_id()),
        server_url: Set(server_url),
        topic: Set(topic),
        access_token: Set(access_token),
        priority: Set(priority),
    };
    model.insert(db).await
}

#[instrument(skip_all, fields(ntfy_id = %id))]
pub async fn update_ntfy(
    db: &DatabaseConnection,
    id: String,
    server_url: String,
    topic: String,
    access_token: Option<String>,
    priority: i32,
) -> Result<ntfy::Model, DbErr> {
    let existing = ntfy::Entity::find_by_id(&id)
        .one(db)
        .await?
        .ok_or_else(|| DbErr::RecordNotFound(format!("ntfy {id} not found")))?;
    let mut active: ntfy::ActiveModel = existing.into();
    active.server_url = Set(server_url);
    active.topic = Set(topic);
    active.access_token = Set(access_token);
    active.priority = Set(priority);
    active.update(db).await
}

// ---- Mattermost ----

#[instrument(skip_all)]
pub async fn create_mattermost(
    db: &DatabaseConnection,
    webhook_url: String,
    channel: Option<String>,
    username: Option<String>,
) -> Result<mattermost::Model, DbErr> {
    let model = mattermost::ActiveModel {
        mattermost_id: Set(generate_id()),
        webhook_url: Set(webhook_url),
        channel: Set(channel),
        username: Set(username),
    };
    model.insert(db).await
}

#[instrument(skip_all, fields(mattermost_id = %id))]
pub async fn update_mattermost(
    db: &DatabaseConnection,
    id: String,
    webhook_url: String,
    channel: Option<String>,
    username: Option<String>,
) -> Result<mattermost::Model, DbErr> {
    let existing = mattermost::Entity::find_by_id(&id)
        .one(db)
        .await?
        .ok_or_else(|| DbErr::RecordNotFound(format!("mattermost {id} not found")))?;
    let mut active: mattermost::ActiveModel = existing.into();
    active.webhook_url = Set(webhook_url);
    active.channel = Set(channel);
    active.username = Set(username);
    active.update(db).await
}

// ---- Custom (webhook) ----

#[instrument(skip_all)]
pub async fn create_custom_notification(
    db: &DatabaseConnection,
    endpoint: String,
    headers: Option<serde_json::Value>,
) -> Result<custom_notification::Model, DbErr> {
    let model = custom_notification::ActiveModel {
        custom_id: Set(generate_id()),
        endpoint: Set(endpoint),
        headers: Set(headers),
    };
    model.insert(db).await
}

#[instrument(skip_all, fields(custom_id = %id))]
pub async fn update_custom_notification(
    db: &DatabaseConnection,
    id: String,
    endpoint: String,
    headers: Option<serde_json::Value>,
) -> Result<custom_notification::Model, DbErr> {
    let existing = custom_notification::Entity::find_by_id(&id)
        .one(db)
        .await?
        .ok_or_else(|| DbErr::RecordNotFound(format!("custom {id} not found")))?;
    let mut active: custom_notification::ActiveModel = existing.into();
    active.endpoint = Set(endpoint);
    active.headers = Set(headers);
    active.update(db).await
}

// ---- Lark ----

#[instrument(skip_all)]
pub async fn create_lark(
    db: &DatabaseConnection,
    webhook_url: String,
) -> Result<lark::Model, DbErr> {
    let model = lark::ActiveModel { lark_id: Set(generate_id()), webhook_url: Set(webhook_url) };
    model.insert(db).await
}

#[instrument(skip_all, fields(lark_id = %id))]
pub async fn update_lark(
    db: &DatabaseConnection,
    id: String,
    webhook_url: String,
) -> Result<lark::Model, DbErr> {
    let existing = lark::Entity::find_by_id(&id)
        .one(db)
        .await?
        .ok_or_else(|| DbErr::RecordNotFound(format!("lark {id} not found")))?;
    let mut active: lark::ActiveModel = existing.into();
    active.webhook_url = Set(webhook_url);
    active.update(db).await
}

// ---- Teams ----

#[instrument(skip_all)]
pub async fn create_teams(
    db: &DatabaseConnection,
    webhook_url: String,
) -> Result<teams::Model, DbErr> {
    let model = teams::ActiveModel { teams_id: Set(generate_id()), webhook_url: Set(webhook_url) };
    model.insert(db).await
}

#[instrument(skip_all, fields(teams_id = %id))]
pub async fn update_teams(
    db: &DatabaseConnection,
    id: String,
    webhook_url: String,
) -> Result<teams::Model, DbErr> {
    let existing = teams::Entity::find_by_id(&id)
        .one(db)
        .await?
        .ok_or_else(|| DbErr::RecordNotFound(format!("teams {id} not found")))?;
    let mut active: teams::ActiveModel = existing.into();
    active.webhook_url = Set(webhook_url);
    active.update(db).await
}

// ---- Pushover ----

#[instrument(skip_all)]
pub async fn create_pushover(
    db: &DatabaseConnection,
    user_key: String,
    api_token: String,
    priority: i32,
    retry: Option<i32>,
    expire: Option<i32>,
) -> Result<pushover::Model, DbErr> {
    let model = pushover::ActiveModel {
        pushover_id: Set(generate_id()),
        user_key: Set(user_key),
        api_token: Set(api_token),
        priority: Set(priority),
        retry: Set(retry),
        expire: Set(expire),
    };
    model.insert(db).await
}

#[instrument(skip_all, fields(pushover_id = %id))]
pub async fn update_pushover(
    db: &DatabaseConnection,
    id: String,
    user_key: String,
    api_token: String,
    priority: i32,
    retry: Option<i32>,
    expire: Option<i32>,
) -> Result<pushover::Model, DbErr> {
    let existing = pushover::Entity::find_by_id(&id)
        .one(db)
        .await?
        .ok_or_else(|| DbErr::RecordNotFound(format!("pushover {id} not found")))?;
    let mut active: pushover::ActiveModel = existing.into();
    active.user_key = Set(user_key);
    active.api_token = Set(api_token);
    active.priority = Set(priority);
    active.retry = Set(retry);
    active.expire = Set(expire);
    active.update(db).await
}

// ---- Notification FK linker ----

/// Link a channel entity FK to a notification record.
#[instrument(skip_all)]
pub async fn link_notification_channel(
    db: &DatabaseConnection,
    notification_id: &str,
    channel_id: &str,
    notification_type: NotificationType,
) -> Result<notification::Model, DbErr> {
    let existing =
        notification::Entity::find_by_id(notification_id).one(db).await?.ok_or_else(|| {
            DbErr::RecordNotFound(format!("notification {notification_id} not found"))
        })?;
    let mut active: notification::ActiveModel = existing.into();
    active.updated_at = Set(now_rfc3339());
    match notification_type {
        NotificationType::Slack => active.slack_id = Set(Some(channel_id.to_string())),
        NotificationType::Telegram => active.telegram_id = Set(Some(channel_id.to_string())),
        NotificationType::Discord => active.discord_id = Set(Some(channel_id.to_string())),
        NotificationType::Email => active.email_id = Set(Some(channel_id.to_string())),
        NotificationType::Resend => active.resend_id = Set(Some(channel_id.to_string())),
        NotificationType::Gotify => active.gotify_id = Set(Some(channel_id.to_string())),
        NotificationType::Ntfy => active.ntfy_id = Set(Some(channel_id.to_string())),
        NotificationType::Mattermost => active.mattermost_id = Set(Some(channel_id.to_string())),
        NotificationType::Custom => active.custom_id = Set(Some(channel_id.to_string())),
        NotificationType::Lark => active.lark_id = Set(Some(channel_id.to_string())),
        NotificationType::Pushover => active.pushover_id = Set(Some(channel_id.to_string())),
        NotificationType::Teams => active.teams_id = Set(Some(channel_id.to_string())),
    }
    active.update(db).await
}

// ===========================================================================
// Resource transfers: clones and server moves (P05.S09)
// ===========================================================================

/// Create the checkpoint row of a transfer.
#[instrument(skip_all)]
pub async fn create_resource_transfer(
    db: &DatabaseConnection,
    transfer: resource_transfer::ActiveModel,
) -> Result<resource_transfer::Model, DbErr> {
    transfer.insert(db).await
}

#[instrument(skip(db), fields(transfer_id = %id))]
pub async fn find_resource_transfer_by_id(
    db: &DatabaseConnection,
    id: &str,
) -> Result<Option<resource_transfer::Model>, DbErr> {
    resource_transfer::Entity::find_by_id(id.to_owned()).one(db).await
}

/// The transfers of one resource, newest first.
pub async fn find_resource_transfers_by_source(
    db: &DatabaseConnection,
    resource_type: &str,
    source_id: &str,
) -> Result<Vec<resource_transfer::Model>, DbErr> {
    resource_transfer::Entity::find()
        .filter(resource_transfer::Column::ResourceType.eq(resource_type))
        .filter(resource_transfer::Column::SourceId.eq(source_id))
        .order_by_desc(resource_transfer::Column::CreatedAt)
        .all(db)
        .await
}

/// Every transfer still queued or running, newest first.
pub async fn find_active_resource_transfers(
    db: &DatabaseConnection,
) -> Result<Vec<resource_transfer::Model>, DbErr> {
    resource_transfer::Entity::find()
        .filter(resource_transfer::Column::Status.is_in(["queued", "running"]))
        .order_by_desc(resource_transfer::Column::CreatedAt)
        .all(db)
        .await
}

/// The one transfer of a resource that is queued or running, if there is one.
pub async fn find_active_resource_transfer_for(
    db: &DatabaseConnection,
    resource_type: &str,
    source_id: &str,
) -> Result<Option<resource_transfer::Model>, DbErr> {
    resource_transfer::Entity::find()
        .filter(resource_transfer::Column::ResourceType.eq(resource_type))
        .filter(resource_transfer::Column::SourceId.eq(source_id))
        .filter(resource_transfer::Column::Status.is_in(["queued", "running"]))
        .one(db)
        .await
}

/// Move a transfer to `phase`, stamping `updated_at`.
#[instrument(skip(db), fields(transfer_id = %id, phase = %phase))]
pub async fn set_resource_transfer_phase(
    db: &DatabaseConnection,
    id: &str,
    phase: &str,
) -> Result<(), DbErr> {
    use sea_orm::sea_query::Expr;
    resource_transfer::Entity::update_many()
        .col_expr(resource_transfer::Column::Phase, Expr::value(phase.to_owned()))
        .col_expr(resource_transfer::Column::UpdatedAt, Expr::current_timestamp().into())
        .filter(resource_transfer::Column::TransferId.eq(id))
        .exec(db)
        .await?;
    Ok(())
}

/// Set a transfer's status and clear its error, stamping `updated_at`.
#[instrument(skip(db), fields(transfer_id = %id, status = %status))]
pub async fn set_resource_transfer_status(
    db: &DatabaseConnection,
    id: &str,
    status: &str,
) -> Result<(), DbErr> {
    use sea_orm::sea_query::Expr;
    resource_transfer::Entity::update_many()
        .col_expr(resource_transfer::Column::Status, Expr::value(status.to_owned()))
        .col_expr(resource_transfer::Column::Error, Expr::cust("NULL"))
        .col_expr(resource_transfer::Column::UpdatedAt, Expr::current_timestamp().into())
        .filter(resource_transfer::Column::TransferId.eq(id))
        .exec(db)
        .await?;
    Ok(())
}

/// Set a transfer's status and the reason it stopped, stamping `updated_at`.
#[instrument(skip(db), fields(transfer_id = %id, status = %status))]
pub async fn fail_resource_transfer(
    db: &DatabaseConnection,
    id: &str,
    status: &str,
    error: &str,
) -> Result<(), DbErr> {
    use sea_orm::sea_query::Expr;
    resource_transfer::Entity::update_many()
        .col_expr(resource_transfer::Column::Status, Expr::value(status.to_owned()))
        .col_expr(resource_transfer::Column::Error, Expr::value(error.to_owned()))
        .col_expr(resource_transfer::Column::UpdatedAt, Expr::current_timestamp().into())
        .filter(resource_transfer::Column::TransferId.eq(id))
        .exec(db)
        .await?;
    Ok(())
}

/// Record what has been copied so far, stamping `updated_at`.
pub async fn set_resource_transfer_copied_volumes(
    db: &DatabaseConnection,
    id: &str,
    copied: &[oxploy_domain::transfer::CopiedVolumeRecord],
) -> Result<(), DbErr> {
    use sea_orm::sea_query::Expr;
    let encoded = serde_json::to_value(copied).map_err(|e| DbErr::Json(e.to_string()))?;
    resource_transfer::Entity::update_many()
        .col_expr(resource_transfer::Column::CopiedVolumes, Expr::value(encoded))
        .col_expr(resource_transfer::Column::UpdatedAt, Expr::current_timestamp().into())
        .filter(resource_transfer::Column::TransferId.eq(id))
        .exec(db)
        .await?;
    Ok(())
}

// ===========================================================================
// Builds as a resource (P05.S13)
// ===========================================================================

/// The build with that id.
#[instrument(skip(db), fields(build_id = %id))]
pub async fn find_build_by_id(
    db: &DatabaseConnection,
    id: &str,
) -> Result<Option<crate::db::entities::build::Model>, DbErr> {
    crate::db::entities::build::Entity::find_by_id(id.to_owned()).one(db).await
}

/// Every build, by name; only those of `environment_id` when it is given.
pub async fn find_builds(
    db: &DatabaseConnection,
    environment_id: Option<&str>,
) -> Result<Vec<crate::db::entities::build::Model>, DbErr> {
    use sea_orm::QueryOrder;

    let mut query = crate::db::entities::build::Entity::find();
    if let Some(environment_id) = environment_id {
        query = query.filter(crate::db::entities::build::Column::EnvironmentId.eq(environment_id));
    }
    query.order_by_asc(crate::db::entities::build::Column::Name).all(db).await
}

/// How many applications follow the build, deploying its newest version.
pub async fn count_build_followers(db: &DatabaseConnection, build_id: &str) -> Result<u64, DbErr> {
    use sea_orm::PaginatorTrait;

    crate::db::entities::application::Entity::find()
        .filter(crate::db::entities::application::Column::BuildId.eq(build_id))
        .count(db)
        .await
}

// ===========================================================================
// Builder (P05.S14, BLD-022)
// ===========================================================================

/// The builder with that id.
#[instrument(skip(db), fields(builder_id = %id))]
pub async fn find_builder_by_id(
    db: &DatabaseConnection,
    id: &str,
) -> Result<Option<crate::db::entities::builder::Model>, DbErr> {
    crate::db::entities::builder::Entity::find_by_id(id.to_owned()).one(db).await
}

/// Every builder, by name.
pub async fn find_builders(
    db: &DatabaseConnection,
) -> Result<Vec<crate::db::entities::builder::Model>, DbErr> {
    use sea_orm::QueryOrder;

    crate::db::entities::builder::Entity::find()
        .order_by_asc(crate::db::entities::builder::Column::Name)
        .all(db)
        .await
}

/// How many cloud instances the builder has that are not terminated.
pub async fn count_live_cloud_instances(
    db: &DatabaseConnection,
    builder_id: &str,
) -> Result<u64, DbErr> {
    use sea_orm::PaginatorTrait;

    crate::db::entities::cloud_builder_instance::Entity::find()
        .filter(crate::db::entities::cloud_builder_instance::Column::BuilderId.eq(builder_id))
        .filter(
            crate::db::entities::cloud_builder_instance::Column::Status
                .ne(crate::db::entities::enums::CloudInstanceStatus::Terminated),
        )
        .count(db)
        .await
}
