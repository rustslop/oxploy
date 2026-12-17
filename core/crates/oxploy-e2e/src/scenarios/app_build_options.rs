//! The build options of P05.S03, each proven by its effect.
//!
//! An inline Dockerfile builds with no Git source, a broken custom
//! nginx config fails the deploy with the parser output while the old
//! version keeps serving, the source commit reaches the build only
//! when asked, debug output lands in the deploy log, and a Railpack
//! build command override changes what is served.

use futures_util::future::BoxFuture;
use serde_json::{Value, json};

use super::steps::{App, accepted, add_domain, deploy_long, git_app, project};
use crate::Failure;
use crate::api::ApiClient;
use crate::env::Env;
use crate::git::{COMMIT_REPO, FIRST_PAGE, NIXPACKS_REPO, PY_REPO};

/// An inline Dockerfile whose page it writes itself.
const INLINE_DOCKERFILE: &str = "FROM busybox:1.37\nRUN mkdir -p /www && printf '<h1>oxploy-e2e inline</h1>\\n' > /www/index.html\nCMD [\"/bin/busybox\", \"httpd\", \"-f\", \"-p\", \"80\", \"-h\", \"/www\"]\n";

/// A custom nginx configuration nginx itself refuses.
const BROKEN_NGINX: &str = "server {\n    listen 80;\n    root /usr/share/nginx/html;\n    oxploy_bogus_directive on;\n}\n";

/// `PATCH /applications/{id}` with a raw JSON body: the typed
/// `UpdateApplication` names only the fields the older scenarios set.
async fn patch(api: &ApiClient, id: &str, body: Value) -> Result<(), Failure> {
    let response = api.patch(&format!("applications/{id}"), body).await?;
    accepted("update application", &response)
}

