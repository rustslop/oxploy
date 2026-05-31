//! Docker Swarm task operations.
//!
//! Provides task listing, inspection, and log streaming for Docker Swarm tasks.
//! A Swarm task is the atomic scheduling unit: each replica of a service runs
//! as one task, assigned to a specific node.
//!
//! Maps to:
//! - `dokploy/packages/server/src/utils/docker/utils.ts` — `checkSwarmServiceRunning`,
//!   `getSwarmServiceContainerId` (which call `docker.listTasks`)
//! - `dokploy/packages/server/src/services/docker.ts` — `getApplicationInfo`,
//!   `getServiceContainersByAppName`, `getStackContainersByAppName`
//! - `dokploy/apps/dokploy/server/api/routers/swarm.ts` — `getNodes`, `getAppInfos`

#![allow(
    clippy::missing_errors_doc,
    clippy::redundant_closure,
    clippy::result_large_err,
    clippy::needless_pass_by_value
)]

use bollard::container::LogOutput;
use futures_core::Stream;
use tracing::instrument;

use crate::error::InfraError;
use crate::docker::DockerClient;

impl DockerClient {
    // ---------------------------------------------------------------------------
    // Swarm task operations
    // ---------------------------------------------------------------------------

    /// List Docker Swarm tasks, optionally filtered by service name, node ID,
    /// desired state, label selectors, or any other Docker filter.
    ///
    /// Supported filter keys: `"service"`, `"node"`, `"desired-state"`,
    /// `"id"`, `"label"`, `"name"`.
    ///
    /// Maps to: `dokploy/packages/server/src/utils/docker/utils.ts` —
    /// `docker.listTasks({ filters: ... })` calls.
    #[instrument(skip(self))]
    pub async fn list_tasks(
        &self,
        filters: Option<std::collections::HashMap<String, Vec<String>>>,
    ) -> Result<Vec<bollard::models::Task>, InfraError> {
        let options = filters.map(|f| {
            bollard::query_parameters::ListTasksOptionsBuilder::default()
                .filters(&f)
                .build()
        });
        self.raw().list_tasks(options).await.map_err(InfraError::Docker)
    }

    /// Inspect a Docker Swarm task by ID.
    ///
    /// Returns the full task object including status, spec, assigned node,
    /// container status, and slot number.
    #[instrument(skip(self))]
    pub async fn inspect_task(
        &self,
        task_id: &str,
    ) -> Result<bollard::models::Task, InfraError> {
        self.raw().inspect_task(task_id).await.map_err(InfraError::Docker)
    }

    /// Get task logs as a stream of log lines.
    ///
    /// `since` is an optional UNIX timestamp; only log lines after this time
    /// are returned. `tail` limits the number of log lines retrieved.
    #[instrument(skip(self))]
    pub fn task_logs(
        &self,
        task_id: &str,
        tail: u64,
        since: Option<i64>,
    ) -> impl Stream<Item = Result<LogOutput, bollard::errors::Error>> {
        let mut builder = bollard::query_parameters::LogsOptionsBuilder::default()
            .stdout(true)
            .stderr(true)
            .tail(&tail.to_string())
            .follow(true);
        if let Some(ts) = since
            && let Ok(ts_i32) = ts.try_into()
        {
            builder = builder.since(ts_i32);
        }
        self.raw().task_logs(task_id, Some(builder.build()))
    }

    /// List tasks for a specific Swarm service, optionally filtering by desired
    /// state (e.g. `"running"`).
    ///
    /// Convenience wrapper around [`Self::list_tasks`] with a `"service"` filter.
    #[instrument(skip(self))]
    pub async fn list_service_tasks(
        &self,
        service_name: &str,
        desired_state: Option<&str>,
    ) -> Result<Vec<bollard::models::Task>, InfraError> {
        let mut filters = std::collections::HashMap::new();
        filters.insert("service".to_string(), vec![service_name.to_string()]);
        if let Some(state) = desired_state {
            filters.insert("desired-state".to_string(), vec![state.to_string()]);
        }
        self.list_tasks(Some(filters)).await
    }

