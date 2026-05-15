---
active: true
iteration: 20
session_id: fa6943e8-f384-4b15-90bf-2c7137ede749
max_iterations: 99
completion_promise: null
started_at: "2026-05-14T05:24:13Z"
---

Work through docs/audit.md tier by tier, starting at Tier 1 (parity blockers). For each tier: (1) pick the next unfinished item by number, (2) create a detailed implementation plan at
  docs/audit-plans/{tier}-{slug}.md if one doesn't exist — the plan must specify exact files, functions, and lines to change with before/after snippets, (3) audit that plan against the audit entry's description,
  the codebase reality, and the rules in docs/rust-conventions.md — fix any shortcomings before coding, (4) implement the change, (5) write unit tests covering the fix/feature and E2E tests covering the
  user-visible workflow, (6) use browser-agent skill to test admin SPA changes end-to-end — take screenshots and use z.ai vision MCP to verify correctness against expected behavior, (7) mark the item done by
  moving its plan to docs/audit-plans/completed/ and updating the corresponding entry in docs/audit.md with a ✓ status and commit hash, (8) update the summary scorecard at the top of docs/audit.md to reflect the
  new state. Do not skip tiers — finish all items in a tier before moving to the next. Use sub-agents with sonnet model for exploration, file lookups, and simple mechanical tasks.
