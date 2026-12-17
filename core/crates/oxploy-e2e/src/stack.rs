//! One clean environment, kept up for a browser suite (P01.S05).
//!
//! With `--stack` the runner brings an environment up as it does for a
//! scenario, adds what the admin's pages list, and then holds it: nothing runs
//! until the suite is done. `cd admin && bunx playwright test` starts it in
//! place of a web server and learns from one line where everything is
//! ([`Ready::line`]). The suite lets go of the stack by a signal or by closing
//! the stack's standard input: the first is what a Playwright that is done
//! sends, the second what one that exited leaves behind and what an ssh session
//! that ended leaves behind. The stack is removed either way.

use std::time::Instant;

use reqwest::header::CONTENT_TYPE;
use tokio::io::AsyncReadExt;

use crate::api::{CreateCompose, CreateDatabase, DatabaseKind, UpdateCompose};
use crate::env::{Env, Options};
use crate::nodes::Topology;
use crate::report::Out;
use crate::runner::with_problems;
use crate::scenarios::steps::{DB_PASSWORD, WHOAMI, accepted, image_app, project};
use crate::{E2eError, Failure};

/// The project the admin's pages list.
pub const PROJECT: &str = "browser";

/// An application in it, from a published image.
const APPLICATION: &str = "browser-app";

/// A compose in it, with raw text.
const COMPOSE: &str = "browser-compose";

/// A Postgres in it.
const DATABASE: &str = "browser-db";

/// What a browser suite needs to know about the stack.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Ready {
    /// Where the server under test answers a browser on this machine: its
    /// admin SPA and its API.
    pub url: String,
    /// The email the admin logs in with.
    pub email: String,
    /// The admin's password, made up for this run: the ready line is the one
    /// place it is written.
    pub password: String,
    /// The project the admin's pages list.
    pub project: String,
    /// An application in the project.
    pub application: String,
    /// A compose in the project.
    pub compose: String,
    /// A database in the project.
    pub database: String,
    /// The stack's data directory on this machine, where the proxies write their logs.
    pub data_dir: String,
    /// Where the proxy of the throwaway Docker host answers on this
    /// machine: send a request here with a Host header to reach an
    /// application through the proxy, as the scenarios do. Absent where the
    /// host published no web port; the ready line then carries no proxy field.
    pub proxy: Option<String>,
    /// Where the proxy answers TLS on this machine, for a spec that proves a
    /// custom certificate served on Caddy. Absent where the host published
    /// no TLS port; the ready line then carries no proxy_secure field.
    pub proxy_secure: Option<String>,
    /// Where the stack's S3 stand-in answers on this machine, for a
    /// destination a browser spec makes. Absent where no S3 port was
    /// published; the ready line then carries no s3 field.
    pub s3: Option<String>,
    /// Where the stack's Telegram stand-in answers on this machine, for a
    /// spec that proves a message lands in the thread of its event. Absent
    /// where the stand-in never started; the ready line then has no field.
    pub telegram: Option<String>,
    /// Where the fake GitHub of the run answers, for a spec that makes a
    /// preview of its pull request or installs an App on it. The ready line
    /// carries no field where it never started.
    pub github: Option<String>,
    /// Where the stack points the panel for the Cloudflare API of a DNS
    /// provider (`OXPLOY_DNS_API_BASE`), for a spec that makes a provider and
    /// its records against it. The ready line carries no field where it never
    /// started.
    pub dns: Option<String>,
    /// The issuer an SSO provider names so the auth service inside the
    /// throwaway host reaches the OpenID Connect stand-in. The ready line
    /// carries no field where the bridge network named no gateway.
    pub oidc: Option<String>,
}

