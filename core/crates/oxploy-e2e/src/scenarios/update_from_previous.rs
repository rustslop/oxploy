//! P18.S07: the published upgrade path (REL-009).
//!
//! Brings the panel up as a container of the previous release image
//! (`OXPLOY_E2E_PREVIOUS_IMAGE`, default the v0.1.2 image), seeds data
//! through its API, then runs `oxploy update --image
//! OXPLOY_E2E_UPDATED_IMAGE` (default v0.1.3) inside it — the same swap
//! the Settings page starts — and checks the panel answers again on the
//! new image with the seeded data intact. Runs on the host daemon, not
//! the harness's Docker-in-Docker: the swap recreates the panel
//! container through the socket it is mounted, which only the host
//! daemon can give it. Best run through a `workflow_dispatch` of the CI
//! e2e job, where the images are pulled from the registry.

use futures_util::future::BoxFuture;
use std::time::Duration;

use crate::Failure;
use crate::env::Env;

const POSTGRES_IMAGE: &str = "postgres:16-alpine";
const SECRET: &str = "update-scenario-secret-0123456789abcdef0123456789ab";
const DATA_KEY: &str = "update-scenario-data-key-0123456789abcdef0123456789";
const PG_PASSWORD: &str = "update-scenario-pg-pass";

fn image_from(var: &str, fallback: &str) -> String {
    std::env::var(var).unwrap_or_else(|_| fallback.to_string())
}

async fn panel_health(port: u16) -> bool {
    let client = reqwest::Client::builder().timeout(Duration::from_secs(5)).build();
    let Ok(client) = client else { return false };
    client
        .get(format!("http://127.0.0.1:{port}/api/v1/health"))
        .send()
        .await
        .is_ok_and(|response| response.status().is_success())
}

async fn wait_health(env: &mut Env, port: u16, label: &str) {
    let ok = env.wait_for(60, Duration::from_secs(5), || panel_health(port)).await;
    env.is(label, ok, || format!("the panel did not answer healthy on port {port}"));
}

/// The panel container's published 3000 port, by name, when it is listed.
async fn panel_published_port(docker: &bollard::Docker, name: &str) -> Option<u16> {
    let listed = docker
        .list_containers(Some(
            bollard::query_parameters::ListContainersOptionsBuilder::default().all(true).build(),
        ))
        .await
        .ok()?;
    let found = listed.iter().find(|one| {
        one.names
            .as_ref()
            .is_some_and(|names| names.iter().any(|n| n.trim_start_matches('/') == name))
    })?;
    let id = found.id.clone()?;
    let settings = crate::docker::network_settings(docker, &id).await.ok()?;
    crate::docker::published_port(&settings, 3000).map(|addr| addr.port())
}

