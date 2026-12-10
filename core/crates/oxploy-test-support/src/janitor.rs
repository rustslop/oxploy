use std::cell::RefCell;
use std::collections::HashMap;
use std::path::Path;
use std::str::FromStr;
use std::sync::OnceLock;
use std::sync::mpsc::{RecvTimeoutError, channel};
use std::time::Duration;

use sea_orm::sqlx::Error;
use sea_orm::sqlx::Executor;
use sea_orm::sqlx::postgres::PgConnectOptions;
use sea_orm::sqlx::{Connection, PgConnection, Row};
use tokio::sync::OnceCell;
use tokio::sync::mpsc::{UnboundedReceiver, UnboundedSender, unbounded_channel};
use tokio::sync::oneshot;

use crate::containers::{say, without_credentials};

const RELEASE_WAIT: Duration = Duration::from_secs(30);
const LOCK_TIMEOUT: &str = "5s";
const JANITOR_TAG: &str = "oxploy-test-support";
const UNTAGGED: &str = "SELECT n.nspname::text \
     FROM pg_catalog.pg_namespace n \
     WHERE n.nspname ~ '^t_[0-9]+_[0-9]+$' \
       AND NOT EXISTS (SELECT 1 FROM pg_catalog.pg_stat_activity a \
                       WHERE a.datname = current_database() \
                         AND a.application_name = n.nspname) \
     ORDER BY n.nspname";

enum Order {
    Create { url: String, schema: String, reply: oneshot::Sender<Result<(), String>> },
    Release { url: String, schema: String, reply: Option<std::sync::mpsc::Sender<()>> },
    Sweep { url: String, reply: oneshot::Sender<()> },
}

#[derive(Debug, Default)]
struct Swept {
    dropped: usize,
    kept: Vec<String>,
    failed: Vec<String>,
}

static ORDERS: OnceLock<UnboundedSender<Order>> = OnceLock::new();

static SWEPT_AT_START: OnceCell<()> = OnceCell::const_new();

thread_local! {
    static MADE_HERE: MadeHere = const { MadeHere(RefCell::new(Vec::new())) };
}

struct MadeHere(RefCell<Vec<(String, String)>>);

impl Drop for MadeHere {
    fn drop(&mut self) {
        for (url, schema) in self.0.get_mut().drain(..) {
            release_on_exit(&url, &schema);
        }
    }
}

pub async fn create(url: &str, schema: &str) -> Result<(), String> {
    MADE_HERE.with(|made| made.0.borrow_mut().push((url.to_owned(), schema.to_owned())));
    let (reply, made) = oneshot::channel();
    let outcome = match orders().send(Order::Create {
        url: url.to_owned(),
        schema: schema.to_owned(),
        reply,
    }) {
        Err(_) => Err("the janitor is gone".to_owned()),
        Ok(()) => made.await.unwrap_or_else(|_| Err("the janitor is gone".to_owned())),
    };
    if outcome.is_err() {
        MADE_HERE.with(|made| made.0.borrow_mut().retain(|(_, name)| name != schema));
    }
    outcome
}

pub async fn sweep_at_start(url: &str) {
    SWEPT_AT_START
        .get_or_init(|| async {
            let (reply, swept) = oneshot::channel();
            let sent = orders().send(Order::Sweep { url: url.to_owned(), reply });
            if sent.is_ok() {
                let _ = swept.await;
            }
        })
        .await;
}

fn report(url: &str, swept: &Swept) {
    if swept.dropped == 0 && swept.kept.is_empty() && swept.failed.is_empty() {
        return;
    }
    say(&format!(
        "test schemas: {} left behind dropped from {}{}{}",
        swept.dropped,
        without_credentials(url),
        list("kept, their process alive", &swept.kept),
        list("not dropped", &swept.failed),
    ));
}

fn list(what: &str, names: &[String]) -> String {
    if names.is_empty() {
        return String::new();
    }
    format!("; {what}: {}", names.join(", "))
}

