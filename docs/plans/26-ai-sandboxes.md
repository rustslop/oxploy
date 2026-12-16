# P26 — AI gateway, agents and sandboxes

**Depends on:** P18, P23

**Goal:** an AI gateway for apps, agents that use a project's own data, and isolated sandboxes for running code. All of this comes from Temps.

**Scope:** see [O-6](../decisions.md#open-decisions). These come after 1.0. Temps itself labels AI, agents and sandboxes Experimental: `ref/temps/docs/feature-maturity/page.mdx`.

**Safety:** sandboxes run untrusted code. They need their own threat model, and never share a Docker socket with the panel. Agents are read-only unless a person approves each change.

**Done means:** an app calls the gateway with one key and stays within its budget, an agent proposes a fix that a person approves, and code in a sandbox cannot reach the panel or another project.

## Feature status

| ID | Feature | Src | Status | Evidence / gap | Step |
|---|---|---|---|---|---|
| AIX-001 | AI gateway: OpenAI-compatible API, keys, budgets, usage | T | 🟡 | Implemented (gateway providers/keys/usage + OpenAI-compatible chat/embeddings/responses proxy, streaming, budget 429, usage recording). Pending CI evidence (`just e2e ai_gateway` / API test). | P26.S01 |
| AIX-002 | AI assistant over a project's errors, logs and traces | T | 🟡 | Implemented (read-only chat cites project errors/logs/traces; log content sanitized as untrusted data; mutating asks become pending actions). Pending CI evidence. | P26.S02 |
| AIX-003 | Agents and workflows: fix an error, open a PR | T | 🟡 | Implemented (workflows/runs, allowlist, budget stop, transcript, fake-git PR hook, memory). Pending CI evidence. | P26.S03 |
| AIX-004 | Docker sandboxes: exec, files, snapshots, egress rules, preview URLs | T | 🟡 | Implemented (DB/API + docker provision with no socket/privileged, NetworkMode none by default, limits/timeout, exec/stop/preview token). Pending CI evidence; full isolation E2E needs sandbox-enabled node. | P26.S04 |
| AIX-005 | Firecracker sandboxes | T | 🟡 | Implemented API/provider selection; returns 422 when /dev/kvm or OXPLOY_FIRECRACKER_BIN missing. No KVM/Firecracker host in CI/testbed, so isolation suite not runnable here (hardware blocker). | P26.S05 |
| AIX-006 | Workspace preview gateway | T | 🟡 | Implemented (preview token + access endpoint, off when sandboxes disabled; sandbox preview_enabled flag). Pending CI evidence. | P26.S04 |
| AIX-007 | Skills and a guided setup for coding agents | T | 🟡 | Implemented (skills CRUD + setup endpoint with scoped-key guidance). Pending CI evidence. | P26.S02 |
| AIX-008 | MCP servers for agents, per project | T | 🟡 | Implemented (per-project MCP server records with allowlist; workflow run enforces allowlist). Pending CI evidence. | P26.S03 |
| AIX-009 | Embeddings and workflow memory | T | 🟡 | Implemented (embeddings proxy endpoint + workflow memory_json updated on runs). Pending CI evidence. | P26.S03 |

## Steps

### P26.S01 — AI gateway
- **Features:** AIX-001
- **Depends on:** P18.S07
- **Do:** Proxy OpenAI-compatible chat, responses, embeddings, batches and files to configured providers. Add per-project keys, budgets, rate limits and usage with cost. Provider keys are encrypted and never returned. Prompt logging is off by default.
- **Acceptance:** A call through a fake provider returns correctly, including streaming. A key over its budget gets `429`. Usage matches the fake provider's reported tokens.
- **Verify:** `just e2e ai_gateway`
- **Size:** L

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
- **Do:** Write a threat model first. Run sandboxes with no Docker socket, a default-deny egress policy, resource limits and a timeout. Add exec, files, a PTY, snapshots and preview URLs with access tokens. The preview gateway is off until enabled, and no node hosts sandboxes until chosen: Temps' audit flagged its own defaults here.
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


## Implementation note

- **Implemented:** 2026-12-16 on `feat/p26` (worktree `/home/axent/fo/oxploy-wt/p26`). Verification deferred to CI dispatch (shared testbed/soak10 constraint: no local Docker/testbed/cargo builds). Evidence to be attached after CI runs.
- **Hardware blocker (AIX-005):** no KVM/Firecracker host available in CI/testbed; API returns 422 with reason when unavailable. Firecracker isolation E2E requires a KVM-enabled node.
