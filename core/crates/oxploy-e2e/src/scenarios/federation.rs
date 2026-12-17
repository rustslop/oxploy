//! Federation between panels (P21.S03, MSH-008/009/010).
//!
//! Two genuinely separate Oxploy panels run here: this environment's panel A
//! and a second panel B process with its own database, port and data
//! directory. Panel B issues a scoped grant; panel A registers it as a peer,
//! syncs its cached projects and stacks, acts on a stack over HTTP (deploy,
//! redeploy, stop, restart, logs), and every action is audited on both sides.
//! A peer whose cached data is older than five minutes is marked stale while
//! its snapshot stays readable, an unreachable peer records why and keeps its
//! snapshot, and revoking the grant stops the very next remote action and
//! sync at once. Finally a signed promotion bundle exports a server with its
//! application, project, environment and compose stack from panel A; panel B
//! refuses a tampered bundle and imports the real one with the server's apps
//! intact and attached to the promoted server.

use std::collections::BTreeMap;
use std::time::Duration;

use futures_util::future::BoxFuture;
use serde_json::{Value, json};

use super::steps::WHOAMI;
use crate::Failure;
use crate::api::{CreateApplication, DeploymentKind, Source};
use crate::env::Env;

fn body_of(text: &str) -> Value {
    serde_json::from_str(text).unwrap_or(Value::Null)
}

fn peer_by_id(body: &Value, id: &str) -> Value {
    body.get("peers")
        .and_then(Value::as_array)
        .and_then(|peers| {
            peers.iter().find(|peer| peer.get("id").and_then(Value::as_str) == Some(id))
        })
        .cloned()
        .unwrap_or(Value::Null)
}

fn snapshot_has_project(peer: &Value, name: &str) -> bool {
    peer.get("snapshot")
        .and_then(|snapshot| snapshot.get("projects"))
        .and_then(Value::as_array)
        .is_some_and(|items| {
            items.iter().any(|item| item.get("name").and_then(Value::as_str) == Some(name))
        })
}

fn snapshot_has_application(peer: &Value, id: &str) -> bool {
    peer.get("snapshot")
        .and_then(|snapshot| snapshot.get("applications"))
        .and_then(Value::as_array)
        .is_some_and(|items| {
            items.iter().any(|item| item.get("id").and_then(Value::as_str) == Some(id))
        })
}

fn named_item<'a>(items: &'a Value, name: &str) -> Option<&'a Value> {
    items.as_array()?.iter().find(|item| item.get("name").and_then(Value::as_str) == Some(name))
}

fn payload_item(payload: &Value, key: &str, name: &str) -> Value {
    payload
        .get(key)
        .and_then(Value::as_array)
        .and_then(|items| {
            items.iter().find(|item| item.get("name").and_then(Value::as_str) == Some(name))
        })
        .cloned()
        .unwrap_or(Value::Null)
}

fn sql_literal(value: &str) -> String {
    format!("'{}'", value.replace('\'', "''"))
}

