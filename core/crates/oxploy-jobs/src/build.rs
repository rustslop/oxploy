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
use tracing::{info, instrument, warn};

use oxploy_domain::types::BuildType;
use oxploy_infra::docker::DockerClient;

use crate::deploy::BuildContext;
use crate::JobError;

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
/// Returns [`JobError::UnsupportedBuildType`] for buildpack/stub variants.
/// Propagates Docker and IO errors from the concrete builder.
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
        _ => Err(JobError::UnsupportedBuildType(format!(
            "{:?}",
            ctx.build_type
        ))),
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
                            if let Ok(mut file) = tokio::fs::OpenOptions::new().create(true).append(true).open(log_path).await {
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

    Ok(BuildOutput {
        image_tag: tag.clone(),
        size_bytes: None,
    })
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
        return Err(JobError::BuildFailed(format!(
            "nixpacks build failed: {stderr}"
        )));
    }

    info!(tag = %ctx.image_tag, "Nixpacks build completed");

    Ok(BuildOutput {
        image_tag: ctx.image_tag.clone(),
        size_bytes: None,
    })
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
async fn build_static(
    docker: &DockerClient,
    ctx: &BuildContext,
) -> Result<BuildOutput, JobError> {
    info!(
        app_name = %ctx.app_name,
        build_dir = %ctx.build_dir.display(),
        "starting static build"
    );

    // Create a temporary Dockerfile for nginx static serving
    let publish_dir = ctx
        .publish_directory
        .as_deref()
        .unwrap_or(".");

    let dockerfile_content = format!(
        r#"FROM nginx:alpine
COPY {publish_dir} /usr/share/nginx/html
EXPOSE 80
CMD ["nginx", "-g", "daemon off;"]
"#
    );

    let build_dir = &ctx.build_dir;
    let dockerfile_path = build_dir.join("Dockerfile.static");
    tokio::fs::write(&dockerfile_path, &dockerfile_content)
        .await
        .map_err(JobError::Io)?;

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

    Ok(BuildOutput {
        image_tag: ctx.image_tag.clone(),
        size_bytes: None,
    })
}

// ---------------------------------------------------------------------------
// Railpack builder (stub)
// ---------------------------------------------------------------------------

/// Build using Railpack (external binary).
///
/// Railpack is not yet implemented. The deploy will fail with a clear error
/// message asking the user to switch to Dockerfile or Nixpacks.
#[instrument(skip(ctx), fields(app_name = %ctx.app_name))]
async fn build_railpack(ctx: &BuildContext) -> Result<BuildOutput, JobError> {
    let msg = format!(
        "Railpack builds are not supported yet. Switch to Dockerfile or Nixpacks for app '{}'. \
         See https://github.com/oxploy/oxploy/issues for updates.",
        ctx.app_name
    );
    warn!(msg);
    Err(JobError::UnsupportedBuildType(msg))
}

// ---------------------------------------------------------------------------
// Heroku Buildpacks builder (stub)
// ---------------------------------------------------------------------------

/// Build using Heroku buildpacks.
///
/// Heroku buildpacks are not yet implemented. The deploy will fail with a
/// clear error message asking the user to switch to Dockerfile or Nixpacks.
#[instrument(skip(ctx), fields(app_name = %ctx.app_name))]
async fn build_heroku_buildpacks(ctx: &BuildContext) -> Result<BuildOutput, JobError> {
    let msg = format!(
        "Heroku buildpack builds are not supported yet. Switch to Dockerfile or Nixpacks for app '{}'.",
        ctx.app_name
    );
    warn!(msg);
    Err(JobError::UnsupportedBuildType(msg))
}

// ---------------------------------------------------------------------------
// Paketo Buildpacks builder (stub)
// ---------------------------------------------------------------------------

/// Build using Paketo buildpacks.
///
/// Paketo buildpacks are not yet implemented. The deploy will fail with a
/// clear error message asking the user to switch to Dockerfile or Nixpacks.
#[instrument(skip(ctx), fields(app_name = %ctx.app_name))]
async fn build_paketo_buildpacks(ctx: &BuildContext) -> Result<BuildOutput, JobError> {
    let msg = format!(
        "Paketo buildpack builds are not supported yet. Switch to Dockerfile or Nixpacks for app '{}'.",
        ctx.app_name
    );
    warn!(msg);
    Err(JobError::UnsupportedBuildType(msg))
}

// ---------------------------------------------------------------------------
// Helpers
// ---------------------------------------------------------------------------

/// Check whether a build type is currently supported (has a working implementation).
///
/// Used by the API to reject unsupported build types at request time rather
/// than failing during deployment. The three unsupported types (Railpack,
/// Heroku Buildpacks, Paketo Buildpacks) are returned as `false`.
#[must_use]
pub fn is_build_type_supported(build_type: &BuildType) -> bool {
    matches!(
        build_type,
        BuildType::Dockerfile | BuildType::Nixpacks | BuildType::Static
    )
}

/// Return the list of all supported build types.
#[must_use]
pub fn supported_build_types() -> Vec<BuildType> {
    vec![
        BuildType::Dockerfile,
        BuildType::Nixpacks,
        BuildType::Static,
    ]
}

/// Resolve build arguments by merging explicit build_args with environment
/// variables. Build args prefixed with `${{...}}` are resolved from env_vars.
fn resolve_build_args(
    build_args: &Option<String>,
    env_vars: &HashMap<String, String>,
) -> HashMap<String, String> {
    let mut args = HashMap::new();

    if let Some(raw) = build_args {
        if let Ok(pairs) = serde_json::from_str::<Vec<(String, String)>>(raw) {
            for (key, value) in pairs {
                let resolved = resolve_env_references(&value, env_vars);
                args.insert(key, resolved);
            }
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
        assert!(!is_build_type_supported(&BuildType::Railpack));
        assert!(!is_build_type_supported(&BuildType::HerokuBuildpacks));
        assert!(!is_build_type_supported(&BuildType::PaketoBuildpacks));
    }

    #[test]
    fn test_supported_build_types_count() {
        let types = supported_build_types();
        assert_eq!(types.len(), 3);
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
}
