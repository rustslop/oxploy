//! Steps more than one scenario takes. A scenario records its own checks;
//! these do the work, and stop the scenario when a prerequisite is missing.

use std::future::Future;
use std::time::{Duration, Instant};

use tokio::sync::watch;
use tokio::time::sleep;

use crate::E2eError;
use crate::Failure;
use crate::api::{
    ApiClient, ApplicationAction, CreateApplication, CreateDatabase, CreateDomain, DatabaseKind,
    DeploymentKind, Response, SaveGitProvider, Source, UpdateCompose,
};
use crate::docker::{ContainerExit, ExecResult};
use crate::env::{Env, route_once};

/// An image that answers every request with its headers: small, and it needs no build.
pub const WHOAMI: &str = "traefik/whoami:v1.10";

/// The first line of what the [`WHOAMI`] image answers: proof that the
/// container answered, not the proxy.
pub const WHOAMI_ANSWERS: &str = "Hostname:";

/// The password of every database the scenarios deploy.
pub const DB_PASSWORD: &str = "S3cretPw1";

/// How long a request that deploys a database may take.
///
/// It pulls the image before it answers, which took 187 s for `mariadb:11` on a loaded Docker
/// test bed (software-emulated VM) and more than 300 s for `mysql:8`.
pub const DATABASE_DEPLOY: Duration = Duration::from_mins(15);

/// How long a database may take to answer with its credentials once its container has started.
///
/// On that bed it took 72 s on a quiet host and 281 s under load.
pub const DATABASE_READY: Duration = Duration::from_mins(10);

/// The status the proxy answers a host it has no route for.
pub const NOT_ROUTED: u16 = 404;

/// Fewer requests than this during a redeploy proves nothing: the loop
/// would have asked only a handful of times.
pub const MIN_REQUESTS: usize = 10;

/// An application a scenario created.
#[derive(Debug, Clone)]
pub struct App {
    /// Its identifier at the API.
    pub id: String,
    /// Its name, which is also its Docker service's with `oxploy-` in front.
    pub name: String,
}

impl App {
    /// The Docker service that runs it.
    #[must_use]
    pub fn service(&self) -> String {
        format!("oxploy-{}", self.name)
    }

    /// The host a scenario gives it on the proxy.
    #[must_use]
    pub fn host(&self) -> String {
        format!("{}.e2e.test", self.name)
    }
}

/// Stop the scenario when the server did not do what was asked of it: the
/// next steps would report false results.
pub fn accepted(what: &str, response: &Response) -> Result<(), Failure> {
    if is_accepted(response) {
        return Ok(());
    }
    Err(Failure::new(format!("{what}: {}", response.problem())))
}

/// Whether a server answer says the request was accepted: a 2xx status.
fn is_accepted(response: &Response) -> bool {
    (200..300).contains(&response.code())
}

/// Create a project for the scenario.
pub async fn project(env: &Env, api: &ApiClient, name: &str) -> Result<String, Failure> {
    env.need_id("project id", api.create_project(name).await.map(|answer| answer.id))
}

/// Create an application that runs a published image.
pub async fn image_app(
    env: &Env,
    api: &ApiClient,
    project: &str,
    name: &str,
    image: &str,
) -> Result<App, Failure> {
    let application = env.need_id(
        "application id",
        api.create_application(&CreateApplication {
            name: name.to_owned(),
            project_id: project.to_owned(),
            source_type: Some(Source::Docker),
            docker_image: Some(image.to_owned()),
            ..CreateApplication::default()
        })
        .await
        .map(|application| application.id),
    )?;
    Ok(App { id: application, name: name.to_owned() })
}

/// Create an application that builds from one of the runner's Git
/// repositories, with the branch it serves.
pub async fn git_app(
    env: &Env,
    api: &ApiClient,
    project: &str,
    name: &str,
    build_type: &str,
    url: &str,
) -> Result<App, Failure> {
    let application = env.need_id(
        "application id",
        api.create_application(&CreateApplication {
            name: name.to_owned(),
            project_id: project.to_owned(),
            build_type: Some(build_type.to_owned()),
            source_type: Some(Source::Git),
            ..CreateApplication::default()
        })
        .await
        .map(|application| application.id),
    )?;
    let app = App { id: application, name: name.to_owned() };
    let source = api
        .save_git_provider(
            &app.id,
            &SaveGitProvider {
                custom_git_url: url.to_owned(),
                custom_git_branch: crate::git::BRANCH.to_owned(),
                custom_git_build_path: "/".to_owned(),
            },
        )
        .await?;
    accepted("Git source", &source)?;
    Ok(app)
}

/// Give an application a domain on the proxy's port 80.
pub async fn add_domain(api: &ApiClient, app: &App, host: &str) -> Result<(), Failure> {
    let response = api
        .create_domain(&CreateDomain {
            host: host.to_owned(),
            https: false,
            port: Some(80),
            certificate_type: "none".to_owned(),
            application_id: Some(app.id.clone()),
            ..CreateDomain::default()
        })
        .await?;
    accepted(&format!("domain {host}"), &response)
}

/// Deploy an application and wait for its deployment to end. Returns the
/// deployment's status, or `timeout` when it never did.
pub async fn deploy(env: &Env, api: &ApiClient, app: &App) -> Result<String, Failure> {
    let response = api.application(&app.id, ApplicationAction::Deploy).await?;
    accepted("deploy", &response)?;
    // 200 rounds of about three seconds: a builder that pulls its toolchain
    // (Nixpacks, Railpack, pack) on the software-emulated test bed is
    // minutes, not seconds. Fast deploys return as soon as they end.
    env.wait_deploy(DeploymentKind::Application, &app.id, 200).await
}

/// Deploy `app` and wait much longer for it.
///
/// A builder that pulls its toolchain on the software-emulated test bed
/// (Nixpacks' nix-env, Railpack's frontend, pack's builder image) is still
/// running at ten minutes. 600 rounds of about three seconds is half an hour.
pub async fn deploy_long(env: &Env, api: &ApiClient, app: &App) -> Result<String, Failure> {
    let response = api.application(&app.id, ApplicationAction::Deploy).await?;
    accepted("deploy", &response)?;
    env.wait_deploy(DeploymentKind::Application, &app.id, 600).await
}

/// Deploy `app` and wait until its host answers 200 through the proxy. A
/// deploy that does not end in `done` stops the scenario: what follows
/// would report false results.
pub async fn deploy_and_serve(env: &Env, api: &ApiClient, app: &App) -> Result<u16, Failure> {
    let status = deploy(env, api, app).await?;
    if status != "done" {
        return Err(env.abort(format!("the deploy of {} ended as {status}", app.name)));
    }
    // A task takes a few seconds to start, and the proxy a moment to see it.
    let _ = env.wait_service(&app.service(), "1/1", 15).await?;
    Ok(env.wait_route(&app.host(), 200, 15).await)
}

/// Give one service of a compose stack a domain on the proxy's port 80.
pub async fn stack_domain(
    api: &ApiClient,
    stack: &str,
    service: &str,
    host: &str,
) -> Result<(), Failure> {
    let response = api
        .create_domain(&CreateDomain {
            host: host.to_owned(),
            https: false,
            port: Some(80),
            certificate_type: "none".to_owned(),
            compose_id: Some(stack.to_owned()),
            service_name: Some(service.to_owned()),
            ..CreateDomain::default()
        })
        .await?;
    accepted(&format!("domain {host}"), &response)
}

/// A self-signed certificate made with `openssl` on the runner machine:
/// `(chain PEM, key PEM, SHA-256 fingerprint without colons, lowercase)`.
pub fn self_signed_cert(
    env: &Env,
    name: &str,
    cn: &str,
) -> Result<(String, String, String), Failure> {
    let dir = env.work_dir().join("certs").join(name);
    std::fs::create_dir_all(&dir)?;
    let chain_path = dir.join("chain.crt");
    let key_path = dir.join("privkey.key");
    let san = format!("subjectAltName=DNS:{cn}");
    let output = std::process::Command::new("openssl")
        .args([
            "req",
            "-x509",
            "-newkey",
            "rsa:2048",
            "-nodes",
            "-days",
            "2",
            "-subj",
            &format!("/CN={cn}"),
            "-addext",
            &san,
            "-out",
        ])
        .arg(&chain_path)
        .arg("-keyout")
        .arg(&key_path)
        .output()?;
    if !output.status.success() {
        return Err(Failure::new(format!(
            "openssl req failed: {}",
            String::from_utf8_lossy(&output.stderr)
        )));
    }
    let chain = std::fs::read_to_string(&chain_path)?;
    let key = std::fs::read_to_string(&key_path)?;
    let fingerprint = cert_fingerprint(&chain_path)?;
    Ok((chain, key, fingerprint))
}

/// The SHA-256 fingerprint of a PEM certificate file, without colons.
pub fn cert_fingerprint(chain_path: &std::path::Path) -> Result<String, Failure> {
    let output = std::process::Command::new("openssl")
        .args(["x509", "-in"])
        .arg(chain_path)
        .args(["-noout", "-fingerprint", "-sha256"])
        .output()?;
    let text = String::from_utf8_lossy(&output.stdout);
    let hex = text.split('=').nth(1).unwrap_or_default().trim().replace(':', "").to_lowercase();
    if hex.len() != 64 {
        return Err(Failure::new(format!("openssl fingerprint unparsed: {text}")));
    }
    Ok(hex)
}

/// The fingerprint of the certificate `host` is served with on the proxy's
/// TLS port, asked with `openssl s_client` by SNI.
pub fn served_fingerprint(env: &Env, host: &str) -> Option<String> {
    let addr = env.traefik_secure()?;
    let child = std::process::Command::new("openssl")
        .args([
            "s_client",
            "-connect",
            &addr.to_string(),
            "-servername",
            host,
            "-showcerts",
            "-prexit",
        ])
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::null())
        .spawn()
        .ok()?;
    let output = child.wait_with_output().ok()?;
    let text = String::from_utf8_lossy(&output.stdout);
    let debug_dir = env.work_dir().join("certs").join("served");
    let _ = std::fs::create_dir_all(&debug_dir);
    let _ = std::fs::write(debug_dir.join("s_client.txt"), text.as_bytes());
    // Include the PEM fence dashes: slicing from the bare words gave
    // openssl a file it cannot parse, so every fingerprint read empty.
    let start = text.find("-----BEGIN CERTIFICATE-----")?;
    let end = text.find("-----END CERTIFICATE-----")? + "-----END CERTIFICATE-----".len();
    let dir = env.work_dir().join("certs").join("served");
    std::fs::create_dir_all(&dir).ok()?;
    let path = dir.join(format!("{host}.crt"));
    std::fs::write(&path, &text[start..end]).ok()?;
    cert_fingerprint(&path).ok()
}

/// The tail of the last `openssl s_client` probe, for a failure line.
pub fn served_debug(env: &Env) -> String {
    let path = env.work_dir().join("certs").join("served").join("s_client.txt");
    let text = std::fs::read_to_string(path).unwrap_or_default();
    let tail: String = text.chars().rev().take(600).collect::<String>().chars().rev().collect();
    format!("{} chars: {tail}", text.len())
}
/// What one request through the proxy answered.
#[derive(Debug, Default, Clone)]
pub struct ProxyAnswer {
    /// HTTP status, or 0 when nothing answered.
    pub status: u16,
    /// `Location` header, when one came back.
    pub location: String,
    /// `Content-Encoding` header, when one came back.
    pub encoding: String,
    /// Body (already decoded by the HTTP client, so a gzipped answer
    /// reads as its plain text; the encoding header is what a gzip check
    /// looks at).
    pub body: String,
}

fn plain_client() -> Option<reqwest::Client> {
    reqwest::Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .danger_accept_invalid_certs(true)
        .build()
        .ok()
}

/// `GET http://<proxy><path>` with `Host: host`, redirects not followed.
pub async fn http_get(env: &Env, host: &str, path: &str) -> ProxyAnswer {
    let Some(proxy) = env.traefik() else { return ProxyAnswer::default() };
    let Some(client) = plain_client() else { return ProxyAnswer::default() };
    let Ok(response) = client
        .get(format!("http://{proxy}{path}"))
        .header(reqwest::header::HOST, host)
        .send()
        .await
    else {
        return ProxyAnswer::default();
    };
    answer_of(response).await
}

/// `GET https://<host><path>` resolved to the proxy's TLS port, redirects
/// not followed and certificates not verified (the scenarios serve
/// self-signed ones of their own making).
pub async fn https_get(env: &Env, host: &str, path: &str, gzip: bool) -> ProxyAnswer {
    let Some(addr) = env.traefik_secure() else { return ProxyAnswer::default() };
    let Some(client) = reqwest::Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .danger_accept_invalid_certs(true)
        .resolve(host, addr)
        .build()
        .ok()
    else {
        return ProxyAnswer::default();
    };
    let mut request = client.get(format!("https://{host}{path}"));
    if gzip {
        request = request.header(reqwest::header::ACCEPT_ENCODING, "gzip");
    }
    let Ok(response) = request.send().await else { return ProxyAnswer::default() };
    answer_of(response).await
}

