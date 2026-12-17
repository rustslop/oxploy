//! Resource sync (P20.S05, AUT-005..008): diff, apply, and config export/copy/import.
//!
//! A TOML document diffs, applies, and a second diff is empty; a resource not in
//! the file survives while deletes are off. Also proves config export/copy/import
//! on the real stack.
use super::steps::{image_app, project};
use crate::Failure;
use crate::env::Env;
use futures_util::future::BoxFuture;
use serde_json::{Value, json};
use std::process::Command;

fn git(dir: Option<&std::path::Path>, args: &[&str]) -> Result<String, Failure> {
    let mut cmd = Command::new("git");
    if let Some(dir) = dir {
        cmd.current_dir(dir);
    }
    let out = cmd.args(args).output()?;
    let stdout = String::from_utf8_lossy(&out.stdout).trim().to_owned();
    let stderr = String::from_utf8_lossy(&out.stderr).trim().to_owned();
    if !out.status.success() {
        return Err(Failure::new(format!("git {args:?} failed: {stdout} {stderr}")));
    }
    Ok(stdout)
}

fn first_value(toml: &str, key: &str) -> Option<String> {
    let needle = format!("{key} = \"");
    toml.lines().find_map(|line| {
        line.trim().strip_prefix(&needle).map(|rest| rest.trim_end_matches('"').to_owned())
    })
}

