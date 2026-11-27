#![allow(clippy::unwrap_used, clippy::expect_used)]
//! Whether libtest counts a test as passed is decided outside the test, so each
//! proof here runs this binary again as a child and reads what came back.

use std::io::{Read, Write};
use std::net::TcpListener;
use std::process::Command;
use std::time::Duration;

use oxploy_test_support::containers::{
    DATABASE_URL_ENV, REQUIRE_DATABASE_ENV, shared_database_url,
};
use oxploy_test_support::db::create_test_db_core;
use oxploy_test_support::skip_without_database;

const CHILD_ENV: &str = "OXPLOY_TEST_SKIP_PROOF_CHILD";

const GOES_UNRUN: &str = "a_database_test_goes_unrun_and_says_why_when_no_postgres_answers";
const REQUIRED: &str = "a_required_database_fails_the_test_instead_of_letting_it_go_unrun";
const LIVE: &str = "a_live_database_does_not_make_a_test_go_unrun";
const LOG_FILE: &str = "the_skip_message_is_appended_to_a_log_file_not_written_over_its_start";

fn in_child(proof: &str) -> bool {
    std::env::var_os(CHILD_ENV).is_some_and(|value| value == proof)
}

/// This binary again, running one test by its exact name, with nothing of this run's
/// surroundings kept: not the mark of a proof's inner half, and not a requirement.
fn one_test(test: &'static str) -> Command {
    let mut command = Command::new(std::env::current_exe().expect("this test binary"));
    command
        .args(["--exact", test, "--test-threads=1"])
        .env_remove(CHILD_ENV)
        .env_remove(REQUIRE_DATABASE_ENV);
    command
}

fn child_command(proof: &'static str) -> Command {
    let mut command = one_test(proof);
    command.env(CHILD_ENV, proof);
    command
}

fn url_of_a_port_nothing_listens_on() -> (String, u16) {
    let listener = TcpListener::bind("127.0.0.1:0").expect("a loopback port");
    let port = listener.local_addr().expect("its address").port();
    drop(listener);
    (format!("postgres://oxploy@127.0.0.1:{port}/oxploy_test"), port)
}

const PASSWORD: &str = "hunter2";

fn locked_url_of_a_port_nothing_listens_on() -> (String, u16) {
    let (url, port) = url_of_a_port_nothing_listens_on();
    (url.replacen("oxploy@", &format!("oxploy:{PASSWORD}@"), 1), port)
}

#[tokio::test]
async fn a_database_test_goes_unrun_and_says_why_when_no_postgres_answers() {
    if in_child(GOES_UNRUN) {
        if skip_without_database().await {
            return;
        }
        let _db = create_test_db_core().await;
        return;
    }
    let (url, port) = url_of_a_port_nothing_listens_on();
    let output = child_command(GOES_UNRUN).env(DATABASE_URL_ENV, &url).output().expect("the child");
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        output.status.success(),
        "the child failed instead of going unrun:\n{}{stderr}",
        String::from_utf8_lossy(&output.stdout)
    );
    for expected in [
        "SKIPPED".to_owned(),
        format!("127.0.0.1:{port}"),
        DATABASE_URL_ENV.to_owned(),
        REQUIRE_DATABASE_ENV.to_owned(),
        format!("SKIP {GOES_UNRUN}"),
    ] {
        assert!(
            stderr.contains(&expected),
            "the child's stderr does not say {expected:?}:\n{stderr}"
        );
    }
}

#[tokio::test]
async fn a_required_database_fails_the_test_instead_of_letting_it_go_unrun() {
    if in_child(REQUIRED) {
        if skip_without_database().await {
            return;
        }
        let _db = create_test_db_core().await;
        return;
    }
    let (url, port) = url_of_a_port_nothing_listens_on();
    let output = child_command(REQUIRED)
        .env(DATABASE_URL_ENV, &url)
        .env(REQUIRE_DATABASE_ENV, "1")
        .output()
        .expect("the child");
    let said = format!(
        "{}{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(!output.status.success(), "a required database let the test go unrun:\n{said}");
    assert!(!said.contains("SKIPPED"), "a required database was skipped:\n{said}");
    assert!(
        said.contains(&format!("127.0.0.1:{port}")) && said.contains(DATABASE_URL_ENV),
        "the failure does not say which database was missing:\n{said}"
    );
}

#[tokio::test]
async fn a_live_database_does_not_make_a_test_go_unrun() {
    if in_child(LIVE) {
        assert!(!skip_without_database().await, "a live database was reported as missing");
        return;
    }
    let url = if let Some(url) = live_override().await {
        url
    } else {
        if skip_without_database().await {
            return;
        }
        shared_database_url().await
    };
    let output = child_command(LIVE).env(DATABASE_URL_ENV, &url).output().expect("the child");
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(output.status.success(), "{}{stderr}", String::from_utf8_lossy(&output.stdout));
    assert!(!stderr.contains("SKIP"), "a live database made a test go unrun:\n{stderr}");
}

/// How long the proof's own attempt waits for the override's server: as long as the harness gives one.
const OWN_ATTEMPT: Duration = Duration::from_secs(5);

/// The URL `OXPLOY_TEST_DATABASE_URL` names, once this proof has seen its server answer.
/// The harness is not asked: one that reports a live server as missing must fail the proof, not excuse it.
async fn live_override() -> Option<String> {
    use sea_orm::sqlx::Connection;

    let url = std::env::var(DATABASE_URL_ENV).ok()?;
    let attempt =
        tokio::time::timeout(OWN_ATTEMPT, sea_orm::sqlx::PgConnection::connect(&url)).await;
    attempt.is_ok_and(|connected| connected.is_ok()).then_some(url)
}

#[test]
fn the_live_database_proof_says_why_when_its_url_names_a_server_that_does_not_answer() {
    let (url, port) = locked_url_of_a_port_nothing_listens_on();
    let output = one_test(LIVE).env(DATABASE_URL_ENV, &url).output().expect("the proof");
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        output.status.success(),
        "the proof failed instead of going unrun:\n{}{stderr}",
        String::from_utf8_lossy(&output.stdout)
    );
    for expected in [
        "SKIPPED".to_owned(),
        format!("127.0.0.1:{port}"),
        DATABASE_URL_ENV.to_owned(),
        REQUIRE_DATABASE_ENV.to_owned(),
        format!("SKIP {LIVE}"),
    ] {
        assert!(
            stderr.contains(&expected),
            "the proof went unrun without saying {expected:?}:\n{stderr}"
        );
    }
    assert!(!stderr.contains(PASSWORD), "the proof printed the password:\n{stderr}");
}

