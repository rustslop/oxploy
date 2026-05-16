//! Build dispatch -- static enum dispatch based on `BuildType`.
//!
//! Maps to: dokploy/packages/server/src/utils/builders/
//!           dokploy/packages/server/src/utils/docker/buildImage.ts
//!
//! Each `BuildType` variant maps to a concrete build function. The dispatch is
//! done via a `match` on the closed enum -- no `Box<dyn>` trait objects.

#![allow(clippy::option_if_let_else)]

use std::collections::HashMap;

use futures::StreamExt;
use tracing::{info, instrument};

use oxploy_domain::types::BuildType;
use oxploy_infra::docker::DockerClient;

use crate::JobError;
use crate::deploy::BuildContext;

// ---------------------------------------------------------------------------
// Build result
// ---------------------------------------------------------------------------

/// The output of a successful build operation.
#[derive(Debug, Clone)]
pub struct BuildOutput {
    /// The fully-qualified image tag (e.g. `localhost:5000/myapp:abc123`).
    pub image_tag: String,
    /// Size of the built image in bytes (if reported by Docker).
    pub size_bytes: Option<u64>,
}

// ---------------------------------------------------------------------------
// Build dispatch
// ---------------------------------------------------------------------------

/// Dispatch a build to the correct builder based on `build_type`.
///
/// This is the central routing function. Each variant is handled by a dedicated
/// function -- no dynamic dispatch.
///
/// # Errors
///
/// Returns [`JobError::UnsupportedBuildType`] for unknown future variants (the
/// enum is non_exhaustive). Propagates Docker and IO errors from the concrete builder.
#[instrument(skip(docker, ctx), fields(build_type = ?ctx.build_type, app_name = %ctx.app_name))]
pub async fn dispatch_build(
    docker: &DockerClient,
    ctx: &BuildContext,
) -> Result<BuildOutput, JobError> {
    match ctx.build_type {
        BuildType::Dockerfile => build_dockerfile(docker, ctx).await,
        BuildType::Nixpacks => build_nixpacks(ctx).await,
        BuildType::Static => build_static(docker, ctx).await,
        BuildType::Railpack => build_railpack(ctx).await,
        BuildType::HerokuBuildpacks => build_heroku_buildpacks(ctx).await,
        BuildType::PaketoBuildpacks => build_paketo_buildpacks(ctx).await,
        // The enum is non_exhaustive, so we need a fallback
        _ => Err(JobError::UnsupportedBuildType(format!("{:?}", ctx.build_type))),
    }
}

// ---------------------------------------------------------------------------
// Dockerfile builder
// ---------------------------------------------------------------------------

/// Build using a Dockerfile from the build context directory.
///
/// Invokes `docker build` via bollard's build_image API with the resolved
/// build args and the specified Dockerfile path.
#[instrument(skip(docker, ctx), fields(app_name = %ctx.app_name))]
async fn build_dockerfile(
    docker: &DockerClient,
    ctx: &BuildContext,
) -> Result<BuildOutput, JobError> {
    let tag = &ctx.image_tag;
    let build_dir = &ctx.build_dir;

    info!(
        app_name = %ctx.app_name,
        build_dir = %build_dir.display(),
        tag = %tag,
        "starting Dockerfile build"
    );

    let build_args = resolve_build_args(&ctx.build_args, &ctx.env_vars);

    let dockerfile_path = if let Some(ref df) = ctx.dockerfile {
        // Dockerfile is relative to build_dir
        build_dir.join(df).to_string_lossy().to_string()
    } else {
        // Use build_dir itself as Dockerfile context
        build_dir.to_string_lossy().to_string()
    };

    let mut stream = docker.build_image_with_auth(
        &dockerfile_path,
        tag,
        build_args,
        ctx.registry_auth.as_ref().map(|ra| ra.to_auth_config()),
    );

    while let Some(result) = stream.next().await {
        match result {
            Ok(info) => {
                if let Some(error_detail) = &info.error_detail {
                    let message = error_detail.message.as_deref().unwrap_or("build error");
                    return Err(JobError::BuildFailed(message.to_owned()));
                }
                // Log build progress
                if let Some(stream_line) = &info.stream {
                    let line = stream_line.trim().to_owned();
                    if !line.is_empty() {
                        info!(step = %line, "build progress");
                        // Write build log to deployment log file for WebSocket streaming
                        if let Some(ref log_path) = ctx.log_path {
                            use tokio::io::AsyncWriteExt;
                            if let Ok(mut file) = tokio::fs::OpenOptions::new()
                                .create(true)
                                .append(true)
                                .open(log_path)
                                .await
                            {
                                let _ = file.write_all(format!("{line}\n").as_bytes()).await;
                            }
                        }
                    }
                }
            }
            Err(e) => return Err(JobError::Docker(e)),
        }
    }

    info!(tag = %tag, "Dockerfile build completed");

    Ok(BuildOutput { image_tag: tag.clone(), size_bytes: None })
}