fn release_on_exit(url: &str, schema: &str) {
    let Some(orders) = ORDERS.get() else {
        return;
    };
    let (reply, done) = channel();
    let sent = orders.send(Order::Release {
        url: url.to_owned(),
        schema: schema.to_owned(),
        reply: Some(reply),
    });
    let why = match sent {
        Err(_) => "the janitor is gone",
        Ok(()) => match done.recv_timeout(RELEASE_WAIT) {
            Ok(()) => return,
            Err(RecvTimeoutError::Timeout) => "the janitor did not answer in time",
            Err(RecvTimeoutError::Disconnected) => "the janitor is gone",
        },
    };
    say(&format!("test schema {schema} was not dropped: {why}; the next run drops it"));
}

fn orders() -> &'static UnboundedSender<Order> {
    ORDERS.get_or_init(|| {
        let (orders, received) = unbounded_channel();
        std::thread::Builder::new()
            .name("test-schema-janitor".to_owned())
            .spawn(move || run(received))
            .expect("the janitor's thread");
        orders
    })
}

fn run(mut received: UnboundedReceiver<Order>) {
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .expect("the janitor's runtime");
    runtime.block_on(async move {
        let mut held: HashMap<String, PgConnection> = HashMap::new();
        while let Some(order) = received.recv().await {
            match order {
                Order::Create { url, schema, reply } => {
                    let made = match hold(&url, &schema).await {
                        Ok(conn) => {
                            held.insert(schema.clone(), conn);
                            Ok(())
                        }
                        Err(why) => Err(why),
                    };
                    let _ = reply.send(made);
                }
                Order::Release { url, schema, reply } => {
                    let conn = held.remove(&schema);
                    tokio::spawn(async move {
                        if let Err(why) = release(conn, &url, &schema).await {
                            say(&format!(
                                "test schema {schema} was not dropped: {why}; the next run drops it"
                            ));
                        }
                        if let Some(reply) = reply {
                            let _ = reply.send(());
                        }
                    });
                }
                Order::Sweep { url, reply } => {
                    let swept = sweep(&url).await;
                    report(&url, &swept);
                    let _ = reply.send(());
                }
            }
        }
    });
}

