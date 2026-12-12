//! A zip upload deploys: the archive is stored, extracted into the build
//! directory and built like any other source. An archive whose entry
//! escapes is refused with 400 and queues nothing.

use std::io::Write as _;

use futures_util::future::BoxFuture;
use serde_json::{Value, json};

use super::steps::{App, accepted, add_domain, project};
use crate::Failure;
use crate::api::DeploymentKind;
use crate::env::Env;
use crate::git::{DOCKERFILE, FIRST_PAGE};

/// Build a zip archive in memory from (name, body) entries.
fn zip_bytes(entries: &[(&str, &[u8])]) -> Result<Vec<u8>, Failure> {
    let mut writer = zip::ZipWriter::new_stream(std::io::Cursor::new(Vec::new()));
    for (name, body) in entries {
        writer
            .start_file(name, zip::write::SimpleFileOptions::default())
            .map_err(|e| Failure::new(format!("zip entry {name}: {e}")))?;
        writer.write_all(body).map_err(|e| Failure::new(format!("zip body {name}: {e}")))?;
    }
    writer
        .finish()
        .map_err(|e| Failure::new(format!("finishing the zip archive: {e}")))
        .map(|stream| stream.into_inner().into_inner())
}

/// The scenario: upload, deploy, serve; and refusal of an escaping entry.
pub fn run(env: &mut Env) -> BoxFuture<'_, Result<(), Failure>> {
    Box::pin(async move {
        let api = env.api()?;
        let project = project(env, &api, "zipupload").await?;
        let created = api
            .post(
                "applications",
                json!({ "name": "zipapp", "project_id": project, "build_type": "dockerfile" }),
            )
            .await?;
        accepted("create application", &created)?;
        let created: Value = created.decode()?;
        let Some(id) = created
            .get("application_id")
            .or_else(|| created.get("id"))
            .and_then(Value::as_str)
            .map(str::to_owned)
        else {
            return Err(Failure::new(format!(
                "create application answered without an id: {created}"
            )));
        };
        let app = App { id, name: "zipapp".to_owned() };
        add_domain(&api, &app, &app.host()).await?;

        env.section("An archive that escapes is refused");
        let escaping = zip_bytes(&[("../evil.txt", b"x")])?;
        let refused = api
            .post_multipart_file(&format!("applications/{}/upload", app.id), "evil.zip", &escaping)
            .await?;
        env.eq("a traversal entry is refused with 400", &refused.code(), &400);

        env.section("Upload a site and deploy it");
        let archive = zip_bytes(&[
            ("index.html", FIRST_PAGE.as_bytes()),
            ("Dockerfile", DOCKERFILE.as_bytes()),
        ])?;
        let uploaded = api
            .post_multipart_file(&format!("applications/{}/upload", app.id), "app.zip", &archive)
            .await?;
        env.eq("the upload is accepted", &uploaded.code(), &202);
        let status = env.wait_deploy(DeploymentKind::Application, &app.id, 200).await?;
        env.eq("the uploaded archive builds and deploys", status.as_str(), "done");

        env.section("What the uploaded archive serves");
        let status = env.wait_route(&app.host(), 200, 30).await;
        env.eq("the application answers through the proxy", &status, &200);
        let answer = env.fetch(&app.host()).await;
        env.eq("what answers is the page from the archive", answer.body.as_str(), FIRST_PAGE);
        Ok(())
    })
}
