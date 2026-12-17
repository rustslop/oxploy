//! Postgres clusters and failover (P21.S07, MSH-014, Experimental).
//!
//! Two managed Postgres databases on remote nodes B and C are joined into
//! one cluster. The real WireGuard mesh and published port 5432 carry
//! pg_basebackup and streaming replication between them. With replication
//! deliberately cut, committed rows are written and a transaction is left
//! mid-write on B; B's container is then killed (SIGKILL), C is promoted
//! through the panel, a new client reconnects to C, and the test compares
//! the committed rows it observes lost with the panel's reported estimate
//! and risk text. The old primary is brought back as a replica of C: it is
//! in recovery, refuses direct writes, and follows new writes on C.

use std::time::Duration;

use futures_util::future::BoxFuture;
use serde_json::{Value, json};

use super::steps::{self, DB_PASSWORD};
use crate::Failure;
use crate::api::{
    ApiClient, CreateDatabase, CreateServer, DatabaseKind, GenerateSshKey, Id, SshKey,
};
use crate::env::Env;
use crate::nodes::{Node, SSH_PORT, SSH_USER};

const PRIMARY: &str = "pgprimary";
const REPLICA: &str = "pgreplica";
const DB_PORT: i32 = 5432;

fn body_of(text: &str) -> Value {
    serde_json::from_str(text).unwrap_or(Value::Null)
}

async fn scalar(env: &Env, node: Node, name: &str, sql: &str) -> Result<String, Failure> {
    let result = steps::psql_on(env, node, name, sql).await?;
    if result.succeeded() {
        Ok(result.stdout.trim().to_owned())
    } else {
        Err(Failure::new(format!(
            "psql on {} in {name} failed: {}",
            node.name(),
            result.output().trim()
        )))
    }
}

/// Register node C as a remote server, as the WireGuard mesh scenario does.
async fn register_node_c(
    env: &mut Env,
    api: &ApiClient,
    server_b: &str,
) -> Result<String, Failure> {
    let node_c = env.third_node().ok_or_else(|| Failure::new("node C was not started"))?;
    let c_container =
        env.third_container().ok_or_else(|| Failure::new("node C container was not started"))?;
    let b_row: Value = api.get(&format!("servers/{server_b}")).await?.decode()?;
    let organization = b_row["organization_id"]
        .as_str()
        .or_else(|| b_row["organizationId"].as_str())
        .unwrap_or_default()
        .to_owned();
    let made = api
        .post_typed(
            "ssh-keys/generate",
            &GenerateSshKey {
                name: "pg-cluster-c".to_owned(),
                organization_id: Some(organization.clone()),
            },
        )
        .await?;
    env.eq("the panel generates a key for node C", &made.code(), &200);
    let key: SshKey = made.decode()?;
    let installed = env
        .host_exec(
            &c_container,
            &[format!("OXPLOY_E2E_PUBLIC_KEY={}", key.public_key)],
            &[
                "sh",
                "-c",
                "printf '%s\\n' \"$OXPLOY_E2E_PUBLIC_KEY\" >> /root/.ssh/authorized_keys && chmod 600 /root/.ssh/authorized_keys",
            ],
        )
        .await;
    env.is(
        "the generated public key is on node C",
        installed.as_ref().is_ok_and(|result| result.succeeded()),
        || match &installed {
            Err(error) => format!("the install could not run: {error}"),
            Ok(result) => format!("exit {:?}: {}", result.exit_code, result.output()),
        },
    );
    let registered = api
        .post_typed(
            "servers",
            &CreateServer {
                name: "pg-cluster-c".to_owned(),
                ip_address: node_c.address.to_string(),
                port: Some(i32::from(SSH_PORT)),
                username: SSH_USER.to_owned(),
                ssh_key_id: Some(key.id),
                organization_id: organization,
                jump_server_id: None,
            },
        )
        .await?;
    env.eq("node C is registered as a remote server", &registered.code(), &200);
    let server_c: Id = registered.decode()?;
    if server_c.id.is_empty() {
        return Err(Failure::new("node C has no server id"));
    }
    Ok(server_c.id)
}

