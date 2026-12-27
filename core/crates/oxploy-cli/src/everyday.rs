//! The everyday commands of the CLI, each on the client of the OpenAPI document
//! (PLT-024; P16.S07): `oxploy list`, `oxploy deploy`, `oxploy logs`, `oxploy exec` and
//! `oxploy ssh`.
//!
//! Each takes `--json`, and then prints what the panel answered as JSON on stdout, and nothing
//! else there. What a command has to say about trouble goes to stderr.

// A CLI reports on stderr by design; the deny lints otherwise stay enforced.
#![allow(clippy::print_stderr)]

use std::io::{IsTerminal, Read, Write};
use std::time::Duration;

use anyhow::{Context, Result, bail};
use clap::Args;
use futures_util::{SinkExt, StreamExt};
use serde::Serialize;
use serde_json::{Value, json};
use tokio_tungstenite::tungstenite::Message;

use crate::client::generated::operations as ops;
use crate::client::generated::schemas;
use crate::client::{Client, PanelArgs, send};

/// The lines the panel reads of a log when `--tail` says nothing.
const TAIL: u64 = 100;

/// Print `value` as JSON, and nothing else.
fn print_json<T: Serialize>(value: &T) -> Result<()> {
    println!("{}", serde_json::to_string_pretty(value)?);
    Ok(())
}

/// Print `rows` under `head`, each column as wide as its widest cell.
fn table<const N: usize>(head: [&str; N], rows: Vec<Vec<String>>) {
    let mut widths = head.map(|cell| cell.len());
    for row in &rows {
        for (width, cell) in widths.iter_mut().zip(row) {
            *width = (*width).max(cell.len());
        }
    }
    let head: Vec<String> = head.into_iter().map(ToOwned::to_owned).collect();
    for row in std::iter::once(head).chain(rows) {
        let line: Vec<String> =
            row.iter().zip(widths).map(|(cell, width)| format!("{cell:<width$}")).collect();
        println!("{}", line.join("  "));
    }
}

/// Every resource of `kind`, as `GET /resources` lists them.
async fn resources(client: &Client, kind: Option<String>) -> Result<Vec<schemas::ResourceItem>> {
    Ok(client
        .call(
            ops::GetResources,
            (),
            ops::GetResourcesQuery { resource_type: kind, project_id: None, tag: None },
            (),
        )
        .await?)
}

/// The resource `target` names: by its id, or by its name where exactly one carries it.
async fn resource(
    client: &Client,
    target: &str,
    kind: Option<String>,
) -> Result<schemas::ResourceItem> {
    match named(&resources(client, kind).await?, target) {
        Named::One(resource) => Ok(*resource),
        Named::None => {
            bail!("no resource has the id or the name `{target}`: `oxploy list` names them")
        }
        Named::Several { candidates } => bail!(
            "several resources are named `{target}`: pass --type, or its id. {}",
            candidates.join("; ")
        ),
    }
}

/// What `target` names among resources.
enum Named {
    /// Nothing.
    None,
    /// One resource.
    One(Box<schemas::ResourceItem>),
    /// More than one, each said as its kind, its id and its name.
    Several { candidates: Vec<String> },
}

fn named(resources: &[schemas::ResourceItem], target: &str) -> Named {
    if let Some(found) = resources.iter().find(|resource| resource.id == target) {
        return Named::One(Box::new(schemas::ResourceItem::clone(found)));
    }
    let same_name: Vec<&schemas::ResourceItem> =
        resources.iter().filter(|resource| resource.name == target).collect();
    match same_name.as_slice() {
        [] => Named::None,
        [one] => Named::One(Box::new(schemas::ResourceItem::clone(one))),
        many => Named::Several {
            candidates: many
                .iter()
                .map(|resource| {
                    format!("{} {} ({})", resource.resource_type, resource.id, resource.name)
                })
                .collect(),
        },
    }
}

