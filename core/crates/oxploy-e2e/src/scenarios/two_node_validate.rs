//! Server validate and prerequisites check the actual remote server (P03.S01).
//!
//! A healthy node B passes over SSH, a stopped one fails, a missing server id
//! is an error and never falls back to local, and a key stored with its
//! private half logs in while one stored by its public
//! half alone is refused.

use futures_util::future::BoxFuture;
use serde_json::{Value, json};

use super::steps;
use crate::Failure;
use crate::api::{CreateServer, Id, Page, Prerequisites, SshKey};
use crate::env::Env;
use crate::nodes::{Node, SSH_PORT, SSH_USER};

/// The scenario: prerequisites and validate against node B, a dead server,
/// a missing server id, and a key the scenario itself owns.
pub fn run(env: &mut Env) -> BoxFuture<'_, Result<(), Failure>> {
    Box::pin(async move {
        let api = env.api()?;
        let server = env.need("remote server id", env.remote_server())?;
        let node_b = env.node(Node::B)?.clone();
        let version = crate::docker::daemon_version(&node_b).await.unwrap_or_default();

        env.section("Prerequisites over SSH");
        let report = api.get(&format!("servers/{}/prerequisites", server.id)).await?;
        env.eq("prerequisites on node B are answered", &report.code(), &200);
        let report: Prerequisites = report.decode()?;
        env.is(
            "the report names node B's Docker daemon",
            !version.is_empty() && report.docker_version.contains(&version),
            || format!("it says '{}'; node B's daemon is version {version}", report.docker_version),
        );
        let docker_check = report.checks.iter().find(|check| check.name == "docker_version");
        env.is(
            "the docker_version check passes on node B",
            docker_check.is_some_and(|check| check.passed),
            || {
                docker_check.map_or_else(
                    || String::from("no docker_version check in the report"),
                    |check| format!("{}: {}", check.name, check.detail),
                )
            },
        );

        env.section("Validate a healthy remote");
        let validated = api.validate_server(&server.id).await?;
        env.eq("validate answers for node B", &validated.code(), &200);
        let answer: Value = validated.decode()?;
        env.eq("validate vouches for the healthy node B", &answer["valid"], &Value::Bool(true));
        env.eq("validate reports ssh on node B", &answer["ssh"], &Value::Bool(true));
        env.eq("validate reports docker on node B", &answer["docker"], &Value::Bool(true));

        env.section("Validate a stopped remote");
        // A server row at an address nothing listens on, with the generated key: the
        // connection is refused at once, so validate must say so rather than vouch.
        let keys: Page<SshKey> = api.get("ssh-keys").await?.decode()?;
        let generated = env.need(
            "the generated key's id",
            keys.data.iter().find(|key| !key.id.is_empty()).map(|key| key.id.clone()),
        )?;
        let dead = api
            .post_typed(
                "servers",
                &CreateServer {
                    name: "stopped".to_owned(),
                    ip_address: "127.0.0.1".to_owned(),
                    port: Some(1),
                    username: SSH_USER.to_owned(),
                    ssh_key_id: Some(generated),
                    organization_id: "default".to_owned(),
                    jump_server_id: None,
                },
            )
            .await?
            .decode::<Id>()?;
        let refused = api.validate_server(&dead.id).await?;
        env.eq("validate answers about a stopped remote", &refused.code(), &200);
        let answer: Value = refused.decode()?;
        env.eq(
            "validate does not vouch for a stopped remote",
            &answer["valid"],
            &Value::Bool(false),
        );
        env.eq("validate reports no ssh on a stopped remote", &answer["ssh"], &Value::Bool(false));
        let prerequisites = api.get(&format!("servers/{}/prerequisites", dead.id)).await?;
        env.is(
            "prerequisites on a stopped remote are refused, not answered",
            !(200..300).contains(&prerequisites.code()),
            || format!("it answered {}: {}", prerequisites.code(), prerequisites.problem()),
        );

        env.section("A missing server id");
        let missing_validate = api.validate_server("no-such-server").await?;
        env.eq("validate of a missing server is an error", &missing_validate.code(), &404);
        let missing_prerequisites = api.get("servers/no-such-server/prerequisites").await?;
        env.eq(
            "prerequisites of a missing server is an error",
            &missing_prerequisites.code(),
            &404,
        );

        env.section("A key stored by its public half");
        // Stored by its public half alone, a key can never log in, so the server must
        // refuse it instead of answering success for a key that cannot work.
        let public = env.need(
            "the generated key's public half",
            keys.data
                .iter()
                .find(|key| !key.public_key.is_empty())
                .map(|key| key.public_key.clone()),
        )?;
        let stored =
            api.post("ssh-keys", json!({ "name": "public-half", "public_key": public })).await?;
        env.is(
            "a key stored by its public half alone is refused",
            !(200..300).contains(&stored.code()),
            || format!("it answered {}: {}", stored.code(), stored.problem()),
        );

        env.section("A key stored with its private half");
        let (private_key, owned_public) = steps::make_keypair(env).await?;
        steps::authorize_key_on_b(env, &owned_public).await?;
        let stored = api
            .post(
                "ssh-keys",
                json!({ "name": "owned", "private_key": private_key, "public_key": owned_public }),
            )
            .await?;
        env.eq("a key stored with its private half is accepted", &stored.code(), &200);
        let stored: SshKey = stored.decode()?;
        let owned = api
            .post_typed(
                "servers",
                &CreateServer {
                    name: "owned-b".to_owned(),
                    ip_address: server.address.to_string(),
                    port: Some(i32::from(SSH_PORT)),
                    username: SSH_USER.to_owned(),
                    ssh_key_id: Some(stored.id),
                    organization_id: "default".to_owned(),
                    jump_server_id: None,
                },
            )
            .await?;
        env.eq("a server can be given the owned key", &owned.code(), &200);
        let owned: Id = owned.decode()?;
        let report = api.get(&format!("servers/{}/prerequisites", owned.id)).await?;
        env.eq("prerequisites over the owned key are answered", &report.code(), &200);
        let validated = api.validate_server(&owned.id).await?;
        let answer: Value = validated.decode()?;
        env.eq(
            "validate vouches for node B over the owned key",
            &answer["valid"],
            &Value::Bool(true),
        );
        Ok(())
    })
}
