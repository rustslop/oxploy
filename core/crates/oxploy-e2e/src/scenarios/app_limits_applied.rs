//! CPU and memory limits saved on an application are on the task that runs
//! it, not only in the database (P04.S01): on Swarm that is the running
//! task, on a standalone server the container itself.

use std::time::Duration;

use bollard::models::Limit;
use futures_util::future::BoxFuture;

use super::steps::{DATABASE_DEPLOY, WHOAMI, deploy, image_app, project};
use crate::Failure;
use crate::api::{CreateDatabase, DatabaseKind, UpdateApplication};
use crate::env::Env;

/// The application's name.
const NAME: &str = "limited";

/// The limits, in the units the admin form takes: cores, and megabytes
/// (`admin/src/lib/pages/project/ApplicationDetail.svelte` labels them so).
const CPU: &str = "0.5";
const MEMORY: &str = "256";

/// What `cores` is in NanoCPUs, the unit the Docker API takes: `0.5` is
/// half a core. `None` for anything that is not a non-negative number.
#[must_use]
pub fn nano_cpus(cores: &str) -> Option<i64> {
    let (whole, fraction) = cores.split_once('.').unwrap_or((cores, ""));
    if !whole.bytes().chain(fraction.bytes()).all(|byte| byte.is_ascii_digit())
        || fraction.len() > 9
    {
        return None;
    }
    let fraction = format!("{fraction:0<9}");
    let whole = whole.parse::<i64>().ok()?;
    let fraction = fraction.parse::<i64>().ok()?;
    whole.checked_mul(1_000_000_000)?.checked_add(fraction)
}

/// What `megabytes` is in bytes. `None` for anything that is not a positive
/// whole number.
#[must_use]
pub fn memory_bytes(megabytes: &str) -> Option<i64> {
    let megabytes = megabytes.parse::<i64>().ok().filter(|megabytes| *megabytes > 0)?;
    megabytes.checked_mul(1024 * 1024)
}

/// The limits as the Docker API should show them on the task.
#[must_use]
pub fn expected_limits() -> Limit {
    Limit { nano_cpus: nano_cpus(CPU), memory_bytes: memory_bytes(MEMORY), pids: None }
}