/// The scenario: previous image up with seeded data, update in place, healthy again on the new image.
pub fn run(env: &mut Env) -> BoxFuture<'_, Result<(), Failure>> {
    Box::pin(async move {
        let previous = image_from("OXPLOY_E2E_PREVIOUS_IMAGE", "ghcr.io/hmziqagent/oxploy:v0.1.2");
        let updated = image_from("OXPLOY_E2E_UPDATED_IMAGE", "ghcr.io/hmziqagent/oxploy:v0.1.3");
        let run_id = env.run_id().to_owned();
        let docker = env.host_docker()?.clone();
        let network = format!("oxploy-e2e-{run_id}-upd");
        let volume = format!("oxploy-e2e-{run_id}-upd-data");
        let pg_name = format!("oxploy-e2e-{run_id}-upd-pg");
        let panel_role = "upd-panel";

        env.section("Previous release, with data");
        crate::docker::create_network(&docker, &network, &run_id).await?;
        let volume_created = docker
            .create_volume(bollard::models::VolumeCreateRequest {
                name: Some(volume.clone()),
                ..Default::default()
            })
            .await;
        env.is("the data volume is made", volume_created.is_ok(), || {
            format!("volume create answered {volume_created:?}")
        });
        let postgres = crate::docker::start(
            &docker,
            &crate::docker::Spec {
                run_id: run_id.clone(),
                role: "upd-pg",
                image: POSTGRES_IMAGE,
                env: vec![
                    "POSTGRES_USER=oxploy".to_string(),
                    format!("POSTGRES_PASSWORD={PG_PASSWORD}"),
                    "POSTGRES_DB=oxploy".to_string(),
                ],
                cmd: Vec::new(),
                privileged: false,
                binds: Vec::new(),
                ports: Vec::new(),
                network: Some(&network),
                static_ip: None,
                fixed_ports: false,
            },
        )
        .await?;
        let pg_ready = env
            .wait_for(30, Duration::from_secs(2), || async {
                crate::docker::exec(&docker, &postgres.name, &[], &["pg_isready", "-U", "oxploy"])
                    .await
                    .is_ok_and(|r| r.succeeded())
            })
            .await;
        env.is("Postgres answers", pg_ready, || "pg_isready never succeeded".to_string());

        let database_url = format!("postgres://oxploy:{PG_PASSWORD}@{pg_name}:5432/oxploy");
        let panel = crate::docker::start(
            &docker,
            &crate::docker::Spec {
                run_id: run_id.clone(),
                role: panel_role,
                image: &previous,
                env: vec![
                    format!("DATABASE_URL={database_url}"),
                    format!("OXPLOY_SECRET={SECRET}"),
                    format!("OXPLOY_DATA_KEY={DATA_KEY}"),
                    "OXPLOY_DATA_DIR=/data".to_string(),
                ],
                cmd: vec!["--no-setup".to_string()],
                privileged: false,
                binds: vec![
                    "/var/run/docker.sock:/var/run/docker.sock".to_string(),
                    format!("{volume}:/data"),
                ],
                ports: vec![3000],
                network: Some(&network),
                static_ip: None,
                fixed_ports: false,
            },
        )
        .await?;
        env.is("previous panel container started", !panel.ports.is_empty(), || {
            "the panel published no port".to_string()
        });
        let port = panel.ports[&3000].port();
        wait_health(env, port, "previous panel is healthy").await;

        let admin = crate::docker::exec(
            &docker,
            &panel.name,
            &[format!("DATABASE_URL={database_url}")],
            &[
                "oxploy",
                "setup-admin",
                "--email",
                "upd@example.com",
                "--password",
                "Update-Scenario-Passw0rd!",
                "--database-url",
                &database_url,
            ],
        )
        .await?;
        env.is("first administrator exists", admin.succeeded(), || {
            format!("setup-admin answered {}: {}", admin.exit_code.unwrap_or(-1), admin.output())
        });

        let base = format!("http://127.0.0.1:{port}/api/v1");
        let http = reqwest::Client::builder()
            .timeout(Duration::from_secs(30))
            .build()
            .map_err(|error| Failure::new(format!("building the http client: {error}")))?;
        let login = http
            .post(format!("{base}/auth/login"))
            .json(&serde_json::json!({"email": "upd@example.com", "password": "Update-Scenario-Passw0rd!"}))
            .send()
            .await
            .map_err(|error| Failure::new(format!("login request: {error}")))?;
        let cookie = login
            .headers()
            .get("set-cookie")
            .and_then(|value| value.to_str().ok())
            .unwrap_or("")
            .split(';')
            .next()
            .unwrap_or("")
            .to_string();
        env.is("signed in to the previous panel", !cookie.is_empty(), || {
            format!("login answered {}", login.status())
        });
        let project = http
            .post(format!("{base}/projects"))
            .header("cookie", &cookie)
            .json(&serde_json::json!({"name": "update-marker"}))
            .send()
            .await
            .map_err(|error| Failure::new(format!("project create request: {error}")))?
            .error_for_status()
            .map_err(|error| Failure::new(format!("project create: {error}")))?
            .json::<serde_json::Value>()
            .await
            .map_err(|error| Failure::new(format!("project create answer: {error}")))?;
        let marker_id = project["id"].as_str().unwrap_or("").to_string();
        env.is("marker project seeded", !marker_id.is_empty(), || {
            format!("project create answered {project}")
        });
        let before = docker
            .inspect_container(
                &panel.name,
                None::<bollard::query_parameters::InspectContainerOptions>,
            )
            .await
            .map_err(|error| Failure::new(format!("inspecting the panel container: {error}")))?;
        let before_image = before.image.clone().unwrap_or_default();

        env.section("Update to the next image");
        // The updater runs in its own container of the new image, as the
        // panel's update endpoint starts it: an exec inside the panel
        // would be killed (137) when the swap stops that container.
        let update_box = crate::docker::start_with_entrypoint(
            &docker,
            &crate::docker::Spec {
                run_id: run_id.clone(),
                role: "upd-updater",
                image: &updated,
                env: vec![
                    format!("DATABASE_URL={database_url}"),
                    format!("OXPLOY_SECRET={SECRET}"),
                    format!("OXPLOY_DATA_KEY={DATA_KEY}"),
                    "OXPLOY_DATA_DIR=/data".to_string(),
                ],
                cmd: vec![
                    "update".to_string(),
                    "--container".to_string(),
                    panel.name.clone(),
                    "--image".to_string(),
                    updated.clone(),
                    "--data-dir".to_string(),
                    "/data".to_string(),
                ],
                privileged: false,
                binds: vec![
                    "/var/run/docker.sock:/var/run/docker.sock".to_string(),
                    format!("{volume}:/data"),
                ],
                ports: Vec::new(),
                network: Some(&network),
                static_ip: None,
                fixed_ports: false,
            },
            &["/usr/local/bin/oxploy"],
        )
        .await?;
        let update_done = env
            .wait_for(120, Duration::from_secs(5), || async {
                match docker
                    .inspect_container(
                        &update_box.name,
                        None::<bollard::query_parameters::InspectContainerOptions>,
                    )
                    .await
                {
                    Ok(state) => state.state.and_then(|s| s.running) == Some(false),
                    Err(_) => false,
                }
            })
            .await;
        let updater_log =
            crate::docker::logs(&docker, &update_box.name, 40).await.unwrap_or_default();
        let updater_state = docker
            .inspect_container(
                &update_box.name,
                None::<bollard::query_parameters::InspectContainerOptions>,
            )
            .await;
        let updater_code = updater_state
            .as_ref()
            .ok()
            .and_then(|state| state.state.as_ref().and_then(|s| s.exit_code));
        env.is("the update finished done", update_done && updater_code == Some(0), || {
            format!(
                "updater exit {updater_code:?}, log tail: {}",
                updater_log.lines().rev().take(12).collect::<Vec<_>>().join(" | ")
            )
        });
        let _ = docker
            .remove_container(
                &update_box.name,
                Some(
                    bollard::query_parameters::RemoveContainerOptionsBuilder::default()
                        .force(true)
                        .build(),
                ),
            )
            .await;

        // The swap recreates the container; its published port may move.
        let mut new_port = port;
        for _ in 0..30 {
            if let Some(found_port) = panel_published_port(&docker, &panel.name).await {
                new_port = found_port;
            }
            if panel_health(new_port).await {
                break;
            }
            tokio::time::sleep(Duration::from_secs(5)).await;
        }
        wait_health(env, new_port, "updated panel is healthy").await;
        let after = docker
            .inspect_container(
                &panel.name,
                None::<bollard::query_parameters::InspectContainerOptions>,
            )
            .await
            .map_err(|error| Failure::new(format!("inspecting the panel container: {error}")))?;
        let after_image = after.image.clone().unwrap_or_default();
        env.is(
            "the panel container runs the new image",
            after_image != before_image && !after_image.is_empty(),
            || format!("image before {before_image}, after {after_image}"),
        );

        let base = format!("http://127.0.0.1:{new_port}/api/v1");
        let projects = http
            .get(format!("{base}/projects"))
            .header("cookie", &cookie)
            .send()
            .await
            .map_err(|error| Failure::new(format!("projects request: {error}")))?
            .error_for_status()
            .map_err(|error| Failure::new(format!("projects: {error}")))?
            .json::<serde_json::Value>()
            .await
            .map_err(|error| Failure::new(format!("projects answer: {error}")))?;
        let text = projects.to_string();
        env.is("the seeded project survived the update", text.contains("update-marker"), || {
            format!("projects after update: {text}")
        });

        // Best-effort clean-up on the host daemon.
        let _ = docker
            .stop_container(&panel.name, None::<bollard::query_parameters::StopContainerOptions>)
            .await;
        let _ = docker
            .remove_container(
                &panel.name,
                Some(
                    bollard::query_parameters::RemoveContainerOptionsBuilder::default()
                        .force(true)
                        .build(),
                ),
            )
            .await;
        let _ = docker
            .stop_container(&postgres.name, None::<bollard::query_parameters::StopContainerOptions>)
            .await;
        let _ = docker
            .remove_container(
                &postgres.name,
                Some(
                    bollard::query_parameters::RemoveContainerOptionsBuilder::default()
                        .force(true)
                        .build(),
                ),
            )
            .await;
        let _ = docker.remove_network(&network).await;
        let _ = docker
            .remove_volume(&volume, None::<bollard::query_parameters::RemoveVolumeOptions>)
            .await;
        Ok(())
    })
}
