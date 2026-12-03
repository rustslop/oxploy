//! Live status of a resource, from what Docker reports about its containers
//! and tasks (RUN-032).
//!
//! Pure: the poller in `oxploy-jobs` reads Docker and the database, and this
//! module decides what the observations mean. The rule is Coolify's
//! `ContainerStatusAggregator`, cut to the four live values.

use crate::types::ApplicationStatus;

/// Restarts a resource may make on its own by default before the poller
/// stops it (RUN-033).
pub const DEFAULT_MAX_RESTART_COUNT: i32 = 5;

/// What one container looked like when it was polled.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ContainerObservation {
    /// The container runs. `healthy` is `false` when its health check reports
    /// `unhealthy`; a container without a health check is `healthy`.
    Running {
        /// Whether the health check, if there is one, does not report
        /// `unhealthy`.
        healthy: bool,
    },
    /// Docker is restarting it after it exited.
    Restarting,
    /// It exited and nothing is restarting it.
    Exited,
    /// It was paused and serves nothing until it is unpaused. It is not
    /// exited: nothing restarts it, and it goes on where it left off.
    Paused,
    /// It exists but serves nothing and is not exited either: `created`,
    /// `dead` or `removing`.
    Unresponsive,
}

/// The status of a resource as its containers are right now, not as its last
/// deployment ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum LiveStatus {
    /// Every container runs and is healthy.
    Running,
    /// Some containers run and others do not, or a running container is
    /// unhealthy.
    Degraded,
    /// Nothing runs: every container exited, or there is no container.
    Exited,
    /// At least one container is being restarted after a crash.
    Restarting,
    /// At least one container is paused, and none runs or restarts (RUN-036).
    Paused,
}

impl LiveStatus {
    /// The name the status column stores and JSON sends.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Running => "running",
            Self::Degraded => "degraded",
            Self::Exited => "exited",
            Self::Restarting => "restarting",
            Self::Paused => "paused",
        }
    }
}

/// The status of one resource from the state of each of its containers.
///
/// In order: a restarting container makes the resource `restarting`; a
/// resource that is partly up, or up and unhealthy, is `degraded`; one that is
/// wholly up is `running`; with nothing running, a paused container makes it
/// `paused`; containers that neither run nor exited make it `degraded` when
/// there is nothing else; and otherwise it is `exited`, which is also what no
/// container at all means.
#[must_use]
pub fn aggregate_containers(observations: &[ContainerObservation]) -> LiveStatus {
    let any = |f: fn(ContainerObservation) -> bool| observations.iter().copied().any(f);
    if any(|o| o == ContainerObservation::Restarting) {
        return LiveStatus::Restarting;
    }
    let running = any(|o| matches!(o, ContainerObservation::Running { .. }));
    if running {
        let all_healthy_running = observations
            .iter()
            .copied()
            .all(|o| matches!(o, ContainerObservation::Running { healthy: true }));
        return if all_healthy_running { LiveStatus::Running } else { LiveStatus::Degraded };
    }
    if any(|o| o == ContainerObservation::Paused) {
        return LiveStatus::Paused;
    }
    if any(|o| o == ContainerObservation::Unresponsive) {
        return LiveStatus::Degraded;
    }
    LiveStatus::Exited
}

/// The status of a Swarm service from how many of the tasks it wants run.
///
/// A service scaled to zero is `exited`. All tasks running is `running`, none
/// is `restarting` (Swarm keeps replacing the tasks that fail) and anything
/// between is `degraded`.
#[must_use]
pub fn aggregate_service(running: usize, desired: usize) -> LiveStatus {
    if desired == 0 {
        LiveStatus::Exited
    } else if running == desired {
        LiveStatus::Running
    } else if running == 0 {
        LiveStatus::Restarting
    } else {
        LiveStatus::Degraded
    }
}

/// Whether polling found a change: the observed status does not mean the
/// same thing as the status the row stores.
///
/// `done` is what a successful deployment leaves, and it means the resource
/// is up, like `running`. `idle` is a resource its user stopped, and it means
/// nothing runs, like `exited`. `error` is a failed deployment: the row keeps
/// it while nothing runs, so the failure stays visible, and loses it to what
/// runs. `paused` means there is a container to unpause, so the row loses it
/// as soon as anything else is true of the containers.
#[must_use]
pub fn is_status_change(stored: ApplicationStatus, observed: LiveStatus) -> bool {
    let stored_up = matches!(stored, ApplicationStatus::Running | ApplicationStatus::Done);
    let stored_down = matches!(
        stored,
        ApplicationStatus::Idle | ApplicationStatus::Exited | ApplicationStatus::Error
    );
    match observed {
        LiveStatus::Running => !stored_up,
        LiveStatus::Exited => !stored_down,
        LiveStatus::Degraded => stored != ApplicationStatus::Degraded,
        LiveStatus::Restarting => stored != ApplicationStatus::Restarting,
        LiveStatus::Paused => stored != ApplicationStatus::Paused,
    }
}
