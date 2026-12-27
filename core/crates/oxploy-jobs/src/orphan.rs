use oxploy_domain::types::RuntimeTarget;
use oxploy_infra::db::services::core::{find_application_by_id, find_compose_by_id};
use oxploy_infra::server::ServerContext;
use sea_orm::DatabaseConnection;
use tracing::warn;

use crate::preview_data::remove_data_dir;
use crate::proxy_routes;

pub async fn clean_up_deleted_application(
    db: &DatabaseConnection,
    application_id: &str,
    server_id: Option<&str>,
    app_name: &str,
    data_dir: &str,
) {
    if !matches!(find_application_by_id(db, application_id).await, Ok(None)) {
        return;
    }
    warn!(application_id, app_name, "the application was deleted while its deploy ran");
    let Ok(server) = ServerContext::resolve(db, server_id).await else {
        warn!(app_name, "the server cannot be reached to remove a deleted application");
        return;
    };
    match server.runtime_target() {
        RuntimeTarget::Swarm => {
            let service = oxploy_infra::docker::swarm_service_name(app_name);
            if let Err(error) = server.docker().remove_service(&service).await {
                warn!(service, %error, "no service of a deleted application was removed");
            }
        }
        RuntimeTarget::Standalone => {
            let label = format!("com.oxploy.app-name={app_name}");
            match server.docker().list_containers_by_label(&label).await {
                Ok(containers) => {
                    for id in containers.into_iter().filter_map(|c| c.id) {
                        if let Err(error) = server.docker().remove_container(&id, true).await {
                            warn!(%error, "failed to remove a container of a deleted application");
                        }
                    }
                }
                Err(error) => {
                    warn!(%error, "failed to list the containers of a deleted application");
                }
            }
        }
    }
    let proxy_type = proxy_routes::proxy_type_for_server(db, server.server_id()).await;
    proxy_routes::remove_routes(&server, proxy_type, app_name, data_dir).await;
    if let Err(error) =
        remove_data_dir(&server, data_dir, &format!("applications/{app_name}")).await
    {
        warn!(%error, "failed to remove the files of a deleted application");
    }
    server.close().await;
}

pub async fn clean_up_deleted_compose(
    db: &DatabaseConnection,
    compose_id: &str,
    server_id: Option<&str>,
    app_name: &str,
    is_stack: bool,
    data_dir: &str,
) {
    if !matches!(find_compose_by_id(db, compose_id).await, Ok(None)) {
        return;
    }
    warn!(compose_id, app_name, "the compose was deleted while its deploy ran");
    let Ok(server) = ServerContext::resolve(db, server_id).await else {
        warn!(app_name, "the server cannot be reached to remove a deleted compose");
        return;
    };
    server.docker().disconnect_proxy_containers_from_network(app_name).await;
    let args: Vec<String> = if is_stack {
        ["stack", "rm", app_name].map(str::to_owned).to_vec()
    } else {
        ["compose", "-p", app_name, "down"].map(str::to_owned).to_vec()
    };
    if let Err(error) = crate::deploy::run_docker_args(&server, &args, None, "").await {
        warn!(%error, "failed to take down the stack of a deleted compose");
    }
    let relative = format!("{}/{app_name}", oxploy_domain::constants::COMPOSE_PATH);
    if let Err(error) = remove_data_dir(&server, data_dir, &relative).await {
        warn!(%error, "failed to remove the files of a deleted compose");
    }
    if !server.is_local() {
        let local = std::path::Path::new(data_dir).join(&relative);
        if let Err(error) = tokio::fs::remove_dir_all(local).await
            && error.kind() != std::io::ErrorKind::NotFound
        {
            warn!(%error, "failed to remove the local files of a deleted compose");
        }
    }
    server.close().await;
}