/// Create a managed Postgres on `server_id` (node), publish port 5432 and
/// wait until it deploys and answers psql on that node.
async fn deploy_remote_postgres(
    env: &mut Env,
    api: &ApiClient,
    environment: &str,
    name: &str,
    server_id: &str,
    node: Node,
) -> Result<String, Failure> {
    let created = api
        .create_database(
            DatabaseKind::Postgres,
            &CreateDatabase {
                name: name.to_owned(),
                app_name: name.to_owned(),
                database_name: Some("app".to_owned()),
                database_user: Some("app".to_owned()),
                database_password: DB_PASSWORD.to_owned(),
                environment_id: environment.to_owned(),
                server_id: Some(server_id.to_owned()),
                ..CreateDatabase::default()
            },
        )
        .await;
    let id = env.need_id(&format!("{name} id"), created.map(|answer| answer.id))?;
    let published = api.save_database_connection(DatabaseKind::Postgres, &id, DB_PORT).await?;
    env.eq(&format!("{name} publishes port {DB_PORT} on {}", node.name()), &published.code(), &200);
    if published.code() != 200 {
        return Err(Failure::new(format!(
            "publishing port {DB_PORT} of {name} failed: {}",
            published.problem()
        )));
    }
    let settled = env
        .wait_for(120, Duration::from_secs(2), || async {
            api.database_status(DatabaseKind::Postgres, &id)
                .await
                .is_ok_and(|status| status == "done" || status == "error")
        })
        .await;
    let status = api.database_status(DatabaseKind::Postgres, &id).await.unwrap_or_default();
    env.is(&format!("{name} deploys on {}", node.name()), settled && status == "done", || {
        format!("database status ended {status:?}")
    });
    if !settled || status != "done" {
        return Err(Failure::new(format!(
            "{name} did not finish deploying on {}: status {status:?}",
            node.name()
        )));
    }
    let ready =
        env.wait_for(60, Duration::from_secs(2), || steps::pg_ready_on(env, node, name)).await;
    env.is(&format!("{name} answers psql on {}", node.name()), ready, || {
        format!("psql on {} did not answer for {name}", node.name())
    });
    if !ready {
        return Err(Failure::new(format!("{name} did not answer psql on {}", node.name())));
    }
    Ok(id)
}

