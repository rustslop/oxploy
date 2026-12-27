use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::OnceLock;

use bollard::models::{ContainerSummary, ContainerSummaryStateEnum};
use sea_orm::{ConnectionTrait, Database, DatabaseBackend, DatabaseConnection, Statement};
use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};

use super::{InstanceBackupError, refused, starts_like_a_dump};
use crate::docker::{DockerClient, ExecChunk};
use crate::private_fs;
use crate::update::{DatabaseUrl, database_container, parse_database_url};

const CLIENTS: &str = "/usr/lib/postgresql";

const POSTGRES_PORT: u16 = 5432;

fn client_for(root: &Path, server: u32) -> Option<PathBuf> {
    std::fs::read_dir(root)
        .ok()?
        .filter_map(|entry| {
            let entry = entry.ok()?;
            let major: u32 = entry.file_name().to_str()?.parse().ok()?;
            let bin = entry.path().join("bin");
            (major >= server && bin.join("pg_dump").is_file()).then_some((major, bin))
        })
        .min_by_key(|(major, _)| *major)
        .map(|(_, bin)| bin)
}

static PANEL_DATABASE_URL: OnceLock<String> = OnceLock::new();

/// Tell which database the panel runs on.
pub fn set_panel_database_url(url: &str) {
    let _ = PANEL_DATABASE_URL.set(url.to_owned());
}

#[derive(Debug, Clone)]
enum Tool {
    Local(Option<PathBuf>),
    Container { docker: DockerClient, id: String },
}

/// A database and the way to run the PostgreSQL tools on it.
#[derive(Clone)]
pub struct PanelDatabase {
    url: String,
    parsed: DatabaseUrl,
    tool: Tool,
    searched: Option<String>,
}

impl std::fmt::Debug for PanelDatabase {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("PanelDatabase")
            .field("host", &self.parsed.host)
            .field("name", &self.parsed.name)
            .finish_non_exhaustive()
    }
}

fn database_error(e: impl std::fmt::Display) -> InstanceBackupError {
    InstanceBackupError::Database(e.to_string())
}

fn with_database(url: &str, name: &str) -> Option<String> {
    let (scheme, rest) = url.split_once("://")?;
    let (credentials, address) = rest.rsplit_once('@')?;
    let authority = address.split(['/', '?']).next()?;
    let query = address.find('?').map_or("", |at| &address[at..]);
    Some(format!("{scheme}://{credentials}@{authority}/{name}{query}"))
}

fn quoted(identifier: &str) -> String {
    format!("\"{}\"", identifier.replace('"', "\"\""))
}

fn derived_name(base: &str, suffix: &str) -> String {
    let room = 63_usize.saturating_sub(suffix.len());
    let mut end = base.len().min(room);
    while !base.is_char_boundary(end) {
        end -= 1;
    }
    format!("{}{suffix}", &base[..end])
}

async fn own_container_database(
    docker: &DockerClient,
    parsed: &DatabaseUrl,
) -> Result<String, String> {
    let own = std::env::var("HOSTNAME").map_err(|_| "HOSTNAME is not set".to_owned())?;
    let panel = docker.inspect_container(&own).await.map_err(|e| e.to_string())?;
    let container =
        database_container(docker, &panel, &parsed.host).await.map_err(|e| e.to_string())?;
    container.id.ok_or_else(|| "the daemon named no container".to_owned())
}

fn is_this_machine(host: &str) -> bool {
    matches!(host, "localhost" | "127.0.0.1" | "::1" | "[::1]")
}

fn daemon_is_of_this_machine() -> bool {
    std::env::var("DOCKER_HOST").map_or(true, |host| host.is_empty() || host.starts_with("unix://"))
}

fn publishes_postgres_on(container: &ContainerSummary, port: u16) -> bool {
    container.state == Some(ContainerSummaryStateEnum::RUNNING)
        && container.ports.iter().flatten().any(|published| {
            published.private_port == POSTGRES_PORT && published.public_port == Some(port)
        })
}

