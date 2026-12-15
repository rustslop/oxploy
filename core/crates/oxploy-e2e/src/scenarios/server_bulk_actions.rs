//! Server-wide container actions on a disposable node B (SRV-025, P11.S11).
//!
//! On a standalone node B, stop_all with the server's name as confirm stops
//! every container, and start_all brings each one back running.

use std::time::Duration;

use futures_util::future::BoxFuture;
use serde_json::{Value, json};

use crate::Failure;
use crate::env::Env;
use crate::nodes::Node;

/// The scenario: stop and start every container of node B.
pub fn run(env: &mut Env) -> BoxFuture<'_, Result<(), Failure>> {
    Box::pin(async move {
        let api = env.api()?;
        let server = env.need("remote server id", env.remote_server())?;
        let node_b = env.node(Node::B)?.clone();

        env.section("Two containers on a standalone node B");
        let updated = api
            .patch(&format!("servers/{}", server.id), json!({"runtime_target": "standalone"}))
            .await?;
        env.eq("node B is set to the standalone runtime", &updated.code(), &200);
        let details = api.get(&format!("servers/{}", server.id)).await?;
        let server_row: Value = details.decode()?;
        let server_name =
            env.need("server name", server_row["name"].as_str().map(str::to_owned))?;
        let mut names = Vec::new();
        for role in ["bulk1", "bulk2"] {
            let started = crate::docker::start(
                &node_b,
                &crate::docker::Spec {
                    run_id: env.run_id().to_owned(),
                    role,
                    image: "busybox:stable",
                    env: Vec::new(),
                    cmd: vec!["sleep".to_owned(), "300".to_owned()],
                    privileged: false,
                    binds: Vec::new(),
                    ports: Vec::new(),
                    network: None,
                    static_ip: None,
                    fixed_ports: false,
                },
            )
            .await?;
            names.push(started.name);
        }
        env.eq("two containers were started on node B", &names.len(), &2);

        env.section("Stop every container on node B");
        let stopped = api
            .post(
                &format!("servers/{}/containers/actions", server.id),
                json!({"action": "stop_all", "confirm": server_name}),
            )
            .await?;
        env.eq("stop_all with the server name as confirm answers 200", &stopped.code(), &200);
        let report: Value = stopped.decode()?;
        env.eq("no container failed to stop", &report["failed"], &json!(0));
        env.is(
            "stop_all did it for both containers",
            report["done"].as_u64().is_some_and(|done| done >= 2),
            || format!("answered {report}"),
        );
        let all_exited = report["containers"].as_array().is_some_and(|outcomes| {
            outcomes.iter().all(|outcome| outcome["after"] == json!("exited"))
        });
        env.is("every container reports exited after stop_all", all_exited, || {
            format!("answered {report}")
        });
        for name in &names {
            let state = crate::docker::container_exit(&node_b, name).await?;
            env.is(
                &format!("{name} is stopped on node B"),
                !matches!(&state, crate::docker::ContainerExit::Running),
                || format!("state is {state:?}"),
            );
        }

        env.section("Start every container on node B again");
        let started = api
            .post(
                &format!("servers/{}/containers/actions", server.id),
                json!({"action": "start_all"}),
            )
            .await?;
        env.eq("start_all answers 200", &started.code(), &200);
        let report: Value = started.decode()?;
        env.eq("no container failed to start", &report["failed"], &json!(0));
        env.is(
            "start_all did it for both containers",
            report["done"].as_u64().is_some_and(|done| done >= 2),
            || format!("answered {report}"),
        );
        let all_running = report["containers"].as_array().is_some_and(|outcomes| {
            outcomes.iter().all(|outcome| outcome["after"] == json!("running"))
        });
        env.is("every container reports running after start_all", all_running, || {
            format!("answered {report}")
        });
        for name in &names {
            let state = crate::docker::container_exit(&node_b, name).await?;
            env.is(
                &format!("{name} runs again on node B"),
                matches!(&state, crate::docker::ContainerExit::Running),
                || format!("state is {state:?}"),
            );
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
        Ok(())
    })
}