/// `GET https://<host>/` with `Accept-Encoding: gzip` and a padding
/// header, for a gzip check on an echoes-headers app (whoami): the
/// padded request makes its answer body large.
pub async fn https_get_padded(env: &Env, host: &str) -> ProxyAnswer {
    let Some(addr) = env.traefik_secure() else { return ProxyAnswer::default() };
    let Some(client) = reqwest::Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .danger_accept_invalid_certs(true)
        .resolve(host, addr)
        .build()
        .ok()
    else {
        return ProxyAnswer::default();
    };
    let pad = "x".repeat(3000);
    let Ok(response) = client
        .get(format!("https://{host}/"))
        .header(reqwest::header::ACCEPT_ENCODING, "gzip")
        .header("x-pad", pad)
        .send()
        .await
    else {
        return ProxyAnswer::default();
    };
    answer_of(response).await
}
async fn answer_of(response: reqwest::Response) -> ProxyAnswer {
    let status = response.status().as_u16();
    let location = response
        .headers()
        .get(reqwest::header::LOCATION)
        .and_then(|v| v.to_str().ok())
        .unwrap_or_default()
        .to_owned();
    let encoding = response
        .headers()
        .get(reqwest::header::CONTENT_ENCODING)
        .and_then(|v| v.to_str().ok())
        .unwrap_or_default()
        .to_owned();
    let body = response.text().await.unwrap_or_default();
    ProxyAnswer { status, location, encoding, body }
}

/// Wait until `path` over HTTPS on `host` answers `expected`.
pub async fn wait_https(env: &Env, host: &str, path: &str, expected: u16, rounds: usize) -> u16 {
    let mut status = https_get(env, host, path, false).await.status;
    for _ in 0..rounds {
        if status == expected {
            break;
        }
        sleep(Duration::from_secs(2)).await;
        status = https_get(env, host, path, false).await.status;
    }
    status
}

/// Wait until the certificate `host` is served with has `expected`
/// fingerprint, or the rounds run out. Returns the last seen fingerprint.
pub async fn wait_fingerprint(env: &Env, host: &str, expected: &str, rounds: usize) -> String {
    let mut seen = served_fingerprint(env, host).unwrap_or_default();
    for _ in 0..rounds {
        if seen == expected {
            break;
        }
        sleep(Duration::from_secs(2)).await;
        seen = served_fingerprint(env, host).unwrap_or_default();
    }
    seen
}

/// Upload a custom certificate; returns its row id.
pub async fn upload_cert(
    api: &ApiClient,
    organization_id: &str,
    name: &str,
    chain: &str,
    key: &str,
) -> Result<String, Failure> {
    let response = api
        .post(
            "certificates",
            serde_json::json!({
                "name": name,
                "certificate_chain": chain,
                "private_key": key,
                "organization_id": organization_id,
            }),
        )
        .await?;
    accepted("upload certificate", &response)?;
    let value: serde_json::Value = response.decode()?;
    value
        .get("id")
        .and_then(|v| v.as_str())
        .map(ToOwned::to_owned)
        .ok_or_else(|| Failure::new("certificate upload answered without an id"))
}

/// Create a domain with the full option set a scenario names; returns the
/// raw response so refusals (422) can be checked.
pub async fn create_domain_raw(
    api: &ApiClient,
    body: serde_json::Value,
) -> Result<crate::api::Response, Failure> {
    Ok(api.post("domains", body).await?)
}

/// The id a domain-create answer carries.
pub fn domain_id_of(response: &crate::api::Response) -> Result<String, Failure> {
    let value: serde_json::Value = response.decode()?;
    value
        .get("id")
        .and_then(|v| v.as_str())
        .map(ToOwned::to_owned)
        .ok_or_else(|| Failure::new("domain create answered without an id"))
}

/// Create a compose stack from a raw JSON body: the fields a scenario sets
/// vary too much for one typed request.
pub async fn compose_json(
    env: &Env,
    api: &ApiClient,
    body: serde_json::Value,
) -> Result<String, Failure> {
    env.need_id(
        "compose id",
        api.post("compose", body).await.and_then(|answer| {
            answer.decode::<serde_json::Value>().map(|value| {
                value.get("id").and_then(serde_json::Value::as_str).unwrap_or_default().to_owned()
            })
        }),
    )
}

/// Create a `raw` compose holding `content`, as `compose_raw_with_domain` does.
pub async fn raw_compose(
    env: &Env,
    api: &ApiClient,
    project: &str,
    name: &str,
    content: &str,
) -> Result<String, Failure> {
    let id = compose_json(
        env,
        api,
        serde_json::json!({ "name": name, "project_id": project, "compose_source_type": "raw" }),
    )
    .await?;
    let text =
        api.update_compose(&id, &UpdateCompose { compose_content: content.to_owned() }).await?;
    accepted("compose text", &text)?;
    Ok(id)
}

/// Deploy a compose stack and wait for its newest deployment to end.
pub async fn deploy_compose(
    env: &Env,
    api: &ApiClient,
    id: &str,
    rounds: usize,
) -> Result<String, Failure> {
    let response = api.deploy_compose(id).await?;
    accepted("compose deploy", &response)?;
    env.wait_deploy(DeploymentKind::Compose, id, rounds).await
}

/// Redeploy a compose stack and wait for its newest deployment to end.
pub async fn redeploy_compose(
    env: &Env,
    api: &ApiClient,
    id: &str,
    rounds: usize,
) -> Result<String, Failure> {
    let response = api.post(&format!("compose/{id}/redeploy"), serde_json::json!({})).await?;
    accepted("compose redeploy", &response)?;
    env.wait_deploy(DeploymentKind::Compose, id, rounds).await
}

/// One field of `GET /compose/{id}`, as text.
pub async fn compose_field(
    env: &Env,
    api: &ApiClient,
    id: &str,
    field: &str,
) -> Result<String, Failure> {
    let value: serde_json::Value = api.get(&format!("compose/{id}")).await?.decode()?;
    env.need(
        &format!("compose field {field}"),
        value.get(field).and_then(|v| {
            v.as_str().map(str::to_owned).or_else(|| v.as_bool().map(|b| b.to_string()))
        }),
    )
}

/// The stored environment of a compose, as `KEY=value` lines.
pub async fn compose_environment(api: &ApiClient, id: &str) -> Result<String, E2eError> {
    let value: serde_json::Value = api.get(&format!("compose/{id}/environment")).await?.decode()?;
    Ok(value.get("env").and_then(serde_json::Value::as_str).unwrap_or_default().to_owned())
}

/// The value of `key` in a compose's stored environment, when it holds one.
#[must_use]
pub fn env_value(environment: &str, key: &str) -> Option<String> {
    environment
        .lines()
        .filter_map(|line| line.split_once('='))
        .find(|(k, _)| *k == key)
        .map(|(_, v)| v.to_owned())
}

/// `GET /compose/{id}/converted-compose`: the file a deploy wrote, or the
/// file a deploy would deploy while the stack was never deployed.
pub async fn compose_converted(api: &ApiClient, id: &str) -> Result<String, E2eError> {
    let value: serde_json::Value =
        api.get(&format!("compose/{id}/converted-compose")).await?.decode()?;
    Ok(value.get("composeFile").and_then(serde_json::Value::as_str).unwrap_or_default().to_owned())
}

/// The file a local deploy wrote for the stack named `app_name`, read from the
/// product's own code directory on this host.
#[must_use]
pub fn deployed_compose_file(env: &Env, app_name: &str) -> String {
    let path = env.work_dir().join("data/compose").join(app_name).join("code/docker-compose.yml");
    std::fs::read_to_string(path).unwrap_or_default()
}

/// The log of a compose's newest deployment, read through
/// `GET /deployments/{id}/logs` as a user reads it.
pub async fn compose_log_text(api: &ApiClient, id: &str) -> Result<String, E2eError> {
    let deployments: serde_json::Value =
        api.get(&format!("deployments/compose/{id}")).await?.decode()?;
    let rows = deployments.as_array().cloned().unwrap_or_default();
    let newest = rows.iter().max_by_key(|r| {
        r.get("created_at").and_then(serde_json::Value::as_str).unwrap_or_default()
    });
    let Some(deployment_id) = newest.and_then(|row| {
        ["id", "deploymentId", "deployment_id"]
            .iter()
            .find_map(|key| row.get(*key).and_then(serde_json::Value::as_str))
            .map(str::to_owned)
    }) else {
        return Ok(String::new());
    };
    let answer: serde_json::Value =
        api.get(&format!("deployments/{deployment_id}/logs")).await?.decode()?;
    Ok(answer.get("logs").and_then(serde_json::Value::as_str).unwrap_or_default().to_owned())
}

/// Run `cmd` in the first running container whose name contains `needle`.
pub async fn exec_text(env: &Env, needle: &str, cmd: &[&str]) -> Result<ExecResult, Failure> {
    env.exec_in(needle, &[], cmd).await
}

/// A throwaway RSA key for the fake GitHub App the GitHub scenarios use.
/// It signs nothing real: the fake API ignores the signature and only
/// checks that a bearer token was presented.
const FAKE_APP_PRIVATE_KEY: &str = r#"-----BEGIN PRIVATE KEY-----
MIIEvgIBADANBgkqhkiG9w0BAQEFAASCBKgwggSkAgEAAoIBAQCdeHBHiw35dci/
3B3UGu2j50DFEPVtoSzHR3H1tnjzB8uq9XiGn8NDSlQmVQmgwiEOz/frIV0DW/0m
n6lYK1ra2uFDgtx9N9JVCyPtpZcjbXe7S53Lw0j8XpibN+N3GVG0lRBE3VCyjJPJ
jew2HzOXhkXJKgpuhb9F32NyKYM/Ms6U8L8mhzXiUo8DxZ7MB/RI/Rz31RHDJq8h
8OC1cU9GNMNuBGzy81AB+nzd01569U4mq/k/Aiq+DxLj0XgTVj+yEBhM34qIvOZq
Md5YvBoXQho2BcblRkZ2BYTsfbcnfHie9+uVtcwKaBAU1IPZoEq4IULx3sBev5Nv
h/QyWFfnAgMBAAECggEABFr9GrLOk3nIhatRlTjxcw5wYi2n5tJbFLVLLPVRFG0W
Gwe9v6t85nLl2kbmhJsZ+E4+7d1MX01qC77FcPoyAcpQCg1SipFtWzYlq5W1lSCa
poQ0PHCNp5KjkezSeSGAJbMscgXVDOXf0zv+WTjftRnc+vATaHSBPS4tPU5x94t7
GPviOEwCznNxK4QWAZ4ax1Vn1XQu7frH3SV65ALy++lPYfOsI/cnkPbxevrEwS6M
5mAzSfT/FCNQ/JgmK3OxTKnpPtDxx00cQlKaZsKi3MSkO0x3AM98q+UjyYyKfo34
bAU6AOJgg+gB9UIxueOy1VMoCbfCb6jtUxwM1jodsQKBgQDLprVmoy1OJ5W8DDrS
hTay3uUcHrdod3c+30ldZlGUpZKFqIGaCmjZ/vxGopNy9y6Lpwu6fpZFQIJUzHI7
7Ual9hY0Vr0V0RYtiH7pUaDEWjdLDvcaqxUIhzpWghIqu0T66TAgGbQMU7BM8qrZ
OYk+OPxZeYBoLpJbqK8Ve/MSXQKBgQDF8s0EgPb70BM3GpPnbzFsVUKVZKWoPKlv
VEJjXn5OOxiYo3ebUMXX0a3uZ3dRrU0ymORFOdZsuJ8ht42LSvzyR/91UvEhW6IT
oV2NjNhB9Nm1dRr2zdkYK7yh7/nOdQBeQ7exAw/Eqe70YnJ+1S3TY9drp0jzPqv+
/21C8gw3EwKBgQCLgf1cfUYI9wcVFg+prYYmDJlIpSYhU02F7XIVoIUcXjw8gY2e
16iyRYHOZYq6w+fH1TwsmpEYibN+obtToBy4jhbx7cWET4Jw2MOP09JdECw2p97R
DwfOmsx0/I+zZCxB8kJ8iv8TPrVUURyGyGpjDKiaJqi3NcgfMDQYdJu0JQKBgDtP
CEZ1LYs9SMSV3gLVugUvdoe0ZD4IDuwgXtPPGCDwa+ov8EJE7UJAvNBVh9adCihC
zwI+1hQ1LNi5WluF2EvvbocEluLbxbAEBTfIH3ODnUdVEwMnoggv8pDCiiJlw/p6
Z6tNs4fFMqdeZ9fAn75ah8zljmHzQS1h8qbARxCpAoGBAJ/cUhVlmF1/doPsVR/c
PfMAPrH5X1MsqEPQQXMN6MAHnVawUYE2HubZFTJ+vO0MuTyxdDZeuyXSHcbc3vr6
jeTYN3f5EfQHGItJUzZqJKpbd54021CBA8ihpyo3e4JcKeU6ahLFvThdOw7lKD/s
oQpAk12u8dYbkVY9ibFxNyJS
-----END PRIVATE KEY-----"#;