async fn published_database(docker: &DockerClient, port: u16) -> Result<String, String> {
    let containers = docker.list_containers().await.map_err(|e| e.to_string())?;
    let mut ids = containers
        .into_iter()
        .filter(|container| publishes_postgres_on(container, port))
        .filter_map(|container| container.id);
    match (ids.next(), ids.next()) {
        (Some(id), None) => Ok(id),
        (None, _) => Err(format!("no running container publishes PostgreSQL on port {port}")),
        (Some(_), Some(_)) => {
            Err(format!("more than one running container publishes PostgreSQL on port {port}"))
        }
    }
}

async fn containerized_database(parsed: &DatabaseUrl) -> Result<(DockerClient, String), String> {
    let docker = DockerClient::connect_defaults().map_err(|e| e.to_string())?;
    let id = match own_container_database(&docker, parsed).await {
        Ok(id) => id,
        Err(reason) if is_this_machine(&parsed.host) && daemon_is_of_this_machine() => {
            published_database(&docker, parsed.port)
                .await
                .map_err(|published| format!("{reason}; {published}"))?
        }
        Err(reason) => return Err(reason),
    };
    Ok((docker, id))
}

impl PanelDatabase {
    /// Find the tools for the database of `url`.
    pub async fn detect(url: &str, bin_dir: Option<PathBuf>) -> Result<Self, InstanceBackupError> {
        let parsed = parse_database_url(url)
            .ok_or_else(|| refused("DATABASE_URL is not a PostgreSQL URL"))?;
        let bin_dir = bin_dir.or_else(|| std::env::var_os("OXPLOY_PG_BIN_DIR").map(PathBuf::from));
        let (tool, searched) = match bin_dir {
            Some(dir) => (Tool::Local(Some(dir)), None),
            None => match containerized_database(&parsed).await {
                Ok((docker, id)) => (Tool::Container { docker, id }, None),
                Err(reason) => (Tool::Local(None), Some(reason)),
            },
        };
        Ok(Self { url: url.to_owned(), parsed, tool, searched })
    }

    /// The database of the running panel.
    pub async fn of_the_panel() -> Result<Self, InstanceBackupError> {
        let url = PANEL_DATABASE_URL
            .get()
            .cloned()
            .or_else(|| std::env::var("DATABASE_URL").ok())
            .ok_or_else(|| refused("DATABASE_URL is not set, so the database cannot be dumped"))?;
        Self::detect(&url, None).await
    }

    /// The name of the database.
    #[must_use]
    pub fn name(&self) -> &str {
        &self.parsed.name
    }

    fn command(&self, bin_dir: Option<&Path>, program: &str) -> tokio::process::Command {
        let path = bin_dir.map_or_else(|| PathBuf::from(program), |dir| dir.join(program));
        let mut command = tokio::process::Command::new(path);
        command
            .env("PGHOST", &self.parsed.host)
            .env("PGPORT", self.parsed.port.to_string())
            .env("PGUSER", &self.parsed.user)
            .env("PGPASSWORD", self.parsed.password.as_deref().unwrap_or(""))
            .env("LC_MESSAGES", "C")
            .kill_on_drop(true);
        command
    }

    fn unavailable(&self, program: &str, e: &std::io::Error) -> String {
        let searched = self.searched.as_deref().map_or_else(String::new, |reason| {
            format!("; no database container was found ({reason})")
        });
        format!("{program} could not be run: {e}{searched}")
    }

    async fn matching_client(&self) -> Option<PathBuf> {
        let mut options = sea_orm::ConnectOptions::new(self.url.clone());
        options.max_connections(1).sqlx_logging(false);
        let database = Database::connect(options).await.ok()?;
        let row = database
            .query_one(Statement::from_string(DatabaseBackend::Postgres, "SHOW server_version_num"))
            .await;
        let _ = database.close().await;
        let version: String = row.ok()??.try_get("", "server_version_num").ok()?;
        client_for(Path::new(CLIENTS), version.parse::<u32>().ok()? / 10_000)
    }

