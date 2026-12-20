//! The backup safety net (P08.S04).
//!
//! The backup safety net (P08.S04, BAK-013/014/015): a replica destination
//! holds a copy, a replica failure is a warning and not a failed backup,
//! blocking the primary destination raises one alert and recovery clears
//! it. The missed-schedule alert (BAK-014) runs hourly in the server and
//! is proven against the real database by the `backup_safety` test in
//! oxploy-jobs, which calls the hourly pass directly.

use std::time::Duration;

use futures_util::future::BoxFuture;
use serde_json::json;

use super::steps::{
    deploy_postgres, environment_of, organization_of, project, s3_destination, s3_keys,
    wait_execution, write_row,
};
use crate::Failure;
use crate::api::{ApiClient, CreateBackup, CreateDestination};
use crate::env::Env;

/// The database's name.
const NAME: &str = "pgsafe";

/// The dead endpoint of a destination nothing listens on.
const DEAD: &str = "http://127.0.0.1:9";

/// Create a destination at `endpoint` in `bucket`, without making the bucket.
async fn destination_at(
    env: &Env,
    api: &ApiClient,
    name: &str,
    bucket: &str,
    endpoint: &str,
) -> Result<String, Failure> {
    let organization = organization_of(api).await?;
    env.need_id(
        "destination id",
        api.create_destination(&CreateDestination {
            name: name.to_owned(),
            access_key: "any".to_owned(),
            secret_access_key: "any".to_owned(),
            bucket: bucket.to_owned(),
            region: "us-east-1".to_owned(),
            endpoint: endpoint.to_owned(),
            organization_id: organization,
            ..CreateDestination::default()
        })
        .await
        .map(|answer| answer.id),
    )
}

/// Create the one backup of the database, with `replica` as its second
/// destination. `backup.app_name` is unique, so the replica-failure run
/// below patches this row instead of making a second one.
///
/// # Errors
///
/// When the backup could not be created.
async fn make_backup(
    env: &Env,
    api: &ApiClient,
    postgres: &str,
    destination: &str,
    replica: &str,
) -> Result<String, Failure> {
    env.need_id(
        "backup id",
        api.create_backup(&CreateBackup {
            service_type: "postgres".to_owned(),
            service_id: postgres.to_owned(),
            database: Some("app".to_owned()),
            schedule: Some("0 3 * * *".to_owned()),
            retention: Some(3),
            destination_id: Some(destination.to_owned()),
            replica_destination_id: Some(replica.to_owned()),
            ..CreateBackup::default()
        })
        .await
        .map(|answer| answer.id),
    )
}

/// Run the backup by hand and answer its newest execution row.
///
/// # Errors
///
/// When the run was not accepted.
async fn run_once(
    env: &mut Env,
    api: &ApiClient,
    backup: &str,
) -> Result<Option<serde_json::Value>, Failure> {
    let response = api.run_postgres_backup(backup, Duration::from_secs(60)).await?;
    env.is("the backup is accepted", matches!(response.code(), 200 | 202), || response.problem());
    Ok(wait_execution(api, backup).await)
}

/// The state of a destination, as the API answers it now.
///
/// # Errors
///
/// When the destination cannot be read.
async fn destination_state(api: &ApiClient, id: &str) -> Result<serde_json::Value, Failure> {
    Ok(api.get(&format!("destinations/{id}")).await?.decode()?)
}

