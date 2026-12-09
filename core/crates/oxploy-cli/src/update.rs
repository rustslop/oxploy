//! `oxploy update`: update the panel from a container of its own (P16.S04).
//!
//! The panel starts this command in a detached container made from its own
//! image once an administrator asks for an update ([`UpdateArgs`] says what
//! it is told). It goes on when the panel's container is replaced, and puts
//! the previous one back when the new one does not answer its health check.

use clap::Args;
use oxploy_infra::docker::DockerClient;
use oxploy_infra::update::{Outcome, UpdatePlan, run_update};

/// Arguments of `oxploy update`.
#[derive(Args, Debug)]
pub struct UpdateArgs {
    /// The container of the panel, by its id.
    #[arg(long)]
    pub container: String,
    /// The image to update to.
    #[arg(long)]
    pub image: String,
    /// Do not dump the database first, and so put nothing back when the update fails.
    #[arg(long)]
    pub no_backup: bool,
    /// The panel's data dir, when this container shares it with the panel.
    #[arg(long, default_value_t)]
    pub data_dir: String,
    /// The panel started this on its own.
    #[arg(long)]
    pub automatic: bool,
}

/// Update the panel's container to `args.image`.
///
/// # Errors
///
/// When the daemon cannot be asked. An update that did not end well is not
/// an error here: the status it prints says how it ended, and the exit code
/// is `1`.
pub async fn run(args: UpdateArgs) -> anyhow::Result<()> {
    let docker = DockerClient::connect_defaults()?;
    let status = Box::pin(run_update(
        &docker,
        UpdatePlan {
            panel: args.container,
            image: args.image,
            backup: !args.no_backup,
            data_dir: args.data_dir,
            automatic: args.automatic,
        },
    ))
    .await;
    println!("{}", serde_json::to_string_pretty(&status)?);
    std::process::exit(i32::from(status.outcome != Some(Outcome::Done)));
}