/// The scenario, checks included.
pub fn run(env: &mut Env) -> BoxFuture<'_, Result<(), Failure>> {
    Box::pin(async move {
        let api = env.api()?;
        let admin_email = env.admin_email().to_owned();

        env.section("Two separate panels, a scoped grant and the cached peer view");
        let panel = env.start_second_panel().await?;
        let panel_a_url = env.url();
        let panel_detail =
            format!("panel A at {panel_a_url}, panel B at {} using {}", panel.url, panel.database);
        env.is(
            "the second panel is a different process and database",
            panel.url != panel_a_url && panel.database == "oxploy_b",
            || panel_detail,
        );
        let project_b = panel.api.create_project("panel-b-project").await?;
        env.is("panel B creates a project of its own", !project_b.id.is_empty(), || {
            "panel B returned an empty project id".to_owned()
        });
        let app_b = panel
            .api
            .create_application(&CreateApplication {
                name: "fedapp-b".to_owned(),
                project_id: project_b.id.clone(),
                source_type: Some(Source::Docker),
                docker_image: Some(WHOAMI.to_owned()),
                ..CreateApplication::default()
            })
            .await?;
        let app_b_id = env.need_id("panel B application id", Ok(app_b.id))?;

        let granted = panel
            .api
            .post(
                "federation/grants",
                json!({ "name": "panel-a", "scopes": ["read", "deploy", "restart", "logs"] }),
            )
            .await?;
        env.eq("panel B issues a scoped grant", &granted.code(), &200);
        let grant = body_of(&granted.body);
        let token = grant["token"].as_str().unwrap_or_default().to_owned();
        let grant_id = grant["id"].as_str().unwrap_or_default().to_owned();
        env.is("a grant token is issued once", !token.is_empty() && !grant_id.is_empty(), || {
            granted.problem()
        });

        let created_peer = api
            .post(
                "federation/peers",
                json!({
                    "name": "panel-b",
                    "base_url": panel.url.clone(),
                    "token": token.clone(),
                    "scopes": ["read", "deploy", "restart", "logs"],
                }),
            )
            .await?;
        env.eq("panel A registers panel B as a peer", &created_peer.code(), &200);
        let peer = body_of(&created_peer.body);
        let peer_id = env.need_id(
            "federation peer id",
            Ok(peer["id"].as_str().unwrap_or_default().to_owned()),
        )?;
        env.is(
            "the peer answer hides the grant token",
            !token.is_empty() && !created_peer.body.contains(&token),
            || created_peer.problem(),
        );
        env.is("a new peer is stale until it syncs", peer["stale"].as_bool() == Some(true), || {
            created_peer.problem()
        });

        let synced = api.post(&format!("federation/peers/{peer_id}/sync"), json!({})).await?;
        env.eq("panel A syncs panel B", &synced.code(), &200);
        let synced_peer = body_of(&synced.body);
        env.is("the synced peer is fresh", synced_peer["stale"].as_bool() == Some(false), || {
            synced.problem()
        });
        env.is(
            "the cached snapshot lists panel B's project",
            snapshot_has_project(&synced_peer, "panel-b-project"),
            || synced.problem(),
        );
        env.is(
            "the cached snapshot lists panel B's application",
            snapshot_has_application(&synced_peer, &app_b_id),
            || synced.problem(),
        );
        let listed = api.get("federation/peers").await?;
        env.eq("panel A lists its peers", &listed.code(), &200);
        let listed_peer = peer_by_id(&body_of(&listed.body), &peer_id);
        env.is(
            "the combined view carries the cached snapshot",
            snapshot_has_application(&listed_peer, &app_b_id),
            || listed.problem(),
        );

        env.section("Panel A redeploys and reads panel B's stack");
        let deploy_path = format!("federation/peers/{peer_id}/application/{app_b_id}/deploy");
        let first_deploy = api.post(&deploy_path, json!({})).await?;
        env.eq("panel A deploys panel B's application", &first_deploy.code(), &200);
        let first_answer = body_of(&first_deploy.body)["answer"].clone();
        env.is(
            "the peer deploy queues a job on panel B",
            first_answer["ok"] == json!(true)
                && first_answer["deployment_id"].as_str().is_some_and(|id| !id.is_empty()),
            || first_deploy.problem(),
        );
        let deployments_before =
            panel.api.deployments(DeploymentKind::Application, &app_b_id).await?;
        env.is("panel B records the deployment", !deployments_before.is_empty(), || {
            "panel B listed no deployment".to_owned()
        });
        let second_deploy = api.post(&deploy_path, json!({})).await?;
        env.eq("panel A redeploys panel B's application", &second_deploy.code(), &200);
        let deployments_after =
            panel.api.deployments(DeploymentKind::Application, &app_b_id).await?;
        env.is(
            "panel B records the redeploy",
            deployments_after.len() > deployments_before.len(),
            || {
                format!(
                    "panel B listed {} deployments before and {} after",
                    deployments_before.len(),
                    deployments_after.len()
                )
            },
        );
        let stopped = api
            .post(&format!("federation/peers/{peer_id}/application/{app_b_id}/stop"), json!({}))
            .await?;
        env.eq("panel A stops panel B's application", &stopped.code(), &200);
        let restarted = api
            .post(&format!("federation/peers/{peer_id}/application/{app_b_id}/restart"), json!({}))
            .await?;
        env.eq("panel A restarts panel B's application", &restarted.code(), &200);
        let logs = api
            .post(&format!("federation/peers/{peer_id}/application/{app_b_id}/logs"), json!({}))
            .await?;
        env.eq("panel A reads panel B's application logs", &logs.code(), &200);
        env.is(
            "the peer answers the logs call",
            body_of(&logs.body)["answer"].get("logs").is_some(),
            || logs.problem(),
        );

        let remote_audit = api.get("audit-logs?action=federation.remote&per_page=200").await?;
        env.eq("panel A lists federation remote audits", &remote_audit.code(), &200);
        let remote_audit_rows =
            body_of(&remote_audit.body)["data"].as_array().cloned().unwrap_or_default();
        for action in ["deploy", "stop", "restart", "logs"] {
            let seen = remote_audit_rows.iter().any(|row| {
                row["resource_id"].as_str() == Some(peer_id.as_str())
                    && row["metadata"].as_str().is_some_and(|meta| meta.contains(action))
            });
            env.is(&format!("panel A audits the remote {action}"), seen, || remote_audit.problem());
        }
        env.is(
            "panel A audits remote actions as the signed-in admin",
            remote_audit_rows
                .iter()
                .any(|row| row["user_email"].as_str() == Some(admin_email.as_str())),
            || remote_audit.problem(),
        );
        let agent_audit = panel.api.get("audit-logs?action=federation.agent&per_page=200").await?;
        env.eq("panel B lists federation agent audits", &agent_audit.code(), &200);
        let agent_audit_rows =
            body_of(&agent_audit.body)["data"].as_array().cloned().unwrap_or_default();
        for action in ["deploy", "stop", "restart", "logs"] {
            let seen = agent_audit_rows.iter().any(|row| {
                row["resource_id"].as_str() == Some(app_b_id.as_str())
                    && row["metadata"].as_str().is_some_and(|meta| meta.contains(action))
            });
            env.is(&format!("panel B audits the agent {action}"), seen, || agent_audit.problem());
        }
        env.is(
            "panel B audits the actions as the grant",
            agent_audit_rows.iter().any(|row| {
                row["user_email"]
                    .as_str()
                    .is_some_and(|email| email.starts_with("federation-grant:"))
            }),
            || agent_audit.problem(),
        );

        env.section("A stale peer keeps its snapshot and an unreachable peer says why");
        let aged_sql = format!(
            "UPDATE federation_peer SET last_sync_at = extract(epoch from now())::bigint - 301 WHERE id = {}",
            sql_literal(&peer_id)
        );
        let aged = env.panel_sql("oxploy", &aged_sql).await?;
        env.is("the peer's last sync is aged past five minutes", aged.succeeded(), || {
            aged.output()
        });
        let stale_list = api.get("federation/peers").await?;
        let stale_peer = peer_by_id(&body_of(&stale_list.body), &peer_id);
        env.is(
            "a peer older than five minutes is marked stale",
            stale_peer["stale"].as_bool() == Some(true),
            || stale_list.problem(),
        );
        env.is(
            "the stale peer keeps its cached snapshot",
            snapshot_has_application(&stale_peer, &app_b_id),
            || stale_list.problem(),
        );
        let refreshed = api.post(&format!("federation/peers/{peer_id}/sync"), json!({})).await?;
        env.eq("panel A syncs the aged peer again", &refreshed.code(), &200);
        let refreshed_peer = body_of(&refreshed.body);
        env.is(
            "the refreshed peer is fresh again",
            refreshed_peer["stale"].as_bool() == Some(false),
            || refreshed.problem(),
        );
        let unreachable_sql = format!(
            "UPDATE federation_peer SET base_url = 'http://127.0.0.1:9' WHERE id = {}",
            sql_literal(&peer_id)
        );
        let unreachable = env.panel_sql("oxploy", &unreachable_sql).await?;
        env.is("the peer's address is pointed at a closed port", unreachable.succeeded(), || {
            unreachable.output()
        });
        let failed = api.post(&format!("federation/peers/{peer_id}/sync"), json!({})).await?;
        env.eq("syncing an unreachable peer fails with bad gateway", &failed.code(), &502);
        let error_list = api.get("federation/peers").await?;
        let error_peer = peer_by_id(&body_of(&error_list.body), &peer_id);
        env.is(
            "the unreachable peer records why its sync failed",
            error_peer["last_sync_error"]
                .as_str()
                .is_some_and(|error| error.contains("could not be reached")),
            || error_list.problem(),
        );
        env.is(
            "the unreachable peer keeps its last snapshot",
            snapshot_has_application(&error_peer, &app_b_id),
            || error_list.problem(),
        );
        let restored_sql = format!(
            "UPDATE federation_peer SET base_url = {} WHERE id = {}",
            sql_literal(&panel.url),
            sql_literal(&peer_id)
        );
        let restored = env.panel_sql("oxploy", &restored_sql).await?;
        env.is("the peer's address is restored", restored.succeeded(), || restored.output());
        let resynced = api.post(&format!("federation/peers/{peer_id}/sync"), json!({})).await?;
        env.eq("the restored peer syncs again", &resynced.code(), &200);
        let resynced_peer = body_of(&resynced.body);
        env.is(
            "a successful sync clears the old error",
            resynced_peer["last_sync_error"].is_null(),
            || resynced.problem(),
        );
        env.is(
            "the snapshot is intact after the error",
            snapshot_has_application(&resynced_peer, &app_b_id),
            || resynced.problem(),
        );

        env.section("A revoked grant stops panel A at once");
        let revoked = panel
            .api
            .post(&format!("federation/grants/{grant_id}/revoke"), json!({ "confirm": true }))
            .await?;
        env.eq("panel B revokes the grant", &revoked.code(), &200);
        let bearer = format!("Bearer {token}");
        let direct = panel
            .api
            .send_with_headers(
                reqwest::Method::GET,
                "federation/agent/snapshot",
                None,
                Duration::from_secs(30),
                &[("authorization", &bearer)],
            )
            .await?;
        env.eq("the revoked token reads nothing directly on panel B", &direct.code(), &401);
        let refused = api
            .post(&format!("federation/peers/{peer_id}/application/{app_b_id}/logs"), json!({}))
            .await?;
        env.eq("panel A's next remote action is stopped at once", &refused.code(), &403);
        let sync_refused = api.post(&format!("federation/peers/{peer_id}/sync"), json!({})).await?;
        env.eq("a revoked grant refuses the next sync", &sync_refused.code(), &403);
        let revoked_list = api.get("federation/peers").await?;
        let revoked_peer = peer_by_id(&body_of(&revoked_list.body), &peer_id);
        env.is(
            "the peer records the refused sync",
            revoked_peer["last_sync_error"].as_str().is_some_and(|error| {
                error.contains("answered 401") || error.contains("peer panel")
            }),
            || revoked_list.problem(),
        );
        env.is(
            "the peer keeps its snapshot after revocation",
            snapshot_has_application(&revoked_peer, &app_b_id),
            || revoked_list.problem(),
        );

        env.section("A promoted server carries its apps and stack to panel B");
        let promote_project = api.create_project("promote-src").await?;
        let server_res = api
            .post(
                "servers",
                json!({
                    "name": "promo-node",
                    "ip_address": "203.0.113.10",
                    "port": 2222,
                    "username": "root",
                    "organization_id": promote_project.organization_id,
                    "runtime_target": "standalone",
                }),
            )
            .await?;
        env.eq("panel A creates the server to promote", &server_res.code(), &200);
        let server_id = env.need_id(
            "promotion server id",
            Ok(body_of(&server_res.body)["id"].as_str().unwrap_or_default().to_owned()),
        )?;
        let promote_app = api
            .create_application(&CreateApplication {
                name: "promoted-app".to_owned(),
                project_id: promote_project.id.clone(),
                server_id: Some(server_id.clone()),
                source_type: Some(Source::Docker),
                docker_image: Some(WHOAMI.to_owned()),
                ..CreateApplication::default()
            })
            .await?;
        let promote_app_id = env.need_id("promoted application id", Ok(promote_app.id))?;
        let saved_env = api
            .save_environment(
                &promote_app_id,
                BTreeMap::from([
                    ("PROMOTED_FLAG".to_owned(), "kept".to_owned()),
                    ("GREETING".to_owned(), "hello world".to_owned()),
                ]),
            )
            .await?;
        env.eq("the promoted application's environment is saved", &saved_env.code(), &200);
        let compose_res = api
            .post(
                "compose",
                json!({
                    "name": "promoted-stack",
                    "project_id": promote_project.id.clone(),
                    "server_id": server_id.clone(),
                    "compose_source_type": "raw",
                    "compose_content": "services:\n  web:\n    image: traefik/whoami:v1.10\n",
                }),
            )
            .await?;
        env.eq("panel A creates the compose stack to promote", &compose_res.code(), &200);
        let promote_stack_id = env.need_id(
            "promoted compose id",
            Ok(body_of(&compose_res.body)["id"].as_str().unwrap_or_default().to_owned()),
        )?;
        let saved_stack_env = api
            .post(
                &format!("compose/{promote_stack_id}/save-environment"),
                json!({ "env_vars": { "STACK_FLAG": "kept" } }),
            )
            .await?;
        env.eq("the promoted stack's environment is saved", &saved_stack_env.code(), &200);

        let bundle_res = api
            .post(
                &format!("servers/{server_id}/federation/promote-bundle"),
                json!({ "confirm": true }),
            )
            .await?;
        env.eq("panel A exports a signed promotion bundle", &bundle_res.code(), &200);
        let bundle = body_of(&bundle_res.body);
        let payload = bundle["payload"].clone();
        env.eq(
            "the bundle names the server",
            payload["server"]["name"].as_str().unwrap_or_default(),
            "promo-node",
        );
        let exported_app = payload_item(&payload, "applications", "promoted-app");
        env.is(
            "the bundle carries the server's application",
            exported_app.get("name").is_some(),
            || bundle_res.problem(),
        );
        env.is(
            "the bundle carries the application's image",
            exported_app["docker_image"].as_str() == Some(WHOAMI),
            || bundle_res.problem(),
        );
        env.is(
            "the bundle carries the application's environment",
            exported_app["env"]
                .as_str()
                .is_some_and(|env_text| env_text.contains("PROMOTED_FLAG=kept")),
            || bundle_res.problem(),
        );
        let exported_stack = payload_item(&payload, "composes", "promoted-stack");
        env.is(
            "the bundle carries the server's compose stack",
            exported_stack.get("name").is_some(),
            || bundle_res.problem(),
        );
        env.is(
            "the bundle carries the compose file",
            exported_stack["compose_file"]
                .as_str()
                .is_some_and(|file| file.contains("traefik/whoami")),
            || bundle_res.problem(),
        );
        env.is(
            "the bundle carries the stack's environment",
            exported_stack["env"]
                .as_str()
                .is_some_and(|env_text| env_text.contains("STACK_FLAG=kept")),
            || bundle_res.problem(),
        );
        env.is(
            "the bundle leaves out server key material and tokens",
            payload["server"].get("ssh_key_id").is_none()
                && payload["server"].get("cloudflare_tunnel_token").is_none()
                && payload["server"].get("agent_token_hash").is_none(),
            || bundle_res.problem(),
        );
        env.is(
            "the bundle leaves out app passwords, tokens and keys",
            [
                "password",
                "refresh_token",
                "build_secrets",
                "custom_git_ssh_key_id",
                "manual_webhook_secret_github",
                "registry_id",
            ]
            .iter()
            .all(|field| exported_app.get(*field).is_none()),
            || bundle_res.problem(),
        );

        let mut tampered = bundle.clone();
        tampered["payload"]["server"]["name"] = json!("tampered");
        let refused_bundle =
            panel.api.post("federation/promote/import", json!({ "bundle": tampered })).await?;
        env.eq("panel B refuses a tampered promotion bundle", &refused_bundle.code(), &422);
        let servers_before = panel.api.get("servers").await?;
        env.is(
            "nothing was imported from the tampered bundle",
            !servers_before.body.contains("promo-node")
                && !servers_before.body.contains("tampered"),
            || servers_before.problem(),
        );
        let imported =
            panel.api.post("federation/promote/import", json!({ "bundle": bundle })).await?;
        env.eq("panel B imports the promotion bundle", &imported.code(), &200);
        let imported_body = body_of(&imported.body);
        let imported_server_id = env.need_id(
            "imported server id",
            Ok(imported_body["server_id"].as_str().unwrap_or_default().to_owned()),
        )?;
        env.is(
            "the import reports the promoted server and its stacks",
            imported_body["promoted"].as_bool() == Some(true)
                && imported_body["applications"].as_u64() == Some(1)
                && imported_body["composes"].as_u64() == Some(1),
            || imported.problem(),
        );

        let servers_b = panel.api.get("servers").await?;
        env.eq("panel B lists its servers after import", &servers_b.code(), &200);
        let servers_body = body_of(&servers_b.body);
        let server_item = named_item(&servers_body["data"], "promo-node").cloned();
        env.is("the promoted server is listed on panel B", server_item.is_some(), || {
            servers_b.problem()
        });
        let server_item = server_item.unwrap_or(Value::Null);
        env.eq(
            "the promoted server has its own id on panel B",
            server_item["id"].as_str().unwrap_or_default(),
            imported_server_id.as_str(),
        );
        env.is(
            "the promoted server keeps its address and runtime",
            server_item["ip_address"].as_str() == Some("203.0.113.10")
                && server_item["runtime_target"].as_str() == Some("standalone"),
            || servers_b.problem(),
        );

        let applications_from_peer = panel.api.get("applications").await?;
        env.eq("panel B lists its applications after import", &applications_from_peer.code(), &200);
        let applications_from_peerody = body_of(&applications_from_peer.body);
        let imported_app = named_item(&applications_from_peerody["data"], "promoted-app").cloned();
        env.is("the promoted application is listed on panel B", imported_app.is_some(), || {
            applications_from_peer.problem()
        });
        let imported_app = imported_app.unwrap_or(Value::Null);
        env.is(
            "the promoted application points at the promoted server",
            imported_app["server_id"].as_str() == Some(imported_server_id.as_str()),
            || applications_from_peer.problem(),
        );
        env.is(
            "the promoted application keeps its image and source",
            imported_app["docker_image"].as_str() == Some(WHOAMI)
                && imported_app["source_type"].as_str() == Some("docker"),
            || applications_from_peer.problem(),
        );
        let imported_app_id = imported_app["id"].as_str().unwrap_or_default();
        let imported_env =
            panel.api.get(&format!("applications/{imported_app_id}/environment")).await?;
        env.eq(
            "panel B answers the promoted application's environment",
            &imported_env.code(),
            &200,
        );
        env.is(
            "the promoted application keeps its environment values",
            body_of(&imported_env.body)["env"]
                .as_str()
                .is_some_and(|env_text| env_text.contains("PROMOTED_FLAG=kept")),
            || imported_env.problem(),
        );

        let projects_from_peer = panel.api.get("projects").await?;
        env.eq("panel B lists its projects after import", &projects_from_peer.code(), &200);
        let projects_from_peerody = body_of(&projects_from_peer.body);
        let imported_project = named_item(&projects_from_peerody["data"], "promote-src").cloned();
        env.is("the promoted project is listed on panel B", imported_project.is_some(), || {
            projects_from_peer.problem()
        });
        let imported_project = imported_project.unwrap_or(Value::Null);
        let imported_project_id = imported_project["id"].as_str().unwrap_or_default();
        let envs_b = panel.api.get(&format!("projects/{imported_project_id}/environments")).await?;
        env.eq("panel B lists the promoted project's environments", &envs_b.code(), &200);
        env.is(
            "the promoted application's environment is in the promoted project",
            body_of(&envs_b.body)["data"].as_array().is_some_and(|items| {
                items
                    .iter()
                    .any(|item| item["id"].as_str() == imported_app["environment_id"].as_str())
            }),
            || envs_b.problem(),
        );

        let composes_b = panel.api.get("compose").await?;
        env.eq("panel B lists its compose stacks after import", &composes_b.code(), &200);
        let composes_body = body_of(&composes_b.body);
        let imported_stack = named_item(&composes_body["data"], "promoted-stack").cloned();
        env.is("the promoted compose stack is listed on panel B", imported_stack.is_some(), || {
            composes_b.problem()
        });
        let imported_stack = imported_stack.unwrap_or(Value::Null);
        env.is(
            "the promoted compose stack points at the promoted server",
            imported_stack["server_id"].as_str() == Some(imported_server_id.as_str()),
            || composes_b.problem(),
        );
        env.is(
            "the promoted compose stack keeps its file",
            imported_stack["compose_content"]
                .as_str()
                .is_some_and(|file| file.contains("traefik/whoami")),
            || composes_b.problem(),
        );
        let imported_stack_id = imported_stack["id"].as_str().unwrap_or_default();
        let imported_stack_env =
            panel.api.get(&format!("compose/{imported_stack_id}/environment")).await?;
        env.eq(
            "panel B answers the promoted stack's environment",
            &imported_stack_env.code(),
            &200,
        );
        env.is(
            "the promoted compose stack keeps its environment values",
            body_of(&imported_stack_env.body)["env"]
                .as_str()
                .is_some_and(|env_text| env_text.contains("STACK_FLAG=kept")),
            || imported_stack_env.problem(),
        );
        Ok(())
    })
}