async fn hold(url: &str, schema: &str) -> Result<PgConnection, String> {
    let options = connect_options(url)?.application_name(schema);
    let mut conn = PgConnection::connect_with(&options).await.map_err(reason)?;
    let made = conn.execute(format!(r#"CREATE SCHEMA "{schema}""#).as_str()).await.map(|_| ());
    if let Err(why) = made {
        let _ = conn.close().await;
        return Err(reason(why));
    }
    Ok(conn)
}

async fn release(conn: Option<PgConnection>, url: &str, schema: &str) -> Result<(), String> {
    let Some(mut conn) = conn else {
        return drop_from_a_new_session(url, schema).await;
    };
    let outcome = drop_schema(&mut conn, schema).await;
    let _ = conn.close().await;
    // No answer from the server means the session was lost, to a restarted server: once more.
    if outcome.as_ref().is_err_and(|why| !matches!(why, Error::Database(_))) {
        return drop_from_a_new_session(url, schema).await;
    }
    outcome.map_err(reason)
}

async fn drop_from_a_new_session(url: &str, schema: &str) -> Result<(), String> {
    let mut conn = connect(url).await?;
    let outcome = drop_schema(&mut conn, schema).await;
    let _ = conn.close().await;
    outcome.map_err(reason)
}

async fn drop_schema(conn: &mut PgConnection, schema: &str) -> Result<(), Error> {
    conn.execute(format!(r#"DROP SCHEMA IF EXISTS "{schema}" CASCADE"#).as_str()).await.map(|_| ())
}

async fn sweep(url: &str) -> Swept {
    let mut swept = Swept::default();
    let mut conn = match connect(url).await {
        Err(why) => {
            swept.failed.push(format!("the database: {why}"));
            return swept;
        }
        Ok(conn) => conn,
    };
    let untagged = sea_orm::sqlx::query(UNTAGGED).fetch_all(&mut conn).await;
    let untagged = match untagged {
        Err(why) => {
            swept.failed.push(format!("the list of those left behind: {}", reason(why)));
            return swept;
        }
        Ok(untagged) => untagged,
    };
    for row in untagged {
        let name = match row.try_get::<String, _>(0) {
            Ok(name) => name,
            Err(why) => {
                swept.failed.push(format!("a schema's name could not be read: {}", reason(why)));
                continue;
            }
        };
        if schema_pid(&name).is_some_and(process_is_running) {
            swept.kept.push(name);
            continue;
        }
        match drop_schema(&mut conn, &name).await {
            Ok(()) => swept.dropped += 1,
            Err(why) => swept.failed.push(format!("{name}: {}", reason(why))),
        }
    }
    let _ = conn.close().await;
    swept
}

async fn connect(url: &str) -> Result<PgConnection, String> {
    let options = connect_options(url)?;
    PgConnection::connect_with(&options).await.map_err(reason)
}

fn connect_options(url: &str) -> Result<PgConnectOptions, String> {
    PgConnectOptions::from_str(url)
        .map(|options| {
            options.application_name(JANITOR_TAG).options([("lock_timeout", LOCK_TIMEOUT)])
        })
        .map_err(reason)
}

fn schema_pid(schema: &str) -> Option<u32> {
    let (pid, last) = schema.strip_prefix("t_")?.rsplit_once('_')?;
    if !last.bytes().all(|byte| byte.is_ascii_digit()) {
        return None;
    }
    pid.parse().ok()
}

fn process_is_running(pid: u32) -> bool {
    Path::new(&format!("/proc/{pid}")).exists()
}

fn reason(error: impl std::fmt::Display) -> String {
    error.to_string()
}

#[cfg(test)]
mod tests {
    use std::io::{BufRead, BufReader, Read};
    use std::process::{Child, Command, Stdio};
    use std::str::FromStr;
    use std::sync::mpsc::{Receiver, channel};
    use std::time::{Duration, Instant};

    use sea_orm::sqlx::Executor;
    use sea_orm::sqlx::postgres::PgConnectOptions;
    use sea_orm::sqlx::{Connection, PgConnection, Row};
    use sea_orm::{ConnectionTrait, DatabaseBackend, Statement};

    use super::{create, schema_pid, sweep};
    use crate::containers::{DATABASE_URL_ENV, say, shared_database_url};
    use crate::skip_without_database;

    const CHILD: &str = "OXPLOY_TEST_SCHEMA_CHILD";
    const HELD: &str = "janitor::tests::a_child_makes_a_schema_and_holds_it";
    const ASKS: &str = "janitor::tests::a_child_asks_for_the_database";
    const LIMIT: Duration = Duration::from_secs(120);

    fn a_runtime() -> tokio::runtime::Runtime {
        tokio::runtime::Builder::new_current_thread().enable_all().build().expect("a runtime")
    }

    fn in_child() -> bool {
        std::env::var_os(CHILD).is_some()
    }

    fn this_binary_running(test: &'static str, url: &str) -> Command {
        let mut command = Command::new(std::env::current_exe().expect("this test binary"));
        command
            .args(["--exact", test, "--test-threads=1", "--nocapture"])
            .env(CHILD, test)
            .env(DATABASE_URL_ENV, url)
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .stderr(Stdio::piped());
        command
    }

    fn a_dead_process_id() -> u32 {
        let mut child = Command::new(std::env::current_exe().expect("this test binary"))
            .arg("--list")
            .spawn()
            .expect("a short-lived child");
        let pid = child.id();
        child.wait().expect("the short-lived child to end");
        pid
    }

    fn stderr_until_held(stderr: impl Read) -> Result<String, String> {
        let mut said = String::new();
        let mut reader = BufReader::new(stderr);
        let mut line = String::new();
        while reader.read_line(&mut line).unwrap_or(0) > 0 {
            if let Some(schema) = line.trim().strip_prefix("HELD ") {
                return Ok(schema.to_owned());
            }
            said.push_str(&line);
            line.clear();
        }
        Err(said)
    }

    fn held_or_killed(
        said: &Receiver<Result<String, String>>,
        child: &mut Child,
    ) -> Result<String, String> {
        said.recv_timeout(LIMIT).unwrap_or_else(|_| {
            let _ = child.kill();
            let _ = child.wait();
            match said.recv_timeout(Duration::from_secs(30)) {
                Ok(Err(said)) => Err(format!("it said:\n{said}")),
                _ => Err(String::from("its output was lost")),
            }
        })
    }

    async fn admin(url: &str) -> PgConnection {
        let options = PgConnectOptions::from_str(url).expect("the URL");
        PgConnection::connect_with(&options).await.expect("the database")
    }

    async fn one<T>(conn: &mut PgConnection, sql: &str, value: &str) -> T
    where
        T: for<'r> sea_orm::sqlx::Decode<'r, sea_orm::sqlx::Postgres>
            + sea_orm::sqlx::Type<sea_orm::sqlx::Postgres>,
    {
        let row = sea_orm::sqlx::query(sql)
            .bind(value)
            .fetch_one(conn)
            .await
            .expect("the catalog to answer");
        row.try_get(0).expect("one column")
    }

    async fn exists(conn: &mut PgConnection, schema: &str) -> bool {
        one(
            conn,
            "SELECT EXISTS (SELECT 1 FROM pg_catalog.pg_namespace WHERE nspname = $1)",
            schema,
        )
        .await
    }

    async fn sessions_tagged(conn: &mut PgConnection, tag: &str) -> i64 {
        one(
            conn,
            "SELECT count(*) FROM pg_catalog.pg_stat_activity \
             WHERE datname = current_database() AND application_name = $1",
            tag,
        )
        .await
    }

    async fn tagged_session(url: &str, tag: &str) -> PgConnection {
        let options = PgConnectOptions::from_str(url).expect("the URL").application_name(tag);
        PgConnection::connect_with(&options).await.expect("a session tagged with a schema's name")
    }

    async fn wait_until_no_session_is_tagged(conn: &mut PgConnection, tag: &str) {
        let deadline = Instant::now() + LIMIT;
        while sessions_tagged(conn, tag).await > 0 {
            assert!(Instant::now() < deadline, "a session still carries {tag}'s name");
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    }

    #[tokio::test]
    async fn a_child_makes_a_schema_and_holds_it() {
        if !in_child() {
            return;
        }
        let db = crate::db::create_empty_schema().await;
        let schema = db
            .query_one(Statement::from_string(DatabaseBackend::Postgres, "SELECT current_schema()"))
            .await
            .expect("the current schema")
            .expect("one row")
            .try_get::<String>("", "current_schema")
            .expect("a name");
        say(&format!("HELD {schema}"));
        let mut line = String::new();
        let _ = std::io::stdin().read_line(&mut line);
    }

    #[tokio::test]
    async fn a_child_asks_for_the_database() {
        if !in_child() {
            return;
        }
        shared_database_url().await;
    }

    #[test]
    fn the_process_is_read_from_a_schema_s_name_and_from_nothing_else() {
        assert_eq!(schema_pid("t_4294967295_12"), Some(u32::MAX));
        for name in ["public", "", "t_1", "t_x_1", "t_1_x", "t_1_2_3", "t_4294967296_1"] {
            assert_eq!(schema_pid(name), None, "{name}");
        }
    }

    #[test]
    fn a_schema_is_dropped_before_the_thread_that_made_it_has_ended() {
        let runtime = a_runtime();
        if runtime.block_on(skip_without_database()) {
            return;
        }
        let url = runtime.block_on(shared_database_url());
        let (sent, made) = channel();
        let (end, ended) = channel::<()>();
        let maker_url = url.clone();
        let maker = std::thread::spawn(move || {
            let schema = format!("t_{}_900000001", std::process::id());
            a_runtime()
                .block_on(create(&maker_url, &schema))
                .expect("the janitor to create the schema");
            sent.send(schema).expect("the test to be listening");
            let _ = ended.recv();
        });
        let schema = made.recv_timeout(LIMIT).expect("the maker thread to say its schema");
        runtime.block_on(async {
            let mut conn = admin(&url).await;
            assert!(exists(&mut conn, &schema).await, "{schema} was not created");
            assert!(
                sessions_tagged(&mut conn, &schema).await >= 1,
                "no session carries {schema}'s name"
            );
        });
        end.send(()).expect("the maker thread to be waiting");
        maker.join().expect("the maker thread");
        runtime.block_on(async {
            let mut conn = admin(&url).await;
            assert!(!exists(&mut conn, &schema).await, "{schema} outlived the thread that made it");
            wait_until_no_session_is_tagged(&mut conn, &schema).await;
        });
    }

    #[test]
    fn the_sweep_drops_what_a_dead_process_left_and_never_what_a_live_one_uses() {
        let runtime = a_runtime();
        if runtime.block_on(skip_without_database()) {
            return;
        }
        runtime.block_on(async {
            let url = shared_database_url().await;
            let mut conn = admin(&url).await;
            let alive = format!("t_{}_900000002", std::process::id());
            let dead_pid = a_dead_process_id();
            let dead = format!("t_{dead_pid}_900000003");
            let tagged = format!("t_{dead_pid}_900000004");
            let tag_holder = tagged_session(&url, &tagged).await;
            for name in [&alive, &dead, &tagged] {
                conn.execute(format!(r#"CREATE SCHEMA "{name}""#).as_str())
                    .await
                    .expect("a schema for the proof");
            }

            let swept = sweep(&url).await;

            assert!(swept.failed.is_empty(), "{:?}", swept.failed);
            assert!(!exists(&mut conn, &dead).await, "{dead} belonged to a dead process");
            assert!(exists(&mut conn, &alive).await, "{alive} was dropped as its process runs");
            assert!(
                exists(&mut conn, &tagged).await,
                "{tagged} was dropped as a session carries its name"
            );
            assert_eq!(
                swept.kept.as_slice(),
                std::slice::from_ref(&alive),
                "the alive process's schema was not kept"
            );

            tag_holder.close().await.expect("the tagged session to close");
            for name in [&alive, &dead, &tagged] {
                conn.execute(format!(r#"DROP SCHEMA IF EXISTS "{name}""#).as_str())
                    .await
                    .expect("the proof's schemas to go");
            }
        });
    }

    #[test]
    fn a_killed_run_schemas_are_dropped_by_the_next_run() {
        let runtime = a_runtime();
        if runtime.block_on(skip_without_database()) {
            return;
        }
        let url = runtime.block_on(shared_database_url());

        let mut child = this_binary_running(HELD, &url).spawn().expect("a child to hold a schema");
        let (held, said) = channel();
        let stderr = child.stderr.take().expect("the child's stderr");
        std::thread::spawn(move || {
            let _ = held.send(stderr_until_held(stderr));
        });
        let schema =
            held_or_killed(&said, &mut child).expect("the child did not hold a schema in time");
        let guard = runtime.block_on(tagged_session(&url, &schema));
        child.kill().expect("the child to be killed");
        child.wait().expect("the child to be gone");
        runtime.block_on(async {
            let mut conn = admin(&url).await;
            assert!(exists(&mut conn, &schema).await, "a killed run did not leave {schema} behind");
            guard.close().await.expect("the proof's session to close");
            wait_until_no_session_is_tagged(&mut conn, &schema).await;
        });
        let next = this_binary_running(ASKS, &url)
            .spawn()
            .expect("the next run")
            .wait()
            .expect("the next run to end");
        assert!(next.success(), "the next run failed");
        runtime.block_on(async {
            let mut conn = admin(&url).await;
            assert!(!exists(&mut conn, &schema).await, "the next run left {schema} behind");
        });
    }
}
