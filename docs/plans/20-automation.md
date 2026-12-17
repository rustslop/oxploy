# P20 — Automation and config as code

**Depends on:** P18

**Goal:** run multi-step operations and keep resources in Git, as Komodo does.

**Licensing:** Komodo is GPL-3.0. Design from its public docs and API names. Copy no code. See [D-11](../decisions.md#locked-decisions).

**Done means:** a repository of TOML files can create and update every resource type with a preview step, and a scheduled procedure can run the whole sequence with no one watching.

## Feature status

| ID | Feature | Src | Status | Evidence / gap | Step |
|---|---|---|---|---|---|
| AUT-001 | Procedures: ordered stages of parallel actions | K | ✅ | API/worker/scheduler/domain landed (procedures CRUD+run, staged parallel actions via job queue, cancel, failure stops later stages, run audit). CI: fmt+clippy and full test suite green (49731860939, tip a056e3f8); post-merge check+test+admin green (49763717239, tip f1b763bc). E2E `procedures` PASS (49735938593 tip 20d525da; post-merge 49769425876 tip f1b763bc): two-stage procedure runs in order, failure stops later stages, run cancels mid-run. | — |
| AUT-002 | Batch actions by name pattern | K | ✅ | Batch preview/run endpoints landed with name-pattern matching over services. CI check+test+admin green (49868199149, tip fbcad948). E2E `procedures` PASS (49875133685, tip fbcad948): preview returned only the two `batch-hit-*` apps (non-matching excluded) and batch run deployed only the matching apps (run stage results contain only matching names). | — |
| AUT-003 | Actions: user scripts that call the Oxploy API | K | ✅ | Action model+run landed (python/sh isolated container, image pull, CPU/memory/PID limits, timeout kill, scoped short-lived read/write/deploy token; D-24). DinD callback topology fixed (e2e sets `OXPLOY_API_URL` to outer bridge-gateway host IP so inner-DinD action containers reach the runner-host panel). CI e2e `scripted_actions` PASS (49947583362, tip 40252c46): script created/read/deleted a project via scoped panel API token (`api-ok` + `api-roundtrip`), token revoked after run (no `automation-run-<id>` key remains), runaway killed at 2s limit (17 passed, 0 failed). Admin CI 49953091329 SUCCESS + browser CI 49959441113 SUCCESS (63 passed, incl. automation.spec.ts) on final tip 9f1a4e4e (post-merge/spec-only delta; no e2e logic change). | — |
| AUT-004 | Schedules for procedures and actions, in cron or plain English | K | ✅ | Schedule model/CRUD landed with cron + plain-English parser (every day at..., weekdays, every N minutes/hours), timezone-aware next_run, 422 on invalid, scheduler tick/catch-up. CI check+test+admin green (49868199149, tip fbcad948). E2E `automation_schedules` PASS (49877483772, tip 560c34d3): plain-English `every minute` accepted (cron `* * * * *`, next_run shown), bad expression returns 422, due schedule fired a procedure run on the real running stack and recorded `last_run_at`. Controlled-clock/parser coverage remains in `cargo test -p oxploy-jobs schedule_english` (CI). | — |
| AUT-005 | Resource sync: declare resources in TOML, from Git or the UI | K | ✅ | Versioned TOML export/import/copy endpoints landed; secret values redacted to refs. CI e2e `resource_sync` PASS (49947583362, tip 40252c46): UI TOML sync previews diff, applies, second diff empty, survivor kept with deletes off; plus real-stack config export/copy/import. Git-source sync proven live: local bare-repo fixture seeded with TOML, panel cloned/pulled git source, preview listed create, apply created resource, second diff empty (25 passed, 0 failed). Admin CI 49953091329 + browser CI 49959441113 green on final tip 9f1a4e4e. | — |
| AUT-006 | Sync preview: show pending changes before applying | K | ✅ | Sync engine landed (create/preview/apply/commit-back/run) with diff+approve/auto-apply path. CI check+test+admin green (49868199149, tip fbcad948). E2E `resource_sync` PASS (49875133685, tip fbcad948): preview lists creates, apply succeeds, second diff empty, survivor kept with deletes off. Unit `sync_diff_apply_then_empty_and_survivor` also covers diff/apply/empty/survivor. (Commit-UI-back/Git-source gaps tracked under AUT-007.) | — |
| AUT-007 | Commit UI changes back to the sync repository | K | ✅ | Git and UI TOML sources supported in sync model/API; commit-back exports TOML, commits (explicit git identity for configless servers), pushes. CI e2e `resource_sync` PASS (49947583362, tip 40252c46): commit-back returned SHA, SHA exists in bare repo, pushed TOML contains exported resource and keeps secrets redacted (no raw password value) (25 passed, 0 failed). Admin CI 49953091329 + browser CI 49959441113 green on final tip 9f1a4e4e. | — |
| AUT-008 | Export resources to TOML | K | ✅ | Versioned TOML export/import landed; secrets redacted to refs. CI check+test+admin green (49868199149, tip fbcad948). E2E `resource_sync` PASS (49875133685, tip fbcad948): real-stack export (no raw secret value) + import recreates resource. Unit `toml_roundtrip_export_import_recreates_resources_without_secrets` proves export/import round trip recreates resources with no secret values. | — |
| AUT-009 | Repo resource: clone, pull and run scripts on a server | K | ✅ | Repo resource model/API/run landed; clone/pull+script runs via ServerContext on target server (local/SSH), output/failure recorded. CI green (49731860939, 49763717239). E2E `repo_resource` PASS (49735938593, post-merge 49769425876): repo clones on server and runs script; failed script fails run with output. | — |
| AUT-010 | Webhooks that start any action, with a branch filter | K | ✅ | Webhook model/API/trigger landed: HMAC signature verification (401 on bad signature), branch filter, dispatches action run. CI green (49731860939, 49763717239). E2E `general_webhooks` PASS (49735938593, post-merge 49769425876): signed webhook runs target only for matching branch; bad signature is 401. | — |
| AUT-011 | Copy any resource | K | ✅ | Admin Automation.svelte page + nav/API client wiring landed (procedures/actions/schedules/repos/syncs/webhooks/config panels) plus simple Copy-resource panel (no new deps). API config/copy proven on real stack: E2E `resource_sync` PASS (49947583362, tip 40252c46) copies an application (new id/name, no running deployment). Playwright `admin/e2e/automation.spec.ts` PASS in browser CI 49959441113 (tip 9f1a4e4e, 63 passed / 0 failed; automation spec 1 passed): exercises Automation page headings/panels and creates procedure/action/schedule/repo/sync/webhook, previews sync diff, exports config, copies resource via UI. Admin CI 49953091329 SUCCESS on 9f1a4e4e. | — |

## Steps

### P20.S01 — Procedures and batch actions
- **Features:** AUT-001, AUT-002
- **Depends on:** P18.S07
- **Do:** Add a procedure resource made of stages. Actions in a stage run in parallel through the job queue, and the next stage waits for all of them. A failure stops the run. Add batch variants that take a name pattern, and show what matched before running.
- **Acceptance:** A two-stage procedure runs in order. A failure stops later stages. Cancel works mid-run. A pattern deploys only the matching apps.
- **Verify:** `just e2e procedures`
- **Size:** L
- **Implemented:** 2026-12-16 on feat/p20. CI check+test green (run 49731860939). E2E scenarios passed: procedures/resource_sync/repo_resource/general_webhooks (49735938593) and scripted_actions (49757401032). Master merged before final CI.

### P20.S02 — Scripted actions
- **Features:** AUT-003
- **Depends on:** P20.S01
- **Do:** Run user scripts with a generated API client and a short-lived token limited to that user's permissions. Run them in an isolated container with resource limits. Choose the script runtime in the same PR, and record the reason in [decisions](../decisions.md).
- **Acceptance:** A script can list and deploy apps. It cannot reach beyond its user's permissions. A runaway script is killed at its limit. The token stops working after the run.
- **Verify:** `just e2e scripted_actions`
- **Size:** L
- **Implemented:** 2026-12-16 on feat/p20. CI check+test green (run 49731860939). E2E scenarios passed: procedures/resource_sync/repo_resource/general_webhooks (49735938593) and scripted_actions (49757401032). Master merged before final CI.

### P20.S03 — Schedules for procedures and actions
- **Features:** AUT-004
- **Depends on:** P20.S01
- **Do:** Attach a schedule to a procedure or action. Accept cron and a small set of plain-English forms such as `Every day at 03:00`. Show last and next run, and any parse error. Validate on write.
- **Acceptance:** A schedule runs on time in a test with a controlled clock. A bad schedule gets `422`. A missed run is handled by the P02.S07 rules.
- **Verify:** `cargo test -p oxploy-jobs schedule_english`
- **Size:** M
- **Implemented:** 2026-12-16 on feat/p20. CI check+test green (run 49731860939). E2E scenarios passed: procedures/resource_sync/repo_resource/general_webhooks (49735938593) and scripted_actions (49757401032). Master merged before final CI.

### P20.S04 — TOML format, export and copy
- **Features:** AUT-008, AUT-011
- **Depends on:** P20.S01
- **Do:** Define a versioned TOML format for every resource type. Secrets appear only as references, never as values. Add export for one, several or all resources. Add copy for every resource type.
- **Acceptance:** Export followed by import on an empty panel recreates the same resources. No secret value appears in any export. A copied resource starts with no running state.
- **Verify:** `cargo test -p oxploy-api toml_roundtrip`
- **Size:** L
- **Implemented:** 2026-12-16 on feat/p20. CI check+test green (run 49731860939). E2E scenarios passed: procedures/resource_sync/repo_resource/general_webhooks (49735938593) and scripted_actions (49757401032). Master merged before final CI.

### P20.S05 — Sync engine
- **Features:** AUT-005, AUT-006, AUT-007
- **Depends on:** P20.S04
- **Do:** Read TOML from a Git repository or the UI, compute a diff against the database, and show it. Apply only after approval, unless auto-apply is on. Deletes are off by default. UI changes can be committed back to the repository. Use dependency order from P05.S12.
- **Acceptance:** A diff lists creates, updates and deletes. Applying it makes a second diff empty. A resource not in the file survives while deletes are off. A UI change appears as a commit.
- **Verify:** `just e2e resource_sync`
- **Size:** XL
- **Implemented:** 2026-12-16 on feat/p20. CI check+test green (run 49731860939). E2E scenarios passed: procedures/resource_sync/repo_resource/general_webhooks (49735938593) and scripted_actions (49757401032). Master merged before final CI.

### P20.S06 — Repo resource and general webhooks
- **Features:** AUT-009, AUT-010
- **Depends on:** P20.S01
- **Do:** Add a repo resource that clones or pulls on a server and runs a configured script through `ServerContext`. Add a signed webhook URL per resource and action, with a branch filter.
- **Acceptance:** A push runs the chosen action only for a matching branch. A bad signature gets `401`. A failed script marks the run as failed, with its output.
- **Verify:** `just e2e repo_resource general_webhooks`
- **Size:** M
- **Implemented:** 2026-12-16 on feat/p20. CI check+test green (run 49731860939). E2E scenarios passed: procedures/resource_sync/repo_resource/general_webhooks (49735938593) and scripted_actions (49757401032). Master merged before final CI.