    /// Dump the database as one consistent snapshot into `path`.
    ///
    /// # Errors
    ///
    /// [`InstanceBackupError::NoDumpTool`] when the database is not in a container of the
    /// panel and no `pg_dump` of this host can dump its server.
    pub async fn dump(&self, path: &Path) -> Result<(), InstanceBackupError> {
        let mut file = tokio::fs::File::from_std(private_fs::create_file(path)?);
        let name = self.parsed.name.as_str();
        let (code, stderr) = match &self.tool {
            Tool::Container { docker, id } => {
                let mut exec = docker
                    .start_exec_output(
                        id,
                        &["pg_dump", "-U", &self.parsed.user, "-d", name, "--format=custom"],
                        &[("PGPASSWORD", self.parsed.password.as_deref().unwrap_or(""))],
                    )
                    .await
                    .map_err(database_error)?;
                let mut stderr = String::new();
                while let Some(chunk) = exec.next_chunk().await.map_err(database_error)? {
                    match chunk {
                        ExecChunk::Stdout(bytes) => file.write_all(&bytes).await?,
                        ExecChunk::Stderr(bytes) if stderr.len() < 4096 => {
                            stderr.push_str(&bytes);
                        }
                        ExecChunk::Stderr(_) => {}
                    }
                }
                (exec.finish().await.map_err(database_error)?, stderr)
            }
            Tool::Local(bin_dir) => {
                let bin_dir = match bin_dir {
                    Some(dir) => Some(dir.clone()),
                    None => self.matching_client().await,
                };
                let mut child = self
                    .command(bin_dir.as_deref(), "pg_dump")
                    .args(["--format=custom", "--dbname", name])
                    .stdin(Stdio::null())
                    .stdout(Stdio::piped())
                    .stderr(Stdio::piped())
                    .spawn()
                    .map_err(|e| {
                        InstanceBackupError::NoDumpTool(self.unavailable("pg_dump", &e))
                    })?;
                let mut out =
                    child.stdout.take().ok_or_else(|| refused("pg_dump has no output"))?;
                let mut err =
                    child.stderr.take().ok_or_else(|| refused("pg_dump has no errors"))?;
                let mut stderr = String::new();
                let (copied, _) = tokio::join!(
                    tokio::io::copy(&mut out, &mut file),
                    err.read_to_string(&mut stderr)
                );
                copied?;
                (i64::from(child.wait().await?.code().unwrap_or(-1)), stderr)
            }
        };
        file.flush().await?;
        if matches!(self.tool, Tool::Container { .. }) && matches!(code, 126 | 127) {
            return Err(InstanceBackupError::NoDumpTool(
                "the container of the database has no pg_dump".to_owned(),
            ));
        }
        if matches!(self.tool, Tool::Local(_))
            && code != 0
            && stderr.contains("server version mismatch")
        {
            return Err(InstanceBackupError::NoDumpTool(stderr.trim().to_owned()));
        }
        if code != 0 || !starts_like_a_dump(path)? {
            return Err(refused(format!(
                "the panel's database could not be dumped (pg_dump ended with code {code}): {}",
                stderr.trim()
            )));
        }
        Ok(())
    }

