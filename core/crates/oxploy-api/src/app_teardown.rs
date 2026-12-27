use oxploy_infra::docker::DockerClient;
use oxploy_infra::error::InfraError;

use crate::error::ApiError;
use crate::routers::application::list_standalone_app_containers;

pub async fn remove_standalone(docker: &DockerClient, app_name: &str) -> Result<(), ApiError> {
    let ids = list_standalone_app_containers(docker, app_name)
        .await
        .map_err(|e| ApiError::Upstream(format!("failed to list standalone containers: {e}")))?;
    let mut left = Vec::new();
    for id in ids {
        match docker.remove_container(&id, true).await {
            Ok(())
            | Err(InfraError::Docker(bollard::errors::Error::DockerResponseServerError {
                status_code: 404,
                ..
            })) => {}
            Err(e) => {
                tracing::warn!(container = %id, error = %e, "failed to remove standalone container");
                left.push(format!("{id}: {e}"));
            }
        }
    }
    if left.is_empty() {
        Ok(())
    } else {
        Err(ApiError::Upstream(format!(
            "failed to remove standalone containers: {}",
            left.join("; ")
        )))
    }
}

#[cfg(test)]
mod tests {
    use axum::http::{Method, StatusCode};
    use axum::response::IntoResponse;

    use super::*;

    async fn daemon(removal: StatusCode) -> DockerClient {
        let answer = move |method: Method, uri: axum::http::Uri| async move {
            if method == Method::DELETE {
                return (removal, axum::Json(serde_json::json!({"message": "busy"})))
                    .into_response();
            }
            assert!(uri.path().ends_with("/containers/json"), "{uri}");
            axum::Json(serde_json::json!([{
                "Id": "stuck",
                "Labels": {"com.oxploy.app-name": "web", "com.oxploy.runtime": "standalone"},
            }]))
            .into_response()
        };
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let router = axum::Router::new().fallback(answer);
        tokio::spawn(async move { axum::serve(listener, router).await.unwrap() });
        DockerClient::connect_http(&addr.to_string()).unwrap()
    }

    #[tokio::test]
    async fn a_container_that_cannot_be_removed_fails_the_teardown() {
        let docker = daemon(StatusCode::INTERNAL_SERVER_ERROR).await;
        let error = remove_standalone(&docker, "web").await.unwrap_err();
        assert!(format!("{error:?}").contains("stuck"), "{error:?}");
    }

    #[tokio::test]
    async fn a_container_that_is_gone_is_torn_down() {
        let docker = daemon(StatusCode::NOT_FOUND).await;
        remove_standalone(&docker, "web").await.unwrap();
    }
}
