# P20 — Automation and config as code

**Depends on:** P18

**Goal:** run multi-step operations and keep resources in Git, as Komodo does.

**Licensing:** Komodo is GPL-3.0. Design from its public docs and API names. Copy no code. See [D-11](../decisions.md#locked-decisions).

**Done means:** a repository of TOML files can create and update every resource type with a preview step, and a scheduled procedure can run the whole sequence with no one watching.

## Feature status

| ID | Feature | Src | Status | Evidence / gap | Step |
|---|---|---|---|---|---|
| AUT-001 | Procedures: ordered stages of parallel actions | K | ❌ | `ref/komodo/docsite/docs/automate/procedures.md` | P20.S01 |
| AUT-002 | Batch actions by name pattern | K | ❌ | `ref/komodo/client/core/rs/src/api/execute/deployment.rs` | P20.S01 |
| AUT-003 | Actions: user scripts that call the Oxploy API | K | ❌ | `ref/komodo/docsite/docs/automate/procedures.md` | P20.S02 |
| AUT-004 | Schedules for procedures and actions, in cron or plain English | K | ❌ | `ref/komodo/docsite/docs/automate/schedules.md`. Oxploy schedules only run commands today | P20.S03 |
| AUT-005 | Resource sync: declare resources in TOML, from Git or the UI | K | ❌ | `ref/komodo/docsite/docs/automate/sync-resources.md` | P20.S05 |
| AUT-006 | Sync preview: show pending changes before applying | K | ❌ | `ref/komodo/client/core/rs/src/api/write/sync.rs` | P20.S05 |
| AUT-007 | Commit UI changes back to the sync repository | K | ❌ | `ref/komodo/client/core/rs/src/api/write/sync.rs` | P20.S05 |
| AUT-008 | Export resources to TOML | K | ❌ | `ref/komodo/client/core/rs/src/api/read/toml.rs` | P20.S04 |
| AUT-009 | Repo resource: clone, pull and run scripts on a server | K | ❌ | `ref/komodo/client/core/rs/src/api/execute/repo.rs` | P20.S06 |
| AUT-010 | Webhooks that start any action, with a branch filter | K | ❌ | `ref/komodo/docsite/docs/automate/webhooks.md` | P20.S06 |
| AUT-011 | Copy any resource | K | ❌ | `Copy*` requests in `ref/komodo/client/core/rs/src/api/write/server.rs`. APP-006 covers only applications | P20.S04 |

## Steps

### P20.S01 — Procedures and batch actions
- **Features:** AUT-001, AUT-002
- **Depends on:** P18.S07
- **Do:** Add a procedure resource made of stages. Actions in a stage run in parallel through the job queue, and the next stage waits for all of them. A failure stops the run. Add batch variants that take a name pattern, and show what matched before running.
- **Acceptance:** A two-stage procedure runs in order. A failure stops later stages. Cancel works mid-run. A pattern deploys only the matching apps.
- **Verify:** `just e2e procedures`
- **Size:** L

### P20.S02 — Scripted actions
- **Features:** AUT-003
- **Depends on:** P20.S01
- **Do:** Run user scripts with a generated API client and a short-lived token limited to that user's permissions. Run them in an isolated container with resource limits. Choose the script runtime in the same PR, and record the reason in [decisions](../decisions.md).
- **Acceptance:** A script can list and deploy apps. It cannot reach beyond its user's permissions. A runaway script is killed at its limit. The token stops working after the run.
- **Verify:** `just e2e scripted_actions`
- **Size:** L

### P20.S03 — Schedules for procedures and actions
- **Features:** AUT-004
- **Depends on:** P20.S01
- **Do:** Attach a schedule to a procedure or action. Accept cron and a small set of plain-English forms such as `Every day at 03:00`. Show last and next run, and any parse error. Validate on write.
- **Acceptance:** A schedule runs on time in a test with a controlled clock. A bad schedule gets `422`. A missed run is handled by the P02.S07 rules.
- **Verify:** `cargo test -p oxploy-jobs schedule_english`
- **Size:** M

### P20.S04 — TOML format, export and copy
- **Features:** AUT-008, AUT-011
- **Depends on:** P20.S01
- **Do:** Define a versioned TOML format for every resource type. Secrets appear only as references, never as values. Add export for one, several or all resources. Add copy for every resource type.
- **Acceptance:** Export followed by import on an empty panel recreates the same resources. No secret value appears in any export. A copied resource starts with no running state.
- **Verify:** `cargo test -p oxploy-api toml_roundtrip`
- **Size:** L

### P20.S05 — Sync engine
- **Features:** AUT-005, AUT-006, AUT-007
- **Depends on:** P20.S04
- **Do:** Read TOML from a Git repository or the UI, compute a diff against the database, and show it. Apply only after approval, unless auto-apply is on. Deletes are off by default. UI changes can be committed back to the repository. Use dependency order from P05.S12.
- **Acceptance:** A diff lists creates, updates and deletes. Applying it makes a second diff empty. A resource not in the file survives while deletes are off. A UI change appears as a commit.
- **Verify:** `just e2e resource_sync`
- **Size:** XL

### P20.S06 — Repo resource and general webhooks
- **Features:** AUT-009, AUT-010
- **Depends on:** P20.S01
- **Do:** Add a repo resource that clones or pulls on a server and runs a configured script through `ServerContext`. Add a signed webhook URL per resource and action, with a branch filter.
- **Acceptance:** A push runs the chosen action only for a matching branch. A bad signature gets `401`. A failed script marks the run as failed, with its output.
- **Verify:** `just e2e repo_resource general_webhooks`
- **Size:** M
