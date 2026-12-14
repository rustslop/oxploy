//! Builds as a resource (P05.S13).
//!
//! A static multi-platform build pushes a manifest list holding
//! `linux/amd64` and `linux/arm64`, its versions increment, a following
//! deployment takes the newest, and the monthly stats count the runs.

use futures_util::future::BoxFuture;
use serde_json::{Value, json};

use super::steps::{accepted, add_domain, create_registry, deploy, project};
use crate::Failure;
use crate::api::ApiClient;
use crate::env::Env;
use crate::git::{DOCKERFILE_REPO, FIRST_PAGE};

/// Poll a build's versions until `want` of them stand, or the rounds end.
async fn wait_versions(env: &Env, api: &ApiClient, build_id: &str, want: usize) -> Vec<Value> {
    let mut rows = Vec::new();
    for _ in 0..200 {
        if let Ok(response) = api.get(&format!("builds/{build_id}/versions")).await
            && let Ok(body) = response.decode::<Value>()
        {
            let items = body.get("data").and_then(Value::as_array).or_else(|| body.as_array());
            if let Some(items) = items {
                rows.clone_from(items);
                if items.len() >= want {
                    return rows;
                }
            }
        }
        tokio::time::sleep(std::time::Duration::from_secs(3)).await;
    }
    let _ = env;
    rows
}

/// The scenario: two runs, a manifest list, stats, and a following app.
pub fn run(env: &mut Env) -> BoxFuture<'_, Result<(), Failure>> {
    Box::pin(async move {
        let api = env.api()?;
        let registry_ref = env.start_registry_gateway().await?;
        let registry_id = create_registry(&api, "e2e-reg", &registry_ref.gateway).await?;
        let project = project(env, &api, "buildresource").await?;
        let environments = api.environments(&project).await.map_err(Failure::from)?;
        let environment_id = environments.data.first().map_or_else(String::new, |e| e.id.clone());
        let source_url = env.git_url_of(DOCKERFILE_REPO);
        let created = api
            .post(
                "builds",
                json!({
                    "name": "pagebuild",
                    "environmentId": environment_id,
                    "registryId": registry_id,
                    "imageName": "pagebuild",
                    "platforms": ["linux/amd64", "linux/arm64"],
                    "tagRules": { "versionMajor": 1, "versionMinor": 0, "versionPatch": 0, "autoIncrement": true, "includeVersionTags": true, "includeLatestTag": true, "includeCommitTag": false },
                    "config": { "buildType": "static", "sourceType": "git", "repository": source_url, "branch": "main" },
                }),
            )
            .await.map_err(Failure::from)?;
        accepted("create the build", &created)?;
        let created: Value = created.decode().map_err(Failure::from)?;
        let build_id = created.get("id").and_then(Value::as_str).unwrap_or_default().to_owned();
        env.is("the build stands", !build_id.is_empty(), || format!("no build id: {created}"));

        env.section("Arm64 emulation in the DinD daemon");
        // A buildx build for linux/arm64 on an amd64 kernel needs qemu
        // registered in binfmt_misc first; the DinD daemon is privileged,
        // so registering from inside it reaches the shared kernel.
        let registered = match env.inner().cloned() {
            Some(docker) => {
                let dind = crate::docker::container_id(&docker, "-dind")
                    .await
                    .ok()
                    .flatten()
                    .unwrap_or_default();
                crate::docker::exec(
                    &docker,
                    &dind,
                    &[],
                    &[
                        "sh",
                        "-c",
                        "docker run --privileged --rm tonistiigi/binfmt:qemu-v8.0.0 --install arm64",
                    ],
                )
                .await
            }
            None => Err(crate::E2eError::Other("no host docker".to_owned())),
        };
        let (registered_ok, registered_out) = match registered {
            Ok(result) => (result.succeeded(), result.output()),
            Err(error) => (false, format!("{error:?}")),
        };
        env.is("arm64 binfmt is registered for the daemon", registered_ok, || {
            format!("registration output: {registered_out}")
        });

        env.section("Two runs");
        for want in [1_usize, 2] {
            let queued = api.post(&format!("builds/{build_id}/deploy"), json!({})).await?;
            env.is("the build run is queued", (200..300).contains(&queued.code()), || {
                queued.problem()
            });
            let rows = wait_versions(env, &api, &build_id, want).await;
            env.is("the run finished and stands as a version", rows.len() >= want, || {
                format!("{} versions stand", rows.len())
            });
        }
        let versions = api.get(&format!("builds/{build_id}/versions")).await?;
        let mut build_log = String::new();
        let build_logs = env.work_dir().join("data").join("builds").join("pagebuild");
        if let Ok(entries) = std::fs::read_dir(&build_logs) {
            for entry in entries.flatten() {
                let text = std::fs::read_to_string(entry.path()).unwrap_or_default();
                if text.len() > build_log.len() {
                    build_log = text;
                }
            }
        }
        let build_log_tail: String =
            build_log.chars().skip(build_log.chars().count().saturating_sub(1500)).collect();
        env.is(
            "the versions are 1.0.1 and 1.0.2",
            versions.body.contains("1.0.1") && versions.body.contains("1.0.2"),
            || format!("{}; build log tail: {build_log_tail}", versions.problem()),
        );
        let stats: Value =
            api.get(&format!("builds/{build_id}/stats")).await?.decode().map_err(Failure::from)?;
        env.eq(
            "the stats count both runs",
            &stats.get("builds").and_then(Value::as_u64).unwrap_or_default(),
            &2_u64,
        );

        env.section("The manifest list holds both platforms");
        let manifest = env
            .http()
            .get(format!("http://{}/v2/pagebuild/manifests/1.0.1", registry_ref.loopback))
            .header("Accept", "application/vnd.oci.image.index.v1+json, application/vnd.docker.distribution.manifest.list.v2+json")
            .send().await.map_err(|e| Failure::from(crate::E2eError::Http(e)))?;
        let manifest_body =
            manifest.text().await.map_err(|e| Failure::from(crate::E2eError::Http(e)))?;
        env.is(
            "the manifest list names amd64 and arm64",
            manifest_body.contains("amd64") && manifest_body.contains("arm64"),
            || manifest_body.clone(),
        );

        env.section("An application following the build deploys its newest version");
        let created_app = api
            .post("applications", json!({ "name": "followingapp", "project_id": project, "source_type": "docker", "build_id": build_id }))
            .await.map_err(Failure::from)?;
        accepted("create the following application", &created_app)?;
        let created_app: Value = created_app.decode().map_err(Failure::from)?;
        let app_id = created_app.get("id").and_then(Value::as_str).unwrap_or_default().to_owned();
        let app = super::steps::App { id: app_id, name: "followingapp".to_owned() };
        add_domain(&api, &app, &app.host()).await?;
        let ended = deploy(env, &api, &app).await?;
        env.eq("the following application deploys", ended.as_str(), "done");
        let _ = env.wait_route(&app.host(), 200, 30).await;
        let answer = env.fetch(&app.host()).await;
        env.eq("what answers is the built page", answer.body.as_str(), FIRST_PAGE);
        Ok(())
    })
}
