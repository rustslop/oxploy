//! Shared Postgres for integration tests (P01.S01, features TST-003/TST-004).
//!
//! One Postgres testcontainer is started lazily **per test binary** and shared
//! by every test in it; each test then gets its own schema (see [`db`]).
//! This keeps container startup off the per-test path while still isolating
//! tests from each other.
//!
//! On machines without a Docker daemon (or with a Postgres that must be
//! reused), set `OXPLOY_TEST_DATABASE_URL` to the connection string of a live
//! Postgres; the container path is skipped entirely.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use testcontainers::ContainerAsync;
use testcontainers::ImageExt;
use testcontainers::TestcontainersError;
use testcontainers::runners::AsyncRunner;
use testcontainers_modules::postgres::Postgres;
use tokio::sync::OnceCell;

/// Environment variable that overrides the testcontainers default with an
/// existing Postgres connection string.
pub const DATABASE_URL_ENV: &str = "OXPLOY_TEST_DATABASE_URL";

/// Set to anything but `0` to make a missing database fail the tests instead of letting them go unrun.
pub const REQUIRE_DATABASE_ENV: &str = "OXPLOY_TEST_REQUIRE_DATABASE";

const PROBE_TIMEOUT: Duration = Duration::from_secs(5);
const DAEMON_TIMEOUT: Duration = Duration::from_secs(10);

#[derive(Debug)]
enum Verdict {
    Ready(Source),
    Missing(String),
    Failed(String),
}

#[derive(Debug)]
enum Source {
    Override(String),
    Container(Arc<PostgresContainer>),
}

impl Source {
    fn url(&self) -> &str {
        match self {
            Self::Override(url) => url,
            Self::Container(container) => container.connection_string(),
        }
    }
}

impl Verdict {
    fn ready_url(&self) -> Option<&str> {
        match self {
            Self::Ready(source) => Some(source.url()),
            _ => None,
        }
    }

    async fn look_for(url: Option<String>) -> Self {
        match url.filter(|url| !url.trim().is_empty()) {
            Some(url) => Self::from_override(url, PROBE_TIMEOUT).await,
            None => Self::from_daemon(daemon_answers().await).await,
        }
    }

    async fn from_override(url: String, timeout: Duration) -> Self {
        match reach(&url, timeout).await {
            Ok(()) => Self::Ready(Source::Override(url)),
            Err(why) => Self::Missing(format!(
                "{DATABASE_URL_ENV} points at {}, which did not answer ({why}); \
                 the harness waits at most {timeout:?} for one",
                without_credentials(&url)
            )),
        }
    }

    async fn from_daemon(answer: Result<(), String>) -> Self {
        if let Err(why) = answer {
            return Self::Missing(format!(
                "neither {DATABASE_URL_ENV} nor a Docker daemon to start a container ({why})"
            ));
        }
        match PostgresContainer::start().await {
            Ok(container) => Self::Ready(Source::Container(Arc::new(container))),
            Err(why) => Self::Failed(format!("the Postgres container did not start: {why}")),
        }
    }
}

pub(crate) fn without_credentials(url: &str) -> String {
    let Some((scheme, after_scheme)) = url.split_once("://") else {
        return "<not a URL>".to_owned();
    };
    let authority_end = after_scheme.find(['/', '?']).unwrap_or(after_scheme.len());
    let (authority, rest) = after_scheme.split_at(authority_end);
    let authority = authority
        .rsplit_once('@')
        .map_or_else(|| authority.to_owned(), |(_, host)| format!("***@{host}"));
    format!("{scheme}://{authority}{rest}")
}

fn skip_due(required: bool, verdict: &Verdict) -> Option<&str> {
    match verdict {
        Verdict::Missing(why) if !required => Some(why),
        _ => None,
    }
}

/// End a test that needs Postgres when this machine has none: `true` means return at once.
/// The harness lists such a test as passed without it having run; stderr says why.
pub async fn skip_without_database() -> bool {
    let Some(why) = skip_due(database_required(), shared().await) else {
        return false;
    };
    announce(why);
    true
}

/// End a test that needs a Docker daemon when this machine has none.
///
/// `true` means return at once. The harness lists such a test as passed
/// without it having run; stderr says why, through the same inherited handle
/// as above.
pub async fn skip_without_docker() -> bool {
    match daemon_answers().await {
        Ok(()) => false,
        Err(why) => {
            let thread = std::thread::current();
            say(&format!(
                "SKIP {}: no Docker daemon on this machine ({why}), so it did not run",
                thread.name().unwrap_or("<unnamed>")
            ));
            true
        }
    }
}

static SHARED: OnceCell<Verdict> = OnceCell::const_new();

