//! Infrastructure CRUD services: registry, ssh_key, destination, backup,
//! certificate, domain, git_provider, notification.
//!
//! Each function wraps a SeaORM active-model operation with tracing spans.

#![allow(clippy::missing_errors_doc, missing_docs, clippy::doc_markdown, clippy::too_many_arguments, clippy::wildcard_imports)]

use sea_orm::*;
use tracing::instrument;

use crate::db::entities::enums::{
    BackupType, CertificateType, DatabaseType, GitProviderType, NotificationType,
    RegistryType,
};
use crate::db::entities::{
    backup, certificate, destination, domain, git_provider, notification, registry, ssh_key,
};

fn generate_id() -> String {
    ulid::Ulid::new().to_string()
}

fn now_rfc3339() -> String {
    chrono::Utc::now().to_rfc3339()
}

// ===========================================================================
// Registry
// ===========================================================================

#[instrument(skip(db), fields(registry_name = %name))]
pub async fn create_registry(
    db: &DatabaseConnection,
    name: String,
    username: String,
    password: String,
    registry_url: String,
    registry_type: RegistryType,
    organization_id: String,
) -> Result<registry::Model, DbErr> {
    let model = registry::ActiveModel {
        registry_id: Set(generate_id()),
        registry_name: Set(name),
        image_prefix: Set(None),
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
    registry::Entity::find()
        .filter(registry::Column::OrganizationId.eq(org_id))
        .all(db)
        .await
}

// ===========================================================================
// SSH Key
// ===========================================================================

#[instrument(skip(db), fields(key_name = %name))]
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

#[instrument(skip(db), fields(ssh_key_id = %id))]
pub async fn find_ssh_key_by_id(
    db: &DatabaseConnection,
    id: &str,
) -> Result<Option<ssh_key::Model>, DbErr> {
    ssh_key::Entity::find_by_id(id).one(db).await
}

#[instrument(skip(db), fields(org_id = %org_id))]
pub async fn find_ssh_keys_by_organization(
    db: &DatabaseConnection,
    org_id: &str,
) -> Result<Vec<ssh_key::Model>, DbErr> {
    ssh_key::Entity::find()
        .filter(ssh_key::Column::OrganizationId.eq(org_id))
        .all(db)
        .await
}

#[instrument(skip(db), fields(ssh_key_id = %id))]
pub async fn delete_ssh_key(
    db: &DatabaseConnection,
    id: &str,
) -> Result<DeleteResult, DbErr> {
    ssh_key::Entity::delete_by_id(id).exec(db).await
}

// ===========================================================================
// Destination (S3 backup target)
// ===========================================================================

#[instrument(skip(db), fields(dest_name = %name))]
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
    destination::Entity::find()
        .filter(destination::Column::OrganizationId.eq(org_id))
        .all(db)
        .await
}

#[instrument(skip(db), fields(destination_id = %id))]
pub async fn delete_destination(
    db: &DatabaseConnection,
    id: &str,
) -> Result<DeleteResult, DbErr> {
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
        user_id: Set(None),
        metadata: Set(None),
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
pub async fn find_all_backups(
    db: &DatabaseConnection,
) -> Result<Vec<backup::Model>, DbErr> {
    backup::Entity::find().all(db).await
}

#[instrument(skip(db), fields(dest_id = %dest_id))]
pub async fn find_backups_by_destination(
    db: &DatabaseConnection,
    dest_id: &str,
) -> Result<Vec<backup::Model>, DbErr> {
    backup::Entity::find()
        .filter(backup::Column::DestinationId.eq(dest_id))
        .all(db)
        .await
}

#[instrument(skip(db), fields(backup_id = %id))]
pub async fn delete_backup(
    db: &DatabaseConnection,
    id: &str,
) -> Result<DeleteResult, DbErr> {
    backup::Entity::delete_by_id(id).exec(db).await
}

// ===========================================================================
// Certificate
// ===========================================================================

#[instrument(skip(db), fields(cert_name = %name))]
pub async fn create_certificate(
    db: &DatabaseConnection,
    name: String,
    certificate_data: String,
    private_key: String,
    certificate_path: String,
    organization_id: String,
) -> Result<certificate::Model, DbErr> {
    let model = certificate::ActiveModel {
        certificate_id: Set(generate_id()),
        name: Set(name),
        certificate_data: Set(certificate_data),
        private_key: Set(private_key),
        certificate_path: Set(certificate_path),
        auto_renew: Set(None),
        organization_id: Set(organization_id),
        server_id: Set(None),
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
    certificate::Entity::find()
        .filter(certificate::Column::OrganizationId.eq(org_id))
        .all(db)
        .await
}

#[instrument(skip(db), fields(cert_id = %id))]
pub async fn delete_certificate(
    db: &DatabaseConnection,
    id: &str,
) -> Result<DeleteResult, DbErr> {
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
    domain::Entity::find()
        .filter(domain::Column::ApplicationId.eq(app_id))
        .all(db)
        .await
}

#[instrument(skip(db), fields(domain_id = %id))]
pub async fn delete_domain(
    db: &DatabaseConnection,
    id: &str,
) -> Result<DeleteResult, DbErr> {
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

#[instrument(skip(db), fields(provider_id = %id))]
pub async fn delete_git_provider(
    db: &DatabaseConnection,
    id: &str,
) -> Result<DeleteResult, DbErr> {
    git_provider::Entity::delete_by_id(id).exec(db).await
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
        app_deploy: Set(false),
        app_build_error: Set(false),
        database_backup: Set(false),
        volume_backup: Set(false),
        dokploy_restart: Set(false),
        dokploy_backup: Set(false),
        docker_cleanup: Set(false),
        server_threshold: Set(false),
        notification_type: Set(notification_type),
        created_at: Set(now_rfc3339()),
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
pub async fn delete_notification(
    db: &DatabaseConnection,
    id: &str,
) -> Result<DeleteResult, DbErr> {
    notification::Entity::delete_by_id(id).exec(db).await
}
