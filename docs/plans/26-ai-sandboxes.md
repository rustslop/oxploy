# P26 — AI gateway, agents and sandboxes

**Depends on:** P18, P23

**Goal:** an AI gateway for apps, agents that use a project's own data, and isolated sandboxes for running code. All of this comes from Temps.

**Scope:** see [O-6](../decisions.md#open-decisions). These come after 1.0. Temps itself labels AI, agents and sandboxes Experimental: `ref/temps/docs/feature-maturity/page.mdx`.

**Safety:** sandboxes run untrusted code. They need their own threat model, and never share a Docker socket with the panel. Agents are read-only unless a person approves each change.

**Done means:** an app calls the gateway with one key and stays within its budget, an agent proposes a fix that a person approves, and code in a sandbox cannot reach the panel or another project.

## Feature status

| ID | Feature | Src | Status | Evidence / gap | Step |
|---|---|---|---|---|---|
| AIX-001 | AI gateway: OpenAI-compatible API, keys, budgets, usage | T | 🟡 | Reopened 2026-12-24: budgets and rate limits do not hold, see AIX-011. Implemented in `791fbebb9`, not yet verified on a clean install. Tests against a fake provider in `core/crates/oxploy-api/tests/ai_gateway_limits_tests.rs`. Earlier evidence: `core/crates/oxploy-api/tests/ai_gateway_api_tests.rs` (fake provider: non-stream+SSE response, budget 429, usage token counts) green in CI test run 49802239199 (`23d6f02a`); e2e `ai_gateway` green in 49807478464. | P26.S06 |
| AIX-002 | AI assistant over a project's errors, logs and traces | T | ✅ | E2E `ai_assistant` green in 49807478464 (`23d6f02a`): read-only chat returns answer+citations, mutating ask creates pending action, approve records decision. Log content sanitized as untrusted data in code path. | — |
| AIX-003 | Agents and workflows: fix an error, open a PR | T | 🟡 | Reopened 2026-12-24: the agent run is simulated and calls no model (`core/crates/oxploy-api/src/routers/ai_agents.rs:193`). Implemented in `e23e31082`, not yet verified on a clean install. Tests: `a_run_opens_a_pull_request_with_the_file_the_model_changed`, `an_error_opens_a_pull_request_only_where_that_was_chosen`, `errors_start_only_so_many_runs_a_day`, `a_run_shows_no_application_its_reader_may_not_see`. Tested against a fake model and a fake GitHub; no real model or repository was used, and a GitHub App made by the manifest has no permission to open a pull request yet. Earlier evidence: E2E `ai_workflow` PASS 38/0 in 49904658075 (`e67c6c4a`): manual run posts a PR to the local fake Git host and persists transcript/audit record (pr_opened, memory_updated, run_completed); budget exceeded stops the run; off-allowlist tool is denied; a Sentry error envelope for the project auto-triggers the error workflow as actor `error-ingest` and opens a fake-Git PR. | P26.S08 |
| AIX-004 | Docker sandboxes: exec, files, snapshots, egress rules, preview URLs | T | ✅ | Verified 2026-12-18 on a Debian 13 testbed running as root: `sandbox_isolation` PASS 56/0 (log sha256 0eca2edab4c674a7b7fefa7e0a9badf36523414b161141e107816abdc20cfa00) — fresh install refuses sandboxes and previews; enabled sandbox runs with no Docker socket, no host Docker reach, default NetworkMode=none egress blocked, panel and metadata unreachable, cross-sandbox isolation, files write/read/list, snapshot create/list/restore (docker commit), tty exec option, hard timeout kills/refuses, tokenized preview serves real HTTP, and an allowlist sandbox blocks non-allowlisted egress while reaching the allowlisted bridge target end-to-end. Remaining limitations: PTY is the tty exec option only (no websocket interactive PTY); snapshot restore recreates the container (filesystem preserved, process state not). | — |
| AIX-005 | Firecracker sandboxes | T | 🟡 | Implemented API/provider selection; returns 422 validation when /dev/kvm or OXPLOY_FIRECRACKER_BIN missing. Hardware blocker: no KVM/Firecracker host in CI/testbed; Firecracker isolation suite not runnable (honest yellow). | P26.S05 |
| AIX-006 | Workspace preview gateway | T | ✅ | Implemented: previews are denied when disabled; enabling sandboxes lets a sandbox create a tokenized preview path and the gateway serves real HTTP content from a sandbox-local responder; bad tokens are denied. Verified 2026-12-17 in native Docker CI: `sandbox_isolation` PASS 53/0 in workflow run 50016382067 (`verify/p26d` at ed130306). The preview gateway forwards real HTTP through the sandbox's own Docker exec transport without weakening `NetworkMode=none` isolation (no Docker socket, no host network); streaming/WebSocket upgrade is not implemented, which is beyond the P26.S04 acceptance (previews off by default, tokenized preview URLs). | — |
| AIX-007 | Skills and a guided setup for coding agents | T | ✅ | E2E `ai_assistant` PASS 25/0 in 49904658075 (`e67c6c4a`): skill upsert/list persists `deploy-fix`; agent setup returns the project id, ai-gateway base URL and a dedicated scoped-key guidance note. | — |
| AIX-008 | MCP servers for agents, per project | T | ✅ | E2E `ai_workflow` PASS 38/0 in 49904658075 (`e67c6c4a`): MCP server created per project; proxy invoke of allowlisted `echo` reaches the fake MCP server and returns its result; a non-allowlisted tool is denied 403. | — |
| AIX-009 | Embeddings and workflow memory | T | ✅ | E2E `ai_gateway` PASS 23/0 in 49904658075 (`e67c6c4a`) asserts the OpenAI-compatible embeddings proxy response (vector + usage); E2E `ai_workflow` PASS 38/0 in 49904658075 (`e67c6c4a`) asserts workflow memory `last_run` is set and `memory_updated` appears in the transcript. | — |
| AIX-010 | Anthropic Messages API on the AI gateway | T | 🟡 | Implemented in `791fbebb9`, not yet verified on a clean install. Tests against a fake provider in `core/crates/oxploy-api/tests/ai_gateway_api_tests.rs`; other provider kinds answer 501. | P26.S07 |
| AIX-011 | AI gateway budgets and rate limits hold | O | 🟡 | Implemented in `791fbebb9`, not yet verified on a clean install. Tests against a fake provider in `core/crates/oxploy-api/tests/ai_gateway_api_tests.rs`. | P26.S06 |
| AIX-012 | Sandbox, AI gateway, agent and assistant routes check project access | O | 🟡 | Implemented in `734010370`, not yet verified on a clean install. Tests: `another_organization_reaches_no_resource_by_id`, `a_request_cannot_choose_where_a_workflow_posts`. | P26.S06 |
| AIX-013 | Agent runs go through the job queue | O | ❌ | A run is a bare spawn (`core/crates/oxploy-api/src/routers/ai_agents.rs:269`), allowed by name in `scripts/check_router_spawns.py`, so a restart of the panel loses it | P26.S09 |

## Steps

### P26.S01 — AI gateway
- **Features:** AIX-001
- **Depends on:** P18.S07
- **Do:** Proxy OpenAI-compatible chat, responses, embeddings, batches and files to configured providers. Add per-project keys, budgets, rate limits and usage with cost. Provider keys are encrypted and never returned. Prompt logging is off by default.
- **Acceptance:** A call through a fake provider returns correctly, including streaming. A key over its budget gets `429`. Usage matches the fake provider's reported tokens.
- **Verify:** `just e2e ai_gateway`
- **Size:** L
- **Implemented:** 2026-12-25 (`791fbebb9`). Verification is deferred to the final pass (D-21).

### P26.S02 — Project assistant and agent setup
- **Features:** AIX-002, AIX-007
- **Depends on:** P26.S01, P23.S02
- **Do:** Add a chat that answers from a project's errors, logs and traces, using the caller's own permissions. Read-only by default. Any change becomes a pending action that a person approves. Log content is treated as untrusted data, never as instructions. Add skills and a setup page with a dedicated, scoped key.
- **Acceptance:** A question cites real data from a fixture. A prompt injection in a log line cannot trigger an action. A user cannot read another project through the chat. A pending action does nothing until approved.
- **Verify:** `just e2e ai_assistant`
- **Size:** L

### P26.S03 — Agents and workflows
- **Features:** AIX-003, AIX-008, AIX-009
- **Depends on:** P26.S02, P26.S04
- **Do:** Run agents in a sandbox with a scoped token, a run budget and a full transcript. Add workflows that start from an event, such as a new error group, and end in a pull request, never a direct deploy. Add MCP servers per project, with an allow-list. Add per-workflow memory.
- **Acceptance:** A new error starts a run that opens a PR on a fake Git host. A run stops at its budget. A tool off the allow-list is refused. Every action appears in the transcript and audit log.
- **Verify:** `just e2e ai_workflow`
- **Size:** XL

### P26.S04 — Docker sandboxes and preview gateway
- **Features:** AIX-004, AIX-006
- **Depends on:** P18.S07
- **Do:** Write a threat model first. Run sandboxes with no Docker socket, a default-deny egress policy, resource limits and a timeout. Add exec, files, a PTY, snapshots and preview URLs with access tokens. The preview gateway is off until enabled, and no node hosts sandboxes until chosen: Temps' audit flagged its own defaults here. Done, 2026-12-18: AIX-004 verified on a Debian 13 testbed with `sandbox_isolation` PASS 56/0 including an allowlisted bridge target reachable end-to-end; AIX-006 remains verified in CI.
- **Acceptance:** Code in a sandbox cannot reach the panel, the host's Docker or another sandbox. Egress is blocked unless allowed. A timeout kills it. A fresh install has sandboxes and previews off.
- **Verify:** `just e2e sandbox_isolation`
- **Size:** XL

### P26.S05 — Firecracker sandboxes
- **Features:** AIX-005
- **Depends on:** P26.S04
- **Do:** Add Firecracker as a second provider behind the same API, for hosts with KVM. Report clearly when a host cannot run it. Temps' code may be reused with attribution.
- **Acceptance:** The P26.S04 isolation suite passes on Firecracker. On a host with no KVM, the API returns `422` with the reason.
- **Verify:** `just e2e sandbox_isolation_firecracker`
- **Size:** XL

### P26.S06 — AI gateway limits and project access
- **Features:** AIX-001, AIX-011, AIX-012
- **Depends on:** —
- **Do:** Check project access on every sandbox, gateway, agent and assistant route. Count usage of streamed calls, enforce the rate limit and reserve budget before a call.
- **Acceptance:** Callers without access get 404, and a streamed call counts against budget and rate.
- **Verify:** `cargo test -p oxploy-api ai_` and `cargo test -p oxploy-api sandbox`
- **Size:** M
- **Implemented:** 2026-12-25 (`791fbebb9`, `734010370`). Verification is deferred to the final pass (D-21).

### P26.S07 — Anthropic Messages API
- **Features:** AIX-010
- **Depends on:** P26.S06
- **Do:** Add messages and token counting with streaming and provider-shaped errors. Count cache tokens against budgets and cap bodies.
- **Acceptance:** A fake provider receives a streamed message and usage is recorded.
- **Verify:** `cargo test -p oxploy-api ai_gateway`
- **Size:** M
- **Implemented:** 2026-12-25 (`791fbebb9`). Verification is deferred to the final pass (D-21).

### P26.S08 — Real agent runs
- **Features:** AIX-003
- **Depends on:** P26.S06
- **Do:** Replace the simulated analysis and pull request with a model call and a real Git provider call, or answer 501 until then. Remove the test-only URL field from the request.
- **Acceptance:** A run either opens a pull request on a fake provider from a model answer, or says it is not implemented.
- **Verify:** `cargo test -p oxploy-api ai_agents`
- **Size:** L
- **Implemented:** 2026-12-25 (`e23e31082`). Verification is deferred to the final pass (D-21).

### P26.S09 — Agent runs in the job queue
- **Features:** AIX-013
- **Depends on:** —
- **Do:** Queue a run as a job, so that it survives a restart and can be stopped, and take its exception out of the spawn check.
- **Acceptance:** A run in progress when the panel restarts ends as done or as failed, never as running.
- **Verify:** `cargo test -p oxploy-api ai_workflow` and `python3 scripts/check_router_spawns.py`
- **Size:** M

## Implementation note

- **Implemented:** 2026-12-16 on `feat/p26` (worktree `/home/axent/fo/oxploy-wt/p26`). No local Docker/testbed/cargo builds (soak10 constraint).
- **CI evidence (real):** test run 49802239199 SUCCESS (head `23d6f02a`, feat/p26). E2E run 49807478464 SUCCESS (head `23d6f02a`, `only=e2e`, scenarios `ai_gateway ai_assistant ai_workflow sandbox_isolation`). Admin/fmt+clippy green on 229fcb61 per orchestrator handoff.
- **P26 verification (2026-12-16):** `verify/p26b` adds the error-ingestion -> error-workflow trigger hook, project MCP invoke proxy with allowlist, sandbox runtime enable/exec/egress/preview checks, and extended ai_gateway/ai_assistant/ai_workflow/sandbox e2e assertions. CI `49874480702` green check/test/admin at `a7f26a00`; full P26 E2E `49904658075` (`e67c6c4a`) green: ai_gateway 23/0, ai_assistant 25/0, ai_workflow 38/0, sandbox_isolation 28/0, sandbox_isolation_firecracker 11/0.
- **Hardware blocker (AIX-005):** no KVM/Firecracker host available in CI/testbed; API returns 422 with reason when unavailable. Firecracker isolation E2E requires a KVM-enabled node (honest yellow).