    /// Check whether a Swarm service has at least one running task.
    ///
    /// Returns `(is_healthy, message)` where `is_healthy` is true when at
    /// least one task is in the `"running"` state.
    ///
    /// Maps to: `dokploy/packages/server/src/utils/docker/utils.ts` —
    /// `checkSwarmServiceRunning`
    #[instrument(skip(self))]
    pub async fn is_service_healthy(
        &self,
        service_name: &str,
    ) -> Result<(bool, Option<String>), InfraError> {
        // First, verify the service exists and has replicas configured
        let service = self.inspect_service(service_name).await?;
        let spec = service.spec.as_ref();
        let mode = spec.and_then(|s| s.mode.as_ref());
        let replicas = mode.and_then(|m| m.replicated.as_ref()).and_then(|r| r.replicas);

        if replicas == Some(0) {
            return Ok((false, Some("Service has 0 replicas configured".to_string())));
        }

        // Check that at least one task is actually running
        let tasks = self.list_service_tasks(service_name, None).await?;
        let running = tasks.iter().find(|t| {
            t.status
                .as_ref()
                .and_then(|s| s.state)
                .is_some_and(|s| s == bollard::models::TaskState::RUNNING)
        });

        if running.is_some() {
            return Ok((true, None));
        }

        // Not healthy — report the current state
        let latest = tasks.first();
        let state_str = latest
            .and_then(|t| t.status.as_ref())
            .and_then(|s| s.state)
            .map(|s| s.to_string())
            .unwrap_or_else(|| "unknown".to_string());

        Ok((false, Some(format!("No running tasks (current state: {state_str})"))))
    }

    /// Get the container ID of the first running task for a Swarm service.
    ///
    /// Returns `None` if no running task is found.
    ///
    /// Maps to: `dokploy/packages/server/src/utils/docker/utils.ts` —
    /// `getSwarmServiceContainerId`
    #[instrument(skip(self))]
    pub async fn get_service_container_id(
        &self,
        service_name: &str,
    ) -> Result<Option<String>, InfraError> {
        let tasks = self.list_service_tasks(service_name, None).await?;
        let container_id = tasks.iter().find_map(|t| {
            let is_running = t
                .status
                .as_ref()
                .and_then(|s| s.state)
                .is_some_and(|s| s == bollard::models::TaskState::RUNNING);

            if is_running {
                t.status
                    .as_ref()
                    .and_then(|s| s.container_status.as_ref())
                    .and_then(|cs| cs.container_id.clone())
            } else {
                None
            }
        });
        Ok(container_id)
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used)]
mod tests {
    use bollard::models::{
        ContainerStatus, Task, TaskState, TaskStatus,
    };

    // ---- TaskState display tests ----

    #[test]
    fn task_state_enum_variants() {
        let states = [
            (TaskState::NEW, "new"),
            (TaskState::PENDING, "pending"),
            (TaskState::ASSIGNED, "assigned"),
            (TaskState::ACCEPTED, "accepted"),
            (TaskState::PREPARING, "preparing"),
            (TaskState::STARTING, "starting"),
            (TaskState::RUNNING, "running"),
            (TaskState::COMPLETE, "complete"),
            (TaskState::SHUTDOWN, "shutdown"),
            (TaskState::FAILED, "failed"),
            (TaskState::REJECTED, "rejected"),
            (TaskState::REMOVE, "remove"),
            (TaskState::ORPHANED, "orphaned"),
        ];
        for (variant, expected) in states {
            assert_eq!(variant.to_string(), expected);
        }
    }

    // ---- TaskStatus construction tests ----

    #[test]
    fn task_status_construction() {
        let status = TaskStatus {
            timestamp: None,
            state: Some(TaskState::RUNNING),
            message: Some("started".to_string()),
            err: None,
            container_status: Some(ContainerStatus {
                container_id: Some("abc123".to_string()),
                pid: Some(42),
                exit_code: Some(0),
            }),
            port_status: None,
        };
        assert_eq!(status.state, Some(TaskState::RUNNING));
        assert!(status.container_status.is_some());
        let cs = status.container_status.as_ref().unwrap();
        assert_eq!(cs.container_id.as_deref(), Some("abc123"));
        assert_eq!(cs.pid, Some(42));
        assert_eq!(cs.exit_code, Some(0));
    }

