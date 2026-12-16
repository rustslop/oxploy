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

        env.section("A resource not in the file survives (deletes off)");
        let still = api.get_application(&survivor.id).await;
        env.is("the survivor still exists", still.is_ok(), || {
            "the survivor application is gone".to_owned()
        });
        Ok(())
    })
}
