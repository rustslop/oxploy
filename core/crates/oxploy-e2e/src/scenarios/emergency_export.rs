//! Emergency export and Bunny destinations (P08.S06).
//!
//! Emergency export and Bunny destinations (P08.S06, BAK-024/025): the
//! archive opens only with its password and holds the env and a dump, its
//! manifest says what was included, no temp file is left on the host, and
//! a backup round-trips through a destination whose provider is Bunny
//! (its endpoint pointed at the harness S3 server, no network involved).

use std::collections::{BTreeMap, HashSet};
use std::io::{Cursor, Read};
use std::time::Duration;

use futures_util::future::BoxFuture;
use serde_json::json;

use super::steps::{
    READ_ROW, deploy_postgres, environment_of, image_app, project, psql, s3_destination, write_row,
};
use crate::Failure;
use crate::api::CreateBackup;
use crate::env::Env;

/// The password the archive is sealed with.
const PASSWORD: &str = "exp0rt-pw-42";

/// The env value only the archive may carry.
const MARKER: &str = "export-me-42";

/// The database's name.
const NAME: &str = "pgexport";

/// The Bunner bucket's name on the harness S3 server.
const BUNNY_BUCKET: &str = "e2e-bunny";

/// The names in the runner's temp directory, as the server (which runs on
/// this host) would leave a file there.
fn temp_names() -> HashSet<String> {
    std::fs::read_dir(std::env::temp_dir()).map_or_else(
        |_| HashSet::new(),
        |entries| {
            entries
                .flatten()
                .map(|entry| entry.file_name().to_string_lossy().into_owned())
                .collect()
        },
    )
}

/// Read one entry of the archive with `password`, as text.
///
/// # Errors
///
/// When the entry cannot be opened or read.
fn entry_text(
    archive: &mut zip::ZipArchive<Cursor<Vec<u8>>>,
    name: &str,
    password: &str,
) -> Result<String, Failure> {
    let index = archive
        .index_for_name(name)
        .ok_or_else(|| Failure::new(format!("no entry {name} in the archive")))?;
    let mut entry = archive
        .by_index_decrypt(index, password.as_bytes())
        .map_err(|e| Failure::new(format!("{name} with the password: {e}")))?;
    let mut text = String::new();
    entry.read_to_string(&mut text).map_err(|e| Failure::new(format!("{name}: {e}")))?;
    Ok(text)
}

/// Read one entry of the archive with `password`, as bytes: a dump is not
/// text and must not be read as such.
///
/// # Errors
///
/// When the entry cannot be opened or read.
fn entry_bytes(
    archive: &mut zip::ZipArchive<Cursor<Vec<u8>>>,
    name: &str,
    password: &str,
) -> Result<Vec<u8>, Failure> {
    let index = archive
        .index_for_name(name)
        .ok_or_else(|| Failure::new(format!("no entry {name} in the archive")))?;
    let mut entry = archive
        .by_index_decrypt(index, password.as_bytes())
        .map_err(|e| Failure::new(format!("{name} with the password: {e}")))?;
    let mut bytes = Vec::new();
    entry.read_to_end(&mut bytes).map_err(|e| Failure::new(format!("{name}: {e}")))?;
    Ok(bytes)
}