    #[test]
    fn task_status_default() {
        let ts = TaskStatus::default();
        assert!(ts.timestamp.is_none());
        assert!(ts.state.is_none());
        assert!(ts.message.is_none());
        assert!(ts.err.is_none());
        assert!(ts.container_status.is_none());
        assert!(ts.port_status.is_none());
    }

    // ---- Task construction tests ----

    #[test]
    fn task_construction_with_all_fields() {
        let task = Task {
            id: Some("task-001".to_string()),
            version: Some(bollard::models::ObjectVersion { index: Some(1) }),
            created_at: None,
            updated_at: None,
            name: Some("web-app.1".to_string()),
            labels: Some({
                let mut m = std::collections::HashMap::new();
                m.insert("com.docker.swarm.service.name".to_string(), "web-app".to_string());
                m
            }),
            spec: None,
            service_id: Some("svc-abc".to_string()),
            slot: Some(1),
            node_id: Some("node-xyz".to_string()),
            assigned_generic_resources: None,
            status: Some(TaskStatus {
                timestamp: None,
                state: Some(TaskState::RUNNING),
                message: Some("started".to_string()),
                err: None,
                container_status: Some(ContainerStatus {
                    container_id: Some("container-123".to_string()),
                    pid: Some(100),
                    exit_code: Some(0),
                }),
                port_status: None,
            }),
            desired_state: Some(TaskState::RUNNING),
            job_iteration: None,
        };
        assert_eq!(task.id.as_deref(), Some("task-001"));
        assert_eq!(task.service_id.as_deref(), Some("svc-abc"));
        assert_eq!(task.node_id.as_deref(), Some("node-xyz"));
        assert_eq!(task.slot, Some(1));
        assert_eq!(task.desired_state, Some(TaskState::RUNNING));
        let status = task.status.as_ref().unwrap();
        assert_eq!(status.state, Some(TaskState::RUNNING));
    }

    #[test]
    fn task_with_failed_state() {
        let task = Task {
            id: Some("task-failed".to_string()),
            version: None,
            created_at: None,
            updated_at: None,
            name: None,
            labels: None,
            spec: None,
            service_id: Some("svc-abc".to_string()),
            slot: None,
            node_id: Some("node-1".to_string()),
            assigned_generic_resources: None,
            status: Some(TaskStatus {
                timestamp: None,
                state: Some(TaskState::FAILED),
                message: Some("task failed".to_string()),
                err: Some("exit code 1".to_string()),
                container_status: Some(ContainerStatus {
                    container_id: Some("dead-container".to_string()),
                    pid: Some(0),
                    exit_code: Some(1),
                }),
                port_status: None,
            }),
            desired_state: Some(TaskState::SHUTDOWN),
            job_iteration: None,
        };
        assert_eq!(
            task.status.as_ref().and_then(|s| s.state),
            Some(TaskState::FAILED)
        );
        assert_eq!(task.status.as_ref().and_then(|s| s.err.as_deref()), Some("exit code 1"));
        assert_eq!(task.desired_state, Some(TaskState::SHUTDOWN));
    }

    #[test]
    fn task_with_shutdown_state() {
        let task = Task {
            id: Some("task-shutdown".to_string()),
            version: None,
            created_at: None,
            updated_at: None,
            name: None,
            labels: None,
            spec: None,
            service_id: None,
            slot: None,
            node_id: None,
            assigned_generic_resources: None,
            status: Some(TaskStatus {
                timestamp: None,
                state: Some(TaskState::SHUTDOWN),
                message: None,
                err: None,
                container_status: None,
                port_status: None,
            }),
            desired_state: Some(TaskState::SHUTDOWN),
            job_iteration: None,
        };
        assert_eq!(
            task.status.as_ref().and_then(|s| s.state),
            Some(TaskState::SHUTDOWN)
        );
    }