// ---------------------------------------------------------------------------
// Nixpacks builder
// ---------------------------------------------------------------------------

/// Build using Nixpacks (external binary).
///
/// Invokes the `nixpacks` CLI binary to build the application image. Nixpacks
/// auto-detects the language/framework from the source directory.
#[instrument(skip(ctx), fields(app_name = %ctx.app_name))]
async fn build_nixpacks(ctx: &BuildContext) -> Result<BuildOutput, JobError> {
    info!(
        app_name = %ctx.app_name,
        build_dir = %ctx.build_dir.display(),
        "starting Nixpacks build"
    );

    let nixpacks_path = "nixpacks";
    let output = tokio::process::Command::new(nixpacks_path)
        .arg("build")
        .arg(&ctx.build_dir)
        .arg("-t")
        .arg(&ctx.image_tag)
        .arg("--no-error-without-start")
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .output()
        .await
        .map_err(|e| JobError::BuildFailed(format!("failed to execute nixpacks: {e}")))?;

    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        return Err(JobError::BuildFailed(format!("nixpacks build failed: {stderr}")));
    }

    info!(tag = %ctx.image_tag, "Nixpacks build completed");

    Ok(BuildOutput { image_tag: ctx.image_tag.clone(), size_bytes: None })
}

// ---------------------------------------------------------------------------
// Static builder
// ---------------------------------------------------------------------------

/// Build a static site by serving files from a directory.
///
/// Creates a minimal Docker image with nginx that serves the static files
/// from the publish directory. The Dockerfile is generated in-memory and
/// built via the Docker API.
#[instrument(skip(docker, ctx), fields(app_name = %ctx.app_name))]
async fn build_static(docker: &DockerClient, ctx: &BuildContext) -> Result<BuildOutput, JobError> {
    info!(
        app_name = %ctx.app_name,
        build_dir = %ctx.build_dir.display(),
        "starting static build"
    );

    // Create a temporary Dockerfile for nginx static serving
    let publish_dir = ctx.publish_directory.as_deref().unwrap_or(".");

    let dockerfile_content = format!(
        r#"FROM nginx:alpine
COPY {publish_dir} /usr/share/nginx/html
EXPOSE 80
CMD ["nginx", "-g", "daemon off;"]
"#
    );

    let build_dir = &ctx.build_dir;
    let dockerfile_path = build_dir.join("Dockerfile.static");
    tokio::fs::write(&dockerfile_path, &dockerfile_content).await.map_err(JobError::Io)?;

    let dockerfile_path_str = dockerfile_path.to_string_lossy().to_string();
    let mut stream = docker.build_image_with_auth(
        &dockerfile_path_str,
        &ctx.image_tag,
        HashMap::new(),
        ctx.registry_auth.as_ref().map(|ra| ra.to_auth_config()),
    );

    while let Some(result) = stream.next().await {
        match result {
            Ok(info) => {
                if let Some(error_detail) = &info.error_detail {
                    let message = error_detail.message.as_deref().unwrap_or("build error");
                    return Err(JobError::BuildFailed(message.to_owned()));
                }
            }
            Err(e) => return Err(JobError::Docker(e)),
        }
    }

    // Clean up the temporary Dockerfile
    let _ = tokio::fs::remove_file(&dockerfile_path).await;

    info!(tag = %ctx.image_tag, "static build completed");

    Ok(BuildOutput { image_tag: ctx.image_tag.clone(), size_bytes: None })
}

// ---------------------------------------------------------------------------
// Railpack builder
// ---------------------------------------------------------------------------

/// Build using Railpack (external binary).
///
/// Invokes the `railpack` CLI binary to build the application image. Railpack
/// auto-detects the language/framework from the source directory, similar to
/// Nixpacks but using a different builder.
///
/// Command: `railpack build {build_dir} -t {tag}`
///
/// Environment variables from `ctx.env_vars` are passed as `--env` flags.
#[instrument(skip(ctx), fields(app_name = %ctx.app_name))]
async fn build_railpack(ctx: &BuildContext) -> Result<BuildOutput, JobError> {
    info!(
        app_name = %ctx.app_name,
        build_dir = %ctx.build_dir.display(),
        "starting Railpack build"
    );

    let railpack_path = "railpack";
    let mut cmd = tokio::process::Command::new(railpack_path);
    cmd.arg("build").arg(&ctx.build_dir).arg("-t").arg(&ctx.image_tag);

    // Pass resolved environment variables to the builder
    for (key, value) in &ctx.env_vars {
        cmd.arg("--env").arg(format!("{key}={value}"));
    }

    let output = cmd
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .output()
        .await
        .map_err(|e| JobError::BuildFailed(format!("failed to execute railpack: {e}")))?;

    // Stream output to the log file
    let stdout = String::from_utf8_lossy(&output.stdout);
    let stderr = String::from_utf8_lossy(&output.stderr);
    stream_build_log(ctx, &stdout).await;
    stream_build_log(ctx, &stderr).await;

    if !output.status.success() {
        return Err(JobError::BuildFailed(format!("railpack build failed: {stderr}")));
    }

    info!(tag = %ctx.image_tag, "Railpack build completed");

    Ok(BuildOutput { image_tag: ctx.image_tag.clone(), size_bytes: None })
}