/// A fake GitHub (App API + authenticated clone) serving one repository
/// written under this run's work directory.
pub async fn fake_github(
    env: &Env,
    files: &[(&str, &str)],
) -> Result<crate::git::FakeGitHub, Failure> {
    let repo = std::sync::Arc::new(crate::git::GitRepo::write(
        &env.work_dir().join("fakegh/repo"),
        files,
    )?);
    Ok(crate::git::FakeGitHub::start(repo).await?)
}

/// Make a GitHub App account on the fake GitHub at `github_url` and return
/// its `github_id`: the account a compose names to clone with its App.
pub async fn github_app_account(
    env: &mut Env,
    api: &ApiClient,
    github_url: &str,
) -> Result<String, Failure> {
    let me: serde_json::Value = api.get("users/me").await?.decode()?;
    let user_id = env.need(
        "admin user id",
        me.get("id").and_then(serde_json::Value::as_str).map(str::to_owned),
    )?;
    let organization_id =
        api.list_projects().await?.data.into_iter().next().map_or_default(|p| p.organization_id);
    let provider = api.post("git-providers", serde_json::json!({
        "name": "fake-github", "provider_type": "github", "organization_id": organization_id, "user_id": user_id,
    })).await?;
    accepted("git provider", &provider)?;
    let provider_json: serde_json::Value = provider.decode()?;
    let provider_id = env.need(
        "git provider id",
        provider_json.get("id").and_then(serde_json::Value::as_str).map(str::to_owned),
    )?;
    let account = api
        .post(
            &format!("github/{provider_id}/account"),
            serde_json::json!({
                "github_app_id": 12345, "github_installation_id": "6789", "github_url": github_url,
                "github_private_key": FAKE_APP_PRIVATE_KEY,
            }),
        )
        .await?;
    env.is("the GitHub App account is made", matches!(account.code(), 200 | 201), || {
        account.problem()
    });
    let account_json: serde_json::Value = account.decode()?;
    env.need(
        "github account id",
        account_json.get("github_id").and_then(serde_json::Value::as_str).map(str::to_owned),
    )
}

/// What a request loop through the proxy saw.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct Tally {
    /// How many answers came back.
    pub requests: usize,
    /// The status of every answer that was not a 200, in order. A 0 is no
    /// answer at all.
    pub failures: Vec<u16>,
}

/// Ask `request` over and over, without a pause, until `stopped` turns
/// true. The answer that is in flight when the signal comes still counts.
pub async fn hammer<F, Fut>(mut stopped: watch::Receiver<bool>, mut request: F) -> Tally
where
    F: FnMut() -> Fut,
    Fut: Future<Output = u16>,
{
    let mut tally = Tally::default();
    while !*stopped.borrow_and_update() {
        let status = request().await;
        tally.requests += 1;
        if status != 200 {
            tally.failures.push(status);
        }
    }
    tally
}

/// Run `during`, with requests to `host` going through the proxy the whole
/// time, and count what they got back.
pub async fn requests_during<F: Future>(env: &Env, host: &str, during: F) -> (F::Output, Tally) {
    let Some(proxy) = env.traefik() else {
        return (during.await, Tally::default());
    };
    let (stop, stopped) = watch::channel(false);
    let http = env.http();
    let host = host.to_owned();
    let requests = tokio::spawn(async move {
        hammer(stopped, || async { route_once(&http, proxy, &host).await }).await
    });
    let outcome = during.await;
    // The loop may have stopped by itself; a signal nobody reads is not an error here.
    let _ = stop.send(true);
    let tally = requests.await.unwrap_or_default();
    (outcome, tally)
}

/// What came of a redeploy that a request loop watched.
#[derive(Debug)]
pub struct Redeploy {
    /// The server's answer to the request: an error when the server could
    /// not be asked in time.
    pub answer: Result<Response, E2eError>,
    /// How the deployment ended: `done`, `error`, `cancelled`, or `timeout`
    /// when it was still running when the wait ran out. `None` when the
    /// request was not accepted: nothing ran.
    pub ended: Option<String>,
    /// What the requests got, from before the request until the new version
    /// was up.
    pub tally: Tally,
}

/// Redeploy `id` under a request loop.
///
/// Requests to `host` go through the proxy without a pause, from two seconds
/// before the request until the new version of `service` is up. A request the
/// server did not accept is not waited for. [`kept_serving`] turns what came
/// of it into a check.
///
/// # Errors
///
/// When the proxy published no port, or the environment cannot be asked.
pub async fn redeploy_under_requests(
    env: &Env,
    api: &ApiClient,
    id: &str,
    host: &str,
    service: &str,
) -> Result<Redeploy, Failure> {
    if env.traefik().is_none() {
        return Err(env.abort("the proxy published no port"));
    }
    let (outcome, tally) = requests_during(env, host, async {
        sleep(Duration::from_secs(2)).await;
        let answer = api.application(id, ApplicationAction::Redeploy).await;
        let ended = match &answer {
            Ok(response) if is_accepted(response) => {
                let ended = env.wait_deploy(DeploymentKind::Application, id, 30).await?;
                if ended == "done" {
                    let _ = env.wait_service(service, "1/1", 15).await?;
                }
                Some(ended)
            }
            _ => None,
        };
        Ok::<_, Failure>((answer, ended))
    })
    .await;
    let (answer, ended) = outcome?;
    Ok(Redeploy { answer, ended, tally })
}

/// Record the check `label` from what a redeploy under a request loop came to.
///
/// It passes only when the server accepted the redeploy, it ended `done` and
/// at least [`MIN_REQUESTS`] requests were made while it ran, none of which
/// failed. What came short is in the line, and the count is in it when
/// nothing did.
pub fn kept_serving(env: &mut Env, label: &str, redeploy: &Redeploy) {
    match why_not_serving(redeploy) {
        Ok(total) => env.pass(&format!("{label}: {total} of {total} requests answered 200")),
        Err(reason) => env.fail(label, reason),
    }
}

/// Why the application was not seen to keep serving during a redeploy, or
/// how many requests were made when it was. The redeploy comes first: the
/// requests say nothing about an update that never ran, which is how this
/// check once passed while the old task simply went on serving.
fn why_not_serving(redeploy: &Redeploy) -> Result<usize, String> {
    if let Some(reason) = why_no_redeploy_ran(redeploy) {
        return Err(reason);
    }
    let Tally { requests, failures } = &redeploy.tally;
    let failed = failures.len();
    if *requests < MIN_REQUESTS {
        Err(format!(
            "only {requests} requests were made, too few to prove anything (at least {MIN_REQUESTS} needed)"
        ))
    } else if failed == 0 {
        Ok(*requests)
    } else {
        Err(format!(
            "{failed} of {requests} requests did not answer 200, with statuses {failures:?}"
        ))
    }
}

/// What kept a redeploy from being an update that requests could have met.
fn why_no_redeploy_ran(redeploy: &Redeploy) -> Option<String> {
    match (
        why_no_update_ran("redeploy", &redeploy.answer, &redeploy.ended),
        redeploy.ended.as_deref(),
    ) {
        (Some(reason), _) => Some(reason),
        (_, Some("done") | None) => None,
        (_, Some(ended)) => Some(format!("the redeploy ended as {ended}")),
    }
}

/// What kept a request from becoming an update that ran to its end: the
/// server was not asked in time, did not accept it, or the wait ran out
/// while the deployment was still going. `None` when it ended, however it
/// ended. `what` names the update, as the line says it: `redeploy` or
/// `deploy`.
fn why_no_update_ran(
    what: &str,
    answer: &Result<Response, E2eError>,
    ended: &Option<String>,
) -> Option<String> {
    if let Some(reason) = why_not_accepted(what, answer) {
        return Some(reason);
    }
    let never_waited = || Some(format!("the {what} was accepted but never waited for"));
    ended.as_ref().map_or_else(never_waited, |status| {
        (status == "timeout").then(|| format!("the {what} ended as timeout"))
    })
}

/// Why a request did not get the server to do what was asked of it.
///
/// It could not be asked in time, or the server did not take it. `None`
/// when the server accepted it. `what` names the request, as the line says
/// it: `redeploy`, `deploy`, `stop`.
#[must_use]
pub fn why_not_accepted(what: &str, answer: &Result<Response, E2eError>) -> Option<String> {
    match answer {
        Err(error) => Some(format!("the server could not be asked to {what}: {error}")),
        Ok(response) if !is_accepted(response) => {
            Some(format!("the server did not accept the {what}: {}", response.problem()))
        }
        Ok(_) => None,
    }
}

/// What came of a deploy that a check for a known bug needed to have
/// happened.
#[derive(Debug)]
pub struct WatchedDeploy {
    /// The server's answer to the request: an error when the server could
    /// not be asked in time.
    pub answer: Result<Response, E2eError>,
    /// How the deployment ended: `done`, `error`, `cancelled`, or `timeout`
    /// when it was still running when the wait ran out. `None` when the
    /// request was not accepted: nothing ran.
    pub ended: Option<String>,
}

impl WatchedDeploy {
    /// Why the deploy is not one a bug could have shown in: the server was
    /// not asked in time, did not accept the request, or the deployment
    /// never ended. `None` when it ended, however it ended.
    #[must_use]
    pub fn why_not_ran(&self) -> Option<String> {
        why_no_update_ran("deploy", &self.answer, &self.ended)
    }
}

/// Deploy `id` for a check that looks for a known bug in what the deploy
/// did, and wait for its deployment to end.
///
/// A request the server did not accept is not waited for.
/// [`WatchedDeploy::why_not_ran`] says when nothing came of the deploy that
/// a bug could have shown in.
///
/// # Errors
///
/// When the environment is not up.
pub async fn deploy_watched(
    env: &Env,
    api: &ApiClient,
    id: &str,
    rounds: usize,
) -> Result<WatchedDeploy, Failure> {
    let answer = api.application(id, ApplicationAction::Deploy).await;
    let ended = match &answer {
        Ok(response) if is_accepted(response) => {
            Some(env.wait_deploy(DeploymentKind::Application, id, rounds).await?)
        }
        _ => None,
    };
    Ok(WatchedDeploy { answer, ended })
}

/// The last line of an answer that says something, cut to 200 characters: what a check reports.
fn last_line(text: &str) -> String {
    text.lines()
        .rev()
        .map(str::trim)
        .find(|line| !line.is_empty())
        .unwrap_or_default()
        .chars()
        .take(200)
        .collect()
}

/// Whether the server refused a command, from the one try that was made.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Verdict {
    /// The command ran and did not exit 0.
    Refused,
    /// The command exited 0, so what it asked for was allowed.
    NotRefused,
    /// The command never ran: Docker's own exit codes, or no exit code at all.
    NotRun,
}

impl Verdict {
    /// Read one try of a command that was expected to be refused.
    pub fn read(result: &ExecResult) -> Self {
        match result.exit_code {
            Some(0) => Self::NotRefused,
            Some(125..=127) | None => Self::NotRun,
            Some(_) => Self::Refused,
        }
    }
}

/// Wait until a command in the container named `name` exits 0; the check passes when it does.
///
/// The wait lasts `DATABASE_READY` at most, and stops at once when waiting cannot help: the
/// container has exited, or no container by that name exists. A refusal is waited out like
/// silence, because on a first start the MongoDB image serves its port for some seconds before
/// it has the user, and refuses the right password then.
pub async fn command_works(
    env: &mut Env,
    label: &str,
    name: &str,
    cmd: &[&str],
) -> Result<(), Failure> {
    let variables = Vec::new();
    let started = Instant::now();
    let mut missing_since: Option<Instant> = None;
    let mut last = String::from("nothing answered yet");
    loop {
        let over = started.elapsed() >= DATABASE_READY;
        let too_long = |last: &str| {
            format!("still not answering after {} s: {last}", DATABASE_READY.as_secs())
        };
        let failed = match env.exec_in(name, &variables, cmd).await {
            Ok(result) if result.succeeded() => {
                env.pass(label);
                return Ok(());
            }
            Ok(result) => {
                missing_since = None;
                last = last_line(&result.output());
                over.then(|| too_long(&last))
            }
            // No running container answered to that name. An accepted deploy started one, so it
            // exited or it is gone, unless this one command could not be run and it is still there.
            // Missing is not gone at once: the deploy job may still be pulling
            // the image, and no container exists until the pull finishes. Give
            // it a grace window before calling it missing for good.
            Err(_) => match env.container_exit(name).await? {
                ContainerExit::Stopped(code, line) => {
                    Some(format!("the container exited with code {code}; last log line: {line}"))
                }
                ContainerExit::Missing => {
                    let since = *missing_since.get_or_insert_with(Instant::now);
                    (since.elapsed() >= Duration::from_secs(180))
                        .then(|| format!("there is no container named {name}"))
                }
                ContainerExit::Running => {
                    missing_since = None;
                    over.then(|| too_long(&last))
                }
            },
        };
        if let Some(detail) = failed {
            env.fail(label, detail);
            return Ok(());
        }
        sleep(Duration::from_secs(3)).await;
    }
}