/// The resource `target` names, where it names one. Where it names none, or the list cannot be
/// read, the caller takes `target` for the name of a container, which the panel finds or refuses.
async fn maybe_resource(client: &Client, target: &str) -> Result<Option<schemas::ResourceItem>> {
    Ok(match resources(client, None).await {
        Ok(resources) => match named(&resources, target) {
            Named::One(resource) => Some(*resource),
            Named::None => None,
            Named::Several { candidates } => bail!(
                "several resources are named `{target}`: pass its id. {}",
                candidates.join("; ")
            ),
        },
        Err(_) => None,
    })
}

/// The server `target` names: by its id, or by its name where one carries it. What names no
/// server is passed on as the id, and the panel says it does not know it.
async fn server_id(client: &Client, target: &str) -> Result<String> {
    let page: schemas::PaginatedResponse_ServerResponse = client
        .call(ops::GetServers, (), ops::GetServersQuery { page: Some(1), per_page: Some(200) }, ())
        .await?;
    // The document types the items of the page only as objects: each is read as a server.
    let servers: Vec<schemas::ServerResponse> = serde_json::from_value(Value::Array(page.data))
        .context("the panel answered a page of servers the document does not describe")?;
    if let Some(server) = servers.iter().find(|server| server.id == target) {
        return Ok(server.id.clone());
    }
    let same_name: Vec<&schemas::ServerResponse> =
        servers.iter().filter(|server| server.name == target).collect();
    match same_name.as_slice() {
        [] => Ok(target.to_owned()),
        [one] => Ok(one.id.clone()),
        many => bail!(
            "several servers are named `{target}`: pass its id. {}",
            many.iter().map(|server| format!("({})", server.id)).collect::<Vec<_>>().join("; ")
        ),
    }
}

/// The container of the resource `target` names, or `None` where `target` names none and is
/// the name of a container itself.
async fn container_of(client: &Client, target: &str) -> Result<Option<String>> {
    Ok(match maybe_resource(client, target).await? {
        Some(resource) if resource.resource_type == "compose" => {
            bail!("a compose holds several containers: name the container itself")
        }
        Some(resource) => Some(resolve_container(client, &resource).await),
        None => None,
    })
}

/// The id of a running container in `containers`, as the panel answers them: the Docker
/// `Id` of the first whose state is running.
fn running_container_id(containers: &[Value]) -> Option<String> {
    let pick = |container: &Value| {
        container
            .get("Id")
            .and_then(Value::as_str)
            .or_else(|| container.get("id").and_then(Value::as_str))
            .map(str::to_owned)
    };
    containers
        .iter()
        .find(|container| container.get("State").and_then(Value::as_str) == Some("running"))
        .and_then(pick)
}

/// The container a resource actually runs in, by its id.
///
/// The `container_name` of a resource is its app name, which is the name of its Swarm service
/// (`oxploy-<app_name>`), not of any container: a task container is named
/// `oxploy-<app_name>.1.<task>`. `POST /terminals/execute` and the container terminal stream
/// take a container, so the name alone answers Docker 404 (found by `cli_everyday`). Ask the
/// panel for the containers of the application, then for containers whose names hold the app
/// name, and fall back to the app name itself where neither answers (a container the user
/// named directly).
async fn resolve_container(client: &Client, resource: &schemas::ResourceItem) -> String {
    let by_service = client
        .call(
            ops::GetDockerContainersServiceByAppName,
            ops::GetDockerContainersServiceByAppNameParams {
                app_name: resource.container_name.clone(),
            },
            ops::GetDockerContainersServiceByAppNameQuery { server_id: resource.server_id.clone() },
            (),
        )
        .await;
    if let Ok(containers) = by_service
        && let Some(id) = running_container_id(&containers)
    {
        return id;
    }
    let by_name = client
        .call(
            ops::GetDockerContainersByAppName,
            (),
            ops::GetDockerContainersByAppNameQuery {
                server_id: resource.server_id.clone(),
                app_name: resource.container_name.clone(),
            },
            (),
        )
        .await;
    if let Ok(containers) = by_name
        && let Some(id) = running_container_id(&containers)
    {
        return id;
    }
    resource.container_name.clone()
}