/// The scenario: save limits, deploy, read them off the running task.
pub fn run(env: &mut Env) -> BoxFuture<'_, Result<(), Failure>> {
    Box::pin(async move {
        let api = env.api()?;
        let project = project(env, &api, "limits").await?;
        let app = image_app(env, &api, &project, NAME, WHOAMI).await?;

        env.section("Resource limits");
        let saved = api
            .patch_application(
                &app.id,
                &UpdateApplication {
                    cpu_limit: Some(CPU.to_owned()),
                    memory_limit: Some(MEMORY.to_owned()),
                },
            )
            .await?;
        env.is(
            "CPU and memory limits are saved on the application",
            saved.cpu_limit.as_deref() == Some(CPU)
                && saved.memory_limit.as_deref() == Some(MEMORY),
            || format!("saved as {:?} CPU and {:?} megabytes", saved.cpu_limit, saved.memory_limit),
        );
        let status = deploy(env, &api, &app).await?;
        env.eq("the application deploys with limits", status.as_str(), "done");
        let _ = env.wait_service(&app.service(), "1/1", 15).await?;
        // A task takes a few seconds to start, and one from before the update a moment to go.
        // On Swarm the limits are on the task; on a standalone server they
        // are on the container itself (HostConfig). Either is the running
        // thing the saved limits had to reach.
        let expected = expected_limits();
        let (want_cpus, want_memory) =
            (expected.nano_cpus.unwrap_or(0), expected.memory_bytes.unwrap_or(0));
        let applied = env
            .wait_for(10, Duration::from_secs(2), || async {
                let on_service =
                    env.service(&app.service()).await.ok().flatten().is_some_and(|service| {
                        service.running_tasks_have_limits(&expected).is_ok()
                    });
                on_service
                    || env
                        .container_details(&app.service())
                        .await
                        .ok()
                        .flatten()
                        .is_some_and(|c| c.nano_cpus == want_cpus && c.memory == want_memory)
            })
            .await;
        let verdict = match env.service(&app.service()).await.ok().flatten() {
            Some(service) => service
                .running_tasks_have_limits(&expected)
                .err()
                .unwrap_or_else(|| String::from("the service tasks carry the limits")),
            None => match env.container_details(&app.service()).await.ok().flatten() {
                Some(c) => format!(
                    "container {} has {} NanoCPUs and {} bytes of memory (want {want_cpus} and {want_memory})",
                    c.name, c.nano_cpus, c.memory
                ),
                None => String::from("there is no such service or container"),
            },
        };
        env.is("CPU and memory limits appear on the running task", applied, || verdict);

        env.section("Database container limits");
        // The same saved limits on a managed database reach its container
        // (HostConfig), through the database deploy path.
        let environment = env.need_id(
            "environment id",
            async {
                Ok::<_, crate::E2eError>(
                    api.environments(&project)
                        .await?
                        .data
                        .into_iter()
                        .next()
                        .map_or_default(|e| e.id),
                )
            }
            .await,
        )?;
        let db = env.need_id(
            "postgres id",
            api.create_database(
                DatabaseKind::Postgres,
                &CreateDatabase {
                    name: "pglimits".to_owned(),
                    app_name: "pglimits".to_owned(),
                    database_name: Some("app".to_owned()),
                    database_user: Some("app".to_owned()),
                    database_password: "S3cretPw1".to_owned(),
                    environment_id: environment,
                    ..CreateDatabase::default()
                },
            )
            .await
            .map(|a| a.id),
        )?;
        let saved_db = api
            .post(
                &format!("postgres/{db}/update"),
                serde_json::json!({ "cpu_limit": CPU, "memory_limit": MEMORY }),
            )
            .await?;
        env.eq("database limits are saved", &saved_db.code(), &200);
        let deployed_db = api.deploy_database(DatabaseKind::Postgres, &db, DATABASE_DEPLOY).await?;
        env.is("the database deploy is accepted", matches!(deployed_db.code(), 200 | 202), || {
            deployed_db.problem()
        });
        let db_applied = env
            .wait_for(60, Duration::from_secs(3), || async {
                env.container_details("pglimits")
                    .await
                    .ok()
                    .flatten()
                    .is_some_and(|c| c.nano_cpus == want_cpus && c.memory == want_memory)
            })
            .await;
        let db_seen = env.container_details("pglimits").await.ok().flatten();
        env.is("database limits appear on its container", db_applied, || {
            db_seen.as_ref().map_or_else(
                || String::from("no pglimits container appeared"),
                |c| {
                    format!(
                        "container {} has {} NanoCPUs and {} bytes (want {want_cpus} and {want_memory})",
                        c.name, c.nano_cpus, c.memory
                    )
                },
            )
        });
        Ok(())
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cores_become_nanocpus_and_megabytes_become_bytes_without_losing_a_digit() {
        assert_eq!(nano_cpus("0.5"), Some(500_000_000));
        assert_eq!(nano_cpus("1"), Some(1_000_000_000));
        assert_eq!(nano_cpus("1.0"), Some(1_000_000_000));
        assert_eq!(nano_cpus("0.25"), Some(250_000_000));
        assert_eq!(nano_cpus("2.000000001"), Some(2_000_000_001));
        assert_eq!(nano_cpus("0"), Some(0));
        for not_a_number in ["", "-1", "half", "1e3", " 1", "0.1234567891", "9223372037"] {
            assert_eq!(nano_cpus(not_a_number), None, "{not_a_number}");
        }
        assert_eq!(memory_bytes("256"), Some(268_435_456));
        assert_eq!(memory_bytes("1"), Some(1_048_576));
        for not_a_size in ["", "0", "-5", "1.5", "1g", " 8", "8796093022208"] {
            assert_eq!(memory_bytes(not_a_size), None, "{not_a_size}");
        }
        assert_eq!(
            (expected_limits().nano_cpus, expected_limits().memory_bytes),
            (Some(500_000_000), Some(268_435_456))
        );
    }
}
