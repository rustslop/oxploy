//! A closed pull request takes git-source previews with it (P05.S30,
//! PRV-027; also the teardown half of P05.S31, PRV-028).
//!
//! Driven through each application's manual webhook secret, so no
//! GitHub account is asked: an opened webhook queues the preview, a
//! closed one tears that pull request's preview down and no other.

use futures_util::future::BoxFuture;
use serde_json::Value;

use super::steps::{
    PullEvent, accepted, add_domain, enable_previews, github_webhook_signed, previews_of, project,
    pull_request_event, pull_request_number_of, wait_preview,
};
use crate::Failure;
use crate::env::Env;
use crate::git::DOCKERFILE_REPO;

/// The manual webhook secret both applications keep.
const MANUAL_SECRET: &str = "manual-secret-1";

/// Deliver a webhook the way GitHub would: the public webhook routes
/// are rate limited per address (burst 5), and this scenario's four
/// opened webhooks land inside that burst, so a delivery can answer
/// 429. GitHub retries deliveries on a non-2xx answer; retry here too.
async fn deliver(env: &Env, payload: &Value) -> Result<(u16, String), Failure> {
    for attempt in 0..8 {
        let (status, body) =
            github_webhook_signed(env, MANUAL_SECRET, "pull_request", payload).await?;
        if status != 429 || attempt == 7 {
            return Ok((status, body));
        }
        tokio::time::sleep(std::time::Duration::from_secs(3)).await;
    }
    Err(Failure::new("the webhook delivery never answered"))
}

/// Open a preview by manual-secret webhook and return its row.
async fn open_preview(
    env: &Env,
    api: &crate::api::ApiClient,
    app_id: &str,
    number: u64,
    sha: &str,
) -> Result<Value, Failure> {
    let payload = pull_request_event(PullEvent {
        repo_base: "https://github.com",
        action: "opened",
        number,
        title: "Title",
        head_ref: "feature",
        head_sha: sha,
        head_full_name: "org/api",
        base_ref: "main",
        author: "dev1",
        owner: "org",
        repo: "api",
    });
    let (status, _) = deliver(env, &payload).await?;
    if status != 200 {
        return Err(Failure::new(format!("the opened webhook answered {status}")));
    }
    Ok(wait_preview(env, api, app_id, number).await)
}

/// The scenario: closed tears down only its own pull request's previews.
pub fn run(env: &mut Env) -> BoxFuture<'_, Result<(), Failure>> {
    Box::pin(async move {
        let api = env.api()?;
        let project = project(env, &api, "gitsourceclosed").await?;
        let repo = env.need("the dockerfile sample repository", env.git_repo(DOCKERFILE_REPO))?;
        let head_sha = repo.head().to_string();
        // Two applications of org/api: one by HTTPS URL, one by the

        // mixed-case SSH URL of PRV-028. Both clone from the runner's

        // repository server only through their configured URL being

        // github.com; the queueing and teardown here never clone.

        let mut apps = Vec::new();

        for (name, url) in [
            ("closedapp", "https://github.com/org/api.git"),
            ("closedcase", "git@GitHub.com:org/api.git"),
        ] {
            let created = api.post("applications", serde_json::json!({ "name": name, "project_id": project, "build_type": "dockerfile", "source_type": "git" })).await?;

            accepted("create the application", &created)?;

            let created: Value = created.decode()?;

            let id = created.get("id").and_then(Value::as_str).unwrap_or_default().to_owned();

            let app = super::steps::App { id: id.clone(), name: name.to_owned() };

            let saved = api
                .save_git_provider(
                    &app.id,
                    &crate::api::SaveGitProvider {
                        custom_git_url: url.to_owned(),
                        custom_git_branch: "main".to_owned(),
                        custom_git_build_path: "/".to_owned(),
                    },
                )
                .await?;

            accepted("set the git source", &saved)?;

            enable_previews(&api, &app.id).await?;

            add_domain(&api, &app, &app.host()).await?;

            let secret = api
                .send(
                    reqwest::Method::PUT,
                    &format!("applications/{}/manual-webhook/github", app.id),
                    Some(serde_json::json!({ "secret": MANUAL_SECRET }).to_string()),
                    std::time::Duration::from_secs(30),
                )
                .await?;

            accepted("set the manual webhook secret", &secret)?;

            apps.push(app);
        }

        env.section("Opened webhooks queue previews of both applications");

        for app in &apps {
            let row = open_preview(env, &api, &app.id, 7, &head_sha).await?;

            env.is("a preview stands", !row.is_null(), || format!("no preview for {}", app.name));

            let row8 = open_preview(env, &api, &app.id, 8, &head_sha).await?;

            env.is("a second preview stands", !row8.is_null(), || {
                format!("no second preview for {}", app.name)
            });
        }

        env.section("A closed webhook tears down only pull request 7");

        for _app in &apps {
            let payload = pull_request_event(PullEvent {
                repo_base: "https://github.com",
                action: "closed",
                number: 7,
                title: "Title",
                head_ref: "feature",
                head_sha: &head_sha,
                head_full_name: "org/api",
                base_ref: "main",
                author: "dev1",
                owner: "org",
                repo: "api",
            });

            let (status, _) = deliver(env, &payload).await?;

            env.eq("the closed webhook answers 200", &status, &200);
        }

        let emptied = env
            .wait_for(60, std::time::Duration::from_secs(3), || async {
                for app in &apps {
                    if previews_of(&api, &app.id)
                        .await
                        .iter()
                        .any(|row| pull_request_number_of(row) == Some(7))
                    {
                        return false;
                    }
                }
                true
            })
            .await;

        env.is("pull request 7's previews are gone from both applications", emptied, || {
            "a pull request 7 preview stands".to_owned()
        });

        for app in &apps {
            let rows = previews_of(&api, &app.id).await;

            env.is(
                "pull request 8's preview stands",
                rows.iter().any(|row| pull_request_number_of(row) == Some(8)),
                || format!("{} keeps no pull request 8 preview", app.name),
            );
        }

        Ok(())
    })
}