/// `word` as one word for a shell: quoted where it holds anything a shell reads.
fn quoted(word: &str) -> String {
    let plain = !word.is_empty()
        && word.chars().all(|c| c.is_ascii_alphanumeric() || "_@%+=:,./-".contains(c));
    if plain { word.to_owned() } else { format!("'{}'", word.replace('\'', "'\\''")) }
}

// ---------------------------------------------------------------------------
// list
// ---------------------------------------------------------------------------

#[derive(Args, Debug)]
pub struct CreateApiKeyArgs {
    #[command(flatten)]
    panel: PanelArgs,
    #[arg(long)]
    name: String,
    /// `read`, `read:sensitive`, `write`, `deploy` or `root`; repeatable. `read` when none.
    #[arg(long = "scope")]
    scopes: Vec<String>,
    /// Limit the key to this project, by its id; repeatable.
    #[arg(long = "project")]
    projects: Vec<String>,
    /// Limit the key to this service, by its id; repeatable.
    #[arg(long = "service")]
    services: Vec<String>,
    #[arg(long)]
    expires_in_days: Option<i64>,
    #[arg(long)]
    json: bool,
}

#[derive(Args, Debug)]
pub struct ListArgs {
    /// The panel to list, and the key that signs the request.
    #[command(flatten)]
    panel: PanelArgs,
    /// Only this kind: `application`, `compose`, or the slug of a database engine.
    #[arg(long = "type", value_name = "KIND")]
    resource_type: Option<String>,
    /// Only what is in the environments of this project, by its id.
    #[arg(long)]
    project: Option<String>,
    /// Only what is in the environments of the projects carrying this tag.
    #[arg(long)]
    tag: Option<String>,
    /// Print the resources as the panel answers `GET /resources`, and nothing else.
    #[arg(long)]
    json: bool,
}

/// `oxploy list`: the resources the caller may read.
pub async fn create_api_key(args: CreateApiKeyArgs) -> Result<()> {
    let client = Client::signed_in(&args.panel)?;
    let mut body = json!({
        "name": args.name,
        "project_ids": args.projects,
        "service_ids": args.services,
    });
    if !args.scopes.is_empty() {
        body["scopes"] = json!(args.scopes);
    }
    if let Some(days) = args.expires_in_days {
        body["expires_in_days"] = json!(days);
    }
    let answer = client.post("/api/v1/api-keys", &body).await?;
    if args.json {
        return print_json(&answer);
    }
    let key = answer["key"].as_str().context("the panel answered no key")?;
    println!("{key}");
    eprintln!("The key is shown this once.");
    Ok(())
}

pub async fn list(args: ListArgs) -> Result<()> {
    let client = Client::signed_in(&args.panel)?;
    let items: Vec<schemas::ResourceItem> = client
        .call(
            ops::GetResources,
            (),
            ops::GetResourcesQuery {
                resource_type: args.resource_type,
                project_id: args.project,
                tag: args.tag,
            },
            (),
        )
        .await?;
    if args.json {
        return print_json(&items);
    }
    if items.is_empty() {
        println!("No resource.");
        return Ok(());
    }
    let rows = items
        .iter()
        .map(|item| {
            vec![
                item.resource_type.clone(),
                item.name.clone(),
                item.status.clone(),
                format!("{}/{}", item.project_name, item.environment_name),
                item.id.clone(),
            ]
        })
        .collect();
    table(["TYPE", "NAME", "STATUS", "PROJECT/ENV", "ID"], rows);
    Ok(())
}

// ---------------------------------------------------------------------------
// deploy
// ---------------------------------------------------------------------------

#[derive(Args, Debug)]
pub struct DeployArgs {
    /// The panel to deploy on, and the key that signs the request.
    #[command(flatten)]
    panel: PanelArgs,
    /// The resource to deploy, by its id or by its name.
    #[arg(required_unless_present = "tag", value_name = "RESOURCE")]
    resource: Option<String>,
    /// Deploy every resource of the projects carrying this tag.
    #[arg(long, conflicts_with = "resource")]
    tag: Option<String>,
    /// The kind the resource is, where its name alone leaves it open.
    #[arg(long = "type", value_name = "KIND")]
    resource_type: Option<String>,
    /// Print what the panel answered `POST /deploy`, and nothing else.
    #[arg(long)]
    json: bool,
}

