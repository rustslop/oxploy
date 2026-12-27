//! The data a preview keeps apart from production.

use std::collections::HashMap;
use std::time::Duration;

use bollard::models::MountVolumeOptions;
use oxploy_infra::db::entities::application;
use oxploy_infra::git::contain::inside_repo;
use oxploy_infra::process::ProcessExecutor;
use oxploy_infra::server::ServerContext;

const PREVIEW_VOLUME_LABEL: &str = "com.oxploy.preview";
const VOLUME_REMOVAL_TRIES: usize = 10;

#[must_use]
/// The volume a preview uses in place of `volume`.
pub fn preview_volume_name(volume: &str, preview_app_name: &str) -> String {
    format!("{volume}-{preview_app_name}")
}

pub(crate) fn preview_volume_options(preview_app_name: &str) -> MountVolumeOptions {
    MountVolumeOptions {
        labels: Some(HashMap::from([(
            PREVIEW_VOLUME_LABEL.to_owned(),
            preview_app_name.to_owned(),
        )])),
        ..Default::default()
    }
}

pub(crate) fn without_host_ports(app: &application::Model) -> application::Model {
    let mut app = app.clone();
    app.endpoint_spec_swarm = None;
    if app.network_swarm.as_ref().is_some_and(|networks| {
        oxploy_domain::swarm::parse_network_swarm(networks)
            .is_ok_and(|networks| networks.iter().any(|n| n.target.as_deref() == Some("host")))
    }) {
        app.network_swarm = None;
    }
    app
}

/// Remove the directory `relative` below `data_dir` on the server of `server`.
///
/// # Errors
///
/// The reason the directory is still there.
pub async fn remove_data_dir(
    server: &ServerContext,
    data_dir: &str,
    relative: &str,
) -> Result<(), String> {
    let relative = inside_repo("", relative).map_err(|e| e.to_string())?;
    if relative.split('/').count() < 2 {
        return Err(format!("refusing to remove {relative} from the data directory"));
    }
    let path = std::path::Path::new(data_dir).join(relative);
    if server.is_local() {
        return match tokio::fs::remove_dir_all(&path).await {
            Ok(()) => Ok(()),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
            Err(e) => Err(format!("failed to remove {}: {e}", path.display())),
        };
    }
    let quoted = crate::deploy::shell_quote(&path.to_string_lossy());
    let output = server
        .executor()
        .exec(&format!("rm -rf -- {quoted}"))
        .await
        .map_err(|e| format!("failed to remove {}: {e}", path.display()))?;
    if output.success() {
        Ok(())
    } else {
        Err(format!("failed to remove {}: {}", path.display(), output.stderr.trim()))
    }
}

/// Remove the volumes and mounted files a preview had of its own.
///
/// # Errors
///
/// The reason something of them is still there.
pub async fn remove_preview_data(
    server: &ServerContext,
    data_dir: &str,
    preview_app_name: &str,
) -> Result<(), String> {
    let docker = server.docker();
    let volumes = docker
        .list_volumes_by_label(PREVIEW_VOLUME_LABEL, preview_app_name)
        .await
        .map_err(|e| format!("failed to list the volumes of the preview: {e}"))?;
    for volume in volumes {
        for attempt in 1..=VOLUME_REMOVAL_TRIES {
            match docker.remove_volume(&volume).await {
                Ok(()) => break,
                Err(e) if attempt == VOLUME_REMOVAL_TRIES => {
                    return Err(format!("failed to remove the preview volume {volume}: {e}"));
                }
                Err(_) => tokio::time::sleep(Duration::from_secs(1)).await,
            }
        }
    }
    remove_data_dir(server, data_dir, &format!("applications/{preview_app_name}")).await
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_preview_volume_is_named_and_labelled_for_its_preview() {
        assert_eq!(preview_volume_name("data", "pr-1-web"), "data-pr-1-web");
        let labels = preview_volume_options("pr-1-web").labels.unwrap_or_default();
        assert_eq!(labels.get(PREVIEW_VOLUME_LABEL).map(String::as_str), Some("pr-1-web"));
    }
}
