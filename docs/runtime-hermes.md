# Runtime — Hermes Agent + ZAI Provider

> This project is operated by **Hermes Agent** using the **ZAI (z.ai) provider** (main model `glm-5.1`, delegation model `GLM-5-Turbo`, endpoint `https://api.z.ai/api/coding/paas/v4`). The full Hermes config lives at `hermes.md` in the repo root.
>
> **ZAI is OpenAI-compatible.** It exposes no MCP servers of its own. ZAI's *platform-side* tools (`web_search`, `web_read`, `image_vision`, `code_interpreter`, `drawing` on bigmodel.cn) are **not** reachable through this integration — they are bigmodel-only. Use the Hermes-native equivalents listed below.

---

## ZAI platform tool → Hermes-native tool

| ZAI platform tool (NOT available) | Use this Hermes-native tool instead | Notes |
|---|---|---|
| `web_search` | `web_search` | Independent backend; configured in Hermes, not ZAI |
| `web_read` / `zread` | `web_extract` or `browser_navigate` | `web_extract` for plain HTML→text; `browser_navigate` for SPAs |
| `image_vision` | `vision_analyze` | Pass URL or local path; ask questions about the image |
| `code_interpreter` | `execute_code` | Python with `hermes_tools` access |
| `drawing` | `image_gen` (if configured) | Otherwise use a browser-based image tool |

If a doc, prompt, or PR description says "use the image vision MCP" or "browser agent" generically, the concrete tool calls are `vision_analyze` and `browser_navigate` + `browser_snapshot` (or `browser_get_images`).

---

## Hermes-native tool catalog (full)

| Category | Tools |
|---|---|
| **Web** | `web_search`, `web_extract` |
| **Browser** | `browser_navigate`, `browser_snapshot`, `browser_click`, `browser_type`, `browser_scroll`, `browser_back`, `browser_press`, `browser_get_images`, `browser_vision`, `browser_console` |
| **Terminal** | `terminal` (foreground / background, process management) |
| **File** | `read_file`, `write_file`, `patch`, `search_files` |
| **Vision** | `vision_analyze` |
| **Code** | `execute_code` (Python with `hermes_tools`) |
| **Planning** | `todo`, `memory`, `session_search` |
| **Skills** | `skills_list`, `skill_view`, `skill_manage` |
| **Delegation** | `delegate_task` |
| **Automation** | `cronjob` |

Use the dedicated tool — do not shell out via `terminal` for things a typed tool covers (e.g., `read_file` instead of `cat`).

---

## Subagent (`delegate_task`) rules

Hard limits configured in `~/.hermes/config.yaml`:

| Limit | Value |
|---|---|
| Max concurrent subagents per `delegate_task` call | **3** |
| Max spawn depth | **1** (subagents cannot spawn further subagents) |
| Per-child timeout | **600 s** (10 minutes) |
| Max iterations per subagent | **50** |
| Orchestrator mode | enabled, but effectively leaf at depth 1 |

### When to delegate
- Research-heavy tasks needing multiple searches in parallel.
- Independent code areas to explore in parallel.
- Long analysis that would otherwise flood the main context.
- Isolated terminal sessions (e.g., one per service in a multi-service test).

### When NOT to delegate
- Single tool calls — call the tool directly.
- Simple file reads or edits.
- Tasks needing user interaction (subagents cannot use `clarify`).
- Sequential multi-step shell work with no reasoning — use `execute_code` (Python loop with `hermes_tools`).

### Subagent best practices
1. **Provide thorough `context`.** Subagents have **no memory of the conversation**. Restate the goal, the relevant file paths, the constraints, and any prior findings. Briefing a subagent is briefing a smart colleague who just walked into the room.
2. **Specify `toolsets`** to keep token overhead down: `["terminal", "file"]` for code work; `["web"]` for research; `["browser", "vision"]` for visual parity verification.
3. **State the user's language** in `context` if non-English (subagents default to English).
4. **Keep goals self-contained.** Subagents know nothing about prior turns — every fact must be in the prompt.
5. **Verify side-effecting reports.** For HTTP POSTs, file writes, or any state change, re-check the result yourself rather than trusting the subagent's "done."
6. **Split into 2–3 parallel** when possible — that maximizes throughput within the 3-subagent ceiling. For >3 streams, batch (Batch 1 of 3 → Batch 2 may consume Batch 1's output).

---

## Project workflow patterns

### UI 1:1 parity verification (per `docs/ui-parity.md`)

Concrete Hermes tool calls for the parity workflow:

```
1. terminal (background): cd dokploy && pnpm --filter=dokploy dev
2. terminal (background): cd admin && bun run dev
3. browser_navigate → http://localhost:3000/{dokploy-route}
4. browser_snapshot → save dokploy-{viewport}.png
5. browser_navigate → http://localhost:5173/#{oxploy-route}
6. browser_snapshot → save oxploy-{viewport}.png
7. (repeat steps 3–6 for sm/md/lg/xl/2xl viewports)
8. vision_analyze → load both PNGs, ask "structural deltas? variant deltas? spacing deltas?"
9. patch the .svelte file based on the report
10. write_file → save the report into admin/__visual_parity__/{page}/delta.md
```

For interaction states (hover/focus/disabled/loading/empty), add `browser_click` / `browser_type` / `browser_press` between the navigate and snapshot calls.

### Codebase exploration

| Need | Use |
|---|---|
| Find a symbol or string | `search_files` (ripgrep under the hood) |
| Read a known file | `read_file` |
| Run cargo/bun/pnpm commands | `terminal` |
| Multi-area parallel exploration | `delegate_task` with 2–3 subagents, each scoped to one area |
| Inspect a live web page or API | `web_extract` (static) or `browser_navigate` (interactive) |
| Look up library docs | `web_search` then `web_extract` (or use the `claude-api`/`svelte-code-writer` skills if available) |

### Long-running builds

`terminal` supports background mode. For a long Cargo build:
```
terminal (background): cargo build --release --workspace
# do other work
# when ready, check status via terminal output
```

Do not poll-sleep. The runtime notifies on completion if backgrounded.

---

## What to put in `delegate_task` prompts (template)

```
Goal: <one sentence>

Why: <one sentence — what we're trying to accomplish overall>

Context (subagent has no prior knowledge):
- Repo root: /Users/hmziq/ps/oxploy
- Vendored Dokploy reference: dokploy/...
- Files already explored: <paths + one-line summaries>
- Constraints: <e.g., don't modify package manifests; docs-only this turn>
- Tooling: this project uses Hermes-native tools — see docs/runtime-hermes.md

Deliverable: <what to return; word/length cap if any>

Toolsets: <e.g., ["file", "terminal"]>
```

The subagent's output is text-only; it cannot show files or run anything that persists outside its sandbox unless explicitly granted via `toolsets`.

---

## What lives where

| Topic | File |
|---|---|
| Hermes provider config + subagent limits | `hermes.md` (repo root) |
| Hermes ↔ ZAI tool mapping (this doc) | `docs/runtime-hermes.md` |
| Project-level rules / locked stack / docs map | `CLAUDE.md` |
| Quick start / prereqs / structure | `README.md` |
| UI parity workflow (concrete tool calls) | `docs/ui-parity.md` |

If a future contributor asks "how do I run a Python snippet with repo file access?" — the answer is `execute_code`, and that fact lives here, not in `CLAUDE.md`.
