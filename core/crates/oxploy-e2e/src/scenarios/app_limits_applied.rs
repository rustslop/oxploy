//! CPU and memory limits saved on an application are on the task that runs
//! it, not only in the database.
//!
//! It waits for P04.S01: the deploy builds an empty `Limit` today, so the
//! columns are stored and never read.

use std::time::Duration;

use bollard::models::Limit;
use futures_util::future::BoxFuture;

use super::steps::{WHOAMI, deploy, image_app, project};
use crate::Failure;
use crate::api::UpdateApplication;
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
        let expected = expected_limits();
        let applied = env
            .wait_for(10, Duration::from_secs(2), || async {
                env.service(&app.service())
                    .await
                    .ok()
                    .flatten()
                    .is_some_and(|service| service.running_tasks_have_limits(&expected).is_ok())
            })
            .await;
        let verdict = env
            .service(&app.service())
            .await
            .ok()
            .flatten()
            .and_then(|service| service.running_tasks_have_limits(&expected).err())
            .unwrap_or_else(|| String::from("there is no such service"));
        env.is("CPU and memory limits appear on the running task", applied, || verdict);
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