/// `oxploy deploy`: queue the deploy of a resource, or of every resource of a tag.
pub async fn deploy(args: DeployArgs) -> Result<()> {
    let client = Client::signed_in(&args.panel)?;
    let body = match (&args.resource, &args.tag) {
        (Some(target), _) => {
            let resource = resource(&client, target, args.resource_type.clone()).await?;
            schemas::DeployRequest {
                resource_id: Some(resource.id),
                resource_type: Some(resource.resource_type),
                tag: None,
            }
        }
        (None, Some(tag)) => schemas::DeployRequest {
            resource_id: None,
            resource_type: None,
            tag: Some(tag.clone()),
        },
        (None, None) => bail!("name a resource, or --tag"),
    };
    let answer: schemas::DeployResponse = client.call(ops::PostDeploy, (), (), body).await?;
    if args.json {
        print_json(&answer)?;
    } else {
        for queued in &answer.deployments {
            println!(
                "Queued {} {}: deployment {}",
                queued.resource_type, queued.resource_id, queued.deployment_id
            );
        }
        for skipped in &answer.skipped {
            println!("Skipped {} {}: {}", skipped.resource_type, skipped.name, skipped.reason);
        }
    }
    if answer.deployments.is_empty() {
        eprintln!("Nothing was queued.");
        std::process::exit(1);
    }
    Ok(())
}

// ---------------------------------------------------------------------------
// logs
// ---------------------------------------------------------------------------

#[derive(Args, Debug)]
pub struct LogsArgs {
    /// The panel to read from, and the key that signs the request.
    #[command(flatten)]
    panel: PanelArgs,
    /// The resource to read, by its id or by its name. With `--follow`, the name of a container
    /// no resource names is read too.
    #[arg(value_name = "RESOURCE")]
    resource: String,
    /// The service of a compose: a compose holds several, and one is read.
    #[arg(long)]
    service: Option<String>,
    /// The last lines to read first: 100, or what the panel reads (500) with `--follow`.
    #[arg(long)]
    tail: Option<u64>,
    /// Keep reading as the resource writes.
    #[arg(long)]
    follow: bool,
    /// Print the logs as JSON: the answer of the panel.
    ///
    /// With `--follow`, one `{"log": ...}` a line.
    #[arg(long)]
    json: bool,
}