#[test]
fn a_required_database_fails_the_live_database_proof_instead_of_letting_it_pass() {
    let (url, port) = locked_url_of_a_port_nothing_listens_on();
    let output = one_test(LIVE)
        .env(DATABASE_URL_ENV, &url)
        .env(REQUIRE_DATABASE_ENV, "1")
        .output()
        .expect("the proof");
    let said = format!(
        "{}{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(
        !output.status.success(),
        "a required database let the live-database proof pass without one:\n{said}"
    );
    assert!(!said.contains("SKIPPED"), "a required database skipped the proof:\n{said}");
    assert!(
        said.contains(&format!("127.0.0.1:{port}")) && said.contains(DATABASE_URL_ENV),
        "the failure does not say which database was missing:\n{said}"
    );
    assert!(!said.contains(PASSWORD), "the failure printed the password:\n{said}");
}

/// What a child wrote to one pipe, read on a thread of its own so that the child
/// never waits on a full one.
fn drained(pipe: impl Read + Send + 'static) -> std::thread::JoinHandle<Vec<u8>> {
    std::thread::spawn(move || {
        let mut pipe = pipe;
        let mut said = Vec::new();
        pipe.read_to_end(&mut said).expect("what the child said");
        said
    })
}

#[test]
fn the_live_database_proof_gives_up_on_a_server_that_never_answers_and_says_why() {
    use std::process::Stdio;
    use std::time::Instant;

    // The listener's queue takes the proof's connection, and nothing ever reads it.
    let listener = TcpListener::bind("127.0.0.1:0").expect("a loopback port");
    let port = listener.local_addr().expect("its address").port();
    let mut proof = one_test(LIVE)
        .env(DATABASE_URL_ENV, format!("postgres://oxploy@127.0.0.1:{port}/oxploy_test"))
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("the proof");
    let stdout = drained(proof.stdout.take().expect("the proof's stdout"));
    let stderr = drained(proof.stderr.take().expect("the proof's stderr"));
    let deadline = Instant::now() + Duration::from_secs(30);
    let ended = loop {
        if let Some(status) = proof.try_wait().expect("to ask the proof") {
            break Some(status);
        }
        if Instant::now() >= deadline {
            proof.kill().expect("the proof");
            proof.wait().expect("the proof");
            break None;
        }
        std::thread::sleep(Duration::from_millis(100));
    };
    let stdout = stdout.join().expect("the proof's stdout");
    let stderr = stderr.join().expect("the proof's stderr");
    let stderr = String::from_utf8_lossy(&stderr);
    let waiting =
        format!("the proof was still waiting on a server that never answers 30 s on:\n{stderr}");
    let status = ended.expect(&waiting);
    assert!(
        status.success(),
        "the proof failed instead of going unrun:\n{}{stderr}",
        String::from_utf8_lossy(&stdout)
    );
    for expected in
        [format!("SKIP {LIVE}"), format!("127.0.0.1:{port}"), "nothing came back".to_owned()]
    {
        assert!(
            stderr.contains(&expected),
            "the proof's stderr does not say {expected:?}:\n{stderr}"
        );
    }
}

#[tokio::test]
async fn the_skip_message_is_appended_to_a_log_file_not_written_over_its_start() {
    if in_child(LOG_FILE) {
        if skip_without_database().await {
            return;
        }
        let _db = create_test_db_core().await;
        return;
    }
    let (url, _) = url_of_a_port_nothing_listens_on();
    let mut log = tempfile::NamedTempFile::new().expect("a log file");
    log.write_all(b"already in the log\n").expect("the first line of the log");
    let output = child_command(LOG_FILE)
        .env(DATABASE_URL_ENV, &url)
        .stderr(log.as_file().try_clone().expect("the log for the child"))
        .output()
        .expect("the child");
    let written = std::fs::read_to_string(log.path()).expect("the log");
    assert!(output.status.success(), "{}", String::from_utf8_lossy(&output.stdout));
    assert!(
        written.starts_with("already in the log\n"),
        "the child wrote over the start of the log:\n{written}"
    );
    for expected in ["SKIPPED".to_owned(), format!("SKIP {LOG_FILE}")] {
        assert!(written.contains(&expected), "the log does not say {expected:?}:\n{written}");
    }
}