/// The check passes when the server refused the command: it ran and did not exit 0. A command
/// Docker could not run refused nothing, so that fails the check too.
pub async fn command_refused(
    env: &mut Env,
    label: &str,
    name: &str,
    cmd: &[&str],
) -> Result<(), Failure> {
    let variables = Vec::new();
    let outcome = env.exec_in(name, &variables, cmd).await;
    // The command line carries a password, so a failure says what went wrong without repeating it.
    let (refused, detail) = match &outcome {
        Err(error) => (false, format!("the command could not be run: {error}")),
        Ok(result) => match Verdict::read(result) {
            Verdict::Refused => (true, String::new()),
            Verdict::NotRefused => (false, String::from("it exited 0")),
            Verdict::NotRun => (
                false,
                format!(
                    "the command never ran: exit code {}",
                    result.exit_code.map_or_else(|| String::from("none"), |code| code.to_string())
                ),
            ),
        },
    };
    env.is(label, refused, || detail);
    Ok(())
}

/// The table the database scenarios write to, and the one row in it. One
/// list of statements, which psql runs in a single transaction: running it
/// again leaves the same one row.
pub const WRITE_ROW: &str =
    "drop table if exists keeps; create table keeps(x int); insert into keeps values (42);";

/// Read the row back.
pub const READ_ROW: &str = "select x from keeps";

/// `psql` over TCP inside the application's Postgres, as its user.
///
/// # Errors
///
/// When there is no such container, or it cannot be asked.
pub async fn psql(env: &Env, name: &str, sql: &str) -> Result<ExecResult, Failure> {
    env.exec_in(
        name,
        &[format!("PGPASSWORD={DB_PASSWORD}")],
        &["psql", "-h", "127.0.0.1", "-U", "app", "-d", "app", "-Atc", sql],
    )
    .await
}

/// Whether the application's Postgres takes a connection and answers a query.
///
/// Over TCP, on purpose. The image's entrypoint runs a temporary server on
/// its Unix socket alone while it sets the database up, so a probe on the
/// socket (`pg_isready`, the default of `psql`) says yes before the server
/// that stays is there, and what is written next lands in the gap.
pub async fn pg_ready(env: &Env, name: &str) -> bool {
    psql(env, name, "select 1")
        .await
        .is_ok_and(|result| result.succeeded() && result.stdout.trim() == "1")
}

/// `psql` over TCP inside a database container on `node`, as its user: the
/// same ask as [`psql`], on the node's own daemon rather than the local one.
///
/// # Errors
///
/// When there is no such container on that node, or it cannot be asked.
pub async fn psql_on(
    env: &Env,
    node: crate::nodes::Node,
    name: &str,
    sql: &str,
) -> Result<ExecResult, Failure> {
    let docker = env.node(node)?.clone();
    Ok(crate::docker::exec(
        &docker,
        name,
        &[format!("PGPASSWORD={DB_PASSWORD}")],
        &["psql", "-h", "127.0.0.1", "-U", "app", "-d", "app", "-Atc", sql],
    )
    .await?)
}

/// Whether the database `name` on `node` takes a connection and answers a query.
pub async fn pg_ready_on(env: &Env, node: crate::nodes::Node, name: &str) -> bool {
    psql_on(env, node, name, "select 1")
        .await
        .is_ok_and(|result| result.succeeded() && result.stdout.trim() == "1")
}

/// Write the row into the database `name` on `node`, and record whether it took it.
pub async fn write_row_on(
    env: &mut Env,
    node: crate::nodes::Node,
    name: &str,
) -> Result<(), Failure> {
    let written = env
        .wait_for(10, Duration::from_secs(3), || async {
            psql_on(env, node, name, WRITE_ROW).await.is_ok_and(|result| result.succeeded())
        })
        .await;
    let last = psql_on(env, node, name, WRITE_ROW).await;
    env.is("a row is written into the database", written, || match &last {
        Err(error) => format!("psql could not be run: {error}"),
        Ok(result) => format!("psql answered: {}", result.output().trim_end()),
    });
    Ok(())
}
/// Write the row, and record whether the database took it.
pub async fn write_row(env: &mut Env, name: &str) -> Result<(), Failure> {
    // It is tried again for as long as the database refuses it, so one
    // refused connection is not a failed check.
    let written = env
        .wait_for(10, Duration::from_secs(3), || async {
            psql(env, name, WRITE_ROW).await.is_ok_and(|result| result.succeeded())
        })
        .await;
    let last = psql(env, name, WRITE_ROW).await;
    env.is("a row is written into the database", written, || match &last {
        Err(error) => format!("psql could not be run: {error}"),
        Ok(result) => format!("psql answered: {}", result.output().trim_end()),
    });
    Ok(())
}

/// Create a managed database and deploy it. A deploy the server did not accept stops the
/// scenario: the checks that follow could not tell a refusal from a command that never ran.
pub async fn deploy_database(
    env: &Env,
    api: &ApiClient,
    kind: DatabaseKind,
    request: &CreateDatabase,
) -> Result<String, Failure> {
    let id = env.need_id(
        &format!("{} id", kind.as_str()),
        api.create_database(kind, request).await.map(|answer| answer.id),
    )?;
    let what = format!("deploy of {}", kind.as_str());
    let response = api
        .deploy_database(kind, &id, DATABASE_DEPLOY)
        .await
        .map_err(|error| Failure::new(format!("{what}: {error}")))?;
    accepted(&what, &response)?;
    Ok(id)
}

/// The first environment of `project`: where every database a scenario makes belongs.
pub async fn project_environment(
    env: &Env,
    api: &ApiClient,
    project: &str,
) -> Result<String, Failure> {
    env.need_id(
        "environment id",
        async {
            Ok::<_, E2eError>(
                api.environments(project)
                    .await?
                    .data
                    .into_iter()
                    .next()
                    .map_or_default(|environment| environment.id),
            )
        }
        .await,
    )
}

/// Wait until the product no longer says a deploy of database `id` is on its way, and say
/// whether it ended `done`. A deploy may pull an image first: the wait is the generous one the
/// lifecycle scenarios take.
pub async fn wait_database_done(env: &Env, api: &ApiClient, kind: DatabaseKind, id: &str) -> bool {
    let done = env
        .wait_for(200, Duration::from_secs(3), || async {
            api.database_status(kind, id).await.is_ok_and(|status| status == "done")
        })
        .await;
    if done {
        return true;
    }
    // One more read, to say `error` apart from a wait that ran out in the check that follows.
    api.database_status(kind, id).await.is_ok_and(|status| status == "done")
}

/// Wait for a redeploy of database `id` to end `done`, apart from the `done` it already read
/// before the queued deploy started: first `running`, then `done`.
pub async fn wait_database_redeployed(
    env: &Env,
    api: &ApiClient,
    kind: DatabaseKind,
    id: &str,
) -> bool {
    let running = env
        .wait_for(100, Duration::from_secs(3), || async {
            api.database_status(kind, id).await.is_ok_and(|status| status == "running")
        })
        .await;
    if !running {
        return false;
    }
    wait_database_done(env, api, kind, id).await
}

/// Delete database `id` of `kind`, and check that its container name `app_name` is gone from
/// the daemon and the API no longer knows the row.
pub async fn delete_database(
    env: &mut Env,
    api: &ApiClient,
    kind: DatabaseKind,
    id: &str,
    app_name: &str,
) -> Result<(), Failure> {
    let response = api.delete_database(kind, id).await?;
    env.eq(&format!("{}: delete is accepted", kind.as_str()), &response.code(), &200);
    let gone = env
        .wait_for(15, Duration::from_secs(2), || {
            let env: &Env = env;
            async move {
                env.container_exit(app_name).await.is_ok_and(|exit| exit == ContainerExit::Missing)
            }
        })
        .await;
    env.is(&format!("{}: delete removes the container", kind.as_str()), gone, || {
        String::from("a container of that name is still on the daemon after 30 s")
    });
    let answer = api.get(&format!("{}/{id}", kind.as_str())).await?;
    env.eq(
        &format!("{}: a deleted database is no longer found", kind.as_str()),
        &answer.code(),
        &404,
    );
    Ok(())
}

/// Generate an ed25519 key pair with `ssh-keygen` on the runner host.
///
/// It lives in the run's work directory, and the function returns its private
/// and public halves. Two-node scenarios need a key whose private half the
/// scenario itself knows, to store through `POST /ssh-keys` as an operator
/// with a key of their own would.
///
/// # Errors
///
/// When `ssh-keygen` cannot be run or fails, or a half cannot be read.
pub async fn make_keypair(env: &Env) -> Result<(String, String), Failure> {
    let path = env.work_dir().join("owned-key");
    let _ = std::fs::remove_file(&path);
    let _ = std::fs::remove_file(env.work_dir().join("owned-key.pub"));
    let output = tokio::process::Command::new("ssh-keygen")
        .arg("-t")
        .arg("ed25519")
        .arg("-N")
        .arg("")
        .arg("-f")
        .arg(&path)
        .arg("-q")
        .output()
        .await
        .map_err(|error| Failure::new(format!("ssh-keygen could not be run: {error}")))?;
    if !output.status.success() {
        return Err(Failure::new(format!(
            "ssh-keygen failed: {}",
            String::from_utf8_lossy(&output.stderr).trim()
        )));
    }
    let private = std::fs::read_to_string(&path).map_err(|error| {
        Failure::new(format!("the generated private key could not be read: {error}"))
    })?;
    let public =
        std::fs::read_to_string(env.work_dir().join("owned-key.pub")).map_err(|error| {
            Failure::new(format!("the generated public key could not be read: {error}"))
        })?;
    Ok((private, public.trim().to_owned()))
}

/// Put a public key into node B's `authorized_keys`, as an operator does on a
/// new server: through one `exec`, in an environment variable, never on a
/// command line.
///
/// # Errors
///
/// When there is no node B, or the key cannot be installed there.
pub async fn authorize_key_on_b(env: &Env, public: &str) -> Result<(), Failure> {
    const INSTALL: &str = "printf '%s\\n' \"$OXPLOY_E2E_PUBLIC_KEY\" >> /root/.ssh/authorized_keys && chmod 600 /root/.ssh/authorized_keys";
    let container = env.remote_container().ok_or_else(|| {
        Failure::new("node B was not started; register the scenario with Scenario::two_nodes")
    })?;
    let installed = env
        .host_exec(&container, &[format!("OXPLOY_E2E_PUBLIC_KEY={public}")], &["sh", "-c", INSTALL])
        .await?;
    if installed.succeeded() {
        Ok(())
    } else {
        Err(Failure::new(format!(
            "the public key is not on node B ({container}): exit {:?}: {}",
            installed.exit_code,
            installed.output().trim_end()
        )))
    }
}
/// The last lines of a deployment's log, for a check's failure detail: what
/// the deploy said before it ended, without the whole file.
#[must_use]
pub fn log_tail(env: &Env, key: &str) -> String {
    let log = env.deployment_log(key);
    let mut tail: Vec<&str> = log.lines().rev().take(6).collect();
    tail.reverse();
    let mut text = tail.join(" | ");
    text.truncate(400);
    if text.is_empty() { String::from("<no deployment log>") } else { text }
}
/// Whether the S3 server answers yet.
pub async fn s3_answers(http: &reqwest::Client, s3: &str) -> bool {
    http.get(format!("{s3}/")).timeout(Duration::from_secs(2)).send().await.is_ok()
}

/// The fake OIDC provider's server program: discovery, JWKS, an
/// authorize endpoint that approves at once.
///
/// A token endpoint signing a real RS256 id_token, and userinfo.
/// Stdlib plus `cryptography` for the RSA signing oauth2-proxy
/// verifies against the JWKS. The issuer string comes from
/// `OIDC_ISSUER` so it can name the container.
pub const FAKE_OIDC_PY: &str = r#"
///
import base64, json, os, time
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from urllib.parse import urlparse, parse_qs
from cryptography.hazmat.primitives.asymmetric import rsa
from cryptography.hazmat.primitives import hashes
from cryptography.hazmat.primitives.asymmetric import padding

KEY = rsa.generate_private_key(public_exponent=65537, key_size=2048)
ISSUER = os.environ["OIDC_ISSUER"]
STATE = {"nonce": "", "client_id": ""}

def b64u(b):
    return base64.urlsafe_b64encode(b).rstrip(b"=").decode()

def jwt(payload):
    head = b64u(json.dumps({"alg": "RS256", "kid": "fake-key", "typ": "JWT"}).encode())
    body = b64u(json.dumps(payload).encode())
    msg = f"{head}.{body}".encode()
    sig = KEY.sign(msg, padding.PKCS1v15(), hashes.SHA256())
    return f"{head}.{body}.{b64u(sig)}"