/// The scenario: seal env and dump in an archive; back up through Bunny.
pub fn run(env: &mut Env) -> BoxFuture<'_, Result<(), Failure>> {
    Box::pin(async move {
        let api = env.api()?;
        let project = project(env, &api, "exportproj").await?;
        let environment = environment_of(&api, &project).await?;

        env.section("A project with an env var and a database row");
        let app = image_app(env, &api, &project, "expapp", super::steps::WHOAMI).await?;
        let saved = api
            .save_environment(
                &app.id,
                BTreeMap::from([("EXPORT_MARKER".to_owned(), MARKER.to_owned())]),
            )
            .await?;
        env.is("the env var is saved", matches!(saved.code(), 200 | 202), || saved.problem());
        let postgres = deploy_postgres(env, &api, &environment, NAME, None).await?;
        write_row(env, NAME).await?;

        env.section("The archive opens only with its password");
        let tempt_before = temp_names();
        let bytes = api
            .post_bytes_timeout(
                &format!("export/project/{project}"),
                json!({ "password": PASSWORD }),
                Duration::from_secs(300),
            )
            .await
            .map_err(|e| Failure::new(format!("the export: {e}")))?;
        let mut archive = zip::ZipArchive::new(Cursor::new(bytes))
            .map_err(|e| Failure::new(format!("the export is no zip: {e}")))?;
        let names: Vec<String> = (0..archive.len())
            .filter_map(|i| {
                archive
                    .by_index_data(i)
                    .ok()
                    .and_then(|entry| entry.name().ok().map(|name| name.into_owned()))
            })
            .collect();
        env.is("the archive holds entries", !names.is_empty(), || String::from("it was empty"));
        let manifest = entry_text(&mut archive, "manifest.json", PASSWORD).unwrap_or_default();
        env.is("the manifest says the env was included", manifest.contains("included"), || {
            format!("the manifest was: {manifest}")
        });
        let env_entry = names
            .iter()
            .find(|n| super::steps::has_suffix_ignore_case(n, ".env"))
            .cloned()
            .unwrap_or_default();
        let env_ok = entry_text(&mut archive, &env_entry.clone(), PASSWORD)
            .is_ok_and(|text| text.contains(&format!("EXPORT_MARKER={MARKER}")));
        env.is("the env entry carries the saved variable", env_ok, || {
            format!("entries were {names:?}")
        });
        let dump_entry = names
            .iter()
            .find(|n| {
                n.contains("databases/")
                    && (super::steps::has_suffix_ignore_case(n, ".dump")
                        || super::steps::has_suffix_ignore_case(n, ".pgdump"))
            })
            .cloned()
            .unwrap_or_default();
        let dump_ok = entry_bytes(&mut archive, &dump_entry.clone(), PASSWORD)
            .is_ok_and(|bytes| bytes.starts_with(b"PGDMP"));
        env.is("a database dump is in the archive", dump_ok, || format!("entries were {names:?}"));
        let wrong = entry_text(&mut archive, &env_entry.clone(), "not-the-password");
        env.is("the wrong password opens nothing", wrong.is_err(), || {
            String::from("a wrong password read the env entry")
        });
        let tempt_after = temp_names();
        let left: Vec<&String> = tempt_after
            .difference(&tempt_before)
            .filter(|name| name.contains("oxploy") || name.contains("export"))
            .collect();
        env.is("no temp file remains on the host", left.is_empty(), || {
            format!("new temp names: {left:?}")
        });

        env.section("A backup round-trips through a Bunny destination");
        let bunny = s3_destination(env, &api, "bunny", BUNNY_BUCKET, Some("bunny")).await?;
        let backup = env.need_id(
            "backup id",
            api.create_backup(&CreateBackup {
                service_type: "postgres".to_owned(),
                service_id: postgres,
                database: Some("app".to_owned()),
                schedule: Some("0 3 * * *".to_owned()),
                retention: Some(3),
                destination_id: Some(bunny),
                ..CreateBackup::default()
            })
            .await
            .map(|answer| answer.id),
        )?;
        let response = api.run_postgres_backup(&backup, Duration::from_secs(60)).await?;
        env.is("the backup is accepted", matches!(response.code(), 200 | 202), || {
            response.problem()
        });
        let listed = env
            .wait_for(20, Duration::from_secs(2), || async {
                api.backup_files(&backup).await.is_ok_and(|f| f.total == 1)
            })
            .await;
        env.is("the backup reached the Bunny destination", listed, || {
            String::from("no file was listed at the Bunny destination")
        });
        let _ = psql(env, NAME, "delete from keeps").await;
        let response = api.post(&format!("backups/{backup}/restore"), json!({})).await?;
        env.is("the restore is accepted", matches!(response.code(), 200 | 202), || {
            response.problem()
        });
        let back = env
            .wait_for(30, Duration::from_secs(3), || async {
                psql(env, NAME, READ_ROW).await.is_ok_and(|v| v.stdout.trim_end() == "42")
            })
            .await;
        env.is("the data comes back from the Bunny destination", back, || {
            String::from("the row did not come back")
        });
        Ok(())
    })
}
