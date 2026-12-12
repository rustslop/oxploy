//! Provisioning a real node (P11.S02, SRV-003) on the two-node harness.
//!
//! Node B is provisioned through `POST /servers/{id}/setup-server`, then
//! validated, then provisioned again: the second run changes nothing.
//! Node B is one distro; the other five are covered by the script unit
//! tests in `oxploy-infra` (`six_distro_matrix_scripts`).

use std::time::Duration;

use futures_util::future::BoxFuture;
use serde_json::{Value, json};

use crate::Failure;
use crate::env::Env;

/// Provisioning installs packages and pulls the proxy image: it is given
/// twenty minutes, twice.
const PROVISION_TIMEOUT: Duration = Duration::from_mins(20);

/// Run the scenario: provision node B through the API, validate it, and provision it again.
pub fn run(env: &mut Env) -> BoxFuture<'_, Result<(), Failure>> {
    Box::pin(async move {
        let api = env.api()?;
        let server = env.need("remote server id", env.remote_server())?;

        env.section("Provisioning node B");
        let first = provision(&api, &server.id).await?;
        check_provisioned(env, "the first provisioning", &first);

        env.section("Node B validates after provisioning");
        check_valid(env, &api, &server.id).await?;

        env.section("Provisioning node B again changes nothing");
        let second = provision(&api, &server.id).await?;
        check_provisioned(env, "the second provisioning", &second);
        check_valid(env, &api, &server.id).await?;
        Ok(())
    })
}

async fn provision(api: &crate::api::ApiClient, server_id: &str) -> Result<Value, Failure> {
    let response = api
        .send(
            reqwest::Method::POST,
            &format!("servers/{server_id}/setup-server"),
            Some("{}".to_owned()),
            PROVISION_TIMEOUT,
        )
        .await?;
    if response.code() != 200 {
        return Err(Failure::new(format!(
            "setup-server answered {}: {}",
            response.code(),
            response.problem()
        )));
    }
    response.decode::<Value>().map_err(Failure::from)
}

fn check_provisioned(env: &mut Env, label: &str, result: &Value) {
    for field in [
        "docker_installed",
        "snap_guarded",
        "build_tools_installed",
        "directories_created",
        "swarm_initialized",
        "network_created",
    ] {
        env.is(&format!("{label} reports {field}"), result[field] == Value::Bool(true), || {
            format!("{label} answered {result}")
        });
    }
    env.is(
        &format!("{label} leaves a proxy running"),
        result["proxy_running"] == Value::Bool(true),
        || format!("{label} answered {result}"),
    );
}

async fn check_valid(
    env: &mut Env,
    api: &crate::api::ApiClient,
    server_id: &str,
) -> Result<(), Failure> {
    let validated = api.validate_server(server_id).await?;
    let report: Value = validated.decode().unwrap_or_else(|_| json!({}));
    env.is(
        "validate vouches for the provisioned node",
        report["valid"] == Value::Bool(true),
        || format!("validate answered {}: {report}", validated.code()),
    );
    let docker = report["checks"]
        .as_array()
        .and_then(|checks| checks.iter().find(|check| check["name"] == json!("docker_version")))
        .and_then(|check| check["passed"].as_bool())
        .unwrap_or(false);
    env.is("the docker_version check passes on the provisioned node", docker, || {
        format!("validate answered {report}")
    });
    Ok(())
}