class H(BaseHTTPRequestHandler):
    def log_message(self, *a):
        pass
    def send_json(self, obj, code=200):
        data = json.dumps(obj).encode()
        self.send_response(code)
        self.send_header("Content-Type", "application/json")
        self.send_header("Content-Length", str(len(data)))
        self.end_headers()
        self.wfile.write(data)
    def do_GET(self):
        u = urlparse(self.path)
        if u.path == "/.well-known/openid-configuration":
            self.send_json({
                "issuer": ISSUER,
                "authorization_endpoint": ISSUER + "/authorize",
                "token_endpoint": ISSUER + "/token",
                "userinfo_endpoint": ISSUER + "/userinfo",
                "jwks_uri": ISSUER + "/jwks",
                "id_token_signing_alg_values_supported": ["RS256"],
                "response_types_supported": ["code"],
                "subject_types_supported": ["public"],
                "scopes_supported": ["openid", "email", "profile"],
            })
        elif u.path == "/jwks":
            n = KEY.public_key().public_numbers()
            def enc(v):
                return b64u(v.to_bytes((v.bit_length() + 7) // 8, "big"))
            self.send_json({"keys": [{
                "kty": "RSA", "kid": "fake-key", "use": "sig", "alg": "RS256",
                "n": enc(n.n), "e": enc(n.e),
            }]})
        elif u.path == "/authorize":
            q = parse_qs(u.query)
            STATE["nonce"] = q.get("nonce", [""])[0]
            STATE["client_id"] = q.get("client_id", [""])[0]
            redirect = q.get("redirect_uri", [""])[0]
            state = q.get("state", [""])[0]
            self.send_response(302)
            self.send_header("Location", f"{redirect}?code=fake-code&state={state}")
            self.end_headers()
        elif u.path == "/userinfo":
            self.send_json({"sub": "user-1", "email": "e2e@example.com", "name": "E2E User"})
        else:
            self.send_json({"error": "not found"}, 404)
    def do_POST(self):
        u = urlparse(self.path)
        length = int(self.headers.get("Content-Length", "0"))
        raw = self.rfile.read(length).decode()
        form = parse_qs(raw)
        if u.path == "/token":
            now = int(time.time())
            payload = {
                "iss": ISSUER, "sub": "user-1",
                "aud": form.get("client_id", [STATE["client_id"]])[0],
                "exp": now + 3600, "iat": now, "nonce": STATE["nonce"],
                "email": "e2e@example.com", "name": "E2E User",
                "email_verified": True,
            }
            self.send_json({
                "access_token": "fake-access", "id_token": jwt(payload),
                "token_type": "Bearer", "expires_in": 3600, "scope": "openid email profile",
            })
        else:
            self.send_json({"error": "not found"}, 404)

ThreadingHTTPServer(("0.0.0.0", 18081), H).serve_forever()
"#;

/// Build (once per daemon) and start the fake OIDC provider on
/// `oxploy-network`.
///
/// Returns `(issuer URL, published address)`: the issuer names the
/// container for the auth service beside it, the published address
/// is where this runner reaches its authorize endpoint from the host.
pub async fn start_oidc_fake(env: &Env) -> Result<(String, std::net::SocketAddr), Failure> {
    let docker = env.inner().ok_or_else(|| Failure::new("no inner daemon"))?;
    let image = "oxploy-e2e-fake-oidc:latest";
    if docker.inspect_image(image).await.is_err() {
        let dockerfile = "FROM python:3-alpine\nRUN pip install --no-cache-dir cryptography\nCOPY oidc.py /oidc.py\nCMD [\"python3\", \"/oidc.py\"]\n";
        let mut archive = tar::Builder::new(Vec::new());
        for (path, bytes) in
            [("Dockerfile", dockerfile.as_bytes()), ("oidc.py", FAKE_OIDC_PY.as_bytes())]
        {
            let mut header = tar::Header::new_gnu();
            header.set_path(path)?;
            header.set_size(bytes.len() as u64);
            header.set_mode(0o644);
            header.set_cksum();
            archive.append(&header, std::io::Cursor::new(bytes))?;
        }
        let context = archive.into_inner()?;
        let options = bollard::query_parameters::BuildImageOptionsBuilder::default()
            .dockerfile("Dockerfile")
            .t(image)
            .rm(true)
            .build();
        let body = bollard::body_full(axum::body::Bytes::from(context));
        let mut stream = docker.build_image(options, None, Some(body));
        while let Some(Ok(_event)) = futures_util::StreamExt::next(&mut stream).await {}
        // A build that failed is caught by the inspect below.
        if docker.inspect_image(image).await.is_err() {
            return Err(Failure::new("building the fake OIDC image failed"));
        }
    }
    // The issuer is a fixed address on the shared network, chosen
    // from the subnet a first start reports: Docker's IPAM does not
    // hand the same address back on a restart, and oauth2-proxy's
    // discovery by container name hung where wget answered (its Go
    // resolver and this network's IPv6 answer).
    let first = crate::docker::start(
        docker,
        &crate::docker::Spec {
            run_id: env.run_id().to_owned(),
            role: "oidcfake",
            image,
            env: vec!["OIDC_ISSUER=http://127.0.0.1:18081".to_owned()],
            cmd: Vec::new(),
            privileged: false,
            binds: Vec::new(),
            ports: vec![18081],
            network: Some("oxploy-network"),
            static_ip: None,
            fixed_ports: true,
        },
    )
    .await?;
    let probed =
        first.address.ok_or_else(|| Failure::new("the fake OIDC reported no network address"))?;
    let _ = docker
        .remove_container(
            &first.name,
            Some(
                bollard::query_parameters::RemoveContainerOptionsBuilder::default()
                    .force(true)
                    .build(),
            ),
        )
        .await;
    let std::net::IpAddr::V4(probed) = probed else {
        return Err(Failure::new("the fake OIDC reported no IPv4 network address"));
    };
    let mut octets = probed.octets();
    octets[3] = 50;
    let static_ip = std::net::Ipv4Addr::from(octets).to_string();
    let issuer = format!("http://{static_ip}:18081");
    let _started = crate::docker::start(
        docker,
        &crate::docker::Spec {
            run_id: env.run_id().to_owned(),
            role: "oidcfake",
            image,
            env: vec![format!("OIDC_ISSUER={issuer}")],
            cmd: Vec::new(),
            privileged: false,
            binds: Vec::new(),
            ports: vec![18081],
            network: Some("oxploy-network"),
            static_ip: Some(&static_ip),
            fixed_ports: true,
        },
    )
    .await?;
    let published =
        env.oidc_port().ok_or_else(|| Failure::new("the throwaway host published no OIDC port"))?;
    Ok((issuer, published))
}
/// The fake `cloudflared` program: `tunnel run` starts a metrics
/// listener on `TUNNEL_METRICS`, `tunnel ready` answers from it.
pub const FAKE_CLOUDFLARED_SH: &str = r##"#!/bin/sh
///
METRICS="${TUNNEL_METRICS:-127.0.0.1:60123}"
for a in "$@"; do
  case "$a" in *:*.*) METRICS="$a" ;; esac
done
case " $* " in
  *" ready "*|*" ready")
    wget -q -O /dev/null "http://$METRICS/" 2>/dev/null
    exit $?
    ;;
esac
PORT="${METRICS##*:}"
python3 -m http.server "$PORT" >/dev/null 2>&1 &
exec sleep 1000000
"##;

/// Build (once per daemon) the fake cloudflared image on `docker`.
pub async fn ensure_cloudflared_fake(docker: &bollard::Docker) -> Result<(), Failure> {
    let image = "oxploy-e2e-fake-cloudflared:latest";
    if docker.inspect_image(image).await.is_ok() {
        return Ok(());
    }
    let dockerfile = "FROM python:3-alpine\nCOPY cloudflared /usr/local/bin/cloudflared\nRUN chmod +x /usr/local/bin/cloudflared\nENTRYPOINT [\"/usr/local/bin/cloudflared\"]\n";
    let mut archive = tar::Builder::new(Vec::new());
    for (path, bytes) in
        [("Dockerfile", dockerfile.as_bytes()), ("cloudflared", FAKE_CLOUDFLARED_SH.as_bytes())]
    {
        let mut header = tar::Header::new_gnu();
        header.set_path(path)?;
        header.set_size(bytes.len() as u64);
        header.set_mode(0o755);
        header.set_cksum();
        archive.append(&header, std::io::Cursor::new(bytes))?;
    }
    let context = archive.into_inner()?;
    let options = bollard::query_parameters::BuildImageOptionsBuilder::default()
        .dockerfile("Dockerfile")
        .t(image)
        .rm(true)
        .build();
    let body = bollard::body_full(axum::body::Bytes::from(context));
    let mut stream = docker.build_image(options, None, Some(body));
    while let Some(Ok(_event)) = futures_util::StreamExt::next(&mut stream).await {}
    // A build that failed is caught by the inspect below.
    if docker.inspect_image(image).await.is_err() {
        return Err(Failure::new("building the fake cloudflared image failed"));
    }
    Ok(())
}

/// Build (once per daemon) the agent image on `docker`.
///
/// From the agent binary at `binary`, on a base with a libc, as the
/// agent's own Dockerfile assembles its static build. Node B has no
/// registry image of Oxploy's to pull, and the panel is pinned to this
/// tag by `OXPLOY_AGENT_IMAGE` (see `Env::product_env`).
pub async fn ensure_agent_image(
    docker: &bollard::Docker,
    binary: &std::path::Path,
) -> Result<(), Failure> {
    let image = "oxploy-e2e-agent:latest";
    if docker.inspect_image(image).await.is_ok() {
        return Ok(());
    }
    let bytes = std::fs::read(binary)?;
    // The base carries the glibc the runner-built binary was linked
    // against; a smaller base misses a library it needs at startup.
    let dockerfile = "FROM ubuntu:24.04\nCOPY oxploy-agent /usr/local/bin/oxploy-agent\nENTRYPOINT [\"/usr/local/bin/oxploy-agent\"]\n";
    let mut archive = tar::Builder::new(Vec::new());
    let mut header = tar::Header::new_gnu();
    header.set_path("Dockerfile")?;
    header.set_size(dockerfile.len() as u64);
    header.set_mode(0o644);
    header.set_cksum();
    archive.append(&header, std::io::Cursor::new(dockerfile.as_bytes()))?;
    let mut header = tar::Header::new_gnu();
    header.set_path("oxploy-agent")?;
    header.set_size(bytes.len() as u64);
    header.set_mode(0o755);
    header.set_cksum();
    archive.append(&header, std::io::Cursor::new(bytes))?;
    let context = archive.into_inner()?;
    let options = bollard::query_parameters::BuildImageOptionsBuilder::default()
        .dockerfile("Dockerfile")
        .t(image)
        .rm(true)
        .build();
    let body = bollard::body_full(axum::body::Bytes::from(context));
    let mut stream = docker.build_image(options, None, Some(body));
    while let Some(Ok(_event)) = futures_util::StreamExt::next(&mut stream).await {}
    if docker.inspect_image(image).await.is_err() {
        return Err(Failure::new("building the agent image failed"));
    }
    Ok(())
}

/// The gateway address of the host daemon's bridge network: where a
/// container in a DinD node reaches this host, as a daemon in DinD
/// reaches a registry the runner started beside it.
///
/// # Errors
///
/// When the host daemon cannot be asked, or its bridge network names
/// no gateway.
pub async fn host_bridge_gateway(env: &Env) -> Result<String, Failure> {
    let docker = env.host_docker()?;
    let networks = docker
        .list_networks(Some(
            bollard::query_parameters::ListNetworksOptionsBuilder::default().build(),
        ))
        .await
        .map_err(|e| Failure::new(format!("the host daemon could not list its networks: {e}")))?;
    let bridge = networks
        .iter()
        .find(|network| network.name.as_deref() == Some("bridge"))
        .ok_or_else(|| Failure::new("the host daemon reports no bridge network"))?;
    let id = bridge
        .id
        .as_deref()
        .ok_or_else(|| Failure::new("the host daemon's bridge network has no id"))?;
    let inspected = docker
        .inspect_network(id, None::<bollard::query_parameters::InspectNetworkOptions>)
        .await
        .map_err(|e| Failure::new(format!("the bridge network could not be read: {e}")))?;
    inspected
        .ipam
        .and_then(|ipam| ipam.config)
        .and_then(|configs| configs.into_iter().find_map(|config| config.gateway))
        .ok_or_else(|| Failure::new("the bridge network names no gateway"))
}