impl Ready {
    /// The stack as it stands.
    #[must_use]
    pub fn of(env: &Env) -> Self {
        Self {
            url: env.url(),
            email: env.admin_email().to_owned(),
            password: env.admin_password().to_owned(),
            project: PROJECT.to_owned(),
            application: APPLICATION.to_owned(),
            compose: COMPOSE.to_owned(),
            database: DATABASE.to_owned(),
            data_dir: env.data_dir().display().to_string(),
            proxy: env.traefik().map(|addr| format!("http://{addr}")),
            proxy_secure: env.traefik_secure().map(|addr| format!("https://{addr}")),
            s3: env.s3().map(|addr| format!("http://{addr}")),
            telegram: env.telegram_stand_in_url(),
            github: env.fake_github().map(crate::fake_github::FakeGitHub::url),
            dns: env.cloudflare_stand_in_url(),
            oidc: env.oidc_issuer(),
        }
    }

    /// One line, `name=value` after `OXPLOY_E2E: stack ready`. The regex in
    /// `admin/playwright.config.ts` reads each value by its name. It carries
    /// the admin's password, so it is not for a log that others can read.
    #[must_use]
    pub fn line(&self) -> String {
        let line = format!(
            "OXPLOY_E2E: stack ready url={} email={} password={} project={} application={} compose={} database={} data_dir={}",
            self.url,
            self.email,
            self.password,
            self.project,
            self.application,
            self.compose,
            self.database,
            self.data_dir
        );
        let line = match &self.proxy {
            Some(proxy) => format!("{line} proxy={proxy}"),
            None => line,
        };
        let line = match &self.proxy_secure {
            Some(proxy_secure) => format!("{line} proxy_secure={proxy_secure}"),
            None => line,
        };
        let line = match &self.s3 {
            Some(s3) => format!("{line} s3={s3}"),
            None => line,
        };
        let line = match &self.telegram {
            Some(telegram) => format!("{line} telegram={telegram}"),
            None => line,
        };
        let line = match &self.github {
            Some(github) => format!("{line} github={github}"),
            None => line,
        };
        let line = match &self.dns {
            Some(dns) => format!("{line} dns={dns}"),
            None => line,
        };
        match &self.oidc {
            Some(oidc) => format!("{line} oidc={oidc}"),
            None => line,
        }
    }
}

/// Bring a stack up and hold it for a browser suite (see this module's
/// text). Returns the exit code: 0 when it was removed again without a trace,
/// 1 when it could not come up, or left something behind.
pub async fn hold(options: &Options, out: &Out) -> i32 {
    let started = Instant::now();
    let mut env = match Env::new(options, out.clone()) {
        Ok(env) => env,
        Err(error) => {
            out.line(format!("stack: FAIL ({error})"));
            return 1;
        }
    };
    out.line(format!(
        "run {}: oxploy {}, docker {}",
        env.run_id(),
        options.oxploy_bin.display(),
        options.docker_host
    ));
    out.line(
        "stack: one clean environment for a browser suite, kept up until the suite lets go of it",
    );

    if let Err(failure) = bring_up(&mut env).await {
        env.diagnostics().await;
        let problems = env.teardown().await;
        out.line(format!(
            "stack: FAIL ({}, {})",
            with_problems(&failure.message, &problems),
            env.check_summary()
        ));
        return 1;
    }
    let ready = Ready::of(&env);
    out.line(ready.line());

    let why = let_go().await;
    let held = started.elapsed().as_secs();
    out.line(format!("== The browser suite let go of the stack ({why}) after {held}s"));
    let problems = env.teardown().await;
    if problems.is_empty() {
        out.line(format!("stack: PASS, held for {held}s, {}", env.check_summary()));
        0
    } else {
        out.line(format!(
            "stack: FAIL (left behind: {}), {}",
            problems.join("; "),
            env.check_summary()
        ));
        1
    }
}