/// `oxploy logs`: what a resource wrote.
pub async fn logs(args: LogsArgs) -> Result<()> {
    let client = Client::signed_in(&args.panel)?;
    let found = maybe_resource(&client, &args.resource).await?;
    if args.follow {
        return follow(&client, &args, found).await;
    }
    let Some(resource) = found else {
        bail!("`{}` names no resource: a container alone is read with --follow", args.resource);
    };
    let id = resource.id.as_str();
    let tail = Some(i64::try_from(args.tail.unwrap_or(TAIL)).unwrap_or(i64::MAX));
    // One route per kind, as the document has them; each answers `{ "logs": ... }`.
    let answer: Value = match resource.resource_type.as_str() {
        "application" => serde_json::to_value(
            client
                .call(
                    ops::GetApplicationsByIdLogs,
                    ops::GetApplicationsByIdLogsParams { id: id.to_owned() },
                    ops::GetApplicationsByIdLogsQuery {
                        tail,
                        since: None,
                        until: None,
                        search: None,
                    },
                    (),
                )
                .await?,
        )?,
        "compose" => serde_json::to_value(
            client
                .call(
                    ops::GetComposeByIdLogs,
                    ops::GetComposeByIdLogsParams { id: id.to_owned() },
                    ops::GetComposeByIdLogsQuery {
                        service: args.service.clone(),
                        tail,
                        since: None,
                        until: None,
                    },
                    (),
                )
                .await?,
        )?,
        "postgres" => {
            client
                .call(
                    ops::GetPostgresByIdLogs,
                    ops::GetPostgresByIdLogsParams { id: id.to_owned() },
                    ops::GetPostgresByIdLogsQuery { tail, since: None, until: None, search: None },
                    (),
                )
                .await?
        }
        "mysql" => {
            client
                .call(
                    ops::GetMysqlByIdLogs,
                    ops::GetMysqlByIdLogsParams { id: id.to_owned() },
                    ops::GetMysqlByIdLogsQuery { tail, since: None, until: None, search: None },
                    (),
                )
                .await?
        }
        "mariadb" => {
            client
                .call(
                    ops::GetMariadbByIdLogs,
                    ops::GetMariadbByIdLogsParams { id: id.to_owned() },
                    ops::GetMariadbByIdLogsQuery { tail, since: None, until: None, search: None },
                    (),
                )
                .await?
        }
        "mongo" => {
            client
                .call(
                    ops::GetMongoByIdLogs,
                    ops::GetMongoByIdLogsParams { id: id.to_owned() },
                    ops::GetMongoByIdLogsQuery { tail, since: None, until: None, search: None },
                    (),
                )
                .await?
        }
        "redis" => {
            client
                .call(
                    ops::GetRedisByIdLogs,
                    ops::GetRedisByIdLogsParams { id: id.to_owned() },
                    ops::GetRedisByIdLogsQuery { tail, since: None, until: None, search: None },
                    (),
                )
                .await?
        }
        "libsql" => {
            client
                .call(
                    ops::GetLibsqlByIdLogs,
                    ops::GetLibsqlByIdLogsParams { id: id.to_owned() },
                    ops::GetLibsqlByIdLogsQuery { tail, since: None, until: None, search: None },
                    (),
                )
                .await?
        }
        "keydb" => {
            client
                .call(
                    ops::GetKeydbByIdLogs,
                    ops::GetKeydbByIdLogsParams { id: id.to_owned() },
                    ops::GetKeydbByIdLogsQuery { tail, since: None, until: None, search: None },
                    (),
                )
                .await?
        }
        "dragonfly" => {
            client
                .call(
                    ops::GetDragonflyByIdLogs,
                    ops::GetDragonflyByIdLogsParams { id: id.to_owned() },
                    ops::GetDragonflyByIdLogsQuery { tail, since: None, until: None, search: None },
                    (),
                )
                .await?
        }
        "clickhouse" => {
            client
                .call(
                    ops::GetClickhouseByIdLogs,
                    ops::GetClickhouseByIdLogsParams { id: id.to_owned() },
                    ops::GetClickhouseByIdLogsQuery {
                        tail,
                        since: None,
                        until: None,
                        search: None,
                    },
                    (),
                )
                .await?
        }
        "sqlite" => {
            client
                .call(
                    ops::GetSqliteByIdLogs,
                    ops::GetSqliteByIdLogsParams { id: id.to_owned() },
                    ops::GetSqliteByIdLogsQuery { tail, since: None, until: None, search: None },
                    (),
                )
                .await?
        }
        "valkey" => {
            client
                .call(
                    ops::GetValkeyByIdLogs,
                    ops::GetValkeyByIdLogsParams { id: id.to_owned() },
                    ops::GetValkeyByIdLogsQuery { tail, since: None, until: None, search: None },
                    (),
                )
                .await?
        }
        "postgis" => {
            client
                .call(
                    ops::GetPostgisByIdLogs,
                    ops::GetPostgisByIdLogsParams { id: id.to_owned() },
                    ops::GetPostgisByIdLogsQuery { tail, since: None, until: None, search: None },
                    (),
                )
                .await?
        }
        "timescaledb" => {
            client
                .call(
                    ops::GetTimescaledbByIdLogs,
                    ops::GetTimescaledbByIdLogsParams { id: id.to_owned() },
                    ops::GetTimescaledbByIdLogsQuery {
                        tail,
                        since: None,
                        until: None,
                        search: None,
                    },
                    (),
                )
                .await?
        }
        "rustfs" => {
            client
                .call(
                    ops::GetRustfsByIdLogs,
                    ops::GetRustfsByIdLogsParams { id: id.to_owned() },
                    ops::GetRustfsByIdLogsQuery { tail, since: None, until: None, search: None },
                    (),
                )
                .await?
        }
        other => bail!("the panel names a kind this CLI does not know: `{other}`"),
    };
    if args.json {
        return print_json(&answer);
    }
    let logs = answer.get("logs").and_then(Value::as_str).unwrap_or_default();
    print!("{logs}");
    Ok(())
}