/// The gateway address of a network `container` is on, skipping `bridge`.
///
/// The address a container inside that container reaches this host at,
/// where the default bridge of a DinD daemon would swallow the packet
/// at its own, identically numbered, gateway.
///
/// # Errors
///
/// When the host daemon cannot be asked, or no network of the
/// container names a gateway.
pub async fn container_network_gateway(env: &Env, container: &str) -> Result<String, Failure> {
    let docker = env.host_docker()?;
    let found = docker
        .inspect_container(container, None::<bollard::query_parameters::InspectContainerOptions>)
        .await
        .map_err(|e| Failure::new(format!("the host daemon could not read {container}: {e}")))?;
    let networks =
        found.network_settings.and_then(|settings| settings.networks).unwrap_or_default();
    let mut ids: Vec<(String, String)> = networks
        .iter()
        .filter_map(|(name, endpoint)| {
            endpoint.network_id.as_ref().map(|id| (name.clone(), id.clone()))
        })
        .collect();
    ids.sort_by(|a, b| a.0.cmp(&b.0));
    let ordered = ids
        .iter()
        .filter(|(name, _)| name != "bridge")
        .chain(ids.iter().filter(|(name, _)| name == "bridge"));
    for (_, id) in ordered {
        let inspected = docker
            .inspect_network(id, None::<bollard::query_parameters::InspectNetworkOptions>)
            .await
            .map_err(|e| {
                Failure::new(format!("a network of {container} could not be read: {e}"))
            })?;
        if let Some(gateway) = inspected
            .ipam
            .and_then(|ipam| ipam.config)
            .and_then(|configs| configs.into_iter().find_map(|config| config.gateway))
        {
            return Ok(gateway);
        }
    }
    Err(Failure::new(format!("no network of {container} names a gateway")))
}

// ---- Steps the backup scenarios share (P08) ----

/// The organization of the first project, whose id destinations carry.
pub async fn organization_of(api: &ApiClient) -> Result<String, Failure> {
    Ok(api
        .list_projects()
        .await?
        .data
        .into_iter()
        .next()
        .map_or_default(|project| project.organization_id))
}

/// Whether `text` ends with `suffix`, ignoring case: S3 keys are file
/// names, and an extension comparison is not a case-sensitive one.
#[must_use]
pub fn has_suffix_ignore_case(text: &str, suffix: &str) -> bool {
    text.len() >= suffix.len() && text[text.len() - suffix.len()..].eq_ignore_ascii_case(suffix)
}

/// The identifier of the project's first environment.
pub async fn environment_of(api: &ApiClient, project: &str) -> Result<String, Failure> {
    Ok(api.environments(project).await?.data.into_iter().next().map_or_default(|e| e.id))
}

/// Make a bucket on the S3 server, waiting for the server to answer first.
///
/// # Errors
///
/// When the S3 server never answers.
pub async fn make_bucket(env: &Env, bucket: &str) -> Result<(), Failure> {
    let http = env.http();
    let s3 = env.s3_url();
    let up = env.wait_for(20, Duration::from_secs(2), || s3_answers(&http, &s3)).await;
    if !up {
        return Err(Failure::new(format!("nothing answered on {s3} within 40 seconds")));
    }
    let _ = http.put(format!("{s3}/{bucket}")).timeout(Duration::from_secs(5)).send().await;
    Ok(())
}

/// Create a destination on the harness S3 server, in a bucket made for it.
///
/// # Errors
///
/// When the bucket or the destination could not be made.
pub async fn s3_destination(
    env: &Env,
    api: &ApiClient,
    name: &str,
    bucket: &str,
    provider: Option<&str>,
) -> Result<String, Failure> {
    make_bucket(env, bucket).await?;
    let organization = organization_of(api).await?;
    env.need_id(
        "destination id",
        api.create_destination(&crate::api::CreateDestination {
            name: name.to_owned(),
            provider: provider.map(ToOwned::to_owned),
            access_key: "any".to_owned(),
            secret_access_key: "any".to_owned(),
            bucket: bucket.to_owned(),
            region: "us-east-1".to_owned(),
            endpoint: env.s3_url(),
            organization_id: organization,
        })
        .await
        .map(|answer| answer.id),
    )
}

/// Deploy a managed Postgres named `name` (user and database `app`), with
/// the image `image` where one is given, and wait until it answers queries.
///
/// # Errors
///
/// When the database could not be created, deployed or reached.
pub async fn deploy_postgres(
    env: &mut Env,
    api: &ApiClient,
    environment: &str,
    name: &str,
    image: Option<&str>,
) -> Result<String, Failure> {
    let id = match image {
        None => env.need_id(
            "postgres id",
            api.create_database(
                DatabaseKind::Postgres,
                &CreateDatabase {
                    name: name.to_owned(),
                    app_name: name.to_owned(),
                    database_name: Some("app".to_owned()),
                    database_user: Some("app".to_owned()),
                    database_password: DB_PASSWORD.to_owned(),
                    environment_id: environment.to_owned(),
                    ..CreateDatabase::default()
                },
            )
            .await
            .map(|answer| answer.id),
        )?,
        Some(image) => {
            let response = api
                .post(
                    "postgres",
                    serde_json::json!({
                        "name": name,
                        "app_name": name,
                        "database_name": "app",
                        "database_user": "app",
                        "database_password": DB_PASSWORD,
                        "environment_id": environment,
                        "docker_image": image,
                    }),
                )
                .await?;
            env.need_id("postgres id", response.decode::<crate::api::Id>().map(|answer| answer.id))?
        }
    };
    let response = api.deploy_database(DatabaseKind::Postgres, &id, DATABASE_DEPLOY).await?;
    env.is("managed Postgres deploys", matches!(response.code(), 200 | 202), || response.problem());
    let ready = env.wait_for(120, Duration::from_secs(3), || pg_ready(env, name)).await;
    env.is("the database takes a connection and answers a query", ready, || {
        String::from("psql did not answer 'select 1' within 6 minutes")
    });
    Ok(id)
}

/// Create a database of an engine the typed client does not name
/// (`clickhouse`, `sqlite`, `postgis`, `timescaledb`), deploy it, and answer
/// its id. The caller waits for the engine itself to answer.
///
/// # Errors
///
/// When the database could not be created or its deploy was not accepted.
pub async fn deploy_engine(
    api: &ApiClient,
    slug: &str,
    body: serde_json::Value,
) -> Result<String, Failure> {
    let response = api.post(slug, body).await?;
    let id =
        response.decode::<crate::api::Id>().map_err(|e| Failure::new(format!("{slug}: {e}")))?.id;
    let response = api
        .post(&format!("{slug}/{id}/deploy"), serde_json::json!({}))
        .await
        .map_err(|e| Failure::new(format!("deploy {slug} {id}: {e}")))?;
    if !matches!(response.code(), 200 | 202 | 204) {
        return Err(Failure::new(format!("deploy of {slug}: {}", response.problem())));
    }
    Ok(id)
}

/// The status of one deployment, `running` while its job runs.
///
/// # Errors
///
/// When the deployment cannot be read.
pub async fn deployment_status(api: &ApiClient, deployment_id: &str) -> Result<String, Failure> {
    let value =
        api.get(&format!("deployments/{deployment_id}")).await?.decode::<serde_json::Value>()?;
    Ok(value["status"].as_str().unwrap_or_default().to_owned())
}

/// Wait until a deployment is no longer running; `timeout` when it never got
/// there. Four minutes, three seconds apart.
pub async fn wait_deployment(api: &ApiClient, deployment_id: &str) -> String {
    for _ in 0..80 {
        match deployment_status(api, deployment_id).await {
            Ok(status) if !status.is_empty() && status != "running" => return status,
            _ => sleep(Duration::from_secs(3)).await,
        }
    }
    "timeout".to_owned()
}

/// The log of one deployment, as `GET /deployments/{id}/logs` reads it.
///
/// # Errors
///
/// When the deployment log cannot be read.
pub async fn deployment_logs(api: &ApiClient, deployment_id: &str) -> Result<String, Failure> {
    let value = api
        .get(&format!("deployments/{deployment_id}/logs"))
        .await?
        .decode::<serde_json::Value>()?;
    Ok(value["logs"].as_str().unwrap_or_default().to_owned())
}

/// The execution history of one backup, newest first, as JSON rows.
///
/// # Errors
///
/// When the history cannot be read.
pub async fn backup_executions(
    api: &ApiClient,
    backup_id: &str,
) -> Result<Vec<serde_json::Value>, Failure> {
    let page = api
        .get(&format!("backups/{backup_id}/executions"))
        .await?
        .decode::<crate::api::Page<serde_json::Value>>()?;
    Ok(page.data)
}

/// Wait until the newest execution of a backup is no longer queued or running,
/// and answer that row. `None` when it never got there.
pub async fn wait_execution(api: &ApiClient, backup_id: &str) -> Option<serde_json::Value> {
    for _ in 0..60 {
        if let Ok(rows) = backup_executions(api, backup_id).await
            && let Some(newest) = rows.first()
        {
            let status = newest["status"].as_str().unwrap_or_default();
            if !matches!(status, "queued" | "running" | "cancel_requested") {
                return Some(newest.clone());
            }
        }
        sleep(Duration::from_secs(3)).await;
    }
    None
}

/// Every key under `prefix` in `bucket`, every page of the listing: the
/// harness S3 server needs no signing for a list, as the bucket creation
/// shows. Keys are the plain ASCII the scenarios write.
pub async fn s3_keys(http: &reqwest::Client, s3: &str, bucket: &str, prefix: &str) -> Vec<String> {
    let mut keys = Vec::new();
    let mut marker = String::new();
    for _ in 0..20 {
        let query = if marker.is_empty() {
            format!("prefix={prefix}")
        } else {
            format!("prefix={prefix}&marker={marker}")
        };
        let Ok(response) = http.get(format!("{s3}/{bucket}?{query}")).send().await else {
            break;
        };
        let Ok(xml) = response.text().await else { break };
        let mut page: Vec<String> = Vec::new();
        let mut rest = xml.as_str();
        while let Some(start) = rest.find("<Key>") {
            let after = &rest[start + 5..];
            let Some(end) = after.find("</Key>") else { break };
            page.push(after[..end].to_owned());
            rest = &after[end..];
        }
        if page.is_empty() {
            break;
        }
        if let Some(last) = page.last() {
            marker.clone_from(last);
        }
        let fresh: Vec<String> = page.iter().filter(|key| !keys.contains(*key)).cloned().collect();
        keys.extend(fresh);
        if !xml.contains("<IsTruncated>true</IsTruncated>") {
            break;
        }
    }
    keys.sort();
    keys
}

/// Put one small object in a bucket, unsigned, as the bucket itself was made.
///
/// # Errors
///
/// When the S3 server does not take the object.
pub async fn put_object(
    http: &reqwest::Client,
    s3: &str,
    bucket: &str,
    key: &str,
    body: &[u8],
) -> Result<(), Failure> {
    let response = http
        .put(format!("{s3}/{bucket}/{key}"))
        .body(body.to_vec())
        .timeout(Duration::from_secs(10))
        .send()
        .await
        .map_err(|e| Failure::new(format!("put {key}: {e}")))?;
    if response.status().is_success() {
        Ok(())
    } else {
        Err(Failure::new(format!("put {key} answered {}", response.status())))
    }
}

/// The docker volume whose name ends with `suffix`, once it exists.
pub async fn find_volume(env: &Env, suffix: &str) -> Option<String> {
    for _ in 0..20 {
        if let Ok(volumes) = env.volume_names().await
            && let Some(volume) = volumes.iter().find(|volume| volume.ends_with(suffix))
        {
            return Some(volume.clone());
        }
        sleep(Duration::from_secs(3)).await;
    }
    None
}

/// A raw compose stack named `name` with one `alpine` service `web` holding
/// the named volume `data` at `/data`, deployed. Answers the compose id, the
/// docker volume name, and writes `42` to `/data/keeps.txt`.
///
/// # Errors
///
/// When the stack could not be made, deployed, or written to.
pub async fn compose_with_volume(
    env: &mut Env,
    api: &ApiClient,
    project: &str,
    name: &str,
) -> Result<(String, String), Failure> {
    let stack = env.need_id(
        "compose id",
        api.create_compose(&crate::api::CreateCompose {
            name: name.to_owned(),
            project_id: project.to_owned(),
            compose_source_type: Some("raw".to_owned()),

            server_id: None,
        })
        .await
        .map(|answer| answer.id),
    )?;
    let text = "services:\n  web:\n    image: alpine:latest\n    command: [\"sleep\", \"infinity\"]\n    volumes:\n      - data:/data\nvolumes:\n  data:\n";
    let response = api
        .update_compose(&stack, &crate::api::UpdateCompose { compose_content: text.to_owned() })
        .await?;
    accepted("compose text", &response)?;
    let response = api.deploy_compose(&stack).await?;
    accepted("compose deploy", &response)?;
    let status = env.wait_deploy(DeploymentKind::Compose, &stack, 40).await?;
    env.eq("the stack deploys", status.as_str(), "done");
    let volume = env.need("volume", find_volume(env, "_data").await)?;
    let written = env
        .wait_for(10, Duration::from_secs(3), || async {
            env.exec_in(
                name,
                &[],
                &["sh", "-c", "printf '42\\n' > /data/keeps.txt && sha256sum /data/keeps.txt"],
            )
            .await
            .is_ok_and(|result| result.succeeded())
        })
        .await;
    env.is("a file is written into the volume", written, || String::from("exec wrote nothing"));
    Ok((stack, volume))
}