/// The scenario: replica copy, replica warning, blocked primary, recovery.
pub fn run(env: &mut Env) -> BoxFuture<'_, Result<(), Failure>> {
    Box::pin(async move {
        let api = env.api()?;
        let project = project(env, &api, "safety").await?;
        let environment = environment_of(&api, &project).await?;
        let postgres = deploy_postgres(env, &api, &environment, NAME, None).await?;
        write_row(env, NAME).await?;
        let primary = s3_destination(env, &api, "primary", "e2e-safety-primary", None).await?;
        let replica = s3_destination(env, &api, "replica", "e2e-safety-replica", None).await?;

        env.section("A replica holds a copy");
        let backup = make_backup(env, &api, &postgres, &primary, &replica).await?;
        let row = run_once(env, &api, &backup).await?;
        env.is("the backup ends well", row.clone().is_some_and(|r| r["status"] == "done"), || {
            format!("the execution was {row:?}")
        });
        env.is(
            "the replica upload is recorded as done",
            row.as_ref().is_some_and(|r| r["replica_uploaded"].as_bool() == Some(true)),
            || format!("the execution was {row:?}"),
        );
        let http = env.http();
        let s3 = env.s3_url();
        let copied = env
            .wait_for(20, Duration::from_secs(2), || async {
                s3_keys(&http, &s3, "e2e-safety-replica", "")
                    .await
                    .iter()
                    .any(|key| super::steps::has_suffix_ignore_case(key, ".dump"))
            })
            .await;
        env.is("the replica bucket holds the dump", copied, || {
            String::from("no dump reached the replica bucket")
        });

        env.section("A replica failure is a warning, not a failed backup");
        let dead_replica =
            destination_at(env, &api, "dead-replica", "e2e-safety-dead", DEAD).await?;
        let pointed = api
            .patch(&format!("backups/{backup}"), json!({ "replica_destination_id": dead_replica }))
            .await?;
        env.eq("the replica can be pointed at the dead destination", &pointed.code(), &200);
        let row = run_once(env, &api, &backup).await?;
        env.is(
            "the backup still ends well",
            row.clone().is_some_and(|r| r["status"] == "done"),
            || format!("the execution was {row:?}"),
        );
        env.is(
            "the replica upload is recorded as not done",
            row.as_ref().is_some_and(|r| r["replica_uploaded"].as_bool() == Some(false)),
            || format!("the execution was {row:?}"),
        );
        let warning = row.map_or_else(String::new, |r| {
            r["replica_warning"].as_str().unwrap_or_default().to_owned()
        });
        env.is("the replica failure is recorded as a warning", !warning.is_empty(), || {
            String::from("replica_warning was empty")
        });

        env.section("Blocking the primary raises one alert; recovery clears it");
        let notification = env.need_id(
            "notification id",
            api.create_custom_notification("sink", &format!("{}/hook", env.sink_url()))
                .await
                .map(|n| n.notification_id),
        )?;
        let patched = api
            .patch(&format!("notifications/{notification}"), json!({ "backup_failed": true }))
            .await?;
        env.eq("the channel is told to send backup failures", &patched.code(), &200);
        let before = env.sink_count("backup_failed");

        let blocked = s3_destination(env, &api, "blocked", "e2e-safety-blocked", None).await?;
        let response = api.test_destination(&blocked).await?;
        env.eq("the destination tests well while it answers", &response.code(), &200);
        let response =
            api.patch(&format!("destinations/{blocked}"), json!({ "endpoint": DEAD })).await?;
        env.eq("its endpoint can be pointed at nothing", &response.code(), &200);
        let response = api.test_destination(&blocked).await?;
        env.is("the test fails while it is blocked", response.code() != 200, || {
            format!("the test answered {}", response.code())
        });
        let state = destination_state(&api, &blocked).await?;
        env.is(
            "the destination is marked unusable",
            state["is_usable"].as_bool() == Some(false),
            || format!("is_usable was {}", state["is_usable"]),
        );
        env.is(
            "the reason is recorded",
            !state["last_error"].as_str().unwrap_or_default().is_empty(),
            || format!("the destination was {state}"),
        );
        let alerted = env
            .wait_for(15, Duration::from_secs(2), || async {
                env.sink_count("backup_failed") > before
            })
            .await;
        let bodies = env.sink_count("backup_failed");
        env.is("one backup-failed alert reaches the webhook", alerted, || {
            format!("the sink held {bodies} backup_failed bodies, was {before}")
        });
        let response = api.test_destination(&blocked).await?;
        env.is("the blocked test fails again", response.code() != 200, || {
            format!("the test answered {}", response.code())
        });
        tokio::time::sleep(Duration::from_secs(5)).await;
        let after_second_test = env.sink_count("backup_failed");
        env.eq("testing again raises no second alert", &after_second_test, &(before + 1));

        let response = api
            .patch(&format!("destinations/{blocked}"), json!({ "endpoint": env.s3_url() }))
            .await?;
        env.eq("its endpoint is restored", &response.code(), &200);
        let response = api.test_destination(&blocked).await?;
        env.eq("the destination tests well again", &response.code(), &200);
        let state = destination_state(&api, &blocked).await?;
        env.is(
            "recovery marks it usable again",
            state["is_usable"].as_bool() == Some(true),
            || format!("is_usable was {}", state["is_usable"]),
        );
        env.is("recovery clears the reason", state["last_error"].is_null(), || {
            format!("last_error was {}", state["last_error"])
        });
        Ok(())
    })
}