/// Keep reading what the target writes, over the stream of the panel.
async fn follow(
    client: &Client,
    args: &LogsArgs,
    found: Option<schemas::ResourceItem>,
) -> Result<()> {
    let tail = args.tail.map(|tail| i64::try_from(tail).unwrap_or(i64::MAX));
    let mut socket = match found {
        Some(resource) if resource.resource_type == "compose" => {
            let Some(service) = args.service.clone() else {
                bail!("a compose holds several services: name one with --service");
            };
            client
                .open(
                    ops::GetWsComposeServiceLogsById,
                    ops::GetWsComposeServiceLogsByIdParams { id: resource.id },
                    ops::GetWsComposeServiceLogsByIdQuery { service, tail, ..Default::default() },
                )
                .await?
        }
        Some(resource) => {
            client
                .open(
                    ops::GetWsDockerContainerLogsById,
                    ops::GetWsDockerContainerLogsByIdParams {
                        id: resolve_container(client, &resource).await,
                    },
                    ops::GetWsDockerContainerLogsByIdQuery { tail, ..Default::default() },
                )
                .await?
        }
        None => {
            client
                .open(
                    ops::GetWsDockerContainerLogsById,
                    ops::GetWsDockerContainerLogsByIdParams { id: args.resource.clone() },
                    ops::GetWsDockerContainerLogsByIdQuery { tail, ..Default::default() },
                )
                .await?
        }
    };
    let mut first = true;
    let reason = loop {
        match socket.next().await {
            Some(Ok(Message::Text(text))) => {
                // The panel says what went wrong as one JSON object, before any log.
                if first
                    && serde_json::from_str::<Value>(text.as_str())
                        .is_ok_and(|said| said.get("error").is_some())
                {
                    bail!("the panel: {text}");
                }
                // The lock is taken and let go in the arm: nothing is held across the await.
                let mut stdout = std::io::stdout().lock();
                if args.json {
                    writeln!(stdout, "{}", json!({ "log": text.as_str() }))?;
                } else {
                    write!(stdout, "{text}")?;
                }
                stdout.flush()?;
            }
            Some(Ok(Message::Binary(bytes))) => {
                let mut stdout = std::io::stdout().lock();
                stdout.write_all(&bytes)?;
                stdout.flush()?;
            }
            Some(Ok(Message::Close(_))) | None => break "the panel closed the stream".to_owned(),
            Some(Ok(_)) => {}
            Some(Err(error)) => break error.to_string(),
        }
        first = false;
    };
    if args.json {
        print_json(&json!({ "reason": reason }))?;
    }
    Ok(())
}

// ---------------------------------------------------------------------------
// exec
// ---------------------------------------------------------------------------

#[derive(Args, Debug)]
pub struct ExecArgs {
    /// The panel to run it through, and the key that signs the request.
    #[command(flatten)]
    panel: PanelArgs,
    /// The resource to run it in, by its id or by its name, or the name of a container.
    #[arg(value_name = "RESOURCE")]
    resource: String,
    /// The command, after `--`: each word one argument of it, read by /bin/sh.
    #[arg(last = true, required = true, value_name = "COMMAND")]
    command: Vec<String>,
    /// Run it on this server, in a shell there, by its id or its name, and in no container.
    #[arg(long = "on-server", value_name = "SERVER")]
    on_server: Option<String>,
    /// How long to wait for it: 30 seconds by default, 300 at most.
    #[arg(long)]
    timeout: Option<u64>,
    /// Print what the panel answered `POST /terminals/execute`, and nothing else.
    #[arg(long)]
    json: bool,
}