/// The sha256 of `/data/keeps.txt` in the stack named `name`, as the file
/// holds it now.
///
/// # Errors
///
/// When the file cannot be read in the container.
pub async fn volume_file_sha(env: &Env, name: &str) -> Result<String, Failure> {
    let result = env.exec_in(name, &[], &["sh", "-c", "sha256sum /data/keeps.txt"]).await?;
    Ok(result.stdout.split_whitespace().next().unwrap_or_default().to_owned())
}

/// The webhook secret every fake-GitHub account of the scenarios is made with.
pub const GITHUB_WEBHOOK_SECRET: &str = "fake-github-webhook-secret";

/// Make a GitHub App account on the fake GitHub and return its `github_id`.
///
/// A git provider row, then its account naming the fake as the App's
/// GitHub, with a fresh RSA key the runner generated (the server signs
/// installation-token requests with it; the fake accepts any JWT and
/// mints by installation id).
pub async fn github_account(
    env: &Env,
    api: &ApiClient,
    name: &str,
    installation: &str,
) -> Result<String, Failure> {
    let organizations = api.organizations().await.map_err(Failure::from)?;
    let organization = organizations.data.first().map_or_else(String::new, |org| org.id.clone());
    let members = api.members(&organization).await.map_err(Failure::from)?;
    let user_id = members.first().map_or_else(String::new, |member| member.user_id.clone());
    let provider = api
        .post(
            "git-providers",
            serde_json::json!({ "name": name, "provider_type": "github", "organization_id": organization, "user_id": user_id }),
        )
        .await.map_err(Failure::from)?;
    accepted("create the git provider", &provider)?;
    let provider: serde_json::Value = provider.decode().map_err(Failure::from)?;
    let provider_id =
        provider.get("id").and_then(serde_json::Value::as_str).unwrap_or_default().to_owned();
    let key_path = std::env::temp_dir().join(format!(
        "oxploy-fake-gh-{}-{}",
        std::process::id(),
        ulid::Ulid::new()
    ));
    let generated = std::process::Command::new("ssh-keygen")
        .args(["-t", "rsa", "-b", "2048", "-m", "PEM", "-f"])
        .arg(&key_path)
        .args(["-N", "", "-q"])
        .status();
    let pem = std::fs::read_to_string(&key_path).map_err(Failure::from);
    let _ = std::fs::remove_file(&key_path);
    let _ = std::fs::remove_file(key_path.with_extension("pub"));
    let _ = generated;
    let pem = pem?;
    let account = api
        .post(
            &format!("github/{provider_id}/account"),
            serde_json::json!({
                "github_app_id": 424242,
                "github_installation_id": installation,
                "github_url": env.fake_github_url(),
                "github_private_key": pem,
                "github_webhook_secret": GITHUB_WEBHOOK_SECRET,
            }),
        )
        .await
        .map_err(Failure::from)?;
    accepted("create the GitHub account", &account)?;
    let account: serde_json::Value = account.decode().map_err(Failure::from)?;
    account
        .get("github_id")
        .and_then(serde_json::Value::as_str)
        .map(str::to_owned)
        .ok_or_else(|| Failure::new(format!("the account answer names no github_id: {account}")))
}

/// The parts of a `pull_request` webhook payload one builder assembles.
#[derive(Debug, Clone, Copy)]
pub struct PullEvent<'a> {
    /// The base URL the repository stands on.
    pub repo_base: &'a str,
    /// The action: `opened`, `synchronize`, `closed`.
    pub action: &'a str,
    /// The pull request number.
    pub number: u64,
    /// Its title.
    pub title: &'a str,
    /// The branch of its head.
    pub head_ref: &'a str,
    /// The commit of its head.
    pub head_sha: &'a str,
    /// The repository its head is in.
    pub head_full_name: &'a str,
    /// The branch it is opened against.
    pub base_ref: &'a str,
    /// Who opened it, as a login.
    pub author: &'a str,
    /// The base repository's owner.
    pub owner: &'a str,
    /// The base repository's name.
    pub repo: &'a str,
}

/// A `pull_request` webhook payload for `owner/repo`, as GitHub writes it.
#[must_use]
pub fn pull_request_event(event: PullEvent<'_>) -> serde_json::Value {
    let PullEvent {
        repo_base,
        action,
        number,
        title,
        head_ref,
        head_sha,
        head_full_name,
        base_ref,
        author,
        owner,
        repo,
    } = event;
    let full_name = format!("{owner}/{repo}");
    let from_fork = !head_full_name.eq_ignore_ascii_case(&full_name);
    serde_json::json!({
        "action": action,
        "number": number,
        "repository": { "full_name": full_name, "id": 111, "html_url": format!("{repo_base}/{full_name}"), "owner": { "login": owner } },
        "pull_request": {
            "number": number,
            "title": title,
            "html_url": format!("http://127.0.0.1/{full_name}/pull/{number}"),
            "head": { "ref": head_ref, "sha": head_sha, "repo": { "full_name": head_full_name, "id": if from_fork { 222 } else { 111 }, "fork": from_fork } },
            "base": { "ref": base_ref, "repo": { "full_name": full_name, "id": 111, "fork": false } },
            "user": { "login": author },
        },
    })
}

/// Sign and deliver a GitHub webhook to the server under test, as the App would.
pub async fn github_webhook(
    env: &Env,
    event: &str,
    payload: &serde_json::Value,
) -> Result<(u16, String), Failure> {
    github_webhook_signed(env, GITHUB_WEBHOOK_SECRET, event, payload).await
}

/// Sign and deliver a GitHub webhook with an explicit secret (an application's
/// manual webhook secret, for the manual-secret path).
pub async fn github_webhook_signed(
    env: &Env,
    secret: &str,
    event: &str,
    payload: &serde_json::Value,
) -> Result<(u16, String), Failure> {
    use hmac::{Hmac, Mac as _};
    use sha2::Sha256;
    let body = payload.to_string();
    let mut mac = Hmac::<Sha256>::new_from_slice(secret.as_bytes())
        .map_err(|e| Failure::new(format!("the webhook signature cannot be made: {e}")))?;
    mac.update(body.as_bytes());
    let signature = hex::encode(mac.finalize().into_bytes());
    let response = env
        .http()
        .post(format!("{}github/webhook", env.api_base()))
        .header("X-GitHub-Event", event)
        .header("X-Hub-Signature-256", format!("sha256={signature}"))
        .header(reqwest::header::CONTENT_TYPE, "application/json")
        .body(body)
        .send()
        .await
        .map_err(|e| Failure::from(E2eError::Http(e)))?;
    let status = response.status().as_u16();
    let text = response.text().await.map_err(|e| Failure::from(E2eError::Http(e)))?;
    Ok((status, text))
}

/// Create a GitHub-source application naming `github_id` (when it names
/// one) for `owner/repo` on the given builder, from the fake GitHub.
pub async fn github_app(
    api: &ApiClient,
    project: &str,
    name: &str,
    build_type: &str,
    owner: &str,
    repo: &str,
    github_id: Option<&str>,
) -> Result<App, Failure> {
    let created = api
        .post(
            "applications",
            serde_json::json!({ "name": name, "project_id": project, "build_type": build_type, "source_type": "github" }),
        )
        .await.map_err(Failure::from)?;
    accepted("create GitHub application", &created)?;
    let created: serde_json::Value = created.decode().map_err(Failure::from)?;
    let id = created.get("id").and_then(serde_json::Value::as_str).map(str::to_owned);
    let Some(id) = id else {
        return Err(Failure::new(format!("create application answered without an id: {created}")));
    };
    let app = App { id, name: name.to_owned() };
    let mut body = serde_json::json!({ "owner": owner, "repository": repo, "branch": "main", "build_path": "/" });
    if let Some(github_id) = github_id {
        body["github_id"] = serde_json::Value::String(github_id.to_owned());
    }
    let saved = api
        .post(&format!("applications/{}/save-github-provider", app.id), body)
        .await
        .map_err(Failure::from)?;
    accepted("save the GitHub source", &saved)?;
    Ok(app)
}

/// Turn preview deployments on for an application.
pub async fn enable_previews(api: &ApiClient, app_id: &str) -> Result<(), Failure> {
    let patched = api
        .patch(
            &format!("applications/{app_id}"),
            serde_json::json!({ "is_preview_deployments_active": true }),
        )
        .await
        .map_err(Failure::from)?;
    accepted("enable previews", &patched)
}

/// The preview deployments of an application, as the API lists them.
pub async fn previews_of(api: &ApiClient, app_id: &str) -> Vec<serde_json::Value> {
    let Ok(response) = api.get("preview-deployments?page=1&limit=100").await else {
        return Vec::new();
    };
    let Ok(body) = response.decode::<serde_json::Value>() else { return Vec::new() };
    body.get("data").and_then(serde_json::Value::as_array).map_or_else(Vec::new, |rows| {
        rows.iter()
            .filter(|row| {
                row.get("application_id").and_then(serde_json::Value::as_str) == Some(app_id)
            })
            .cloned()
            .collect()
    })
}

/// The pull request number a preview row names, as a number. The API
/// writes it as a string (the column is text), so a row may carry
/// either shape.
#[must_use]
pub fn pull_request_number_of(row: &serde_json::Value) -> Option<u64> {
    row.get("pull_request_number").and_then(|value| {
        value.as_u64().or_else(|| value.as_str().and_then(|text| text.parse::<u64>().ok()))
    })
}

/// Wait until a preview of `app_id` for pull request `number` stands, and
/// return its row, or an empty object when the rounds ran out.
pub async fn wait_preview(
    env: &Env,
    api: &ApiClient,
    app_id: &str,
    number: u64,
) -> serde_json::Value {
    for _ in 0..100 {
        if let Some(row) = previews_of(api, app_id)
            .await
            .into_iter()
            .find(|row| pull_request_number_of(row) == Some(number))
        {
            return row;
        }
        sleep(std::time::Duration::from_secs(3)).await;
    }
    let _ = env;
    serde_json::Value::Null
}

/// The host a preview of pull request `number` answers on, over the
/// application's domain (the default `{{pr_id}}.{{domain}}` template).
#[must_use]
pub fn preview_host(domain: &str, number: u64) -> String {
    format!("{number}.{domain}")
}

/// Create a registry row naming `gateway` (`host:port`) as its URL and
/// return its id. The throwaway registry needs no real credentials.
pub async fn create_registry(
    api: &ApiClient,
    name: &str,
    gateway: &str,
) -> Result<String, Failure> {
    let organizations = api.organizations().await.map_err(Failure::from)?;
    let organization_id = organizations.data.first().map_or_else(String::new, |org| org.id.clone());
    let created = api
        .post(
            "registry",
            serde_json::json!({
                "registry_name": name,
                "username": "e2e",
                "password": "e2e-pass-1",
                "registry_url": format!("http://{gateway}"),
                "registry_type": "self-hosted",
                "organization_id": organization_id,
            }),
        )
        .await
        .map_err(Failure::from)?;
    accepted("create the registry", &created)?;
    let created: serde_json::Value = created.decode().map_err(Failure::from)?;
    created
        .get("id")
        .and_then(serde_json::Value::as_str)
        .map(str::to_owned)
        .ok_or_else(|| Failure::new(format!("create registry answered without an id: {created}")))
}