async fn bring_up(env: &mut Env) -> Result<(), Failure> {
    env.up(Topology::TwoNodes).await?;
    env.start_panel_forwarder().await?;
    // The remote node B is there for the tunnel, drain and remote-agent
    // controls; the connector a tunnel test starts is the fake image the
    // cloudflared_lifecycle scenario uses.
    let node_b = env.node(crate::nodes::Node::B)?.clone();
    crate::scenarios::steps::ensure_cloudflared_fake(&node_b).await?;
    if let Some(remote) = env.remote_container() {
        let drain_dir = env.data_dir().join("log-drain").to_string_lossy().into_owned();
        env.host_exec(&remote, &[], &["mkdir", "-p", &drain_dir]).await?;
    }
    // The traffic analytics browser test appends a closed-hour line to the
    // proxy's access log. The proxy runs as root in the throwaway host, so the
    // file is made writable by the test process before the proxy opens it.
    let access_log = env.data_dir().join("traefik").join("dynamic").join("access.log");
    if let Some(parent) = access_log.parent() {
        std::fs::create_dir_all(parent)
            .map_err(|e| Failure::new(format!("access log directory: {e}")))?;
    }
    std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(&access_log)
        .map_err(|e| Failure::new(format!("access log file: {e}")))?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&access_log, std::fs::Permissions::from_mode(0o666))
            .map_err(|e| Failure::new(format!("access log permissions: {e}")))?;
    }
    seed(env).await?;
    serves_the_spa(env).await
}

/// What the admin's pages list: a project with an application, a compose and
/// a database in it. None is deployed. The scenarios prove deploys; these
/// pages have to render with nothing running.
async fn seed(env: &mut Env) -> Result<(), Failure> {
    env.section("For the browser");
    // A local template catalog, so the Templates page lists a template without a
    // reachable registry (the listing refuses to serve the bundled catalog alone
    // while the registry is down and no local catalog exists).
    let templates_dir = env.data_dir().join("templates");
    std::fs::create_dir_all(&templates_dir)
        .map_err(|e| Failure::new(format!("local template catalog dir: {e}")))?;
    std::fs::write(
        templates_dir.join("meilisearch.json"),
        r#"{"id":"meilisearch","name":"Meilisearch","description":"Search engine, from the local catalog the browser stack seeds so the Templates page lists it without a registry.","version":"0.1.0","logo":"","links":{"github":"https://github.com/meilisearch/meilisearch"},"tags":["search"]}"#,
    )
    .map_err(|e| Failure::new(format!("local template catalog file: {e}")))?;
    env.pass("the stack has a local template catalog for its pages to list");
    // A pull request on the fake GitHub, so a browser spec makes a preview of
    // it: the sample repository with a Dockerfile serves `acme/api`, with the
    // `preview` branch its pull request builds.
    if let (Some(fake), Some(repo)) =
        (env.fake_github().cloned(), env.git_repo(crate::git::DOCKERFILE_REPO))
    {
        repo.add_branch("preview", repo.head());
        fake.add_repository("acme", "api", &repo);
        fake.grant("1001", "acme", "api");
        fake.add_pull(
            "acme",
            "api",
            7,
            crate::fake_github::PullConfig {
                title: "Preview change".to_owned(),
                head_ref: "preview".to_owned(),
                head_sha: repo.head().to_string(),
                head_full_name: "acme/api".to_owned(),
                base_ref: "main".to_owned(),
                author: "dev1".to_owned(),
            },
        );
        env.pass("the fake GitHub serves acme/api with pull request 7");
    }
    let api = env.api()?;
    let project = project(env, &api, PROJECT).await?;
    env.pass("the stack has a project for its pages to list");
    image_app(env, &api, &project, APPLICATION, WHOAMI).await?;
    env.pass("the stack has an application in the project");

    let compose = env.need_id(
        "compose id",
        api.create_compose(&CreateCompose {
            name: COMPOSE.to_owned(),
            project_id: project.clone(),
            compose_source_type: Some("raw".to_owned()),
            ..CreateCompose::default()
        })
        .await
        .map(|answer| answer.id),
    )?;
    let text = api
        .update_compose(
            &compose,
            &UpdateCompose { compose_content: format!("services:\n  web:\n    image: {WHOAMI}\n") },
        )
        .await?;
    accepted("compose text", &text)?;
    env.pass("the stack has a compose in the project");

    let environment = env.need_id(
        "environment id",
        async {
            Ok::<_, E2eError>(
                api.environments(&project)
                    .await?
                    .data
                    .into_iter()
                    .next()
                    .map_or_default(|environment| environment.id),
            )
        }
        .await,
    )?;
    env.need_id(
        "postgres id",
        api.create_database(
            DatabaseKind::Postgres,
            &CreateDatabase {
                name: DATABASE.to_owned(),
                app_name: DATABASE.to_owned(),
                database_name: Some("app".to_owned()),
                database_user: Some("app".to_owned()),
                database_password: DB_PASSWORD.to_owned(),
                environment_id: environment,
                ..CreateDatabase::default()
            },
        )
        .await
        .map(|answer| answer.id),
    )?;
    env.pass("the stack has a database in the project");
    Ok(())
}