    pub(crate) async fn load(&self, into: &str, path: &Path) -> Result<(), InstanceBackupError> {
        let options = ["--exit-on-error", "--no-owner", "--no-privileges"];
        let dump = tokio::fs::File::open(path).await?;
        let (code, stderr) = match &self.tool {
            Tool::Container { docker, id } => {
                let mut command = vec!["pg_restore", "-U", &self.parsed.user, "-d", into];
                command.extend(options);
                let password = self.parsed.password.as_deref().unwrap_or("");
                let (result, _) = docker
                    .exec_with_stdin_stream(id, &command, &[("PGPASSWORD", password)], dump)
                    .await
                    .map_err(database_error)?;
                (result.exit_code, result.stderr)
            }
            Tool::Local(bin_dir) => {
                let bin_dir = match bin_dir {
                    Some(dir) => Some(dir.clone()),
                    None => self.matching_client().await,
                };
                let output = self
                    .command(bin_dir.as_deref(), "pg_restore")
                    .args(options)
                    .args(["--dbname", into])
                    .stdin(Stdio::from(dump.into_std().await))
                    .output()
                    .await
                    .map_err(|e| refused(self.unavailable("pg_restore", &e)))?;
                (
                    i64::from(output.status.code().unwrap_or(-1)),
                    String::from_utf8_lossy(&output.stderr).into_owned(),
                )
            }
        };
        if code != 0 {
            return Err(refused(format!(
                "the dump could not be read back (pg_restore ended with code {code}): {}",
                stderr.trim()
            )));
        }
        Ok(())
    }

    pub(crate) async fn admin(&self) -> Result<DatabaseConnection, InstanceBackupError> {
        let url = with_database(&self.url, "postgres")
            .ok_or_else(|| refused("DATABASE_URL is not a PostgreSQL URL"))?;
        let mut options = sea_orm::ConnectOptions::new(url);
        options.max_connections(1).sqlx_logging(false);
        Database::connect(options).await.map_err(database_error)
    }

    pub(crate) async fn clients(
        &self,
        admin: &DatabaseConnection,
    ) -> Result<i64, InstanceBackupError> {
        let row = admin
            .query_one(Statement::from_sql_and_values(
                DatabaseBackend::Postgres,
                "SELECT count(*) AS clients FROM pg_stat_activity \
                 WHERE datname = $1 AND backend_type = 'client backend' AND pid <> pg_backend_pid()",
                [self.parsed.name.clone().into()],
            ))
            .await
            .map_err(database_error)?
            .ok_or_else(|| refused("the database did not count its clients"))?;
        row.try_get("", "clients").map_err(database_error)
    }

    async fn exists(admin: &DatabaseConnection, name: &str) -> Result<bool, InstanceBackupError> {
        admin
            .query_one(Statement::from_sql_and_values(
                DatabaseBackend::Postgres,
                "SELECT 1 AS found FROM pg_database WHERE datname = $1",
                [name.into()],
            ))
            .await
            .map(|row| row.is_some())
            .map_err(database_error)
    }

    async fn run(admin: &DatabaseConnection, sql: String) -> Result<(), InstanceBackupError> {
        admin.execute_unprepared(&sql).await.map(|_| ()).map_err(database_error)
    }

    pub(crate) async fn create_beside(
        &self,
        admin: &DatabaseConnection,
        tag: &str,
    ) -> Result<String, InstanceBackupError> {
        let name = derived_name(&self.parsed.name, &format!("_restore_{tag}"));
        Self::run(
            admin,
            format!(
                "CREATE DATABASE {} OWNER {} TEMPLATE template0",
                quoted(&name),
                quoted(&self.parsed.user)
            ),
        )
        .await?;
        Ok(name)
    }

    pub(crate) async fn drop_database(
        admin: &DatabaseConnection,
        name: &str,
    ) -> Result<(), InstanceBackupError> {
        Self::run(admin, format!("DROP DATABASE IF EXISTS {} WITH (FORCE)", quoted(name))).await
    }

