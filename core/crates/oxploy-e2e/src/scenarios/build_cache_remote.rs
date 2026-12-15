//! The build cache of a remote server, read on that server (DCK-021,
//! P11.S16).
//!
//! A tiny image is built on node B itself, through node B's own Docker
//! CLI, so node B holds a build-cache record the panel host's daemon does
//! not. `GET /docker/build-cache?server_id=<node B>` must then answer
//! records the local listing does not have, and the record the seed build
//! just made must be among them.

use std::collections::BTreeSet;
use std::time::Duration;

use futures_util::future::BoxFuture;
use serde_json::Value;

use crate::Failure;
use crate::env::Env;

/// The `ID` fields of a build-cache answer, as a set.
fn record_ids(answer: &Value) -> BTreeSet<String> {
    answer.as_array().map_or_else(BTreeSet::new, |records| {
        records.iter().filter_map(|record| record["ID"].as_str().map(str::to_owned)).collect()
    })
}

/// The scenario: seed a build on node B, then read both listings.
pub fn run(env: &mut Env) -> BoxFuture<'_, Result<(), Failure>> {
    Box::pin(async move {
        let api = env.api()?;
        let server = env.need("remote server id", env.remote_server())?;
        let container_b = env.need("node B's container", env.remote_container())?;

        env.section("Node B's build cache before the seed build");
        let before = api.get(&format!("docker/build-cache?server_id={}", server.id)).await?;
        env.eq("listing node B's cache answers 200", &before.code(), &200);
        let before: Value = before.decode()?;
        let before_ids = record_ids(&before);

        env.section("A build on node B");
        let marker = format!("p11d-{}", env.run_id());
        let seeded = env
            .host_exec(
                &container_b,
                &[],
                &[
                    "sh",
                    "-c",
                    &format!(
                        "mkdir -p /tmp/p11d-cache && printf 'FROM busybox:stable\\nRUN echo {marker} > /marker\\n' > /tmp/p11d-cache/Dockerfile && docker build -q -t {marker} /tmp/p11d-cache"
                    ),
                ],
            )
            .await?;
        env.is("the seed build on node B succeeded", seeded.succeeded(), || {
            format!("the build answered: {}", seeded.output())
        });

        env.section("The route reads node B's records, not the panel host's");
        let after = api.get(&format!("docker/build-cache?server_id={}", server.id)).await?;
        env.eq("listing node B's cache again answers 200", &after.code(), &200);
        let after: Value = after.decode()?;
        let after_ids = record_ids(&after);
        let fresh: Vec<&String> = after_ids.difference(&before_ids).collect();
        env.is("a record the seed build made is in node B's listing", !fresh.is_empty(), || {
            format!("node B's records did not grow: before {before_ids:?}, after {after_ids:?}")
        });
        let local = api.get("docker/build-cache?server_id=local").await?;
        env.eq("listing the panel host's cache answers 200", &local.code(), &200);
        let local: Value = local.decode()?;
        let local_ids = record_ids(&local);
        env.is(
            "none of node B's new records is in the panel host's listing",
            fresh.iter().all(|id| !local_ids.contains(*id)),
            || format!("the panel host also holds {fresh:?}"),
        );
        tokio::time::sleep(Duration::from_millis(100)).await;
        Ok(())
    })
}