/// `oxploy exec`: run one command in the container of a resource, or on a server.
pub async fn exec(args: ExecArgs) -> Result<()> {
    let client = Client::signed_in(&args.panel)?;
    let (server_id, container_id) = match &args.on_server {
        Some(name) => (Some(server_id(&client, name).await?), None),
        None => (None, container_of(&client, &args.resource).await?),
    };
    let timeout = args.timeout.unwrap_or(30);
    let command = args.command.iter().map(|word| quoted(word)).collect::<Vec<_>>().join(" ");
    let answer: schemas::ExecuteResponse = client
        .waiting(Duration::from_secs(timeout.saturating_add(30)))
        .call(
            ops::PostTerminalsExecute,
            (),
            (),
            schemas::ExecuteRequest {
                server_id,
                container_id,
                command,
                timeout_secs: i64::try_from(timeout).ok(),
            },
        )
        .await?;
    if args.json {
        print_json(&answer)?;
    } else {
        let mut stdout = std::io::stdout().lock();
        stdout.write_all(answer.stdout.as_bytes())?;
        stdout.flush()?;
        let mut stderr = std::io::stderr().lock();
        stderr.write_all(answer.stderr.as_bytes())?;
        if answer.timed_out {
            eprintln!("The command did not end within {timeout} seconds and was stopped.");
        }
        if answer.truncated {
            eprintln!("More was written than is shown: each stream is cut at 64 KiB.");
        }
    }
    let ended = i32::try_from(answer.exit_code.unwrap_or(1)).unwrap_or(1);
    let code = if answer.timed_out { 124 } else { ended };
    std::process::exit(code);
}

// ---------------------------------------------------------------------------
// ssh
// ---------------------------------------------------------------------------

#[derive(Args, Debug)]
pub struct SshArgs {
    /// The panel to open the shell through, and the key that signs the request.
    #[command(flatten)]
    panel: PanelArgs,
    /// Where to open the shell: a resource, by its id or by its name, whose container it opens
    /// in; or the name of a container.
    #[arg(required_unless_present = "on_server", value_name = "TARGET")]
    target: Option<String>,
    /// Open the shell on this server instead, in a shell there and in no container.
    ///
    /// The server is named by its id or its name.
    #[arg(long = "on-server", value_name = "SERVER", conflicts_with = "target")]
    on_server: Option<String>,
    /// Print why the shell ended as one JSON object, after what the shell wrote.
    #[arg(long)]
    json: bool,
}

/// The terminal behind stdin in raw mode, put back as it was when this is dropped.
#[cfg(unix)]
struct Raw(Option<rustix::termios::Termios>);

#[cfg(unix)]
impl Raw {
    /// Put the terminal in raw mode, where stdin is one.
    fn enter() -> Result<Self> {
        if !std::io::stdin().is_terminal() {
            return Ok(Self(None));
        }
        let original = rustix::termios::tcgetattr(std::io::stdin())
            .context("could not read the mode of the terminal")?;
        let mut raw = original.clone();
        raw.make_raw();
        rustix::termios::tcsetattr(std::io::stdin(), rustix::termios::OptionalActions::Now, &raw)
            .context("could not put the terminal in raw mode")?;
        Ok(Self(Some(original)))
    }
}

#[cfg(unix)]
impl Drop for Raw {
    fn drop(&mut self) {
        if let Some(original) = &self.0 {
            let _ = rustix::termios::tcsetattr(
                std::io::stdin(),
                rustix::termios::OptionalActions::Drain,
                original,
            );
        }
    }
}

/// The size of the terminal behind stdin, where there is one: its columns and its rows.
#[cfg(unix)]
fn terminal_size(interactive: bool) -> (i64, i64) {
    if !interactive {
        return (80, 24);
    }
    rustix::termios::tcgetwinsize(std::io::stdin())
        .map_or((80, 24), |size| (i64::from(size.ws_col), i64::from(size.ws_row)))
}

/// The size of the terminal behind stdin: none to read on another system.
#[cfg(not(unix))]
fn terminal_size(interactive: bool) -> (i64, i64) {
    let _ = interactive;
    (80, 24)
}