    pub(crate) async fn swap(
        &self,
        admin: &DatabaseConnection,
        new: &str,
        tag: &str,
    ) -> Result<Option<String>, InstanceBackupError> {
        let name = self.parsed.name.as_str();
        let aside = if Self::exists(admin, name).await? {
            let aside = derived_name(name, &format!("_before_{tag}"));
            Self::run(
                admin,
                format!("ALTER DATABASE {} RENAME TO {}", quoted(name), quoted(&aside)),
            )
            .await?;
            Some(aside)
        } else {
            None
        };
        let renamed =
            Self::run(admin, format!("ALTER DATABASE {} RENAME TO {}", quoted(new), quoted(name)))
                .await;
        if let Err(e) = renamed {
            if let Some(aside) = &aside {
                Self::run(
                    admin,
                    format!("ALTER DATABASE {} RENAME TO {}", quoted(aside), quoted(name)),
                )
                .await
                .map_err(|back| {
                    refused(format!("{e}; the previous database is now named {aside}: {back}"))
                })?;
            }
            return Err(e);
        }
        Ok(aside)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_database_of_a_url_is_replaced() {
        assert_eq!(
            with_database("postgres://u:p%40@h:5432/oxploy?sslmode=disable", "postgres").as_deref(),
            Some("postgres://u:p%40@h:5432/postgres?sslmode=disable")
        );
        assert_eq!(derived_name(&"a".repeat(70), "_x").len(), 63);
    }

    fn publishing(private_port: u16, public_port: Option<u16>) -> ContainerSummary {
        ContainerSummary {
            state: Some(ContainerSummaryStateEnum::RUNNING),
            ports: Some(vec![bollard::models::PortSummary {
                private_port,
                public_port,
                ..Default::default()
            }]),
            ..Default::default()
        }
    }

    #[test]
    fn only_a_running_postgres_on_the_port_of_the_url_is_the_database() {
        assert!(publishes_postgres_on(&publishing(5432, Some(15432)), 15432));
        assert!(!publishes_postgres_on(&publishing(5432, Some(15433)), 15432));
        assert!(!publishes_postgres_on(&publishing(6432, Some(15432)), 15432));
        assert!(!publishes_postgres_on(&publishing(5432, None), 5432));
        let exited = ContainerSummary {
            state: Some(ContainerSummaryStateEnum::EXITED),
            ..publishing(5432, Some(15432))
        };
        assert!(!publishes_postgres_on(&exited, 15432));
        assert!(is_this_machine("127.0.0.1") && !is_this_machine("db.example.com"));
    }

    #[tokio::test]
    async fn a_database_published_by_a_container_is_dumped_with_the_tools_of_that_container() {
        if oxploy_test_support::skip_without_docker().await {
            return;
        }
        let postgres = oxploy_test_support::containers::PostgresContainer::start().await.unwrap();
        let url = postgres.connection_string().to_owned();
        let parsed = parse_database_url(&url).unwrap();
        let docker = DockerClient::connect_defaults().unwrap();
        let database = if daemon_is_of_this_machine() {
            PanelDatabase::detect(&url, None).await.unwrap()
        } else {
            let id = published_database(&docker, parsed.port).await.unwrap();
            let tool = Tool::Container { docker: docker.clone(), id };
            PanelDatabase { url, parsed, tool, searched: None }
        };
        assert!(matches!(database.tool, Tool::Container { .. }), "{:?}", database.searched);
        let tmp = tempfile::tempdir().unwrap();
        let out = tmp.path().join("database.dump");

        database.dump(&out).await.unwrap();

        assert!(starts_like_a_dump(&out).unwrap());
        assert!(published_database(&docker, 1).await.is_err());
    }

    #[test]
    fn the_oldest_client_that_covers_the_server_is_used() {
        let tmp = tempfile::tempdir().unwrap();
        for major in ["16", "18", "17"] {
            let bin = tmp.path().join(major).join("bin");
            std::fs::create_dir_all(&bin).unwrap();
            std::fs::write(bin.join("pg_dump"), "").unwrap();
        }
        let used = |server| client_for(tmp.path(), server);
        assert_eq!(used(14), Some(tmp.path().join("16/bin")));
        assert_eq!(used(17), Some(tmp.path().join("17/bin")));
        assert_eq!(used(19), None);
    }
}