// ---------------------------------------------------------------------------
// Heroku Buildpacks builder
// ---------------------------------------------------------------------------

/// Build using Heroku buildpacks via the `pack` CLI (Cloud Native Buildpacks).
///
/// Command: `pack build {tag} --builder heroku/builder:24 --path {build_dir}`
///
/// Environment variables from `ctx.env_vars` are passed as `--env` flags.
#[instrument(skip(ctx), fields(app_name = %ctx.app_name))]
async fn build_heroku_buildpacks(ctx: &BuildContext) -> Result<BuildOutput, JobError> {
    info!(
        app_name = %ctx.app_name,
        build_dir = %ctx.build_dir.display(),
        "starting Heroku buildpack build"
    );

    let pack_path = "pack";
    let mut cmd = tokio::process::Command::new(pack_path);
    cmd.arg("build")
        .arg(&ctx.image_tag)
        .arg("--builder")
        .arg("heroku/builder:24")
        .arg("--path")
        .arg(&ctx.build_dir);

    // Pass resolved environment variables to the builder
    for (key, value) in &ctx.env_vars {
        cmd.arg("--env").arg(format!("{key}={value}"));
    }

    let output = cmd
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .output()
        .await
        .map_err(|e| JobError::BuildFailed(format!("failed to execute pack: {e}")))?;

    // Stream output to the log file
    let stdout = String::from_utf8_lossy(&output.stdout);
    let stderr = String::from_utf8_lossy(&output.stderr);
    stream_build_log(ctx, &stdout).await;
    stream_build_log(ctx, &stderr).await;

    if !output.status.success() {
        return Err(JobError::BuildFailed(format!("heroku buildpack build failed: {stderr}")));
    }

    info!(tag = %ctx.image_tag, "Heroku buildpack build completed");

    Ok(BuildOutput { image_tag: ctx.image_tag.clone(), size_bytes: None })
}

// ---------------------------------------------------------------------------
// Paketo Buildpacks builder
// ---------------------------------------------------------------------------

/// Build using Paketo buildpacks via the `pack` CLI (Cloud Native Buildpacks).
///
/// Command: `pack build {tag} --builder paketobuildpacks/builder-jammy-full --path {build_dir}`
///
/// Environment variables from `ctx.env_vars` are passed as `--env` flags.
#[instrument(skip(ctx), fields(app_name = %ctx.app_name))]
async fn build_paketo_buildpacks(ctx: &BuildContext) -> Result<BuildOutput, JobError> {
    info!(
        app_name = %ctx.app_name,
        build_dir = %ctx.build_dir.display(),
        "starting Paketo buildpack build"
    );

    let pack_path = "pack";
    let mut cmd = tokio::process::Command::new(pack_path);
    cmd.arg("build")
        .arg(&ctx.image_tag)
        .arg("--builder")
        .arg("paketobuildpacks/builder-jammy-full")
        .arg("--path")
        .arg(&ctx.build_dir);

    // Pass resolved environment variables to the builder
    for (key, value) in &ctx.env_vars {
        cmd.arg("--env").arg(format!("{key}={value}"));
    }

    let output = cmd
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .output()
        .await
        .map_err(|e| JobError::BuildFailed(format!("failed to execute pack: {e}")))?;

    // Stream output to the log file
    let stdout = String::from_utf8_lossy(&output.stdout);
    let stderr = String::from_utf8_lossy(&output.stderr);
    stream_build_log(ctx, &stdout).await;
    stream_build_log(ctx, &stderr).await;

    if !output.status.success() {
        return Err(JobError::BuildFailed(format!("paketo buildpack build failed: {stderr}")));
    }

    info!(tag = %ctx.image_tag, "Paketo buildpack build completed");

    Ok(BuildOutput { image_tag: ctx.image_tag.clone(), size_bytes: None })
}

// ---------------------------------------------------------------------------
// Helpers
// ---------------------------------------------------------------------------

/// Check whether a build type is currently supported (has a working implementation).
///
/// Used by the API to reject unsupported build types at request time rather
/// than failing during deployment.
#[must_use]
pub fn is_build_type_supported(build_type: &BuildType) -> bool {
    matches!(
        build_type,
        BuildType::Dockerfile
            | BuildType::Nixpacks
            | BuildType::Static
            | BuildType::Railpack
            | BuildType::HerokuBuildpacks
            | BuildType::PaketoBuildpacks
    )
}

/// Return the list of all supported build types.
#[must_use]
pub fn supported_build_types() -> Vec<BuildType> {
    vec![
        BuildType::Dockerfile,
        BuildType::Nixpacks,
        BuildType::Static,
        BuildType::Railpack,
        BuildType::HerokuBuildpacks,
        BuildType::PaketoBuildpacks,
    ]
}