/// The scenario: every build option by its effect.
pub fn run(env: &mut Env) -> BoxFuture<'_, Result<(), Failure>> {
    Box::pin(async move {
        let api = env.api()?;
        let project = project(env, &api, "options").await?;

        env.section("An inline Dockerfile, with no Git source");
        let created = api
            .post(
                "applications",
                json!({ "name": "inlineapp", "project_id": project, "build_type": "dockerfile" }),
            )
            .await?;
        accepted("create application", &created)?;
        let created: Value = created.decode()?;
        let inline_id = created
            .get("application_id")
            .or_else(|| created.get("id"))
            .and_then(Value::as_str)
            .map(str::to_owned);
        let Some(inline_id) = inline_id else {
            return Err(Failure::new(format!(
                "create application answered without an id: {created}"
            )));
        };
        let inline = App { id: inline_id, name: "inlineapp".to_owned() };
        let saved = api
            .post(
                &format!("applications/{}/save-dockerfile-provider", inline.id),
                json!({ "dockerfile_content": INLINE_DOCKERFILE }),
            )
            .await?;
        accepted("save inline Dockerfile", &saved)?;
        add_domain(&api, &inline, &inline.host()).await?;
        let status = deploy_long(env, &api, &inline).await?;
        env.eq("the inline Dockerfile builds and deploys", status.as_str(), "done");
        let _ = env.wait_route(&inline.host(), 200, 30).await;
        let answer = env.fetch(&inline.host()).await;
        env.eq(
            "what answers is the inline page",
            answer.body.as_str(),
            "<h1>oxploy-e2e inline</h1>\n",
        );

        env.section("A broken custom nginx configuration");
        let static_url = env.git_url_of(NIXPACKS_REPO);
        let static_app = git_app(env, &api, &project, "staticapp", "static", &static_url).await?;
        add_domain(&api, &static_app, &static_app.host()).await?;
        let status = deploy_long(env, &api, &static_app).await?;
        env.eq("the static application deploys", status.as_str(), "done");
        let _ = env.wait_route(&static_app.host(), 200, 30).await;
        patch(&api, &static_app.id, json!({ "custom_nginx_configuration": BROKEN_NGINX })).await?;
        let status = deploy_long(env, &api, &static_app).await?;
        env.eq("the broken nginx configuration fails the deploy", status.as_str(), "error");
        let log = env.deployment_log(&static_app.id);
        env.is(
            "the deploy log carries the nginx parser output",
            log.contains("emerg") || log.contains("unknown directive"),
            || {
                format!(
                    "deploy log tail: {}",
                    log.chars().skip(log.chars().count().saturating_sub(600)).collect::<String>()
                )
            },
        );
        let status = env.wait_route(&static_app.host(), 200, 30).await;
        env.eq("the old version still answers through the proxy", &status, &200);
        let answer = env.fetch(&static_app.host()).await;
        env.eq("what answers is still the old page", answer.body.as_str(), FIRST_PAGE);

        env.section("A Caddy static image serves the same files");
        patch(
            &api,
            &static_app.id,
            json!({ "static_image": "caddy:2-alpine", "custom_nginx_configuration": "" }),
        )
        .await?;
        let status = deploy_long(env, &api, &static_app).await?;
        env.eq("the Caddy static application deploys", status.as_str(), "done");
        let _ = env.wait_route(&static_app.host(), 200, 30).await;
        let answer = env.fetch(&static_app.host()).await;
        env.eq("what answers is still the old page", answer.body.as_str(), FIRST_PAGE);

        env.section("The source commit in the build, and debug output");
        let commit_url = env.git_url_of(COMMIT_REPO);
        let commit_app =
            git_app(env, &api, &project, "commitapp", "dockerfile", &commit_url).await?;
        add_domain(&api, &commit_app, &commit_app.host()).await?;
        let status = deploy_long(env, &api, &commit_app).await?;
        env.eq("the source-commit application deploys", status.as_str(), "done");
        let _ = env.wait_route(&commit_app.host(), 200, 30).await;
        let answer = env.fetch(&commit_app.host()).await;
        env.eq("without the option the page names no commit", answer.body.as_str(), "none\n");
        patch(
            &api,
            &commit_app.id,
            json!({ "include_source_commit_in_build": true, "is_debug_enabled": true }),
        )
        .await?;
        let status = deploy_long(env, &api, &commit_app).await?;
        env.eq("the source-commit application redeploys", status.as_str(), "done");
        let _ = env.wait_route(&commit_app.host(), 200, 30).await;
        let answer = env.fetch(&commit_app.host()).await;
        let head =
            env.git_repo(COMMIT_REPO).map_or_else(String::new, |repo| repo.head().to_string());
        env.eq("with the option the page is the source commit", answer.body.trim(), head.as_str());
        let log = env.deployment_log(&commit_app.id);
        env.is("the deploy log carries debug output", log.contains("[debug]"), || {
            "no [debug] line in the deploy log".to_owned()
        });

        env.section("A Railpack build command override");
        // A Python app, not the static site: Railpack's staticfile provider \
        // generates Caddyfile through its default build command, so replacing \
        // that command drops the file the generated Caddy start needs. The \
        // override's effect is the page it rewrites.
        let py_url = env.git_url_of(PY_REPO);
        let railpack_app =
            git_app(env, &api, &project, "railpackopts", "railpack", &py_url).await?;
        add_domain(&api, &railpack_app, &railpack_app.host()).await?;
        patch(
            &api,
            &railpack_app.id,
            // No quotes or angle brackets: Railpack re-parses the override
            // command it is given, which strips both (seen live).
            json!({ "build_command": "sed -i s/first/override/ index.html" }),
        )
        .await?;
        let status = deploy_long(env, &api, &railpack_app).await?;
        env.eq("the Railpack override application deploys", status.as_str(), "done");
        let _ = env.wait_route(&railpack_app.host(), 200, 30).await;
        let answer = env.fetch(&railpack_app.host()).await;
        env.eq(
            "what answers is the override page",
            answer.body.as_str(),
            "<h1>oxploy-e2e override</h1>\n",
        );
        Ok(())
    })
}
