//! The patch editor (P05.S10): ensure a working copy, edit a file
//! through the API, and the next deploy includes the change; a
//! traversal path is refused with 400.

use futures_util::future::BoxFuture;
use serde_json::json;

use super::steps::{add_domain, deploy, git_app, project};
use crate::Failure;
use crate::env::Env;
use crate::git::DOCKERFILE_REPO;

/// What the patched page says.
const PATCHED_PAGE: &str = "<h1>oxploy-e2e patched</h1>\n";

/// The scenario: browse, save a patch, deploy it, refuse traversal.
pub fn run(env: &mut Env) -> BoxFuture<'_, Result<(), Failure>> {
    Box::pin(async move {
        let api = env.api()?;
        let project = project(env, &api, "patch").await?;
        let url = env.git_url_of(DOCKERFILE_REPO);
        let app = git_app(env, &api, &project, "patchapp", "dockerfile", &url).await?;
        add_domain(&api, &app, &app.host()).await?;

        env.section("Ensure the patch working copy and browse it");
        let ensured =
            api.post(&format!("applications/{}/patches/ensure-repo", app.id), json!({})).await?;
        env.is("ensure-repo is accepted", (200..300).contains(&ensured.code()), || {
            ensured.problem()
        });
        let listed =
            api.get(&format!("applications/{}/patches/repo-directories?path=", app.id)).await?;
        env.is(
            "the working copy lists its files",
            listed.code() == 200 && listed.body.contains("index.html"),
            || listed.problem(),
        );
        let read =
            api.get(&format!("applications/{}/patches/repo-file?path=index.html", app.id)).await?;
        env.is(
            "the page reads as the repository wrote it",
            read.code() == 200 && read.body.contains("oxploy-e2e first"),
            || read.problem(),
        );

        env.section("A traversal path is refused");
        let escaped = api
            .get(&format!("applications/{}/patches/repo-file?path=..%2F..%2Fetc%2Fpasswd", app.id))
            .await?;
        env.eq("a traversal path answers 400", &escaped.code(), &400);
        let escaped_save = api
            .post(
                &format!("applications/{}/patches/save-file", app.id),
                json!({ "file_path": "../evil.txt", "content": "x" }),
            )
            .await?;
        env.eq("saving outside the working copy answers 400", &escaped_save.code(), &400);

        env.section("Save the edited file as a patch and deploy");
        let saved = api
            .post(
                &format!("applications/{}/patches/save-file", app.id),
                json!({ "file_path": "index.html", "content": PATCHED_PAGE }),
            )
            .await?;
        env.is("the patch is saved", (200..300).contains(&saved.code()), || saved.problem());
        let status = deploy(env, &api, &app).await?;
        env.eq("the patched application deploys", status.as_str(), "done");
        let _ = env.wait_route(&app.host(), 200, 30).await;
        let answer = env.fetch(&app.host()).await;
        env.eq("what answers is the patched page", answer.body.as_str(), PATCHED_PAGE);
        Ok(())
    })
}