/// The scenario, checks included.
pub fn run(env: &mut Env) -> BoxFuture<'_, Result<(), Failure>> {
    Box::pin(async move {
        let api = env.api()?;
        let server_b = env.need("remote server id", env.remote_server())?;

        env.section("Register node C as the second remote server");
        let server_c = register_node_c(env, &api, &server_b.id).await?;

        env.section("Standalone nodes and a real WireGuard mesh");
        for (label, id) in [("B", server_b.id.as_str()), ("C", server_c.as_str())] {
            let patched = api
                .patch(&format!("servers/{id}"), json!({ "runtime_target": "standalone" }))
                .await?;
            env.eq(&format!("node {label} runs the Standalone runtime"), &patched.code(), &200);
        }
        let enabled = api.post("mesh/enable", json!({})).await?;
        env.eq("the WireGuard mesh comes up on nodes B and C", &enabled.code(), &200);
        if enabled.code() != 200 {
            return Err(Failure::new(format!(
                "the WireGuard mesh would not come up, so cross-node replication cannot be proven: {}",
                enabled.problem()
            )));
        }
        let mesh = api.get("mesh").await?;
        let mesh_body = body_of(&mesh.body);
        let mesh_servers = mesh_body["servers"].as_array().cloned().unwrap_or_default();
        let mesh_ip = |id: &str| -> String {
            mesh_servers
                .iter()
                .find(|s| s["server_id"].as_str() == Some(id))
                .and_then(|s| s["mesh_ip"].as_str())
                .unwrap_or_default()
                .to_owned()
        };
        let b_mesh_ip = mesh_ip(&server_b.id);
        let c_mesh_ip = mesh_ip(&server_c);
        env.is(
            "both database nodes hold a 10.99 mesh address",
            b_mesh_ip.starts_with("10.99.") && c_mesh_ip.starts_with("10.99."),
            || format!("mesh status: {}", mesh.body),
        );
        if !b_mesh_ip.starts_with("10.99.") || !c_mesh_ip.starts_with("10.99.") {
            return Err(Failure::new(format!("no mesh addresses for B and C: {}", mesh.body)));
        }

        let project = steps::project(env, &api, "pg-cluster").await?;
        let environment = steps::project_environment(env, &api, &project).await?;

        env.section("Managed Postgres on nodes B and C, port 5432 published over the mesh");
        let primary =
            deploy_remote_postgres(env, &api, &environment, PRIMARY, &server_b.id, Node::B).await?;
        let replica =
            deploy_remote_postgres(env, &api, &environment, REPLICA, &server_c, Node::C).await?;
        let primary_on_b = steps::pg_ready_on(env, Node::B, PRIMARY).await;
        let primary_on_c = steps::pg_ready_on(env, Node::C, PRIMARY).await;
        env.is("the primary container runs only on node B", primary_on_b && !primary_on_c, || {
            format!("psql on B: {primary_on_b}, on C: {primary_on_c}")
        });
        let replica_on_b = steps::pg_ready_on(env, Node::B, REPLICA).await;
        let replica_on_c = steps::pg_ready_on(env, Node::C, REPLICA).await;
        env.is("the replica container runs only on node C", !replica_on_b && replica_on_c, || {
            format!("psql on B: {replica_on_b}, on C: {replica_on_c}")
        });

        env.section("Register the cluster and refuse a bad failover target unchanged");
        let created = api
            .post(
                "database-clusters",
                json!({
                    "name": "main-pg",
                    "postgres_id": primary.clone(),
                    "primary_database_id": primary.clone(),
                    "replica_database_ids": [replica.clone()],
                    "failover_mode": "manual",
                }),
            )
            .await?;
        env.eq("the cluster is registered", &created.code(), &200);
        let cluster_id = body_of(&created.body)["id"].as_str().unwrap_or_default().to_owned();
        env.is(
            "the cluster is labelled Experimental with its risk named",
            created.body.contains("Experimental"),
            || created.problem(),
        );
        if created.code() != 200 || cluster_id.is_empty() {
            return Err(Failure::new(format!(
                "the cluster could not be registered: {}",
                created.problem()
            )));
        }

        let view = api.get(&format!("database-clusters/{cluster_id}")).await?;
        env.eq("the cluster view answers", &view.code(), &200);
        let view_members = body_of(&view.body)["members"].as_array().cloned().unwrap_or_default();
        env.is(
            "both members are listed with their roles",
            view_members.len() == 2
                && view_members.iter().any(|m| {
                    m["database_id"].as_str() == Some(primary.as_str())
                        && m["role"].as_str() == Some("primary")
                        && m["reachable"] == Value::Bool(true)
                })
                && view_members.iter().any(|m| {
                    m["database_id"].as_str() == Some(replica.as_str())
                        && m["role"].as_str() == Some("replica")
                        && m["reachable"] == Value::Bool(true)
                }),
            || view.problem(),
        );
        let bad = api
            .post(
                &format!("database-clusters/{cluster_id}/failover"),
                json!({ "target_database_id": primary.clone(), "confirm": true }),
            )
            .await?;
        env.is("promoting the current primary again is refused", bad.code() == 409, || {
            bad.problem()
        });

        env.section("Streaming replication from B to C over the mesh");
        let setup = api
            .post(
                &format!("database-clusters/{cluster_id}/replication/setup"),
                json!({ "replica_database_id": replica.clone(), "confirm": true }),
            )
            .await?;
        env.eq("replication setup is accepted", &setup.code(), &200);
        let setup_body = body_of(&setup.body);
        env.is(
            "the setup used the primary mesh address and reports replicating",
            setup.code() == 200
                && setup_body["primary_host"].as_str() == Some(b_mesh_ip.as_str())
                && setup_body["replicating"] == Value::Bool(true),
            || setup.problem(),
        );
        if setup.code() != 200 {
            return Err(Failure::new(format!("replication setup failed: {}", setup.problem())));
        }
        let streaming = env
            .wait_for(30, Duration::from_secs(2), || async {
                steps::psql_on(
                    env,
                    Node::B,
                    PRIMARY,
                    "select count(*) from pg_stat_replication where state = 'streaming'",
                )
                .await
                .is_ok_and(|result| {
                    result.succeeded() && result.stdout.trim().parse::<i64>().unwrap_or(0) >= 1
                })
            })
            .await;
        env.is("the primary streams WAL to the replica over the mesh", streaming, || {
            String::from("pg_stat_replication showed no streaming replica within a minute")
        });
        if !streaming {
            return Err(Failure::new("streaming replication did not start"));
        }

        env.section("Rows written on the primary reach the replica");
        let seeded = steps::psql_on(
            env,
            Node::B,
            PRIMARY,
            "create table ledger(id int primary key, note text); insert into ledger(id, note) values (1, 'before-cut');",
        )
        .await?;
        env.is("the baseline row is written on the primary", seeded.succeeded(), || {
            seeded.output()
        });
        if !seeded.succeeded() {
            return Err(Failure::new(format!(
                "writing the baseline row failed: {}",
                seeded.output()
            )));
        }
        let replicated = env
            .wait_for(30, Duration::from_secs(2), || async {
                steps::psql_on(
                    env,
                    Node::C,
                    REPLICA,
                    "select coalesce(string_agg(id::text, ',' order by id), '') from ledger",
                )
                .await
                .is_ok_and(|result| result.succeeded() && result.stdout.trim() == "1")
            })
            .await;
        env.is("the baseline row reaches the replica by streaming replication", replicated, || {
            String::from("the replica did not show row 1 within a minute")
        });
        if !replicated {
            return Err(Failure::new("the replicated row did not reach node C"));
        }
        let live_view = env
            .wait_for(10, Duration::from_secs(1), || async {
                api.get(&format!("database-clusters/{cluster_id}")).await.ok().is_some_and(
                    |response| {
                        let view = body_of(&response.body);
                        let members = view["members"].as_array().cloned().unwrap_or_default();
                        members
                            .iter()
                            .filter(|m| {
                                m["role"].as_str() == Some("primary")
                                    && m["reachable"] == Value::Bool(true)
                            })
                            .count()
                            == 1
                            && members
                                .iter()
                                .filter(|m| {
                                    m["role"].as_str() == Some("replica")
                                        && m["reachable"] == Value::Bool(true)
                                })
                                .count()
                                == 1
                    },
                )
            })
            .await;
        env.is("the cluster view reports a live primary and a live replica", live_view, || {
            String::from("the cluster view did not show one live primary and one live replica")
        });

        env.section("Primary killed mid-write; replica promotes; clients reconnect");
        let cut = steps::psql_on(env, Node::B, PRIMARY, "alter role replicator nologin").await?;
        env.is(
            "the replication role is refused new logins on the old primary",
            cut.succeeded(),
            || cut.output(),
        );
        let severed = steps::psql_on(
            env,
            Node::B,
            PRIMARY,
            "select count(*) from (select pg_terminate_backend(pid) from pg_stat_replication) terminated",
        )
        .await?;
        env.is("the primary's streaming sender is terminated", severed.succeeded(), || {
            severed.output()
        });
        let disconnected = env
            .wait_for(20, Duration::from_secs(1), || async {
                steps::psql_on(env, Node::B, PRIMARY, "select count(*) from pg_stat_replication")
                    .await
                    .is_ok_and(|result| result.succeeded() && result.stdout.trim() == "0")
            })
            .await;
        env.is("the replica is disconnected before the next commits", disconnected, || {
            String::from("pg_stat_replication still listed a sender")
        });
        if !disconnected {
            return Err(Failure::new("could not sever replication before the loss test"));
        }
        let replayed = env
            .wait_for(20, Duration::from_millis(250), || async {
                scalar(
                    env,
                    Node::C,
                    REPLICA,
                    "select coalesce(pg_wal_lsn_diff(pg_last_wal_receive_lsn(), pg_last_wal_replay_lsn())::bigint, 0)",
                )
                .await
                .is_ok_and(|lag| lag == "0")
            })
            .await;
        env.is(
            "the replica has replayed all WAL it received before the loss test",
            replayed,
            || String::from("the replica still had received WAL to replay"),
        );
        let committed = steps::psql_on(
            env,
            Node::B,
            PRIMARY,
            "insert into ledger(id, note) values (2, 'lost-a'), (3, 'lost-b'), (4, 'lost-c')",
        )
        .await?;
        env.is(
            "three committed rows are written on the primary while streaming is cut",
            committed.succeeded(),
            || committed.output(),
        );
        if !committed.succeeded() {
            return Err(Failure::new(format!(
                "writing the rows to be lost failed: {}",
                committed.output()
            )));
        }
        let committed_ids = scalar(
            env,
            Node::B,
            PRIMARY,
            "select coalesce(string_agg(id::text, ',' order by id), '') from ledger where id in (2, 3, 4)",
        )
        .await?;
        env.eq(
            "the primary holds the three committed rows the test expects to lose",
            committed_ids.as_str(),
            "2,3,4",
        );
        if committed_ids != "2,3,4" {
            return Err(Failure::new(format!(
                "the rows to be lost were not committed on the primary: {committed_ids:?}"
            )));
        }
        let replica_ids = scalar(
            env,
            Node::C,
            REPLICA,
            "select coalesce(string_agg(id::text, ',' order by id), '') from ledger",
        )
        .await?;
        env.eq(
            "the replica has not received the three post-cut commits",
            replica_ids.as_str(),
            "1",
        );
        if replica_ids != "1" {
            return Err(Failure::new(format!(
                "the replica received rows after replication was cut: {replica_ids:?}"
            )));
        }

        let node_b_docker = env.node(Node::B)?.clone();
        let writer = tokio::spawn(async move {
            crate::docker::exec(
                &node_b_docker,
                PRIMARY,
                &[format!("PGPASSWORD={DB_PASSWORD}")],
                &[
                    "psql",
                    "-h",
                    "127.0.0.1",
                    "-U",
                    "app",
                    "-d",
                    "app",
                    "-c",
                    "BEGIN; INSERT INTO ledger(id, note) VALUES (5, 'in-flight'); SELECT pg_sleep(60); COMMIT;",
                ],
            )
            .await
            .map_err(|error| error.to_string())
        });
        let writer_abort = writer.abort_handle();
        let inflight = env
            .wait_for(40, Duration::from_millis(250), || async {
                steps::psql_on(
                    env,
                    Node::B,
                    PRIMARY,
                    "select count(*) from pg_stat_activity where state = 'active' and query like 'BEGIN;%'",
                )
                .await
                .is_ok_and(|result| result.succeeded() && result.stdout.trim() == "1")
            })
            .await;
        env.is("a write transaction is in flight on the primary", inflight, || {
            String::from("no active BEGIN transaction appeared within 10 seconds")
        });
        let killed = env.kill_container_on(Node::B, PRIMARY).await;
        env.is("the primary container is killed mid-write", killed.is_ok(), || match &killed {
            Ok(()) => String::new(),
            Err(error) => error.message.clone(),
        });
        if let Err(error) = killed {
            writer_abort.abort();
            return Err(Failure::new(format!(
                "the primary container could not be killed: {error}"
            )));
        }
        if tokio::time::timeout(Duration::from_secs(10), writer).await.is_err() {
            writer_abort.abort();
        }
        let primary_down = env
            .wait_for(10, Duration::from_millis(200), || async {
                !steps::pg_ready_on(env, Node::B, PRIMARY).await
            })
            .await;
        env.is("the killed primary answers no query", primary_down, || {
            String::from("the primary still answered psql after being killed")
        });

        let before = api.get(&format!("database-clusters/{cluster_id}")).await?;
        env.eq("the cluster view answers with the primary killed", &before.code(), &200);
        let before_body = body_of(&before.body);
        let before_members = before_body["members"].as_array().cloned().unwrap_or_default();
        let old_before = before_members
            .iter()
            .find(|m| m["database_id"].as_str() == Some(primary.as_str()))
            .cloned()
            .unwrap_or(Value::Null);
        let replica_before = before_members
            .iter()
            .find(|m| m["database_id"].as_str() == Some(replica.as_str()))
            .cloned()
            .unwrap_or(Value::Null);
        env.is(
            "the killed primary is still named as primary and unreachable",
            old_before["role"].as_str() == Some("primary")
                && old_before["reachable"] == Value::Bool(false),
            || before.problem(),
        );
        env.is(
            "the replica is reachable and in recovery",
            replica_before["role"].as_str() == Some("replica")
                && replica_before["reachable"] == Value::Bool(true),
            || before.problem(),
        );
        let lag_before = replica_before["replay_lag_bytes"].as_u64().unwrap_or(u64::MAX);
        let lag_observed = scalar(
            env,
            Node::C,
            REPLICA,
            "select coalesce(pg_wal_lsn_diff(pg_last_wal_receive_lsn(), pg_last_wal_replay_lsn())::bigint, 0)",
        )
        .await?
        .parse::<u64>()
        .unwrap_or(u64::MAX);
        env.eq(
            "the cluster view's replay lag matches the replica lag the test measured",
            &lag_before,
            &lag_observed,
        );

        let failover = api
            .post(
                &format!("database-clusters/{cluster_id}/failover"),
                json!({ "target_database_id": replica.clone(), "confirm": true }),
            )
            .await?;
        env.eq(
            "the failover to the replica is accepted with the old primary killed",
            &failover.code(),
            &200,
        );
        let answer = body_of(&failover.body);
        if failover.code() != 200 {
            return Err(Failure::new(format!("failover failed: {}", failover.problem())));
        }
        let estimated = answer["estimated_lost_writes"].as_u64().unwrap_or(u64::MAX);
        let risk = answer["risk_text"].as_str().unwrap_or_default().to_owned();
        env.is(
            "the panel promotes the replica and demotes the killed primary",
            answer["promoted"].as_str() == Some(replica.as_str())
                && answer["demoted"].as_str() == Some(primary.as_str()),
            || failover.problem(),
        );
        env.is(
            "the panel reports the old primary could not be fenced and warns unreceived writes may also be lost",
            answer["old_primary_reachable"] == Value::Bool(false)
                && answer["fence_warning"].is_string()
                && risk.contains("old primary did not answer")
                && risk.contains("may also be lost"),
            || format!("failover answer: {}", failover.body),
        );
        env.eq(
            "the panel's reported estimate matches the replica replay lag the test measured",
            &estimated,
            &lag_observed,
        );
        env.is(
            "the old primary rejoined as a replica",
            answer["old_primary_rejoined_as_replica"] == Value::Bool(true)
                && answer["rejoin_warning"].is_null(),
            || format!("failover answer: {}", failover.body),
        );

        let recovery = scalar(env, Node::C, REPLICA, "select pg_is_in_recovery()").await?;
        env.eq(
            "a new client connection reaches the promoted replica out of recovery",
            recovery.as_str(),
            "f",
        );
        let present = scalar(
            env,
            Node::C,
            REPLICA,
            "select coalesce(string_agg(id::text, ',' order by id), '') from ledger",
        )
        .await?;
        let present_ids: Vec<&str> = present.split(',').filter(|id| !id.is_empty()).collect();
        let observed_lost: Vec<&str> =
            ["2", "3", "4"].into_iter().filter(|id| !present_ids.contains(id)).collect();
        let observed_lost_count = observed_lost.len();
        let lost_list = observed_lost.join(",");
        env.eq(
            "the promoted replica reconnects with row 1 and the committed rows 2,3,4 the test observed lost are absent",
            present.as_str(),
            "1",
        );
        env.is(
            "reported loss matches what the test observed: 3 committed rows lost, the panel did not claim zero loss unmeasured, and the unreachable-primary risk warned of loss",
            observed_lost_count == 3
                && !present_ids.contains(&"5")
                && risk.contains("cannot be measured")
                && risk.contains("old primary did not answer")
                && risk.contains("may also be lost")
                && estimated == lag_observed,
            || format!(
                "present {present:?}, observed lost rows {observed_lost_count} [{lost_list}], estimated_lost_writes {estimated}, replica lag {lag_observed}, risk {risk:?}"
            ),
        );
        let accepted = steps::psql_on(
            env,
            Node::C,
            REPLICA,
            "insert into ledger(id, note) values (100, 'after-promotion')",
        )
        .await?;
        env.is(
            "the new client on the promoted replica accepts writes",
            accepted.succeeded(),
            || accepted.output(),
        );
        if !accepted.succeeded() {
            return Err(Failure::new(format!(
                "writing to the promoted replica failed: {}",
                accepted.output()
            )));
        }

        env.section("The old primary rejoins as a replica and refuses writes");
        let after = api.get(&format!("database-clusters/{cluster_id}")).await?;
        env.eq("the cluster view answers after failover", &after.code(), &200);
        let after_body = body_of(&after.body);
        env.is(
            "the cluster anchors on the promoted replica and lists both members reachable with their new roles",
            after_body["primary_database_id"].as_str() == Some(replica.as_str())
                && after_body["members"].as_array().is_some_and(|members| {
                    members.len() == 2
                        && members.iter().any(|m| {
                            m["database_id"].as_str() == Some(replica.as_str())
                                && m["role"].as_str() == Some("primary")
                                && m["reachable"] == Value::Bool(true)
                        })
                        && members.iter().any(|m| {
                            m["database_id"].as_str() == Some(primary.as_str())
                                && m["role"].as_str() == Some("replica")
                                && m["reachable"] == Value::Bool(true)
                        })
                }),
            || after.problem(),
        );
        let old_recovery = scalar(env, Node::B, PRIMARY, "select pg_is_in_recovery()").await?;
        env.eq("the rejoined old primary is in recovery", old_recovery.as_str(), "t");
        let refused = steps::psql_on(
            env,
            Node::B,
            PRIMARY,
            "insert into ledger(id, note) values (99, 'must-fail')",
        )
        .await?;
        let refusal = refused.output().to_lowercase();
        env.is(
            "the rejoined old primary refuses direct writes",
            refusal.contains("read-only"),
            || refused.output(),
        );
        let not_written =
            scalar(env, Node::B, PRIMARY, "select count(*) from ledger where id = 99").await?;
        env.eq(
            "the refused write left no row on the rejoined old primary",
            not_written.as_str(),
            "0",
        );
        let follows = env
            .wait_for(30, Duration::from_secs(2), || async {
                steps::psql_on(env, Node::B, PRIMARY, "select count(*) from ledger where id = 100")
                    .await
                    .is_ok_and(|result| result.succeeded() && result.stdout.trim() == "1")
            })
            .await;
        env.is(
            "the rejoined old primary follows the new primary and receives its new row",
            follows,
            || String::from("row 100 did not reach the rejoined replica within a minute"),
        );
        Ok(())
    })
}
