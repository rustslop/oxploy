//! A fork's pull request from a non-collaborator gets no preview
//! (P05.S06, PRV-007): the blocked comment is left through the App,
//! and nothing is queued.

use futures_util::future::BoxFuture;

use super::steps::{
    PullEvent, add_domain, enable_previews, github_account, github_app, github_webhook,
    previews_of, project, pull_request_event,
};
use crate::Failure;
use crate::env::Env;
use crate::fake_github::PullConfig;
use crate::git::DOCKERFILE_REPO;

/// The scenario: a fork by an outsider is blocked and told why.
pub fn run(env: &mut Env) -> BoxFuture<'_, Result<(), Failure>> {
    Box::pin(async move {
        let api = env.api()?;
        let fake =
            env.fake_github().ok_or_else(|| env.abort("the fake GitHub never started"))?.clone();
        let repo_base = fake.url();
        let repo = env.need("the dockerfile sample repository", env.git_repo(DOCKERFILE_REPO))?;
        let head_sha = repo.head().to_string();
        fake.add_repository("acme", "api", &repo);
        fake.add_pull(
            "acme",
            "api",
            7,
            PullConfig {
                title: "Drive-by change".to_owned(),
                head_ref: "feature".to_owned(),
                head_sha: head_sha.clone(),
                head_full_name: "outsider/api".to_owned(),
                base_ref: "main".to_owned(),
                author: "outsider".to_owned(),
            },
        );
        // No permission is configured for the author: GitHub says they are
        // no collaborator of the repository.
        let github_id = github_account(env, &api, "fork-provider", "1001").await?;
        let project = project(env, &api, "forkblocked").await?;
        let app =
            github_app(&api, &project, "forkapp", "dockerfile", "acme", "api", Some(&github_id))
                .await?;
        enable_previews(&api, &app.id).await?;
        add_domain(&api, &app, &app.host()).await?;

        let payload = pull_request_event(PullEvent {
            repo_base: &repo_base,
            action: "opened",
            number: 7,
            title: "Drive-by change",
            head_ref: "feature",
            head_sha: &head_sha,
            head_full_name: "outsider/api",
            base_ref: "main",
            author: "outsider",
            owner: "acme",
            repo: "api",
        });
        let (status, _) = github_webhook(env, "pull_request", &payload).await?;
        env.eq("the fork webhook answers 200", &status, &200);
        let commented = env
            .wait_for(60, std::time::Duration::from_secs(3), || async {
                fake.comments().iter().any(|comment| comment.body.contains("collaborator"))
            })
            .await;
        env.is("the blocked comment is left on the pull request", commented, || {
            "no comment arrived".to_owned()
        });
        let comments = fake.comments();
        env.is(
            "the comment went through the App installation",
            comments.first().is_some_and(|c| c.installation == "1001"),
            || format!("comments: {comments:?}"),
        );
        let rows = previews_of(&api, &app.id).await;
        env.is("no preview was queued", rows.is_empty(), || {
            format!("{} preview rows stand", rows.len())
        });
        Ok(())
    })
}
