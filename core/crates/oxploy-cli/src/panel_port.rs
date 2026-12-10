//! `oxploy panel-port`: publish, or stop publishing, one host port of a
//! container by making the container again as it is (PRX-013).
//!
//! The panel starts this as a one-off container next to its own, because a
//! process cannot make again the container it runs in: the daemon stops that
//! container first. The previous container is kept aside until the new one
//! runs, and gets its name back when the new one does not come up.

use std::time::Duration;

use bollard::models::PortBinding;
use clap::Args;
use oxploy_infra::docker::DockerClient;
use oxploy_infra::docker::recreate::{SwapOutcome, SwapTiming, recreate_body, swap_container};
use tracing::info;

/// How long the new container has to keep running before it counts as up.
const SETTLE: Duration = Duration::from_secs(5);

/// How long the new container gets to be up.
const DEADLINE: Duration = Duration::from_secs(90);

/// Arguments of `oxploy panel-port`.
#[derive(Args, Debug)]
pub struct PanelPortArgs {
    /// The container to change.
    #[arg(long)]
    pub container: String,
    /// The host port to publish the container port on.
    #[arg(long, conflicts_with = "close")]
    pub port: Option<u16>,
    /// Stop publishing the container port.
    #[arg(long)]
    pub close: bool,
    /// The port the container listens on.
    #[arg(long, default_value_t = 3000)]
    pub container_port: u16,
    /// Seconds to wait before starting, so that the server that started this can answer first.
    #[arg(long, default_value_t = 2)]
    pub delay_secs: u64,
}

/// Change the published port of `args.container`.
///
/// # Errors
///
/// When the container cannot be read or made again, or when the new container
/// did not come up and the previous one was put back.
pub async fn run(args: PanelPortArgs) -> anyhow::Result<()> {
    if args.close == args.port.is_some() {
        anyhow::bail!("give one of --port <port> or --close");
    }
    tokio::time::sleep(Duration::from_secs(args.delay_secs)).await;
    let docker = DockerClient::connect_defaults()?;
    let inspect = docker.inspect_container(&args.container).await?;
    let name = inspect.name.as_deref().unwrap_or_default().trim_start_matches('/').to_owned();
    // The image by its ID: the new container runs what this one runs, whatever its tag points at now.
    let image = inspect
        .image
        .clone()
        .or_else(|| inspect.config.as_ref().and_then(|config| config.image.clone()))
        .ok_or_else(|| anyhow::anyhow!("the daemon said nothing about the image of {name}"))?;

    let key = format!("{}/tcp", args.container_port);
    let mut bindings = inspect
        .host_config
        .as_ref()
        .and_then(|host| host.port_bindings.clone())
        .unwrap_or_default();
    bindings.remove(&key);
    if let Some(port) = args.port {
        bindings.insert(
            key,
            Some(vec![PortBinding {
                host_ip: Some("0.0.0.0".to_owned()),
                host_port: Some(port.to_string()),
            }]),
        );
    }
    let body = recreate_body(&inspect, &image, Some(&bindings))?;
    let spare = format!("{name}-previous-{}", args.container.get(..12).unwrap_or(&args.container));
    let before = published_on(&inspect, args.container_port);
    info!(container = %name, before = %before, after = ?args.port, "making the container again with other ports");
    let timing = SwapTiming { settle: SETTLE, deadline: DEADLINE };
    match swap_container(&docker, &inspect, &name, &spare, body, timing, || async { true }).await? {
        SwapOutcome::Done => {
            info!(container = %name, "the container runs again with its new ports");
        }
        SwapOutcome::Reverted { reason } => anyhow::bail!(
            "the container made again did not come up ({reason}); the previous one runs again"
        ),
    }
    Ok(())
}

/// What a container publishes `container_port` on, for the log.
fn published_on(
    inspect: &bollard::models::ContainerInspectResponse,
    container_port: u16,
) -> String {
    inspect
        .host_config
        .as_ref()
        .and_then(|host| host.port_bindings.as_ref())
        .and_then(|bindings| bindings.get(&format!("{container_port}/tcp")))
        .and_then(|binding| binding.as_ref())
        .and_then(|binding| binding.first())
        .and_then(|binding| binding.host_port.as_deref())
        .unwrap_or("nothing")
        .to_owned()
}