/// `oxploy ssh`: an interactive shell in the container of a resource, or on a server.
pub async fn ssh(args: SshArgs) -> Result<()> {
    let client = Client::signed_in(&args.panel)?;
    let interactive = std::io::stdin().is_terminal();
    #[cfg(unix)]
    let raw = Raw::enter()?;
    let (cols, rows) = terminal_size(interactive);
    let socket = if let Some(name) = &args.on_server {
        let id = server_id(&client, name).await?;
        client
            .open(
                ops::GetWsTerminal,
                (),
                ops::GetWsTerminalQuery {
                    server_id: id,
                    container_id: None,
                    cols: Some(cols),
                    rows: Some(rows),
                },
            )
            .await?
    } else {
        let target = args.target.as_deref().unwrap_or_default();
        let container = container_of(&client, target).await?.unwrap_or_else(|| target.to_owned());
        let mut socket = client
            .open(
                ops::GetWsDockerContainerTerminalById,
                ops::GetWsDockerContainerTerminalByIdParams { id: container },
                ops::GetWsDockerContainerTerminalByIdQuery::default(),
            )
            .await?;
        // The size still goes as the `resize` of a terminal and not in the query, which the
        // document declares since P16.S12: what this command sends did not change with it.
        let resize = json!({ "type": "resize", "cols": cols, "rows": rows }).to_string();
        send(&mut socket, Message::text(resize)).await?;
        socket
    };
    let (mut input, mut output) = socket.split();
    let (typed, mut typed_in) = tokio::sync::mpsc::channel::<Vec<u8>>(16);
    std::thread::spawn(move || {
        let mut stdin = std::io::stdin().lock();
        let mut buffer = [0u8; 4096];
        loop {
            match stdin.read(&mut buffer) {
                Ok(0) | Err(_) => break,
                Ok(read) => {
                    let typed_ok = typed.blocking_send(buffer[..read].to_vec()).is_ok();
                    if !typed_ok {
                        break;
                    }
                }
            }
        }
    });
    let mut stdin_open = true;
    // Why the shell ended, and whether the panel refused it.
    let (reason, refused) = loop {
        tokio::select! {
            message = output.next() => {
                match message {
                    Some(Ok(Message::Binary(bytes))) => {
                        // The lock is taken and let go in the arm: nothing is held across the await.
                        let mut stdout = std::io::stdout().lock();
                        stdout.write_all(&bytes)?;
                        stdout.flush()?;
                    }
                    Some(Ok(Message::Text(text))) => eprintln!("the panel: {text}"),
                    Some(Ok(Message::Close(frame))) => {
                        // 4001: the sign-in ended or was revoked. 4003: the server refused the terminal.
                        let refused = frame
                            .as_ref()
                            .is_some_and(|frame| matches!(u16::from(frame.code), 4001 | 4003));
                        let reason = frame.map_or_else(
                            || "the panel closed the shell".to_owned(),
                            |frame| format!("the panel closed the shell: {} ({})", frame.reason, frame.code),
                        );
                        break (reason, refused);
                    }
                    Some(Ok(_)) => {}
                    Some(Err(error)) => {
                        break (format!("the stream ended: {error}"), false);
                    }
                    None => {
                        break ("the panel closed the shell".to_owned(), false);
                    }
                }
            }
            typed = typed_in.recv(), if stdin_open => {
                if let Some(bytes) = typed {
                    if let Err(error) = input.send(Message::binary(bytes)).await {
                        break (format!("the shell could not be reached: {error}"), false);
                    }
                } else {
                    // Nothing more is typed: the shell is told, and what it still writes is read.
                    stdin_open = false;
                    let _ = input.send(Message::Close(None)).await;
                }
            }
        }
    };
    #[cfg(unix)]
    drop(raw);
    if args.json {
        let target = args.on_server.as_deref().or(args.target.as_deref()).unwrap_or_default();
        print_json(&json!({ "target": target, "reason": reason, "refused": refused }))?;
    } else {
        eprintln!("{reason}.");
    }
    if refused {
        std::process::exit(1);
    }
    Ok(())
}