/// How many characters of the script's first line a failure repeats.
const SCRIPT_LINE_CHARS: usize = 120;

/// An answer of the server under test.
struct Served {
    /// The status.
    status: u16,
    /// The `Content-Type`, empty when there was none.
    content_type: String,
    /// The body.
    body: String,
}

/// `GET <server><path>`.
///
/// # Errors
///
/// When the server cannot be reached.
async fn fetch(env: &Env, path: &str) -> Result<Served, E2eError> {
    let response = env.http().get(format!("{}{path}", env.url())).send().await?;
    let status = response.status().as_u16();
    let content_type = response
        .headers()
        .get(CONTENT_TYPE)
        .and_then(|value| value.to_str().ok())
        .unwrap_or_default()
        .to_owned();
    let body = response.text().await?;
    Ok(Served { status, content_type, body })
}

/// Why the answer to `GET /` is not the admin SPA's page, when it is not.
fn spa_problem(status: u16, content_type: &str, body: &str) -> Option<String> {
    const PAGE: &str = "<div id=\"app\"></div>";
    if status != 200 {
        return Some(format!("status {status}"));
    }
    if !content_type.starts_with("text/html") {
        return Some(format!("content type {content_type}, not text/html"));
    }
    if body.contains(PAGE) {
        return None;
    }
    // The product answers 200 with a notice when it finds no admin SPA. A browser would show it, and no suite could run on it.
    Some(if body.contains("Oxploy API is running") {
        String::from("the page is not the admin SPA: it says the admin SPA is not installed")
    } else {
        String::from("the page is not the admin SPA")
    })
}

/// The script the admin SPA's page starts with.
fn entry_script(page: &str) -> Option<&str> {
    let script = page.split("<script").nth(1)?;
    let start = script.find("src=\"")? + "src=\"".len();
    let end = script[start..].find('"')? + start;
    Some(&script[start..end])
}

/// Whether the server under test serves the admin SPA: its page, and the
/// script that starts it. Without them the stack is of no use to a browser.
async fn serves_the_spa(env: &mut Env) -> Result<(), Failure> {
    let page = fetch(env, "/").await?;
    let label = "the server serves the admin SPA";
    let problem = spa_problem(page.status, &page.content_type, &page.body);
    env.is(label, problem.is_none(), || problem.clone().unwrap_or_default());
    if let Some(problem) = problem {
        return Err(Failure::new(format!("{label}: {problem}")));
    }
    let script =
        env.need("the script the admin SPA's page starts with", entry_script(&page.body))?;
    let answer = fetch(env, script).await?;
    let label = "the SPA's entry script is served";
    let served = answer.status == 200 && answer.content_type.contains("javascript");
    env.is(label, served, || {
        let first = answer.body.lines().next().unwrap_or_default();
        format!(
            "{script} answers {} as {}: {}",
            answer.status,
            answer.content_type,
            first.chars().take(SCRIPT_LINE_CHARS).collect::<String>()
        )
    });
    if served { Ok(()) } else { Err(Failure::new(label)) }
}

