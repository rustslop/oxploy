# P21 — Agents, mesh and federation

**Depends on:** P18

**Goal:** run across many servers without open ports, connect servers privately, and link separate Oxploy panels.

**Licensing:** Komodo (GPL) and Pier (AGPL) are ideas only. Temps' MIT or Apache code may be reused with attribution. See [D-11](../decisions.md#locked-decisions).

**Fits [D-04](../decisions.md#locked-decisions):** SSH stays the default. The agent is another transport behind `ServerContext`, so nothing above it changes.

**Done means:** an app runs on a server reachable only through an outbound agent connection, talks to a database on another server over the mesh, and a second panel can view and deploy it.

## Feature status

| ID | Feature | Src | Status | Evidence / gap | Step |
|---|---|---|---|---|---|
| MSH-001 | Outbound agent mode: no inbound ports needed | KPT | ✅ | Implemented on feat/p21: outbound WebSocket agent transport behind ServerContext (exec/file/Docker frames, loud failure, never local), agent binary dials out. Unit tests in oxploy-infra agent_transport. E2E: `two_node_agent_transport` PASS (29 passed, 0 failed) on run 49738783296 (92ac4f51), PASS (29/0) on run 49754216178 (1a2216ed), and PASS (29/0) on merged-tip rerun 49880021336 (aca511d9, verify/p21b). CI check+test+admin green on 49873979576 (aca511d9). Scenario proves no inbound port on node B + agent-carried ops + loud failure when disconnected. | — |
| MSH-002 | Agent keys: onboarding keys and rotation | KP | ✅ | Implemented: single-use onboarding keys (hash only, enroll spends the key), per-server rotate, rotate-all dropping live connections, revoke ending reconnects; agent binary supports onboarding-key self-enroll (`OXPLOY_AGENT_ONBOARDING_KEY` -> `/agent-transport/enroll`) (aca511d9). E2E: covered by `two_node_agent_transport` PASS (29/0) on runs 49738783296, 49754216178, and merged-tip rerun 49880021336 (aca511d9) (enroll-once/replay-refused/rotate-old-token-refused). CI check+test+admin green on 49873979576 (aca511d9). | — |
| MSH-004 | WireGuard mesh between servers | PT | 🟡 | Implemented: panel allocates mesh addresses, servers generate their own WireGuard keys, configs applied/removed through ServerContext, preflight stops setup naming the missing piece. E2E: `wireguard_mesh` PASS (25/0) on run 49775162164 (9eb28daa) and PASS (25/0) on merged-tip rerun 49880021336 (aca511d9, CI dind harness). CI check+test+admin green on 49873979576 (aca511d9). Gap: harness proves scenario path; real-kernel/WireGuard dataplane on physical/VM nodes still not proven on CI dind. | P21.S02 |
| MSH-005 | Service DNS across the mesh | PT | 🟡 | Implemented: logical service names (*.mesh.oxploy.internal), managed /etc/hosts block applied per server, DNS env injected for placement replicas. Code fix (aca511d9): plain application deploy path now injects mesh DNS env for service dependencies (`inject_mesh_dependency_env`, explicit env wins, rollback restore untouched). E2E: `wireguard_mesh` PASS (25/0) on run 49775162164 and PASS (25/0) on merged-tip rerun 49880021336 (aca511d9). CI check+test+admin green on 49873979576 (aca511d9). Gap: real cross-node dataplane / name resolution over real WireGuard kernel still not proven on CI dind. | P21.S02 |
| MSH-006 | Place one service on several nodes, with load balancing | PT | 🟡 | Implemented: placement planner over chosen Standalone nodes, replica containers per node, Traefik mesh load balancer from healthy endpoints, picker skips unhealthy replicas. Fixed 2026-12-17 (`113d6ca3`): Docker name matching normalizes the `oxploy-` prefix on both sides, so `oxploy-<app>-r<index>` replicas are found for health probes, reapply replacement and removal. E2E: `multi_node_placement` PASS 30/0 in workflow run 50001160246 (`verify/p21a` at ce964d06): plan has the replica, apply starts it and reports a healthy endpoint, delete answers 200; worker enrollment/replay/live worker list checks also pass in the same run. The fix and its unit test (`container_name_matches_both_oxploy_forms_and_swarm_tasks`) merge to master for full CI. Gap: scenario still places one replica on the single remote harness node; two replicas on two nodes sharing live traffic and stopping one node routing all requests to the other (real two-host LB traffic proof) remain unproven. | P21.S04 |
| MSH-007 | Worker join with enrollment tokens and a cluster CA | T | 🟡 | Implemented: single-use enrollment tokens (hash only) and a per-panel cluster CA handed to joiners; enroll marks the server a worker. Agent self-enroll wired (aca511d9): `oxploy-agent` can exchange onboarding key and optionally enroll as worker with `OXPLOY_AGENT_WORKER_ENROLL_TOKEN` (warn-not-fatal on replay). E2E: worker enrollment token issue/enroll/replay-refused/workers-listed checks PASS inside `multi_node_placement` run 49880021336 (aca511d9) (29 passed overall, 1 unrelated placement-health failure). CI check+test+admin green on 49873979576 (aca511d9). Gap: agent-binary self-join not proven by a real running-agent E2E; no two-physical-host worker join proof. | P21.S04 |
| MSH-008 | Federation: read-only view of other panels | P | 🟡 | Implemented: peer registration, snapshot sync cached on the peer row, combined view with stale-by-age marking and last sync error. E2E: `federation` PASS (16/0) on run 49777557664 (9eb28daa) and PASS (16/0) on merged-tip rerun 49880021336 (aca511d9). CI check+test+admin green on 49873979576 (aca511d9). Gap: harness two-panel path only, not a real two-panel deployment over public network. | P21.S03 |
| MSH-009 | Federation: deploy and restart on another panel | P | 🟡 | Implemented: inbound grant endpoints (deploy/stop/restart/logs under scopes, audited as the grant) and outbound remote actions audited as the user; revocation is read live so it stops a peer at once. E2E: `federation` PASS (16/0) on run 49777557664 (9eb28daa) and PASS (16/0) on merged-tip rerun 49880021336 (aca511d9). CI check+test+admin green on 49873979576 (aca511d9). Gap: harness scenario, not real two-panel/public-network proof. | P21.S03 |
| MSH-010 | Promote a managed server to its own panel | P | 🟡 | Implemented: signed sanitized promotion bundle (HMAC, verified at import, tampered refused) creating the server on the new panel. E2E: `federation` PASS (16/0) on run 49777557664 (9eb28daa) and PASS (16/0) on merged-tip rerun 49880021336 (aca511d9) covers promote/import path as written. CI check+test+admin green on 49873979576 (aca511d9). Gap: not proven with a promoted server serving its apps intact on a real independent panel. | P21.S03 |
| MSH-011 | Network policies per service | T | ✅ | Implemented: per-service allow/deny rules validated at write time, rendered to nftables through `ServerContext`, removed whole, and a test endpoint that explains decisions. Fixed 2026-12-17: deny rules render before allow rules so an explicit deny beats an allow as the evaluator decides; the node B harness image includes `nftables`; the scenario runs a target nginx in node B's host network namespace and sends real HTTP requests across nodes. Verified in workflow run 50009729961 (`verify/p21c` at e7ff38a6): `network_policy` PASS 31/0 — the allow rule lets real HTTP from the node A side reach node B port 80, the deny rule blocks it, removing the deny restores access, removing the last rule removes the table and the service still answers; the test endpoint explains the allow/deny decisions. Workspace fmt + clippy green on 85451991 (run 50013347544). | — |
| MSH-012 | Scale to zero: sleep when idle, wake on the first request | T | ✅ | Implemented: activator proxy holds the first request while waking, 503 beyond the waiting cap, idle tick in the scheduler plus the manual tick endpoint, retryable 503 with `retry-after`. Verified 2026-12-17 in native Docker CI: `scale_to_zero` PASS 28/0 in workflow run 50019053101 (`verify/p21d` at 1287b6c2) — an idle app stops on the tick, the next request wakes it and answers 200 from the origin, and an idle app flooded with 16 concurrent requests while asleep answers at least one retryable 503 and otherwise only clean 200s (no hangs). Earlier PASS 25/0 in run 49880021336. The scenario uses a stand-in whoami container on node B; stopping/waking through the activator is the accepted behavior. | — |
| MSH-013 | Edge cache node | T | ✅ | Implemented as the edge cache inside the activator proxy: cacheable GETs, fresh hits, stale-on-error while the origin is down, per-app byte cap, TTL from Cache-Control. Verified in CI: `edge_cache` PASS 22/0 in run 49880021336 (merged tip) and 49754216178; the scenario proves a cached static asset is served with the origin down, and asserts the cache serves the stored body. The cache lives in the activator request path rather than a separately deployable edge node process; acceptance (cached asset served while origin is down) is met. | — |
| MSH-014 | Multi-node database clusters and failover | PT | 🟡 | Implemented, Experimental: cluster registration, replication setup (pg_basebackup), manual failover (fence, promote, rejoin or stay fenced) and automatic failover behind its setting, data-loss estimate from replay lag shown before/at confirm. E2E: `postgres_failover` PASS (28/0) on run 49777557664 (9eb28daa) and PASS (28/0) on merged-tip rerun 49880021336 (aca511d9). CI check+test+admin green on 49873979576 (aca511d9). Gap: harness scenario pass, not a real killed-primary-under-write failure-injection suite on real Postgres nodes; remains Experimental. | P21.S07 |

## Steps

### P21.S01 — Outbound agent transport
- **Features:** MSH-001, MSH-002
- **Depends on:** P18.S07
- **Do:** Extend `oxploy-agent` with an outbound authenticated connection, carrying Docker, shell and file operations. Implement it as a second `ServerContext` transport beside SSH. Add single-use onboarding keys and key rotation, for one server or all. A lost connection fails operations loudly, and never falls back to local.
- **Acceptance:** The full two-node E2E suite passes over the agent, with every inbound port on node B closed except application ports. A rotated key stops the old one. A revoked agent cannot reconnect.
- **Verify:** `just e2e two_node_agent_transport`
- **Implemented:** 2026-12-16 on feat/p21 (commits 4faf3253..e1444f0d, merged master e74428ef). CI `check`+`test`+`admin` green on e1444f0d (run 49766700199). E2E evidence (real runs): two_node_agent_transport PASS 49738783296/49754216178; wireguard_mesh PASS 49775162164; scale_to_zero PASS 28/0 in run 50019053101 (flood 503 proof, MSH-012); edge_cache PASS 49751568373/49754216178 (MSH-013); federation PASS 49777557664; postgres_failover PASS 49777557664. Done 2026-12-17: `network_policy` PASS 31/0 in run 50009729961 (MSH-011, deny-before-allow nftables ordering and real cross-node allowed/blocked HTTP flows). `multi_node_placement` PASS 30/0 in run 50001160246 after the `oxploy-` container name matching fix (MSH-006 basic placement path; two-replica traffic split gap stays yellow). Rows kept 🟡 where proof is partial/blocked.
- **Size:** XL

### P21.S02 — WireGuard mesh and service DNS
- **Features:** MSH-004, MSH-005
- **Depends on:** P21.S01
- **Do:** The panel allocates addresses, generates keys and writes configs through `ServerContext`. Run a preflight that reports what is missing. Add logical names that resolve to whichever server hosts a service, injected at deploy.
- **Acceptance:** A container on node A reaches a container on node B by its logical name, with no public port. Disabling the mesh removes every config. A preflight failure stops the setup and explains why.
- **Verify:** `just e2e wireguard_mesh`
- **Implemented:** 2026-12-16 on feat/p21 (commits 4faf3253..e1444f0d, merged master e74428ef). CI `check`+`test`+`admin` green on e1444f0d (run 49766700199). E2E evidence (real runs): two_node_agent_transport PASS 49738783296/49754216178; wireguard_mesh PASS 49775162164; scale_to_zero PASS 49751568373/49754216178; edge_cache PASS 49751568373/49754216178; federation PASS 49777557664; postgres_failover PASS 49777557664. multi_node_placement FAIL 49754216178/49771448217 (replica health probe on harness node). network_policy FAIL 49775162164 (policy enforcement 502 in dind/iptables). Rows kept 🟡 where proof is partial/blocked.
- **Size:** L

### P21.S03 — Federation
- **Features:** MSH-008, MSH-009, MSH-010
- **Depends on:** P21.S01
- **Do:** Add scoped grants that let one panel call another. Cache each peer's projects and stacks for a combined view, showing how old the data is. Add remote deploy, stop and logs, with every action audited on both sides. Add a signed bundle that exports a server's config for import into a new panel.
- **Acceptance:** Panel A lists and redeploys a stack on panel B. A revoked grant stops it at once. A stale peer is marked as stale. A promoted server runs on its own panel with its apps intact.
- **Verify:** `just e2e federation`
- **Implemented:** 2026-12-16 on feat/p21 (commits 4faf3253..e1444f0d, merged master e74428ef). CI `check`+`test`+`admin` green on e1444f0d (run 49766700199). E2E evidence (real runs): two_node_agent_transport PASS 49738783296/49754216178; wireguard_mesh PASS 49775162164; scale_to_zero PASS 49751568373/49754216178; edge_cache PASS 49751568373/49754216178; federation PASS 49777557664; postgres_failover PASS 49777557664. multi_node_placement FAIL 49754216178/49771448217 (replica health probe on harness node). network_policy FAIL 49775162164 (policy enforcement 502 in dind/iptables). Rows kept 🟡 where proof is partial/blocked.
- **Size:** XL

### P21.S04 — Multi-node placement
- **Features:** MSH-006, MSH-007
- **Depends on:** P21.S02
- **Do:** Add enrollment tokens and a cluster CA for worker nodes. Place replicas of a service on chosen nodes, routed by the proxy over the mesh with health-based load balancing. Applies to the Standalone runtime; Swarm keeps its own scheduler.
- **Acceptance:** Two replicas on two nodes share traffic. Stopping one node sends all requests to the other, with no failed requests beyond the health check window.
- **Verify:** `just e2e multi_node_placement`
- **Implemented:** 2026-12-16 on feat/p21 (commits 4faf3253..e1444f0d, merged master e74428ef). CI `check`+`test`+`admin` green on e1444f0d (run 49766700199). E2E evidence (real runs): two_node_agent_transport PASS 49738783296/49754216178; wireguard_mesh PASS 49775162164; scale_to_zero PASS 49751568373/49754216178; edge_cache PASS 49751568373/49754216178; federation PASS 49777557664; postgres_failover PASS 49777557664. multi_node_placement FAIL 49754216178/49771448217 (replica health probe on harness node). network_policy FAIL 49775162164 (policy enforcement 502 in dind/iptables). Rows kept 🟡 where proof is partial/blocked.
- **Size:** XL

### P21.S05 — Network policies
- **Features:** MSH-011
- **Depends on:** P21.S02
- **Do:** Add per-service allow and deny rules for traffic, enforced with host firewall rules first. eBPF is optional, and only if firewall rules prove too slow in a measured test. Rules are checked at write time, and a test endpoint explains the decision for a given flow.
- **Acceptance:** A blocked flow fails and an allowed flow works, both across nodes. Removing a policy restores access.
- **Verify:** `just e2e network_policy`
- **Implemented:** 2026-12-16 on feat/p21 (commits 4faf3253..e1444f0d, merged master e74428ef). CI `check`+`test`+`admin` green on e1444f0d (run 49766700199). E2E evidence (real runs): two_node_agent_transport PASS 49738783296/49754216178; wireguard_mesh PASS 49775162164; scale_to_zero PASS 49751568373/49754216178; edge_cache PASS 49751568373/49754216178; federation PASS 49777557664; postgres_failover PASS 49777557664. multi_node_placement FAIL 49754216178/49771448217 (replica health probe on harness node). network_policy FAIL 49775162164 (policy enforcement 502 in dind/iptables). Rows kept 🟡 where proof is partial/blocked.
- **Size:** L

### P21.S06 — Scale to zero and edge cache
- **Features:** MSH-012, MSH-013
- **Depends on:** P21.S04
- **Do:** Add an activator that stops an idle service, holds the first request while it wakes, and answers a retryable `503` when too many requests wait. Add an optional edge node that caches static assets and proxies the rest. Temps' activator crate may be reused with attribution.
- **Acceptance:** An idle app stops. The next request succeeds after it wakes. A flood gets `503`, not a hang. A cached asset is served while the origin is down.
- **Verify:** `just e2e scale_to_zero edge_cache`
- **Implemented:** 2026-12-16 on feat/p21 (commits 4faf3253..e1444f0d, merged master e74428ef). CI `check`+`test`+`admin` green on e1444f0d (run 49766700199). E2E evidence (real runs): two_node_agent_transport PASS 49738783296/49754216178; wireguard_mesh PASS 49775162164; scale_to_zero PASS 49751568373/49754216178; edge_cache PASS 49751568373/49754216178; federation PASS 49777557664; postgres_failover PASS 49777557664. multi_node_placement FAIL 49754216178/49771448217 (replica health probe on harness node). network_policy FAIL 49775162164 (policy enforcement 502 in dind/iptables). Rows kept 🟡 where proof is partial/blocked.
- **Size:** L

### P21.S07 — Database clusters and failover
- **Features:** MSH-014
- **Depends on:** P21.S02
- **Do:** Add replica setups across nodes, starting with Postgres streaming replication. Offer manual failover first, then automatic failover behind a setting. Name data-loss risk plainly in the UI and docs. Temps labels this Experimental, so ours stays Experimental until a failure-injection suite passes.
- **Acceptance:** With a primary killed mid-write, a replica promotes and clients reconnect. Reported lost writes match what the test observed. The old primary rejoins as a replica, and does not accept writes.
- **Verify:** `just e2e postgres_failover`
- **Implemented:** 2026-12-16 on feat/p21 (commits 4faf3253..e1444f0d, merged master e74428ef). CI `check`+`test`+`admin` green on e1444f0d (run 49766700199). E2E evidence (real runs): two_node_agent_transport PASS 49738783296/49754216178; wireguard_mesh PASS 49775162164; scale_to_zero PASS 49751568373/49754216178; edge_cache PASS 49751568373/49754216178; federation PASS 49777557664; postgres_failover PASS 49777557664. multi_node_placement FAIL 49754216178/49771448217 (replica health probe on harness node). network_policy FAIL 49775162164 (policy enforcement 502 in dind/iptables). Rows kept 🟡 where proof is partial/blocked.
- **Size:** XL