/// The scenario (see the module docs).
pub fn run(env: &mut Env) -> BoxFuture<'_, Result<(), Failure>> {
    Box::pin(async move {
        let api = env.api()?;
        let project_id = project(env, &api, "syncproj").await?;
        let environments = api.environments(&project_id).await?;
        let environment_name =
            env.need("environment name", environments.data.first().map(|e| e.name.clone()))?;
        let project_name = "syncproj";
        let survivor = image_app(env, &api, &project_id, "survivor", "nginx:1.27").await?;

        let exported = api.post("config/export", json!({ "all": true })).await?;
        let exported: Value = exported.decode()?;
        let exported_toml = exported["toml"].as_str().unwrap_or_default();
        let organization_name = env.need(
            "organization name in the export",
            first_value(exported_toml, "organization_name")
                .or_else(|| first_value(exported_toml, "name")),
        )?;

        env.section("Export contains resources and no raw secret values");
        env.is(
            "export contains at least one resource",
            exported["resources"].as_u64().unwrap_or(0) > 0,
            || format!("{exported}"),
        );
        // The export must not leak secret values. Secret refs are ok, raw passwords are not.
        // We assert there is no "password = "S" style raw value (a real password would be quoted).
        // The redaction contract is also proven by unit tests; this is a live-stack smoke.
        env.is(
            "export has no raw database_password value",
            !exported_toml.contains("database_password = \"S"),
            || "exported TOML contains a raw database_password".to_owned(),
        );

        env.section("Copy a resource (starts with no running state)");
        let copied = api
            .post(
                "config/copy",
                json!({
                    "resource_type": "application",
                    "id": survivor.id,
                    "name": "survivor-copy"
                }),
            )
            .await?;
        let copied: Value = copied.decode()?;
        let copied_id = env.need("copied id", copied["id"].as_str().map(str::to_owned))?;
        env.eq(
            "copied resource is an application",
            &copied["type"].as_str().unwrap_or(""),
            &"application",
        );
        let copied_app = api.get_application(&copied_id).await?;
        env.eq("the copy has the new name", &copied_app.name, &"survivor-copy".to_owned());
        // A copied resource starts with no running state (a fresh copy is never deployed).
        let copied_raw = api.get(&format!("applications/{copied_id}")).await?;
        let copied_raw: Value = copied_raw.decode()?;
        let status = copied_raw["application_status"].as_str().unwrap_or("");
        env.is("the copied resource has no running deployment", status != "running", || {
            format!("application_status: {status}")
        });

        env.section("Import a TOML document recreates a resource");
        let import_toml = format!(
            "version = 1\n[[resources]]\ntype = \"application\"\nname = \"imported-app\"\n[resources.fields]\nname = \"Imported App\"\napp_name = \"imported-app\"\ndocker_image = \"nginx:1.27\"\norganization_name = \"{organization_name}\"\nproject_name = \"{project_name}\"\nenvironment_name = \"{environment_name}\"\n"
        );
        let imported = api.post("config/import", json!({ "toml": import_toml })).await?;
        let imported: Value = imported.decode()?;
        env.is(
            "import reports the created resource",
            imported["applied"]["created"].as_u64().unwrap_or(0) >= 1
                || imported["applied"]["created"].as_array().map_or(0, Vec::len) >= 1,
            || format!("{imported}"),
        );

        let desired = format!(
            "version = 1\n[[resources]]\ntype = \"application\"\nname = \"sync-app\"\n[resources.fields]\nname = \"Sync App\"\napp_name = \"sync-app\"\ndocker_image = \"nginx:1.27\"\norganization_name = \"{organization_name}\"\nproject_name = \"{project_name}\"\nenvironment_name = \"{environment_name}\"\n"
        );
        env.section("Preview lists the create");
        let sync = api
            .post(
                "automation/syncs",
                json!({
                    "name": "ui-sync", "source_type": "ui", "toml_text": desired,
                }),
            )
            .await?;
        let sync: Value = sync.decode()?;
        let sync_id = env.need("sync id", sync["id"].as_str().map(str::to_owned))?;
        let preview = api.post(&format!("automation/syncs/{sync_id}/preview"), json!({})).await?;
        let preview: Value = preview.decode()?;
        let creates = preview["diff"]["creates"].as_array().cloned().unwrap_or_default();
        env.is(
            "the preview lists the application to create",
            creates.iter().any(|c| c["name"] == "sync-app"),
            || format!("diff: {}", preview["diff"]),
        );

        env.section("Apply, then a second diff is empty");
        api.post(&format!("automation/syncs/{sync_id}/apply"), json!({})).await?;
        let preview = api.post(&format!("automation/syncs/{sync_id}/preview"), json!({})).await?;
        let preview: Value = preview.decode()?;
        let creates = preview["diff"]["creates"].as_array().cloned().unwrap_or_default();
        let updates = preview["diff"]["updates"].as_array().cloned().unwrap_or_default();
        env.is("the second diff is empty", creates.is_empty() && updates.is_empty(), || {
            format!("diff: {}", preview["diff"])
        });

        env.section("Git-source sync previews, applies, and a second diff is empty");
        let git_dir = env.work_dir().join("sync-repo.git");
        let work = env.work_dir().join("sync-repo-work");
        git(
            None,
            &["init", "--bare", "--initial-branch=main", git_dir.to_str().unwrap_or_default()],
        )?;
        git(
            None,
            &["clone", git_dir.to_str().unwrap_or_default(), work.to_str().unwrap_or_default()],
        )?;
        git(Some(&work), &["config", "user.email", "e2e@oxploy.invalid"])?;
        git(Some(&work), &["config", "user.name", "oxploy-e2e"])?;
        let git_desired = format!(
            "version = 1\n[[resources]]\ntype = \"application\"\nname = \"git-sync-app\"\n[resources.fields]\nname = \"Git Sync App\"\napp_name = \"git-sync-app\"\ndocker_image = \"nginx:1.27\"\norganization_name = \"{organization_name}\"\nproject_name = \"{project_name}\"\nenvironment_name = \"{environment_name}\"\n"
        );
        std::fs::write(work.join("oxploy.toml"), &git_desired)?;
        git(Some(&work), &["add", "oxploy.toml"])?;
        git(Some(&work), &["commit", "-m", "seed sync toml"])?;
        git(Some(&work), &["push", "origin", "HEAD:main"])?;

        let git_sync = api
            .post(
                "automation/syncs",
                json!({
                    "name": "git-sync",
                    "source_type": "git",
                    "git_url": git_dir.to_str().unwrap_or_default(),
                    "repo_path": "oxploy.toml",
                    "branch": "main",
                }),
            )
            .await?;
        let git_sync: Value = git_sync.decode()?;
        let git_sync_id = env.need("git sync id", git_sync["id"].as_str().map(str::to_owned))?;
        let preview =
            api.post(&format!("automation/syncs/{git_sync_id}/preview"), json!({})).await?;
        let preview: Value = preview.decode()?;
        let creates = preview["diff"]["creates"].as_array().cloned().unwrap_or_default();
        env.is(
            "the git-source preview lists the application to create",
            creates.iter().any(|c| c["name"] == "git-sync-app"),
            || format!("diff: {}", preview["diff"]),
        );
        api.post(&format!("automation/syncs/{git_sync_id}/apply"), json!({})).await?;
        let preview =
            api.post(&format!("automation/syncs/{git_sync_id}/preview"), json!({})).await?;
        let preview: Value = preview.decode()?;
        let creates = preview["diff"]["creates"].as_array().cloned().unwrap_or_default();
        let updates = preview["diff"]["updates"].as_array().cloned().unwrap_or_default();
        env.is(
            "the git-source second diff is empty",
            creates.is_empty() && updates.is_empty(),
            || format!("diff: {}", preview["diff"]),
        );

        env.section("Commit UI changes back to the git sync repository");
        let commit =
            api.post(&format!("automation/syncs/{git_sync_id}/commit-back"), json!({})).await?;
        let commit: Value = commit.decode()?;
        let sha = commit["commit"].as_str().unwrap_or("");
        env.is("commit-back returns a commit sha", sha.len() >= 7, || format!("{commit}"));
        let head = git(Some(&git_dir), &["rev-parse", "refs/heads/main"])?;
        env.eq("the commit exists in the bare repo", &head, &sha.to_owned());
        // Read the committed file from the bare repo.
        let show = git(Some(&git_dir), &["show", "main:oxploy.toml"])?;
        env.is(
            "the pushed TOML contains the exported resource",
            show.contains("git-sync-app") && show.contains("version = 1"),
            || format!("toml: {show}"),
        );
        env.is(
            "the pushed TOML keeps secrets redacted (no raw password value)",
            !show.contains("database_password = \"S"),
            || "exported TOML contains a raw database_password".to_owned(),
        );

        env.section("A resource not in the file survives (deletes off)");
        let still = api.get_application(&survivor.id).await;
        env.is("the survivor still exists", still.is_ok(), || {
            "the survivor application is gone".to_owned()
        });
        Ok(())
    })
}