    #[test]
    fn task_with_preparing_state() {
        let task = Task {
            id: Some("task-preparing".to_string()),
            version: None,
            created_at: None,
            updated_at: None,
            name: None,
            labels: None,
            spec: None,
            service_id: Some("svc-prep".to_string()),
            slot: Some(2),
            node_id: Some("node-2".to_string()),
            assigned_generic_resources: None,
            status: Some(TaskStatus {
                timestamp: None,
                state: Some(TaskState::PREPARING),
                message: Some("preparing container".to_string()),
                err: None,
                container_status: None,
                port_status: None,
            }),
            desired_state: Some(TaskState::RUNNING),
            job_iteration: None,
        };
        assert_eq!(
            task.status.as_ref().and_then(|s| s.state),
            Some(TaskState::PREPARING)
        );
        assert_eq!(task.desired_state, Some(TaskState::RUNNING));
    }

    #[test]
    fn task_with_starting_state() {
        let task = Task {
            id: Some("task-starting".to_string()),
            version: None,
            created_at: None,
            updated_at: None,
            name: None,
            labels: None,
            spec: None,
            service_id: Some("svc-start".to_string()),
            slot: Some(3),
            node_id: Some("node-3".to_string()),
            assigned_generic_resources: None,
            status: Some(TaskStatus {
                timestamp: None,
                state: Some(TaskState::STARTING),
                message: Some("starting container".to_string()),
                err: None,
                container_status: Some(ContainerStatus {
                    container_id: Some("starting-ctn".to_string()),
                    pid: None,
                    exit_code: None,
                }),
                port_status: None,
            }),
            desired_state: Some(TaskState::RUNNING),
            job_iteration: None,
        };
        assert_eq!(
            task.status.as_ref().and_then(|s| s.state),
            Some(TaskState::STARTING)
        );
        let cs = task.status.as_ref().unwrap().container_status.as_ref().unwrap();
        assert_eq!(cs.container_id.as_deref(), Some("starting-ctn"));
    }

    #[test]
    fn task_with_complete_state() {
        let task = Task {
            id: Some("task-complete".to_string()),
            version: None,
            created_at: None,
            updated_at: None,
            name: None,
            labels: None,
            spec: None,
            service_id: None,
            slot: None,
            node_id: None,
            assigned_generic_resources: None,
            status: Some(TaskStatus {
                timestamp: None,
                state: Some(TaskState::COMPLETE),
                message: Some("finished".to_string()),
                err: None,
                container_status: Some(ContainerStatus {
                    container_id: Some("done-ctn".to_string()),
                    pid: None,
                    exit_code: Some(0),
                }),
                port_status: None,
            }),
            desired_state: None,
            job_iteration: None,
        };
        assert_eq!(
            task.status.as_ref().and_then(|s| s.state),
            Some(TaskState::COMPLETE)
        );
    }

    #[test]
    fn task_with_rejected_state() {
        let task = Task {
            id: Some("task-rejected".to_string()),
            version: None,
            created_at: None,
            updated_at: None,
            name: None,
            labels: None,
            spec: None,
            service_id: None,
            slot: None,
            node_id: None,
            assigned_generic_resources: None,
            status: Some(TaskStatus {
                timestamp: None,
                state: Some(TaskState::REJECTED),
                message: Some("rejected by scheduler".to_string()),
                err: Some("insufficient resources".to_string()),
                container_status: None,
                port_status: None,
            }),
            desired_state: None,
            job_iteration: None,
        };
        assert_eq!(
            task.status.as_ref().and_then(|s| s.state),
            Some(TaskState::REJECTED)
        );
        assert_eq!(
            task.status.as_ref().and_then(|s| s.err.as_deref()),
            Some("insufficient resources")
        );
    }

