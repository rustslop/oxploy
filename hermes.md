# Hermes Configuration for Oxploy Project

This file defines project-level rules for how Hermes Agent should operate within the Oxploy codebase, including ZAI provider specifics, subagent delegation strategy, and tool usage guidelines.

---

## Provider: ZAI (z.ai)

**Main model:** glm-5.1 (via `https://api.z.ai/api/coding/paas/v4`)
**Delegation model:** GLM-5-Turbo (via same ZAI endpoint)

ZAI is an OpenAI-compatible provider. It uses standard Hermes tool infrastructure — no special MCP integration is needed. All tools listed below are Hermes-native tools exposed to the model via OpenAI function calling.

### ZAI-Specific Notes

- ZAI uses the `/api/coding/paas/v4` endpoint (coding-optimized variant of their API)
- Model IDs with dots (e.g., `glm-5.1`) are passed through verbatim
- ZAI's own platform (bigmodel.cn) has built-in tools (web_search, web_read, image_vision, code_interpreter, drawing) but these are NOT available through the Hermes integration. Use the Hermes-native equivalents listed below instead.
- The `web_search` and `web_extract` tools in Hermes are independent of ZAI's platform tools
- No MCP servers are currently configured. To add ZAI MCP tools in the future, configure `mcp_servers` in `~/.hermes/config.yaml`

---

## Available Hermes-Native Tools (equivalent to ZAI platform tools)

| ZAI Platform Tool | Hermes-Native Equivalent | Notes |
|---|---|---|
| web_search | `web_search` (via web_search tool) | Uses whatever search backend is configured |
| web_read / zread | `web_extract` or `browser_navigate` | Use web_extract for plain-text URLs, browser for interactive pages |
| image_vision | `vision_analyze` | Load image by URL or local path, ask questions about it |
| code_interpreter | `execute_code` | Run Python scripts with access to hermes_tools |
| drawing | `image_gen` (if configured) or browser-based tools | Generate images |

### Full Tool Categories Available

- **Web:** web_search, web_extract
- **Browser:** browser_navigate, browser_snapshot, browser_click, browser_type, browser_scroll, browser_back, browser_press, browser_get_images, browser_vision, browser_console
- **Terminal:** terminal (foreground/background), process management
- **File:** read_file, write_file, patch, search_files
- **Vision:** vision_analyze
- **Code:** execute_code (Python with hermes_tools access)
- **Planning:** todo, memory, session_search
- **Skills:** skills_list, skill_view, skill_manage
- **Delegation:** delegate_task
- **Automation:** cronjob

---

## Subagent Delegation Rules

### Hard Limits
- **Maximum 2-3 (MAximum 3) concurrent subagents** per delegate_task call (configured in `~/.hermes/config.yaml`)
- **Max spawn depth: 1** — subagents cannot spawn further subagents
- **Orchestrator mode: enabled** but effectively acts as leaf (depth=1)
- **Child timeout: 600 seconds** (10 minutes)
- **Max iterations per subagent: 50**

### When to Use Subagents
- Research-heavy tasks requiring multiple searches
- Parallel exploration of independent code areas
- Long-running analysis that would flood the main context
- Tasks requiring isolated terminal sessions

### When NOT to Use Subagents
- Single tool calls (just call the tool directly)
- Simple file reads or edits
- Tasks requiring user interaction (subagents cannot use clarify)
- Sequential multi-step work with no reasoning needed (use execute_code)

### Subagent Best Practices
1. Always provide thorough `context` — subagents have NO memory of the conversation
2. Specify `toolsets` to reduce token overhead (e.g., `["terminal", "file"]` for code work, `["web"]` for research)
3. If the user writes in a non-English language, say so in `context` (subagents default to English)
4. Keep goals specific and self-contained — subagents know nothing about prior turns
5. For operations with side effects (HTTP POST, file writes), verify the subagent's reported results yourself
6. Split work into 2-3 parallel tasks when possible to maximize throughput within the 3-subagent limit

### Task Splitting Strategy
For tasks exceeding 3 parallel workstreams, split into batches:
- Batch 1: First 3 independent subtasks
- Batch 2: Next set (can use results from batch 1)

### Model Fallback on Subagent Failure
Delegation defaults to **GLM-5-Turbo** (cheaper, faster). When it fails, escalate to the main **glm-5.1** model — but only for the failing task, and only after two attempts.

**Rules:**
1. **First failure with GLM-5-Turbo:** retry the same subagent task with GLM-5-Turbo (transient errors, bad tool output, etc. are often one-off).
2. **Second failure with GLM-5-Turbo on the same task:** retry that task with **glm-5.1** (the main model). Do not keep hammering Turbo.
3. **Once the failing task completes (on glm-5.1 or otherwise):** reset to **GLM-5-Turbo** as the default for the *next* subagent task. Do not stay pinned to glm-5.1 globally — each new task starts fresh on Turbo.
4. Track failure counts **per-task**, not globally. A new delegate_task call starts with a clean slate on GLM-5-Turbo.
5. If glm-5.1 also fails twice on the same task, stop delegating and handle the work in the main agent loop (or surface the blocker to the user).

**Why:** GLM-5-Turbo is the cost/latency-optimized path; glm-5.1 is the capability fallback. Switching only on repeated failure keeps us on the cheap path by default while preventing infinite retry loops on tasks Turbo can't handle.

---

## Project-Specific Rules

### Codebase Status (as of project start)
- `core/` — Rust backend: scaffold only (hello-world main.rs). Planned: 11-crate Cargo workspace
- `admin/` — Flutter scaffold (default counter app). Note: docs say Svelte 5 planned but Flutter is current
- `website/` — Astro 5 + TailwindCSS v4 scaffold. Only an ASCII art placeholder page
- `docs/` — Comprehensive planning docs (architecture, stack decisions, parity matrix, feature reference)

### Conventions
- Follow `CLAUDE.md` in project root for all development guidance
- Follow `docs/rust-conventions.md` for Rust coding standards (MSRV 1.85, workspace lint baseline)
- Use `just` commands from project root when available
- Check `docs/` before implementing — features are thoroughly documented there

### Tool Selection Guide for This Project

| Task Type | Preferred Tools |
|---|---|
| Explore Rust code | `read_file`, `search_files`, `terminal` (cargo check/clippy) |
| Explore TypeScript/Astro | `read_file`, `search_files`, `terminal` (bun run) |
| Explore Flutter | `read_file`, `search_files`, `terminal` (flutter) |
| Web research | `web_search` + `web_extract`, or `browser_navigate` |
| Read docs | `read_file` (for local docs/ files) |
| Parallel exploration | `delegate_task` with 2-3 tasks |
| Code generation | `write_file`, `patch` for edits |
| Running builds | `terminal` with appropriate timeout |