static NOTICE_GIVEN: AtomicBool = AtomicBool::new(false);

/// A running Postgres test container with connection details.
#[derive(Debug)]
pub struct PostgresContainer {
    /// The testcontainers handle. Dropping it removes the container, so the
    /// shared instance keeps it alive for the whole test binary. Never read:
    /// holding it is the point.
    #[allow(dead_code)]
    container: ContainerAsync<Postgres>,
    /// Connection URL for SeaORM.
    connection_string: String,
}

impl PostgresContainer {
    /// Start a new Postgres container: `postgres:16-alpine`, on a random port.
    ///
    /// The image is named: `testcontainers-modules` 0.15 defaults to
    /// `postgres:11-alpine`, and `recover_secrets` reads `pg_attribute.attgenerated`,
    /// which Postgres 12 added (the CI test job found this on 2026-12-12).
    pub async fn start() -> Result<Self, TestcontainersError> {
        let container = Postgres::default()
            .with_db_name("oxploy_test")
            .with_user("oxploy")
            .with_password("oxploy_test_password")
            .with_tag("16-alpine")
            .start()
            .await?;

        let host = container.get_host().await?;
        let port = container.get_host_port_ipv4(5432).await?;

        let connection_string =
            format!("postgres://oxploy:oxploy_test_password@{host}:{port}/oxploy_test");

        Ok(Self { container, connection_string })
    }

    /// Get the connection string for SeaORM.
    #[must_use]
    pub fn connection_string(&self) -> &str {
        &self.connection_string
    }

    /// Connect to this Postgres using SeaORM.
    ///
    /// # Panics
    ///
    /// Panics if the connection fails.
    pub async fn connect(&self) -> sea_orm::DatabaseConnection {
        sea_orm::Database::connect(self.connection_string.as_str())
            .await
            .expect("failed to connect to test Postgres")
    }
}

/// The connection string every test in this binary shares: the override, or a started container's.
///
/// The first call in a process has the schemas a killed run left behind dropped from its database.
/// Panics when there is no database here or the container fails to start; the message says which.
pub async fn shared_database_url() -> String {
    let verdict = shared().await;
    let why = match verdict {
        Verdict::Ready(_) => String::new(),
        Verdict::Failed(why) => why.clone(),
        Verdict::Missing(why) => format!(
            "this test needs the shared Postgres, and this machine has none: {why}. Give it one, \
             or, where the test may go unrun, begin it with `skip_without_database`"
        ),
    };
    let url = verdict.ready_url().expect(&why).to_owned();
    crate::janitor::sweep_at_start(&url).await;
    url
}

async fn shared() -> &'static Verdict {
    SHARED
        .get_or_init(|| async { Verdict::look_for(std::env::var(DATABASE_URL_ENV).ok()).await })
        .await
}

// sqlx's pool retries a refused connection until its deadline (sqlx-core 0.8.6, pool/inner.rs:373),
// so a stopped server would cost the whole timeout: one plain connection instead.
async fn reach(url: &str, timeout: Duration) -> Result<(), String> {
    use sea_orm::sqlx::Connection;

    match tokio::time::timeout(timeout, sea_orm::sqlx::PgConnection::connect(url)).await {
        Ok(Ok(connection)) => {
            drop(connection);
            Ok(())
        }
        Ok(Err(error)) => Err(error.to_string()),
        Err(_) => Err("nothing came back".to_owned()),
    }
}

async fn daemon_answers() -> Result<(), String> {
    let client = match testcontainers::core::client::docker_client_instance().await {
        Ok(client) => client,
        Err(why) => return Err(why.to_string()),
    };
    match tokio::time::timeout(DAEMON_TIMEOUT, client.ping()).await {
        Ok(Ok(_)) => Ok(()),
        Ok(Err(why)) => Err(why.to_string()),
        Err(_) => Err("nothing came back".to_owned()),
    }
}

fn database_required() -> bool {
    std::env::var(REQUIRE_DATABASE_ENV).is_ok_and(|value| !value.is_empty() && value != "0")
}

fn announce(why: &str) {
    if !NOTICE_GIVEN.swap(true, Ordering::Relaxed) {
        say(&format!("SKIPPED: the database tests of this run go unrun. {why}."));
        say(&format!(
            "  To run them, start a Docker daemon or point {DATABASE_URL_ENV} at a live Postgres. \
             Each one is still listed as passed; set {REQUIRE_DATABASE_ENV} to make that a failure."
        ));
    }
    let thread = std::thread::current();
    say(&format!(
        "SKIP {}: no database on this machine, so it did not run (see SKIPPED above)",
        thread.name().unwrap_or("<unnamed>")
    ));
}