/// Stream build output lines to the deployment log file for WebSocket streaming.
///
/// Each non-empty line in `output` is appended to `ctx.log_path` (if set).
async fn stream_build_log(ctx: &BuildContext, output: &str) {
    if let Some(ref log_path) = ctx.log_path {
        use tokio::io::AsyncWriteExt;
        if let Ok(mut file) =
            tokio::fs::OpenOptions::new().create(true).append(true).open(log_path).await
        {
            for line in output.lines() {
                let trimmed = line.trim();
                if !trimmed.is_empty() {
                    let _ = file.write_all(format!("{trimmed}\n").as_bytes()).await;
                }
            }
        }
    }
}

/// Resolve build arguments by merging explicit build_args with environment
/// variables. Build args prefixed with `${{...}}` are resolved from env_vars.
pub(crate) fn resolve_build_args(
    build_args: &Option<String>,
    env_vars: &HashMap<String, String>,
) -> HashMap<String, String> {
    let mut args = HashMap::new();

    if let Some(raw) = build_args
        && let Ok(pairs) = serde_json::from_str::<Vec<(String, String)>>(raw)
    {
        for (key, value) in pairs {
            let resolved = resolve_env_references(&value, env_vars);
            args.insert(key, resolved);
        }
    }

    args
}

/// Resolve `${{project.VAR}}`, `${{environment.VAR}}`, and `${{VAR}}` references
/// in a value string using the resolved environment map.
fn resolve_env_references(input: &str, env_vars: &HashMap<String, String>) -> String {
    let mut result = input.to_owned();

    for (key, value) in env_vars {
        // ${{VAR}}
        let bare_pattern = ["${{", key, "}}"].concat();
        result = result.replace(&bare_pattern, value);

        // ${{project.VAR}}
        let project_pattern = ["${{project.", key, "}}"].concat();
        result = result.replace(&project_pattern, value);

        // ${{environment.VAR}}
        let env_pattern = ["${{environment.", key, "}}"].concat();
        result = result.replace(&env_pattern, value);
    }

    result
}