    #[test]
    fn task_with_orphaned_state() {
        let task = Task {
            id: Some("task-orphaned".to_string()),
            version: None,
            created_at: None,
            updated_at: None,
            name: None,
            labels: None,
            spec: None,
            service_id: None,
            slot: None,
            node_id: None,
            assigned_generic_resources: None,
            status: Some(TaskStatus {
                timestamp: None,
                state: Some(TaskState::ORPHANED),
                message: None,
                err: None,
                container_status: None,
                port_status: None,
            }),
            desired_state: None,
            job_iteration: None,
        };
        assert_eq!(
            task.status.as_ref().and_then(|s| s.state),
            Some(TaskState::ORPHANED)
        );
    }

    #[test]
    fn task_minimal_fields() {
        let task = Task {
            id: Some("task-min".to_string()),
            version: None,
            created_at: None,
            updated_at: None,
            name: None,
            labels: None,
            spec: None,
            service_id: None,
            slot: None,
            node_id: None,
            assigned_generic_resources: None,
            status: None,
            desired_state: None,
            job_iteration: None,
        };
        assert_eq!(task.id.as_deref(), Some("task-min"));
        assert!(task.status.is_none());
        assert!(task.desired_state.is_none());
        assert!(task.service_id.is_none());
        assert!(task.node_id.is_none());
    }

    #[test]
    fn task_labels_round_trip() {
        let mut labels = std::collections::HashMap::new();
        labels.insert("com.docker.swarm.service.name".to_string(), "my-app".to_string());
        labels.insert("com.docker.swarm.task.id".to_string(), "task-123".to_string());
        labels.insert("custom-label".to_string(), "value".to_string());

        let task = Task {
            id: Some("task-labeled".to_string()),
            version: None,
            created_at: None,
            updated_at: None,
            name: None,
            labels: Some(labels.clone()),
            spec: None,
            service_id: None,
            slot: None,
            node_id: None,
            assigned_generic_resources: None,
            status: None,
            desired_state: None,
            job_iteration: None,
        };

        let extracted = task.labels.as_ref().unwrap();
        assert_eq!(extracted.len(), 3);
        assert_eq!(extracted.get("com.docker.swarm.service.name").unwrap(), "my-app");
        assert_eq!(extracted.get("com.docker.swarm.task.id").unwrap(), "task-123");
        assert_eq!(extracted.get("custom-label").unwrap(), "value");
    }

    #[test]
    fn task_serialization_roundtrip() {
        let task = Task {
            id: Some("task-serde".to_string()),
            version: Some(bollard::models::ObjectVersion { index: Some(3) }),
            created_at: None,
            updated_at: None,
            name: Some("my-svc.1".to_string()),
            labels: None,
            spec: None,
            service_id: Some("svc-id".to_string()),
            slot: Some(1),
            node_id: Some("node-id".to_string()),
            assigned_generic_resources: None,
            status: Some(TaskStatus {
                timestamp: None,
                state: Some(TaskState::RUNNING),
                message: Some("running".to_string()),
                err: None,
                container_status: Some(ContainerStatus {
                    container_id: Some("ctn-123".to_string()),
                    pid: Some(9999),
                    exit_code: Some(0),
                }),
                port_status: None,
            }),
            desired_state: Some(TaskState::RUNNING),
            job_iteration: None,
        };

        let json = serde_json::to_value(&task).expect("serialize Task");
        assert_eq!(json["ID"], "task-serde");
        assert_eq!(json["ServiceID"], "svc-id");
        assert_eq!(json["NodeID"], "node-id");
        assert_eq!(json["Slot"], 1);
        assert_eq!(json["DesiredState"], "running");
        assert_eq!(json["Status"]["State"], "running");
        assert_eq!(json["Status"]["ContainerStatus"]["ContainerID"], "ctn-123");

        let back: Task = serde_json::from_value(json).expect("deserialize Task");
        assert_eq!(back.id, task.id);
        assert_eq!(back.service_id, task.service_id);
        assert_eq!(back.node_id, task.node_id);
        assert_eq!(back.slot, task.slot);
        assert_eq!(back.desired_state, task.desired_state);
    }

    #[test]
    fn container_status_default() {
        let cs = ContainerStatus::default();
        assert!(cs.container_id.is_none());
        assert!(cs.pid.is_none());
        assert!(cs.exit_code.is_none());
    }
}