/// Say why a test is not running, on stderr, where the harness shows it.
pub fn say(line: &str) {
    use std::io::Write;

    let _ = writeln!(std::io::stderr().lock(), "{line}");
}

/// Run the full migration suite against the given database connection.
///
/// This applies all Oxploy migrations to create the schema.
///
/// # Panics
///
/// Panics if any migration fails.
pub async fn run_migrations(db: &sea_orm::DatabaseConnection) {
    use sea_orm_migration::MigratorTrait;
    oxploy_infra::db::migrations::Migrator::up(db, None).await.expect("failed to run migrations");
}

#[cfg(test)]
#[allow(clippy::panic)]
mod tests {
    use super::*;
    use std::time::Instant;
    use tokio::net::TcpListener;

    async fn silent_server() -> (String, tokio::task::JoinHandle<()>) {
        let listener = TcpListener::bind("127.0.0.1:0").await.expect("a loopback port");
        let port = listener.local_addr().expect("its address").port();
        let hold = tokio::spawn(async move {
            while let Ok((connection, _)) = listener.accept().await {
                tokio::spawn(async move {
                    std::future::pending::<()>().await;
                    drop(connection);
                });
            }
        });
        (format!("postgres://oxploy@127.0.0.1:{port}/oxploy_test"), hold)
    }

    #[tokio::test]
    async fn a_server_that_never_answers_is_given_up_on_at_the_bound() {
        let (url, hold) = silent_server().await;
        let bound = Duration::from_millis(300);
        let started = Instant::now();
        let verdict = Verdict::from_override(url, bound).await;
        hold.abort();
        let elapsed = started.elapsed();
        let reported = format!("{verdict:?}");
        let Verdict::Missing(why) = verdict else {
            panic!("a server that never answers was reported as {reported}")
        };
        assert!(elapsed >= bound, "gave up at {elapsed:?}, before the bound of {bound:?}: {why}");
        assert!(elapsed < Duration::from_secs(5), "took {elapsed:?}: {why}");
        assert!(why.contains("300ms") && why.contains(DATABASE_URL_ENV), "{why}");
    }

    #[tokio::test]
    async fn a_port_nothing_listens_on_is_missing_with_the_server_named() {
        let listener = TcpListener::bind("127.0.0.1:0").await.expect("a loopback port");
        let port = listener.local_addr().expect("its address").port();
        drop(listener);
        let url = format!("postgres://oxploy@127.0.0.1:{port}/oxploy_test");
        let verdict = Verdict::from_override(url, PROBE_TIMEOUT).await;
        let reported = format!("{verdict:?}");
        let Verdict::Missing(why) = verdict else {
            panic!("a port nothing listens on was reported as {reported}")
        };
        assert!(
            why.contains(&format!("127.0.0.1:{port}")) && why.contains(DATABASE_URL_ENV),
            "{why}"
        );
    }

    #[test]
    fn the_reason_names_the_server_but_never_its_password() {
        let shown = without_credentials("postgres://oxploy:hunter2@127.0.0.1:55432/oxploy_test");
        assert!(shown.ends_with("@127.0.0.1:55432/oxploy_test"), "{shown}");
        assert!(!shown.contains("hunter2") && !shown.contains("oxploy:"), "{shown}");
        assert_eq!(without_credentials("oxploy:hunter2@127.0.0.1"), "<not a URL>");
        assert_eq!(
            without_credentials("postgres://127.0.0.1:55432/x"),
            "postgres://127.0.0.1:55432/x"
        );
    }

    #[tokio::test]
    async fn no_url_and_no_daemon_is_missing_with_both_named() {
        let verdict =
            Verdict::from_daemon(Err("Socket not found: /var/run/docker.sock".to_owned())).await;
        let reported = format!("{verdict:?}");
        let Verdict::Missing(why) = verdict else { panic!("no daemon was reported as {reported}") };
        assert!(why.contains(DATABASE_URL_ENV) && why.contains("Socket not found"), "{why}");
    }

    #[test]
    fn a_missing_database_is_skipped_unless_it_is_required() {
        let missing = Verdict::Missing("no daemon".to_owned());
        assert_eq!(skip_due(false, &missing), Some("no daemon"));
        assert_eq!(skip_due(true, &missing), None);
        let ready = Verdict::Ready(Source::Override("postgres://oxploy@127.0.0.1:1/x".to_owned()));
        let failed = Verdict::Failed("the container did not start".to_owned());
        assert_eq!(skip_due(false, &ready), None);
        assert_eq!(skip_due(false, &failed), None);
    }

    #[test]
    fn the_probe_gives_up_before_sqlx_would() {
        assert!(PROBE_TIMEOUT < Duration::from_secs(30), "{PROBE_TIMEOUT:?}");
    }
}