/// Resolve when the suite is done with the stack, and say how it let go.
async fn let_go() -> &'static str {
    let mut input = tokio::io::stdin();
    let mut nothing = Vec::new();
    tokio::select! {
        how = crate::signal::signal() => how,
        // Cancel safe: nothing is ever written to this input, so a read that is dropped loses nothing; only its end matters.
        _ = input.read_to_end(&mut nothing) => "by closing its standard input",
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::env::{Env, Options, bind};
    use crate::report::Out;
    use std::io::{BufRead, BufReader};
    use std::net::SocketAddr;
    use std::path::Path;
    use std::process::{Child, Command, Stdio};
    use std::sync::mpsc::{Receiver, channel};
    use std::time::{Duration, Instant};

    #[cfg(unix)]
    use std::os::unix::process::CommandExt;

    /// The line `admin/tests/e2e-stack.test.ts` reads with the regex of
    /// `admin/playwright.config.ts`: both sides are held to this text. Its
    /// password is an example: the stack's own is made up for each run, and
    /// this line is the one place it is written.
    const LINE: &str = "OXPLOY_E2E: stack ready url=http://127.0.0.1:3000 email=admin@example.com \
                        password=made-up-for-this-line project=browser application=browser-app \
                        compose=browser-compose database=browser-db data_dir=/tmp/oxploy-e2e-data proxy=http://127.0.0.1:8080 proxy_secure=https://127.0.0.1:8443 s3=http://127.0.0.1:8333 \
                        telegram=http://127.0.0.1:8443 github=http://127.0.0.1:9001 dns=http://127.0.0.1:9002 \
                        oidc=http://172.17.0.1:9003";

    fn stand_in(bind: Option<&str>, admin_dir: Option<&Path>) -> (Options, tempfile::TempDir) {
        let root = tempfile::tempdir().unwrap();
        let options = Options {
            work_root: root.path().join("runs"),
            bind: bind.and_then(|bind| bind.parse().ok()),
            admin_dir: admin_dir.map(Path::to_path_buf),
            ..Options::stand_in()
        };
        (options, root)
    }

    /// What follows `flag` in the server's arguments.
    fn flag<'a>(args: &'a [String], flag: &str) -> Option<&'a str> {
        args.windows(2).find(|pair| pair[0] == flag).map(|pair| pair[1].as_str())
    }

    /// The value of `name` in a ready line: what follows its `=`, up to the
    /// next space. That is the part the regex in `admin/playwright.config.ts`
    /// reads.
    fn value_of<'a>(line: &'a str, name: &str) -> &'a str {
        let start = line.find(&format!("{name}=")).unwrap() + name.len() + 1;
        let end = line[start..].find(' ').map_or(line.len(), |space| start + space);
        &line[start..end]
    }

    #[test]
    fn a_ready_line_carries_what_a_browser_suite_needs() {
        let (options, _root) = stand_in(Some("0.0.0.0:3000"), None);
        let (out, _) = Out::buffer();
        let env = Env::new(&options, out).unwrap();
        let mut ready = Ready::of(&env);
        // A stand-in environment never starts its Docker host, so it has no
        // published proxy port; the fixture's is the one a real stack carries.
        ready.data_dir = "/tmp/oxploy-e2e-data".to_owned();
        ready.proxy = Some("http://127.0.0.1:8080".to_owned());
        ready.proxy_secure = Some("https://127.0.0.1:8443".to_owned());
        ready.s3 = Some("http://127.0.0.1:8333".to_owned());
        ready.telegram = Some("http://127.0.0.1:8443".to_owned());
        ready.github = Some("http://127.0.0.1:9001".to_owned());
        ready.dns = Some("http://127.0.0.1:9002".to_owned());
        ready.oidc = Some("http://172.17.0.1:9003".to_owned());
        // The password is the one this run made up, and the line carries it whole: the browser
        // suite has no other way to learn it.
        assert_eq!(ready.password, env.admin_password());
        assert_eq!(value_of(&ready.line(), "password"), env.admin_password());
        // Every other field is where the fixture has it.
        let fixture = format!("password={}", value_of(LINE, "password"));
        assert_eq!(ready.line(), LINE.replace(&fixture, &format!("password={}", ready.password)));
        // One line, and no field that a space could end early.
        assert!(!LINE.contains('\n'));
        for field in LINE.split(' ').skip(3) {
            let (name, value) = field.split_once('=').unwrap();
            assert!(!name.is_empty() && !value.is_empty(), "{field}");
        }
    }

    #[test]
    fn the_server_listens_where_it_was_bound_and_is_reached_on_loopback() {
        let (options, _root) = stand_in(Some("0.0.0.0:20080"), Some(Path::new("/repo/admin/dist")));
        let (out, _) = Out::buffer();
        let env = Env::new(&options, out).unwrap();
        assert_eq!(env.url(), "http://127.0.0.1:20080");
        assert_eq!(env.api_base(), "http://127.0.0.1:20080/api/v1/");
        let args = env.server_args();
        assert_eq!(args.first().map(String::as_str), Some("serve"));
        assert_eq!(flag(&args, "--bind"), Some("0.0.0.0:20080"));
        assert_eq!(flag(&args, "--admin-url"), Some("http://localhost:20080"));
        assert_eq!(flag(&args, "--admin-dir"), Some("/repo/admin/dist"));
        assert_eq!(flag(&args, "--data-dir"), Some(env.work_dir().join("data").to_str().unwrap()));

        // With neither setting, as every scenario has it: a free loopback port, and the SPA
        // where the product looks for it itself.
        let (options, _root) = stand_in(None, None);
        let (out, _) = Out::buffer();
        let env = Env::new(&options, out).unwrap();
        let args = env.server_args();
        assert_eq!(
            flag(&args, "--bind"),
            Some(
                format!(
                    "0.0.0.0:{}",
                    env.url().trim_start_matches("http://").rsplit(':').next().unwrap_or_default()
                )
                .as_str()
            )
        );
        let admin_url = env.url().replace("127.0.0.1", "localhost");
        assert_eq!(flag(&args, "--admin-url"), Some(admin_url.as_str()));
        assert!(flag(&args, "--admin-dir").is_none());
    }

    #[test]
    fn a_bind_is_an_address_with_a_port_or_nothing() {
        assert_eq!(bind(None).unwrap(), None);
        // Blank is no bind: an empty dispatch input passes through as one.
        assert_eq!(bind(Some("")).unwrap(), None);
        assert_eq!(bind(Some("  ")).unwrap(), None);
        assert_eq!(
            bind(Some("0.0.0.0:20080")).unwrap(),
            Some("0.0.0.0:20080".parse::<SocketAddr>().unwrap())
        );
        for value in ["0.0.0.0:0", "localhost:20080", "20080"] {
            let error = bind(Some(value)).unwrap_err().to_string();
            assert!(error.contains("OXPLOY_E2E_BIND") && error.contains(value), "{error}");
        }
    }

    #[test]
    fn the_spa_is_known_by_its_page_and_not_by_the_notice_of_a_missing_one() {
        assert_eq!(spa_problem(200, "text/html; charset=utf-8", "<div id=\"app\"></div>"), None);
        // The product answers 200 with this page when it finds no admin SPA: a browser would see it, and no suite.
        assert_eq!(
            spa_problem(200, "text/html; charset=utf-8", "<h1>Oxploy API is running</h1>")
                .as_deref(),
            Some("the page is not the admin SPA: it says the admin SPA is not installed")
        );
        assert_eq!(spa_problem(404, "text/plain", "Not Found").as_deref(), Some("status 404"));
        assert_eq!(
            spa_problem(200, "application/json", "{}").as_deref(),
            Some("content type application/json, not text/html")
        );
        assert_eq!(
            spa_problem(200, "text/html", "<h1>something else</h1>").as_deref(),
            Some("the page is not the admin SPA")
        );
    }

    #[test]
    fn the_script_the_page_starts_with_is_found_in_the_page() {
        let page = "<!doctype html>\n<html lang=\"en\">\n\t<body>\n\t\t<div id=\"app\"></div>\n\t\t\
                    <script type=\"module\" crossorigin src=\"/assets/index-BV6LuEMf.js\"></script>\n\t</body>\n</html>\n";
        assert_eq!(entry_script(page), Some("/assets/index-BV6LuEMf.js"));
        // A page with no script names none, as one whose script is inline.
        assert_eq!(entry_script("<div id=\"app\"></div>"), None);
        assert_eq!(entry_script("<script>let inline = true;</script>"), None);
    }

    #[tokio::test]
    async fn a_stack_that_cannot_start_says_why_and_removes_what_it_made() {
        let (options, root) = stand_in(None, None);
        let (out, written) = Out::buffer();
        let code = hold(&options, &out).await;
        assert_eq!(code, 1);
        let text = String::from_utf8(written.lock().unwrap().clone()).unwrap();
        assert!(text.contains("stack: FAIL (") && text.contains("docker"), "{text}");
        assert!(
            !text.contains("stack ready"),
            "a browser must not be pointed at a stack that is not there: {text}"
        );
        assert!(text.contains("Teardown removed 0 container(s)"), "{text}");
        assert_eq!(std::fs::read_dir(root.path().join("runs")).unwrap().count(), 0);
    }
    // A remote stack over ssh says that it was removed (P01.S17, TST-024).
    //
    // Playwright ends its web server with SIGTERM to the process group
    // (`gracefulShutdown` in `admin/playwright.config.ts`). Over ssh that
    // signal must not end the ssh session: the recipe owns the wait instead.
    // It holds the remote stack's stdin behind a feeder it stops on SIGTERM
    // or SIGINT, so the remote stack sees the end of its standard input,
    // tears itself down, and prints its last lines through ssh, which the
    // caller reads before the recipe exits with the remote stack's own
    // status. These tests need no Docker and no network: a stand-in ssh runs
    // the remote command locally, and a stand-in remote runner prints the
    // ready line, then waits for the end of its standard input before it
    // prints the teardown line and `stack: PASS`. The stand-in runner has
    // no signal trap, so a SIGTERM that reached it would kill it without
    // those lines: only the end of its standard input, with a marker file
    // written then, proves the path the recipe is meant to take.
    const SSH_LIMIT: Duration = Duration::from_secs(20);

    #[derive(Clone, Copy, Debug)]
    enum HowLetGo {
        GroupSignal,
        RecipeSignal,
        ClosingStdin,
    }

    fn write_executable(path: &Path, text: &str) {
        std::fs::write(path, text).unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o755)).unwrap();
        }
    }

    /// The two stand-ins: an ssh that runs its remote command where it
    /// stands, and a remote runner that holds until its standard input ends.
    fn ssh_stand_ins(work: &Path) -> (std::path::PathBuf, std::path::PathBuf) {
        let ssh = work.join("fake-ssh");
        write_executable(
            &ssh,
            "#!/usr/bin/env bash\nfor last; do :; done\nexec bash -c \"$last\"\n",
        );
        let runner = work.join("fake-runner");
        write_executable(
            &runner,
            "#!/usr/bin/env bash\n\
             printf 'run fake-remote\\n'\n\
             printf 'OXPLOY_E2E: stack ready url=http://127.0.0.1:20080 email=admin@example.com password=abc project=browser application=browser-app compose=browser-compose database=browser-db\\n'\n\
             cat > /dev/null && printf 'eof\\n' > \"$FAKE_MARKER\"\n\
             printf '== Teardown removed 3 container(s) and 0 network(s)\\n'\n\
             printf 'stack: PASS, held for 1s\\n'\n",
        );
        (ssh, runner)
    }

    fn send_signal(pid: u32, group: bool, name: &str) {
        let target = if group { format!("-{pid}") } else { pid.to_string() };
        let status = Command::new("kill")
            .args([format!("-{name}"), "--".to_owned(), target.clone()])
            .status()
            .unwrap();
        assert!(status.success(), "kill -{name} {target} failed");
    }

    fn kill_group(child: &Child) {
        let _ = Command::new("kill").args(["-KILL", "--", &format!("-{}", child.id())]).status();
        let _ = Command::new("kill").args(["-KILL", "--", &child.id().to_string()]).status();
    }

    fn lines_until(channel: &Receiver<String>, until: impl Fn(&str) -> bool) -> Vec<String> {
        let mut lines = Vec::new();
        let deadline = Instant::now() + SSH_LIMIT;
        loop {
            let now = Instant::now();
            assert!(now < deadline, "nothing more came within {SSH_LIMIT:?}; got: {lines:?}");
            match channel.recv_timeout(deadline - now) {
                Ok(line) => {
                    let done = until(&line);
                    lines.push(line);
                    if done {
                        return lines;
                    }
                }
                Err(error) => {
                    panic!(
                        "the recipe's output ended before what was waited for: {error}; got: {lines:?}"
                    )
                }
            }
        }
    }

    fn run_remote_stack(how: HowLetGo) -> (i32, Vec<String>, String) {
        let work = tempfile::tempdir().unwrap();
        let (ssh, runner) = ssh_stand_ins(work.path());
        let marker = work.path().join("saw-eof");
        let script =
            Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../scripts/e2e-ssh-stack.sh");
        let mut command = Command::new("bash");
        command
            .arg(&script)
            .arg(&runner)
            .arg(work.path().join("oxploy"))
            .arg(" ")
            .arg("--stack")
            .env("OXPLOY_E2E_SSH", &ssh)
            .env("FAKE_MARKER", &marker)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        #[cfg(unix)]
        command.process_group(0);
        let mut child = command.spawn().unwrap();
        let pid = child.id();
        let stdin = child.stdin.take().unwrap();
        let stdout = BufReader::new(child.stdout.take().unwrap());
        let (sent, received) = channel();
        std::thread::spawn(move || {
            for line in stdout.lines() {
                match line {
                    Ok(line) => {
                        if sent.send(line).is_err() {
                            return;
                        }
                    }
                    Err(_) => return,
                }
            }
        });

        let mut lines = lines_until(&received, |line| line.contains("stack ready"));
        match how {
            HowLetGo::GroupSignal => send_signal(pid, true, "TERM"),
            HowLetGo::RecipeSignal => send_signal(pid, false, "TERM"),
            HowLetGo::ClosingStdin => drop(stdin),
        }
        // The rest of the output, to the end of the pipe.
        let deadline = Instant::now() + SSH_LIMIT;
        loop {
            let now = Instant::now();
            if now >= deadline {
                kill_group(&child);
                panic!("the recipe did not end within {SSH_LIMIT:?} after {how:?}; got: {lines:?}");
            }
            match received.recv_timeout(deadline - now) {
                Ok(line) => lines.push(line),
                Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => break,
                Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {
                    kill_group(&child);
                    panic!(
                        "the recipe did not end within {SSH_LIMIT:?} after {how:?}; got: {lines:?}"
                    );
                }
            }
        }
        let status = match child.wait() {
            Ok(status) => status,
            Err(error) => {
                kill_group(&child);
                panic!("waiting for the recipe: {error}");
            }
        };
        let code = status.code().unwrap_or(-1);
        let at_eof = std::fs::read_to_string(&marker).unwrap_or_default();
        (code, lines, at_eof)
    }

    fn held_remote_stack(how: HowLetGo) {
        let (code, lines, at_eof) = run_remote_stack(how);
        let shown = lines.join("\n");
        assert_eq!(
            at_eof, "eof\n",
            "the remote stack never saw the end of its stdin after {how:?}:\n{shown}"
        );
        assert_eq!(
            code, 0,
            "the recipe did not exit with the remote stack's 0 after {how:?}:\n{shown}"
        );
        let ready = lines.iter().position(|line| line.contains("stack ready"));
        let removed =
            lines.iter().position(|line| line.contains("== Teardown removed 3 container(s)"));
        let pass = lines.iter().position(|line| line == "stack: PASS, held for 1s");
        assert!(
            ready.is_some() && removed.is_some() && pass.is_some(),
            "the stack's lines are not all there:\n{shown}"
        );
        assert!(
            ready < removed && removed < pass,
            "the teardown line does not stand between the ready line and stack: PASS:\n{shown}"
        );
        assert_eq!(
            lines.last().map(String::as_str),
            Some("stack: PASS, held for 1s"),
            "the run did not end with the removal said and passed:\n{shown}"
        );
    }

    #[test]
    fn a_group_sigterm_ends_a_remote_stack_with_its_last_lines_and_zero() {
        held_remote_stack(HowLetGo::GroupSignal);
    }

    #[test]
    fn a_sigterm_to_the_recipe_alone_ends_a_remote_stack_the_same_way() {
        held_remote_stack(HowLetGo::RecipeSignal);
    }

    #[test]
    fn closing_the_recipes_stdin_ends_a_remote_stack_the_same_way() {
        held_remote_stack(HowLetGo::ClosingStdin);
    }
}