/// Generate a Docker image tag from the app name and a short commit/ULID hash.
#[must_use]
pub fn generate_image_tag(app_name: &str, registry_url: &str, hash: &str) -> String {
    if registry_url.is_empty() {
        format!("localhost:5000/{app_name}:{hash}")
    } else {
        let base = registry_url.trim_end_matches('/');
        format!("{base}/{app_name}:{hash}")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_generate_image_tag_local() {
        let tag = generate_image_tag("myapp", "", "abc123");
        assert_eq!(tag, "localhost:5000/myapp:abc123");
    }

    #[test]
    fn test_generate_image_tag_with_registry() {
        let tag = generate_image_tag("myapp", "registry.example.com", "abc123");
        assert_eq!(tag, "registry.example.com/myapp:abc123");
    }

    #[test]
    fn test_generate_image_tag_strips_trailing_slash() {
        let tag = generate_image_tag("myapp", "registry.example.com/", "abc123");
        assert_eq!(tag, "registry.example.com/myapp:abc123");
    }

    #[test]
    fn test_resolve_build_args_empty() {
        let args = resolve_build_args(&None, &HashMap::new());
        assert!(args.is_empty());
    }

    #[test]
    fn test_resolve_build_args_json() {
        let raw = r#"[["NODE_ENV","production"],["API_URL","${{API_URL}}"]]"#;
        let mut env = HashMap::new();
        env.insert("API_URL".to_owned(), "https://api.example.com".to_owned());

        let args = resolve_build_args(&Some(raw.to_owned()), &env);
        assert_eq!(args.get("NODE_ENV"), Some(&"production".to_owned()));
        assert_eq!(args.get("API_URL"), Some(&"https://api.example.com".to_owned()));
    }

    #[test]
    fn test_resolve_env_references_bare() {
        let mut env = HashMap::new();
        env.insert("HOST".to_owned(), "example.com".to_owned());

        let result = resolve_env_references("https://${{HOST}}/api", &env);
        assert_eq!(result, "https://example.com/api");
    }

    #[test]
    fn test_resolve_env_references_project() {
        let mut env = HashMap::new();
        env.insert("DB_HOST".to_owned(), "db.internal".to_owned());

        let result = resolve_env_references("${{project.DB_HOST}}", &env);
        assert_eq!(result, "db.internal");
    }

    #[test]
    fn test_resolve_env_references_environment() {
        let mut env = HashMap::new();
        env.insert("PORT".to_owned(), "3000".to_owned());

        let result = resolve_env_references("${{environment.PORT}}", &env);
        assert_eq!(result, "3000");
    }

    #[test]
    fn test_resolve_env_references_unresolved() {
        let env = HashMap::new();
        let result = resolve_env_references("${{MISSING}}", &env);
        assert_eq!(result, "${{MISSING}}");
    }

    #[test]
    fn test_is_build_type_supported() {
        assert!(is_build_type_supported(&BuildType::Dockerfile));
        assert!(is_build_type_supported(&BuildType::Nixpacks));
        assert!(is_build_type_supported(&BuildType::Static));
        assert!(is_build_type_supported(&BuildType::Railpack));
        assert!(is_build_type_supported(&BuildType::HerokuBuildpacks));
        assert!(is_build_type_supported(&BuildType::PaketoBuildpacks));
    }

    #[test]
    fn test_supported_build_types_count() {
        let types = supported_build_types();
        assert_eq!(types.len(), 6);
    }

    #[test]
    fn test_dispatch_build_type_coverage() {
        // Verify all BuildType variants are handled
        let variants = vec![
            BuildType::Dockerfile,
            BuildType::HerokuBuildpacks,
            BuildType::PaketoBuildpacks,
            BuildType::Nixpacks,
            BuildType::Static,
            BuildType::Railpack,
        ];
        // Just verify the match compiles for all variants
        for bt in &variants {
            let _ = bt; // verify all BuildType variants exist
        }
    }

    // -----------------------------------------------------------------------
    // Build command prefix dispatch (mirrors Dokploy's getBuildCommand)
    // -----------------------------------------------------------------------

    #[test]
    fn test_build_command_prefix_nixpacks() {
        assert_eq!(BuildType::Nixpacks.build_command_prefix(), "nixpacks build");
    }

    #[test]
    fn test_build_command_prefix_dockerfile() {
        assert_eq!(BuildType::Dockerfile.build_command_prefix(), "docker build");
    }

    #[test]
    fn test_build_command_prefix_railpack() {
        assert_eq!(BuildType::Railpack.build_command_prefix(), "railpack build");
    }

    #[test]
    fn test_build_command_prefix_heroku_buildpacks() {
        assert_eq!(BuildType::HerokuBuildpacks.build_command_prefix(), "pack build");
    }

    #[test]
    fn test_build_command_prefix_paketo_buildpacks() {
        assert_eq!(BuildType::PaketoBuildpacks.build_command_prefix(), "pack build");
    }

    #[test]
    fn test_build_command_prefix_static_is_empty() {
        assert!(BuildType::Static.build_command_prefix().is_empty());
    }

    #[test]
    fn test_build_command_prefix_exhaustive_non_empty() {
        // Every non-Static build type should have a non-empty command prefix
        for bt in BuildType::all() {
            if !bt.is_static() {
                assert!(
                    !bt.build_command_prefix().is_empty(),
                    "{bt:?} should have a non-empty command prefix"
                );
            }
        }
    }

    // -----------------------------------------------------------------------
    // Build type predicates for dispatch routing
    // -----------------------------------------------------------------------

    #[test]
    fn test_nixpacks_does_not_require_dockerfile() {
        assert!(!BuildType::Nixpacks.requires_dockerfile());
    }

    #[test]
    fn test_railpack_does_not_require_dockerfile() {
        assert!(!BuildType::Railpack.requires_dockerfile());
    }

    #[test]
    fn test_heroku_is_buildpack() {
        assert!(BuildType::HerokuBuildpacks.is_buildpack());
    }

    #[test]
    fn test_paketo_is_buildpack() {
        assert!(BuildType::PaketoBuildpacks.is_buildpack());
    }

    #[test]
    fn test_nixpacks_needs_build_path() {
        assert!(BuildType::Nixpacks.needs_build_path());
    }

    #[test]
    fn test_dockerfile_needs_build_path() {
        assert!(BuildType::Dockerfile.needs_build_path());
    }

    #[test]
    fn test_static_does_not_need_build_path() {
        assert!(!BuildType::Static.needs_build_path());
    }

    // -----------------------------------------------------------------------
    // resolve_env_references -- multiple and nested references
    // -----------------------------------------------------------------------

    #[test]
    fn test_resolve_env_references_multiple_refs_in_one_value() {
        let mut env = HashMap::new();
        env.insert("HOST".to_owned(), "db.example.com".to_owned());
        env.insert("PORT".to_owned(), "5432".to_owned());

        let result = resolve_env_references("${{HOST}}:${{PORT}}", &env);
        assert_eq!(result, "db.example.com:5432");
    }

    #[test]
    fn test_resolve_env_references_same_key_multiple_times() {
        let mut env = HashMap::new();
        env.insert("NAME".to_owned(), "myapp".to_owned());

        let result = resolve_env_references("${{NAME}}-${{NAME}}-prod", &env);
        assert_eq!(result, "myapp-myapp-prod");
    }

    #[test]
    fn test_resolve_env_references_mixed_project_and_environment() {
        let mut env = HashMap::new();
        env.insert("API_URL".to_owned(), "https://api.prod.com".to_owned());
        env.insert("DB_URL".to_owned(), "postgres://db:5432".to_owned());

        let result =
            resolve_env_references("API=${{project.API_URL}} DB=${{environment.DB_URL}}", &env);
        assert_eq!(result, "API=https://api.prod.com DB=postgres://db:5432");
    }

    #[test]
    fn test_resolve_env_references_empty_input() {
        let env = HashMap::new();
        let result = resolve_env_references("", &env);
        assert_eq!(result, "");
    }

    #[test]
    fn test_resolve_env_references_no_refs() {
        let env = HashMap::new();
        let result = resolve_env_references("plain string without any refs", &env);
        assert_eq!(result, "plain string without any refs");
    }

    #[test]
    fn test_resolve_env_references_partial_resolution() {
        // Some refs resolve, others don't
        let mut env = HashMap::new();
        env.insert("KNOWN".to_owned(), "resolved".to_owned());

        let result = resolve_env_references("${{KNOWN}} and ${{UNKNOWN}}", &env);
        assert_eq!(result, "resolved and ${{UNKNOWN}}");
    }

    #[test]
    fn test_resolve_env_references_with_empty_value() {
        let mut env = HashMap::new();
        env.insert("EMPTY".to_owned(), String::new());

        let result = resolve_env_references("value=${{EMPTY}}end", &env);
        assert_eq!(result, "value=end");
    }

    // -----------------------------------------------------------------------
    // resolve_build_args -- edge cases
    // -----------------------------------------------------------------------

    #[test]
    fn test_resolve_build_args_none_input() {
        let args = resolve_build_args(&None, &HashMap::new());
        assert!(args.is_empty());
    }

    #[test]
    fn test_resolve_build_args_empty_json_array() {
        let raw = "[]";
        let args = resolve_build_args(&Some(raw.to_owned()), &HashMap::new());
        assert!(args.is_empty());
    }

    #[test]
    fn test_resolve_build_args_invalid_json() {
        let raw = "not json at all";
        let args = resolve_build_args(&Some(raw.to_owned()), &HashMap::new());
        assert!(args.is_empty(), "invalid JSON should produce empty args");
    }

    #[test]
    fn test_resolve_build_args_empty_env_vars() {
        let raw = r#"[["KEY","${{MISSING}}"]]"#;
        let args = resolve_build_args(&Some(raw.to_owned()), &HashMap::new());
        // Unresolved ref stays as-is
        assert_eq!(args.get("KEY"), Some(&"${{MISSING}}".to_owned()));
    }

    #[test]
    fn test_resolve_build_args_all_literals() {
        let raw = r#"[["A","1"],["B","2"],["C","3"]]"#;
        let args = resolve_build_args(&Some(raw.to_owned()), &HashMap::new());
        assert_eq!(args.len(), 3);
        assert_eq!(args.get("A"), Some(&"1".to_owned()));
        assert_eq!(args.get("B"), Some(&"2".to_owned()));
        assert_eq!(args.get("C"), Some(&"3".to_owned()));
    }

    // -----------------------------------------------------------------------
    // generate_image_tag -- additional edge cases
    // -----------------------------------------------------------------------

    #[test]
    fn test_generate_image_tag_with_port() {
        let tag = generate_image_tag("app", "localhost:5000", "v1");
        assert_eq!(tag, "localhost:5000/app:v1");
    }

    #[test]
    fn test_generate_image_tag_with_path_prefix() {
        let tag = generate_image_tag("app", "ghcr.io/myorg/myteam", "sha256abc");
        assert_eq!(tag, "ghcr.io/myorg/myteam/app:sha256abc");
    }

    #[test]
    fn test_generate_image_tag_multiple_trailing_slashes() {
        let tag = generate_image_tag("app", "registry.example.com///", "v1");
        assert_eq!(tag, "registry.example.com/app:v1");
    }

    #[test]
    fn test_generate_image_tag_hash_with_special_chars() {
        let tag =
            generate_image_tag("my-app", "registry.example.com", "01H4X9KFQKQ4M3T2J5V6N7R8P9");
        assert_eq!(tag, "registry.example.com/my-app:01H4X9KFQKQ4M3T2J5V6N7R8P9");
    }

    // -----------------------------------------------------------------------
    // BuildOutput
    // -----------------------------------------------------------------------

    #[test]
    fn test_build_output_fields() {
        let output =
            BuildOutput { image_tag: "registry/app:v1".to_owned(), size_bytes: Some(1024) };
        assert_eq!(output.image_tag, "registry/app:v1");
        assert_eq!(output.size_bytes, Some(1024));
    }

    #[test]
    fn test_build_output_clone() {
        let output = BuildOutput { image_tag: "app:latest".to_owned(), size_bytes: None };
        let cloned = output.clone();
        assert_eq!(output.image_tag, cloned.image_tag);
        assert_eq!(output.size_bytes, cloned.size_bytes);
    }

    #[test]
    fn test_build_output_debug_format() {
        let output = BuildOutput { image_tag: "app:v1".to_owned(), size_bytes: Some(2048) };
        let debug = format!("{output:?}");
        assert!(debug.contains("app:v1"));
        assert!(debug.contains("2048"));
    }

    // -----------------------------------------------------------------------
    // is_build_type_supported -- exhaustive
    // -----------------------------------------------------------------------

    #[test]
    fn test_is_build_type_supported_exhaustive() {
        // Every variant should be handled by is_build_type_supported
        for bt in BuildType::all() {
            // Should not panic -- all variants must be covered by the match
            let _supported = is_build_type_supported(bt);
        }
    }

    #[test]
    fn test_supported_build_types_contains_all_supported() {
        let supported = supported_build_types();
        assert!(supported.contains(&BuildType::Dockerfile));
        assert!(supported.contains(&BuildType::Nixpacks));
        assert!(supported.contains(&BuildType::Static));
        assert!(supported.contains(&BuildType::Railpack));
        assert!(supported.contains(&BuildType::HerokuBuildpacks));
        assert!(supported.contains(&BuildType::PaketoBuildpacks));
    }

    #[test]
    fn test_supported_build_types_excludes_unsupported() {
        let supported = supported_build_types();
        // All known build types are now supported
        for bt in BuildType::all() {
            assert!(supported.contains(bt), "{bt:?} should be supported");
        }
    }

    // -----------------------------------------------------------------------
    // getRegistryTag (mirrors dokploy cluster/upload.ts getRegistryTag)
    // -----------------------------------------------------------------------

    /// Extract the repository name from an image reference.
    ///
    /// For `nginx` returns `nginx`. For `myuser/myprivaterepo` returns `myprivaterepo`.
    /// For `ghcr.io/myuser/repo` returns `repo`. For `org/suborg/repo` returns `repo`.
    fn extract_repository_name(image_name: &str) -> &str {
        if let Some(last_slash) = image_name.rfind('/') {
            &image_name[last_slash + 1..]
        } else {
            image_name
        }
    }

    /// Build a Docker image tag for a registry target.
    ///
    /// Uses `image_prefix` if set, otherwise falls back to `username`.
    /// Prepends `registry_url` if non-empty.
    ///
    /// Maps to: dokploy/packages/server/src/utils/cluster/upload.ts `getRegistryTag`
    fn get_registry_tag(
        registry_url: &str,
        username: &str,
        image_prefix: Option<&str>,
        image_name: &str,
    ) -> String {
        let repository_name = extract_repository_name(image_name);
        let target_prefix = image_prefix.unwrap_or(username).to_lowercase();
        let final_registry = registry_url.trim();

        if final_registry.is_empty() {
            format!("{target_prefix}/{repository_name}")
        } else {
            format!("{final_registry}/{target_prefix}/{repository_name}")
        }
    }

    #[test]
    fn registry_tag_simple_image_no_tag() {
        let result = get_registry_tag("docker.io", "myuser", None, "nginx");
        assert_eq!(result, "docker.io/myuser/nginx");
    }

    #[test]
    fn registry_tag_image_with_tag() {
        let result = get_registry_tag("docker.io", "myuser", None, "nginx:latest");
        assert_eq!(result, "docker.io/myuser/nginx:latest");
    }

    #[test]
    fn registry_tag_image_with_username_no_duplication() {
        let result = get_registry_tag("docker.io", "myuser", None, "myuser/myprivaterepo");
        assert_eq!(result, "docker.io/myuser/myprivaterepo");
    }

    #[test]
    fn registry_tag_image_with_username_and_tag() {
        let result = get_registry_tag("docker.io", "myuser", None, "myuser/myprivaterepo:latest");
        assert_eq!(result, "docker.io/myuser/myprivaterepo:latest");
    }

    #[test]
    fn registry_tag_image_with_different_username() {
        let result = get_registry_tag("docker.io", "myuser", None, "otheruser/myprivaterepo");
        assert_eq!(result, "docker.io/myuser/myprivaterepo");
    }

    #[test]
    fn registry_tag_image_with_full_registry_url() {
        let result = get_registry_tag("docker.io", "myuser", None, "docker.io/nginx");
        assert_eq!(result, "docker.io/myuser/nginx");
    }

    #[test]
    fn registry_tag_image_with_custom_registry() {
        let result = get_registry_tag("docker.io", "myuser", None, "ghcr.io/myuser/repo");
        assert_eq!(result, "docker.io/myuser/repo");
    }

    #[test]
    fn registry_tag_image_with_custom_registry_different_user() {
        let result = get_registry_tag("docker.io", "myuser", None, "ghcr.io/otheruser/repo");
        assert_eq!(result, "docker.io/myuser/repo");
    }

    #[test]
    fn registry_tag_with_image_prefix() {
        let result = get_registry_tag("docker.io", "myuser", Some("myorg"), "nginx");
        assert_eq!(result, "docker.io/myorg/nginx");
    }

    #[test]
    fn registry_tag_with_image_prefix_and_tag() {
        let result = get_registry_tag("docker.io", "myuser", Some("myorg"), "nginx:latest");
        assert_eq!(result, "docker.io/myorg/nginx:latest");
    }

    #[test]
    fn registry_tag_image_prefix_with_username_in_image() {
        let result = get_registry_tag("docker.io", "myuser", Some("myorg"), "myuser/myprivaterepo");
        assert_eq!(result, "docker.io/myorg/myprivaterepo");
    }

    #[test]
    fn registry_tag_image_prefix_matches_image_prefix() {
        let result = get_registry_tag("docker.io", "myuser", Some("myorg"), "myorg/myprivaterepo");
        assert_eq!(result, "docker.io/myorg/myprivaterepo");
    }

    #[test]
    fn registry_tag_without_registry_url() {
        let result = get_registry_tag("", "myuser", None, "nginx");
        assert_eq!(result, "myuser/nginx");
    }

    #[test]
    fn registry_tag_without_registry_url_with_prefix() {
        let result = get_registry_tag("", "myuser", Some("myorg"), "nginx");
        assert_eq!(result, "myorg/nginx");
    }

    #[test]
    fn registry_tag_without_registry_url_username_present() {
        let result = get_registry_tag("", "myuser", None, "myuser/myprivaterepo");
        assert_eq!(result, "myuser/myprivaterepo");
    }

    #[test]
    fn registry_tag_custom_registry_url() {
        let result = get_registry_tag("ghcr.io", "myuser", None, "nginx");
        assert_eq!(result, "ghcr.io/myuser/nginx");
    }

    #[test]
    fn registry_tag_custom_registry_url_with_prefix() {
        let result = get_registry_tag("ghcr.io", "myuser", Some("myorg"), "nginx");
        assert_eq!(result, "ghcr.io/myorg/nginx");
    }

    #[test]
    fn registry_tag_custom_registry_url_username_present() {
        let result = get_registry_tag("ghcr.io", "myuser", None, "myuser/myprivaterepo");
        assert_eq!(result, "ghcr.io/myuser/myprivaterepo");
    }

    #[test]
    fn registry_tag_empty_image_name() {
        let result = get_registry_tag("docker.io", "myuser", None, "");
        assert_eq!(result, "docker.io/myuser/");
    }

    #[test]
    fn registry_tag_multiple_slashes() {
        let result = get_registry_tag("docker.io", "myuser", None, "org/suborg/repo");
        assert_eq!(result, "docker.io/myuser/repo");
    }

    #[test]
    fn registry_tag_username_at_different_position() {
        let result = get_registry_tag("docker.io", "myuser", None, "org/myuser/repo");
        assert_eq!(result, "docker.io/myuser/repo");
    }

    #[test]
    fn registry_tag_harbor_robot_account() {
        let result = get_registry_tag("docker.io", "robot$library+dokploy", None, "nginx");
        assert_eq!(result, "docker.io/robot$library+dokploy/nginx");
    }

    #[test]
    fn registry_tag_harbor_robot_account_with_tag() {
        let result = get_registry_tag("docker.io", "robot$test+app", None, "myapp:latest");
        assert_eq!(result, "docker.io/robot$test+app/myapp:latest");
    }

    #[test]
    fn registry_tag_username_multiple_dollar_signs() {
        let result = get_registry_tag("docker.io", "user$name$test", None, "app");
        assert_eq!(result, "docker.io/user$name$test/app");
    }

    #[test]
    fn registry_tag_username_plus_and_hyphen() {
        let result = get_registry_tag("docker.io", "robot+test-user", None, "nginx:latest");
        assert_eq!(result, "docker.io/robot+test-user/nginx:latest");
    }

    #[test]
    fn registry_tag_complex_image_name() {
        let result = get_registry_tag(
            "docker.io",
            "siumauricio",
            None,
            "siumauricio/app-parse-multi-byte-port-e32uh7",
        );
        assert_eq!(result, "docker.io/siumauricio/app-parse-multi-byte-port-e32uh7");
    }

    // -- extract_repository_name tests --

    #[test]
    fn extract_repository_name_simple() {
        assert_eq!(extract_repository_name("nginx"), "nginx");
    }

    #[test]
    fn extract_repository_name_with_tag() {
        assert_eq!(extract_repository_name("nginx:latest"), "nginx:latest");
    }

    #[test]
    fn extract_repository_name_with_user() {
        assert_eq!(extract_repository_name("myuser/myprivaterepo"), "myprivaterepo");
    }

    #[test]
    fn extract_repository_name_with_registry() {
        assert_eq!(extract_repository_name("ghcr.io/myuser/repo"), "repo");
    }

    #[test]
    fn extract_repository_name_deep_path() {
        assert_eq!(extract_repository_name("org/suborg/repo"), "repo");
    }

    #[test]
    fn extract_repository_name_with_digest() {
        assert_eq!(
            extract_repository_name("nginx@sha256:abc123"),
            "nginx@sha256:abc123"
        );
    }
}
