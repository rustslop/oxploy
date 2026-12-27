use oxploy_infra::db::entities::application::Model;
use oxploy_infra::db::entities::enums::SourceType;
use oxploy_infra::git::contain::inside_repo;

use crate::error::ApiError;

fn inside(base: &str, field: &str, raw: Option<&str>) -> Result<String, ApiError> {
    let Some(raw) = raw else {
        return Ok(base.to_owned());
    };
    inside_repo(base, raw).map_err(|_| {
        super::field_validation_error(field, "the path must stay inside the repository".to_owned())
    })
}

pub fn check_build_path(field: &str, path: Option<&str>) -> Result<(), ApiError> {
    inside("", field, path).map(|_| ())
}

pub fn check_build_paths(
    build_path: Option<&str>,
    docker_context_path: Option<&str>,
    dockerfile: Option<&str>,
    publish_directory: Option<&str>,
) -> Result<(), ApiError> {
    let base = inside("", "build_path", build_path).unwrap_or_default();
    let context = inside(&base, "docker_context_path", docker_context_path)?;
    inside(&context, "dockerfile", dockerfile)?;
    inside("", "publish_directory", publish_directory)?;
    Ok(())
}

pub fn build_path_of(app: &Model) -> Option<&str> {
    match app.source_type {
        SourceType::Gitlab => app.gitlab_build_path.as_deref(),
        SourceType::Gitea => app.gitea_build_path.as_deref(),
        SourceType::Bitbucket => app.bitbucket_build_path.as_deref(),
        SourceType::Azure => app.azure_build_path.as_deref(),
        SourceType::Git => app.custom_git_build_path.as_deref(),
        SourceType::Drop => app.drop_build_path.as_deref(),
        _ => app.build_path.as_deref(),
    }
    .filter(|path| !path.is_empty())
    .or(app.build_path.as_deref())
}

#[cfg(test)]
mod tests {
    use super::check_build_paths;

    #[test]
    fn paths_that_leave_the_repository_are_refused() {
        assert!(
            check_build_paths(Some("/apps/web"), Some("../.."), Some("Dockerfile"), None).is_ok()
        );
        assert!(check_build_paths(Some("app"), Some("../.."), None, None).is_err());
        assert!(check_build_paths(None, None, Some("../Dockerfile"), None).is_err());
        assert!(check_build_paths(None, None, None, Some("dist/../..")).is_err());
    }
}