/// Build `dockerfile` into `tag` with the host's docker CLI and push it.
pub fn docker_build_push(dir: &std::path::Path, tag: &str) -> Result<(), Failure> {
    let run = |mut command: std::process::Command| -> Result<(), Failure> {
        let output = command.output().map_err(Failure::from)?;
        if !output.status.success() {
            let detail = String::from_utf8_lossy(&output.stderr);
            let tail: String =
                detail.chars().rev().take(600).collect::<String>().chars().rev().collect();
            return Err(Failure::new(format!("docker for {tag} failed: {tail}")));
        }
        Ok(())
    };
    {
        let mut command = std::process::Command::new("docker");
        command.args(["build", "-t", tag]).arg(dir);
        run(command)?;
    }
    {
        let mut command = std::process::Command::new("docker");
        command.args(["push", tag]);
        run(command)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::E2eError;
    use crate::env::Options;
    use crate::report::Out;
    use reqwest::StatusCode;
    use std::cell::Cell;
    use std::sync::{Arc, Mutex, PoisonError};

    // ---- a redeploy under a request loop ----

    /// The label the smoke gives this check.
    const LABEL: &str = "no failed requests during a redeploy";

    /// An answer the server gave.
    fn answer(code: u16, body: &str) -> Response {
        Response {
            status: StatusCode::from_u16(code).unwrap(),
            body: body.to_owned(),
            set_cookie: None,
        }
    }

    /// A redeploy as the request loop saw it: the server's `answer`, how the
    /// deployment `ended`, and `requests` answers of which `failures` were no
    /// 200.
    fn seen(
        answer: Result<Response, E2eError>,
        ended: Option<&str>,
        requests: usize,
        failures: &[u16],
    ) -> Redeploy {
        Redeploy {
            answer,
            ended: ended.map(str::to_owned),
            tally: Tally { requests, failures: failures.to_vec() },
        }
    }

    /// Forty clean requests: what the loop sees when the old task simply goes
    /// on serving.
    fn forty_clean(ended: Option<&str>) -> Redeploy {
        seen(Ok(answer(200, "{}")), ended, 40, &[])
    }

    #[test]
    fn a_redeploy_that_did_not_happen_fails_the_check_however_clean_the_requests_were() {
        let refused = seen(Ok(answer(403, r#"{"title":"Forbidden"}"#)), None, 40, &[]);
        assert_eq!(
            why_not_serving(&refused).unwrap_err(),
            r#"the server did not accept the redeploy: 403 Forbidden {"title":"Forbidden"}"#
        );
        // The previous deployment's `done` is the newest row there is once a
        // request was refused. It says nothing about the redeploy.
        let refused = seen(Ok(answer(502, r#"{"title":"Upstream Error"}"#)), Some("done"), 40, &[]);
        assert_eq!(
            why_not_serving(&refused).unwrap_err(),
            r#"the server did not accept the redeploy: 502 Bad Gateway {"title":"Upstream Error"}"#
        );
        for ended in ["error", "cancelled", "timeout"] {
            assert_eq!(
                why_not_serving(&forty_clean(Some(ended))).unwrap_err(),
                format!("the redeploy ended as {ended}"),
                "a redeploy that ended {ended} is not one the application was seen through"
            );
        }
        assert_eq!(
            why_not_serving(&forty_clean(None)).unwrap_err(),
            "the redeploy was accepted but never waited for"
        );
    }

    #[tokio::test]
    async fn a_redeploy_nobody_answered_fails_the_check_too() {
        // The request the smoke sends, to a port nothing listens on.
        let port = {
            let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
            listener.local_addr().unwrap().port()
        };
        let client = ApiClient::anonymous(&format!("http://127.0.0.1:{port}/api/v1/")).unwrap();
        let error = client.application("a1", ApplicationAction::Redeploy).await.unwrap_err();
        let why = why_not_serving(&seen(Err(error), None, 40, &[])).unwrap_err();
        assert!(why.starts_with("the server could not be asked to redeploy: http: "), "{why}");
    }

    #[test]
    fn few_requests_prove_nothing_and_a_failed_one_is_named() {
        let few = forty_clean(Some("done"));
        let few = Redeploy { tally: Tally { requests: MIN_REQUESTS - 1, ..few.tally }, ..few };
        assert_eq!(
            why_not_serving(&few).unwrap_err(),
            format!(
                "only {} requests were made, too few to prove anything (at least {MIN_REQUESTS} needed)",
                MIN_REQUESTS - 1
            )
        );
        let enough = forty_clean(Some("done"));
        let enough = Redeploy { tally: Tally { requests: MIN_REQUESTS, ..enough.tally }, ..enough };
        assert_eq!(why_not_serving(&enough).unwrap(), MIN_REQUESTS);

        let failed = seen(Ok(answer(200, "{}")), Some("done"), 411, &[503, 0]);
        assert_eq!(
            why_not_serving(&failed).unwrap_err(),
            "2 of 411 requests did not answer 200, with statuses [503, 0]"
        );
        assert_eq!(why_not_serving(&forty_clean(Some("done"))).unwrap(), 40);
    }

    #[tokio::test]
    async fn the_check_is_recorded_under_its_label_with_the_count_when_it_passes() {
        let (out, written) = Out::buffer();
        let mut env = Env::new(&Options::stand_in(), out).unwrap();
        kept_serving(
            &mut env,
            LABEL,
            &seen(Ok(answer(403, r#"{"title":"Forbidden"}"#)), None, 40, &[]),
        );
        kept_serving(&mut env, LABEL, &forty_clean(Some("done")));
        assert_eq!(
            text(&written),
            "FAIL   no failed requests during a redeploy: the server did not accept the redeploy: \
             403 Forbidden {\"title\":\"Forbidden\"}\n\
             PASS   no failed requests during a redeploy: 40 of 40 requests answered 200\n"
        );
        assert_eq!(env.failed_checks(), [LABEL]);
        assert_eq!(env.check_summary(), "1 passed, 1 failed, 0 known bugs");
    }

    // ---- a deploy that a check for a known bug watched ----

    /// A deploy as a check for a known bug saw it: the server's `answer` and
    /// how the deployment `ended`.
    fn watched(answer: Result<Response, E2eError>, ended: Option<&str>) -> WatchedDeploy {
        WatchedDeploy { answer, ended: ended.map(str::to_owned) }
    }

    #[test]
    fn a_deploy_that_was_refused_or_never_ended_is_not_one_a_bug_could_have_shown_in() {
        let refused = watched(Ok(answer(403, r#"{"title":"Forbidden"}"#)), None);
        assert_eq!(
            refused.why_not_ran().as_deref(),
            Some("the server did not accept the deploy: 403 Forbidden {\"title\":\"Forbidden\"}")
        );
        // The previous deployment's `done` is the newest row there is once a request was refused. It
        // says nothing about this deploy.
        let refused = watched(Ok(answer(502, r#"{"title":"Upstream Error"}"#)), Some("done"));
        assert_eq!(
            refused.why_not_ran().as_deref(),
            Some(
                "the server did not accept the deploy: 502 Bad Gateway {\"title\":\"Upstream Error\"}"
            )
        );
        assert_eq!(
            watched(Ok(answer(200, "{}")), Some("timeout")).why_not_ran().as_deref(),
            Some("the deploy ended as timeout")
        );
        assert_eq!(
            watched(Ok(answer(200, "{}")), None).why_not_ran().as_deref(),
            Some("the deploy was accepted but never waited for")
        );
        // It ended, however it ended: what came of it is what the check reads.
        for ended in ["done", "error", "cancelled"] {
            assert!(
                watched(Ok(answer(200, "{}")), Some(ended)).why_not_ran().is_none(),
                "a deploy that ended {ended} ran"
            );
        }
    }

    #[tokio::test]
    async fn a_deploy_nobody_answered_is_not_one_either() {
        // The request the smoke sends, to a port nothing listens on.
        let port = {
            let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
            listener.local_addr().unwrap().port()
        };
        let client = ApiClient::anonymous(&format!("http://127.0.0.1:{port}/api/v1/")).unwrap();
        let error = client.application("a1", ApplicationAction::Deploy).await.unwrap_err();
        let why = watched(Err(error), None).why_not_ran().unwrap();
        assert!(why.starts_with("the server could not be asked to deploy: http: "), "{why}");
    }

    fn text(written: &Arc<Mutex<Vec<u8>>>) -> String {
        String::from_utf8(written.lock().unwrap_or_else(PoisonError::into_inner).clone()).unwrap()
    }

    #[test]
    fn an_application_knows_its_service_and_its_host() {
        let app = App { id: "a1".to_owned(), name: "whoami".to_owned() };
        assert_eq!(app.service(), "oxploy-whoami");
        assert_eq!(app.host(), "whoami.e2e.test");
    }

    #[test]
    fn a_refusal_stops_the_scenario_and_says_what_the_server_answered() {
        let refused = Response {
            status: reqwest::StatusCode::FORBIDDEN,
            body: r#"{"title":"Forbidden"}"#.to_owned(),
            set_cookie: None,
        };
        let error = accepted("deploy", &refused).unwrap_err();
        assert_eq!(error.message, "deploy: 403 Forbidden {\"title\":\"Forbidden\"}");
        let made = Response {
            status: reqwest::StatusCode::CREATED,
            body: "{}".to_owned(),
            set_cookie: None,
        };
        assert!(accepted("deploy", &made).is_ok());
    }

    #[tokio::test]
    async fn the_request_loop_counts_every_answer_including_the_one_in_flight_at_the_stop() {
        let (stop, stopped) = watch::channel(false);
        let answers = [200_u16, 200, 503, 0];
        let asked = Cell::new(0_usize);
        let tally = hammer(stopped, || {
            let status = answers[asked.get()];
            asked.set(asked.get() + 1);
            if asked.get() == answers.len() - 1 {
                // The signal comes while this answer is still on its way.
                let _ = stop.send(true);
            }
            async move { status }
        })
        .await;
        assert_eq!(
            tally,
            Tally { requests: 3, failures: vec![503] },
            "three answers were counted, the one that brought the signal included"
        );
    }

    #[tokio::test]
    async fn a_request_loop_that_was_stopped_before_it_started_asks_for_nothing() {
        let (stop, stopped) = watch::channel(false);
        stop.send(true).unwrap();
        let mut asked = 0;
        let tally = hammer(stopped, || {
            asked += 1;
            async { 200 }
        })
        .await;
        assert_eq!(tally, Tally::default());
        assert_eq!(asked, 0);
    }

    /// A command in a container that finished with `exit` and wrote `output` to stderr.
    fn ran(exit: i64, output: &str) -> ExecResult {
        ExecResult { exit_code: Some(exit), stdout: String::new(), stderr: output.to_owned() }
    }

    #[test]
    fn what_a_check_reports_of_an_answer_is_its_last_line_that_says_something() {
        let warning =
            "mysql: [Warning] Using a password on the command line interface can be insecure.";
        let denied =
            "ERROR 1045 (28000): Access denied for user 'app'@'localhost' (using password: YES)";
        assert_eq!(last_line(&format!("{warning}\n{denied}\n")), denied);
        assert_eq!(last_line(""), "");
        assert_eq!(last_line(&"x".repeat(300)).chars().count(), 200);
    }

    #[test]
    fn a_refusal_needs_a_command_that_ran_and_did_not_exit_0() {
        assert_eq!(
            Verdict::read(&ran(1, "ERROR 1045 (28000): Access denied for user 'app'@'localhost'")),
            Verdict::Refused
        );
        assert_eq!(Verdict::read(&ran(0, "1")), Verdict::NotRefused);
        // 125 to 127 are Docker's own: the command never started.
        assert_eq!(
            Verdict::read(&ran(125, "Error response from daemon: Container c1 is not running")),
            Verdict::NotRun
        );
        assert_eq!(
            Verdict::read(&ran(
                127,
                "OCI runtime exec failed: exec failed: unable to start container process"
            )),
            Verdict::NotRun
        );
        let unfinished = ExecResult { exit_code: None, ..ExecResult::default() };
        assert_eq!(Verdict::read(&unfinished), Verdict::NotRun);
    }
}

// ---------------------------------------------------------------------------
// Proxy requests (P25 edge scenarios): one request through the proxy of
// the stack to an application host, with extra headers and cookies, no
// redirect following. Mirrors the helper of `forward_auth` for plain
// HTTP domains.
// ---------------------------------------------------------------------------

/// What the proxy answered.
#[derive(Debug, Clone)]
pub struct EdgeProxyAnswer {
    /// HTTP status.
    pub status: u16,
    /// `Location` header, when one came back.
    pub location: String,
    /// Response body.
    pub body: String,
    /// `Set-Cookie` name=value pairs, for the next request.
    pub set_cookies: Vec<String>,
    /// `X-Oxploy-Cache` header (`HIT`/`MISS`/`BYPASS`), when the cache handled it.
    pub cache: String,
}

/// One request through the proxy to `host` at `path`.
pub async fn edge_proxy_request(
    env: &Env,
    method: &str,
    host: &str,
    path: &str,
    headers: &[(String, String)],
    cookies: &[String],
    body: Option<String>,
) -> Result<EdgeProxyAnswer, Failure> {
    let proxy = env.traefik().ok_or_else(|| Failure::new("the stack has no proxy address"))?;
    let client = reqwest::Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .build()
        .map_err(|e| Failure::new(e.to_string()))?;
    let url = format!("http://{proxy}{path}");
    let mut request = match method {
        "POST" => client.post(&url),
        _ => client.get(&url),
    }
    .header(reqwest::header::HOST, host);
    for (name, value) in headers {
        request = request.header(name.as_str(), value.as_str());
    }
    if !cookies.is_empty() {
        request = request.header(reqwest::header::COOKIE, cookies.join("; "));
    }
    if let Some(body) = body {
        request = request.header(reqwest::header::CONTENT_TYPE, "application/json").body(body);
    }
    let response =
        request.send().await.map_err(|e| Failure::new(format!("proxy request failed: {e}")))?;
    let status = response.status().as_u16();
    let location = response
        .headers()
        .get(reqwest::header::LOCATION)
        .and_then(|v| v.to_str().ok())
        .unwrap_or_default()
        .to_owned();
    let set_cookies: Vec<String> = response
        .headers()
        .get_all(reqwest::header::SET_COOKIE)
        .iter()
        .filter_map(|v| v.to_str().ok())
        .filter_map(|v| v.split(';').next())
        .map(|pair| pair.trim().to_owned())
        .collect();
    let cache = response
        .headers()
        .get("x-oxploy-cache")
        .and_then(|v| v.to_str().ok())
        .unwrap_or_default()
        .to_owned();
    let body = response.text().await.unwrap_or_default();
    Ok(EdgeProxyAnswer { status, location, body, set_cookies, cache })
}
