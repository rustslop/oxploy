//! Pure domain model and graph algorithms for project-scoped service
//! dependencies (APP-022, P05.S12).
//!
//! An edge (`service`, `depends_on`) means `service` depends on `depends_on`:
//! a deploy of `depends_on` queues `service` once `depends_on` is healthy.
//! Cycles, self-dependencies included, are rejected on write before anything
//! is stored. Contains zero I/O.

use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::fmt;

use serde::{Deserialize, Serialize};
use thiserror::Error;

use crate::transfer::TransferResourceKind;

/// The kind of service a dependency edge can join.
///
/// An application, a compose stack or one of the six managed databases: the
/// same closed set as [`TransferResourceKind`], under the name this feature
/// uses for it.
pub type ServiceKind = TransferResourceKind;

/// One service in a project's dependency graph.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub struct ServiceRef {
    /// Which table `service_id` is a key of.
    pub service_type: ServiceKind,
    /// Primary key of the service in its table.
    pub service_id: String,
}

impl ServiceRef {
    /// A reference to the service `service_id` of kind `service_type`.
    #[must_use]
    pub fn new(service_type: ServiceKind, service_id: impl Into<String>) -> Self {
        Self { service_type, service_id: service_id.into() }
    }
}

impl fmt::Display for ServiceRef {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}:{}", self.service_type, self.service_id)
    }
}

/// Directed dependency edge: `service` depends on `depends_on`.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub struct DependencyEdge {
    /// The service redeployed after `depends_on` is healthy.
    pub service: ServiceRef,
    /// The upstream dependency.
    pub depends_on: ServiceRef,
}

/// Why a dependency edge was refused.
#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum DependencyError {
    /// A service cannot depend on itself.
    #[error("a service cannot depend on itself ({0})")]
    SelfDependency(ServiceRef),
    /// Adding the edge would close a cycle.
    #[error("adding {service} -> {depends_on} would create a dependency cycle: {}", path.iter().map(ToString::to_string).collect::<Vec<_>>().join(" -> "))]
    Cycle {
        /// The edge that was refused.
        service: ServiceRef,
        /// What it would depend on.
        depends_on: ServiceRef,
        /// The cycle it would close, each node once.
        path: Vec<ServiceRef>,
    },
    /// The two services are not in the same project.
    #[error("both services of a dependency must be in the same project")]
    CrossProject,
}

/// The edges of one service, as `existing` holds them: the node each edge's
/// `service` points at the nodes it depends on.
fn depends_on_map(existing: &[DependencyEdge]) -> BTreeMap<&ServiceRef, BTreeSet<&ServiceRef>> {
    let mut deps_of: BTreeMap<&ServiceRef, BTreeSet<&ServiceRef>> = BTreeMap::new();
    for edge in existing {
        deps_of.entry(&edge.service).or_default().insert(&edge.depends_on);
    }
    deps_of
}

/// Whether `candidate` may join `existing`.
///
/// The edge `service -> depends_on` closes a cycle exactly when `service` is
/// already reachable from `depends_on` along the edges that stand, and a
/// service is never its own dependency.
///
/// # Errors
///
/// [`DependencyError::SelfDependency`] for `service == depends_on`, and
/// [`DependencyError::Cycle`] when the edge would close a cycle.
pub fn validate_edge(
    existing: &[DependencyEdge],
    candidate: &DependencyEdge,
) -> Result<(), DependencyError> {
    if candidate.service == candidate.depends_on {
        return Err(DependencyError::SelfDependency(candidate.service.clone()));
    }
    let deps_of = depends_on_map(existing);

    let mut parents: BTreeMap<&ServiceRef, &ServiceRef> = BTreeMap::new();
    let mut seen: BTreeSet<&ServiceRef> = BTreeSet::from([&candidate.depends_on]);
    let mut queue = VecDeque::from([&candidate.depends_on]);
    while let Some(current) = queue.pop_front() {
        for &next in deps_of.get(current).into_iter().flatten() {
            if next == &candidate.service {
                // The way back, as it was found: `current` back to `depends_on`.
                let mut path = vec![current];
                let mut cursor = current;
                while let Some(&parent) = parents.get(cursor) {
                    path.push(parent);
                    cursor = parent;
                }
                // The cycle as it is read: each node depends on the next.
                path.reverse();
                path.insert(0, next);
                path.push(next);
                return Err(DependencyError::Cycle {
                    service: candidate.service.clone(),
                    depends_on: candidate.depends_on.clone(),
                    path: path.into_iter().cloned().collect(),
                });
            }
            if seen.insert(next) {
                parents.insert(next, current);
                queue.push_back(next);
            }
        }
    }
    Ok(())
}

/// Every service that depends on `trigger`, directly or through another
/// dependent.
///
/// They come in the order they are to be deployed in: each after every one of
/// its dependencies that is in the list, and ties by [`ServiceRef`] order.
/// `trigger` itself is not in the list.
#[must_use]
pub fn dependents_in_order(edges: &[DependencyEdge], trigger: &ServiceRef) -> Vec<ServiceRef> {
    let mut dependents_of: BTreeMap<&ServiceRef, BTreeSet<&ServiceRef>> = BTreeMap::new();
    for edge in edges {
        dependents_of.entry(&edge.depends_on).or_default().insert(&edge.service);
    }

    let mut reachable: BTreeSet<&ServiceRef> = BTreeSet::new();
    let mut queue = VecDeque::from([trigger]);
    while let Some(node) = queue.pop_front() {
        for &child in dependents_of.get(node).into_iter().flatten() {
            if *child != *trigger && reachable.insert(child) {
                queue.push_back(child);
            }
        }
    }

    // Kahn's algorithm over the edges among the reachable nodes.
    let mut waiting_on: BTreeMap<&ServiceRef, usize> =
        reachable.iter().map(|&node| (node, 0)).collect();
    let mut downstream: BTreeMap<&ServiceRef, BTreeSet<&ServiceRef>> = BTreeMap::new();
    for edge in edges {
        if reachable.contains(&edge.depends_on)
            && downstream.entry(&edge.depends_on).or_default().insert(&edge.service)
            && let Some(count) = waiting_on.get_mut(&edge.service)
        {
            *count += 1;
        }
    }

    let mut ready: BTreeSet<&ServiceRef> =
        waiting_on.iter().filter_map(|(&node, &count)| (count == 0).then_some(node)).collect();
    let mut ordered = Vec::with_capacity(reachable.len());
    while let Some(node) = ready.pop_first() {
        ordered.push(node.clone());
        for &child in downstream.get(node).into_iter().flatten() {
            if let Some(count) = waiting_on.get_mut(child) {
                *count = count.saturating_sub(1);
                if *count == 0 {
                    ready.insert(child);
                }
            }
        }
    }
    ordered
}
