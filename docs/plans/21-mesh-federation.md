# P21 — Agents, mesh and federation

**Depends on:** P18

**Goal:** run across many servers without open ports, connect servers privately, and link separate Oxploy panels.

**Licensing:** Komodo (GPL) and Pier (AGPL) are ideas only. Temps' MIT or Apache code may be reused with attribution. See [D-11](../decisions.md#locked-decisions).

**Fits [D-04](../decisions.md#locked-decisions):** SSH stays the default. The agent is another transport behind `ServerContext`, so nothing above it changes.

**Done means:** an app runs on a server reachable only through an outbound agent connection, talks to a database on another server over the mesh, and a second panel can view and deploy it.

## Feature status

| ID | Feature | Src | Status | Evidence / gap | Step |
|---|---|---|---|---|---|
| MSH-001 | Outbound agent mode: no inbound ports needed | KPT | ❌ | `ref/komodo/bin/periphery/src`, `ref/pier/crates/pier-agent/src`, `ref/temps/crates/temps-node-agent`. Builds on the metrics agent from P12.S01 | P21.S01 |
| MSH-002 | Agent keys: onboarding keys and rotation | KP | ❌ | `ref/komodo/docsite/docs/setup/connect-servers.mdx`, `ref/pier/crates/pier-core/src/auth/rotation.rs` | P21.S01 |
| MSH-004 | WireGuard mesh between servers | PT | ❌ | `ref/pier/crates/pier-core/src/network/wireguard.rs`, `ref/temps/crates/temps-wireguard` | P21.S02 |
| MSH-005 | Service DNS across the mesh | PT | ❌ | `ref/pier/crates/pier-core/src/api/service_dns.rs`, `ref/temps/crates/temps-node-dns` | P21.S02 |
| MSH-006 | Place one service on several nodes, with load balancing | PT | ❌ | `ref/temps/crates/temps-workload-plane`, `ref/pier/crates/pier-core/src/api/resources.rs` | P21.S04 |
| MSH-007 | Worker join with enrollment tokens and a cluster CA | T | ❌ | `ref/temps/crates/temps-nodes`, `ref/temps/crates/temps-config-handlers` | P21.S04 |
| MSH-008 | Federation: read-only view of other panels | P | ❌ | `ref/pier/crates/pier-core/src/federation/sync.rs` | P21.S03 |
| MSH-009 | Federation: deploy and restart on another panel | P | ❌ | `ref/pier/crates/pier-core/src/federation/write_client.rs`, `ref/pier/crates/pier-core/src/api/federation_agent.rs` | P21.S03 |
| MSH-010 | Promote a managed server to its own panel | P | ❌ | `ref/pier/crates/pier-core/src/api/promote.rs` | P21.S03 |
| MSH-011 | Network policies per service | T | ❌ | `ref/temps/crates/temps-network-policy`, `ref/temps/crates/temps-netpol-ebpf` | P21.S05 |
| MSH-012 | Scale to zero: sleep when idle, wake on the first request | T | ❌ | `ref/temps/crates/temps-workload-activator/src/lib.rs` | P21.S06 |
| MSH-013 | Edge cache node | T | ❌ | `ref/temps/crates/temps-edge/src/lib.rs` | P21.S06 |
| MSH-014 | Multi-node database clusters and failover | PT | ❌ | `ref/pier/crates/pier-core/src/catalog/cluster.rs`, `ref/temps/crates/temps-providers-postgres` | P21.S07 |

## Steps

### P21.S01 — Outbound agent transport
- **Features:** MSH-001, MSH-002
- **Depends on:** P18.S07
- **Do:** Extend `oxploy-agent` with an outbound authenticated connection, carrying Docker, shell and file operations. Implement it as a second `ServerContext` transport beside SSH. Add single-use onboarding keys and key rotation, for one server or all. A lost connection fails operations loudly, and never falls back to local.
- **Acceptance:** The full two-node E2E suite passes over the agent, with every inbound port on node B closed except application ports. A rotated key stops the old one. A revoked agent cannot reconnect.
- **Verify:** `just e2e two_node_agent_transport`
- **Size:** XL

### P21.S02 — WireGuard mesh and service DNS
- **Features:** MSH-004, MSH-005
- **Depends on:** P21.S01
- **Do:** The panel allocates addresses, generates keys and writes configs through `ServerContext`. Run a preflight that reports what is missing. Add logical names that resolve to whichever server hosts a service, injected at deploy.
- **Acceptance:** A container on node A reaches a container on node B by its logical name, with no public port. Disabling the mesh removes every config. A preflight failure stops the setup and explains why.
- **Verify:** `just e2e wireguard_mesh`
- **Size:** L

### P21.S03 — Federation
- **Features:** MSH-008, MSH-009, MSH-010
- **Depends on:** P21.S01
- **Do:** Add scoped grants that let one panel call another. Cache each peer's projects and stacks for a combined view, showing how old the data is. Add remote deploy, stop and logs, with every action audited on both sides. Add a signed bundle that exports a server's config for import into a new panel.
- **Acceptance:** Panel A lists and redeploys a stack on panel B. A revoked grant stops it at once. A stale peer is marked as stale. A promoted server runs on its own panel with its apps intact.
- **Verify:** `just e2e federation`
- **Size:** XL

### P21.S04 — Multi-node placement
- **Features:** MSH-006, MSH-007
- **Depends on:** P21.S02
- **Do:** Add enrollment tokens and a cluster CA for worker nodes. Place replicas of a service on chosen nodes, routed by the proxy over the mesh with health-based load balancing. Applies to the Standalone runtime; Swarm keeps its own scheduler.
- **Acceptance:** Two replicas on two nodes share traffic. Stopping one node sends all requests to the other, with no failed requests beyond the health check window.
- **Verify:** `just e2e multi_node_placement`
- **Size:** XL

### P21.S05 — Network policies
- **Features:** MSH-011
- **Depends on:** P21.S02
- **Do:** Add per-service allow and deny rules for traffic, enforced with host firewall rules first. eBPF is optional, and only if firewall rules prove too slow in a measured test. Rules are checked at write time, and a test endpoint explains the decision for a given flow.
- **Acceptance:** A blocked flow fails and an allowed flow works, both across nodes. Removing a policy restores access.
- **Verify:** `just e2e network_policy`
- **Size:** L

### P21.S06 — Scale to zero and edge cache
- **Features:** MSH-012, MSH-013
- **Depends on:** P21.S04
- **Do:** Add an activator that stops an idle service, holds the first request while it wakes, and answers a retryable `503` when too many requests wait. Add an optional edge node that caches static assets and proxies the rest. Temps' activator crate may be reused with attribution.
- **Acceptance:** An idle app stops. The next request succeeds after it wakes. A flood gets `503`, not a hang. A cached asset is served while the origin is down.
- **Verify:** `just e2e scale_to_zero edge_cache`
- **Size:** L

### P21.S07 — Database clusters and failover
- **Features:** MSH-014
- **Depends on:** P21.S02
- **Do:** Add replica setups across nodes, starting with Postgres streaming replication. Offer manual failover first, then automatic failover behind a setting. Name data-loss risk plainly in the UI and docs. Temps labels this Experimental, so ours stays Experimental until a failure-injection suite passes.
- **Acceptance:** With a primary killed mid-write, a replica promotes and clients reconnect. Reported lost writes match what the test observed. The old primary rejoins as a replica, and does not accept writes.
- **Verify:** `just e2e postgres_failover`
- **Size:** XL
