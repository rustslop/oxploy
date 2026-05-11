# UI Parity (Hard Rule)

> The Oxploy admin SPA must be **visually 1:1** with Dokploy's web UI. Same layouts, same shadcn components, same component variants, same placement, same spacing, same iconography, same empty states, same dialog flows. The only differences allowed are the underlying framework (Svelte 5 instead of Next.js + React) and the data layer (TanStack Query/Form/Table instead of tRPC + react-hook-form).
>
> This is a hard rule. PRs that introduce a "cleaner" or "improved" UI variant get rejected on sight — we are reproducing Dokploy's surface, not redesigning it.

---

## Why this rule exists

1. **Migration ergonomics**: existing Dokploy users should be able to switch with zero re-learning. If a settings panel lives at the third tab of a sidebar in Dokploy, it lives there in Oxploy too.
2. **Documentation reuse**: Dokploy's screenshots, video tutorials, and community blog posts remain useful references.
3. **Bug-for-bug parity**: when Dokploy's UI does something subtle (a button enables only after both fields validate; a dialog returns to the previous step on cancel; a long log line wraps but the timestamp stays on its own line), we replicate it. Reinventing means re-discovering edge cases.
4. **Reviewable diffs**: with side-by-side screenshots, a reviewer can spot drift in seconds. Without the rule, every PR becomes a design discussion.

---

## What "1:1" means

| Aspect | Requirement |
|---|---|
| Page layout | Same primary regions (sidebar, header, content, drawer/panel) in the same positions |
| Component selection | Same shadcn primitive (`Button`, `Card`, `Dialog`, `Tabs`, `DropdownMenu`, `Sheet`, `Table`, etc.) |
| Component variant | Same `variant` (`default`, `outline`, `secondary`, `ghost`, `destructive`, `link`) and `size` |
| Spacing | Same Tailwind spacing scale (`gap-4`, `space-y-6`, `p-4`, etc. — match the class) |
| Typography | Same Tailwind text classes (`text-sm`, `font-medium`, etc.) |
| Iconography | Same icons via `@lucide/svelte` (Dokploy uses `lucide-react`; the icon set is identical, names match) |
| Color usage | Same semantic colors (`text-muted-foreground`, `bg-destructive`, etc.) |
| Empty states | Same illustration/text/CTA |
| Loading states | Same skeleton placement |
| Error states | Same toast/alert text and severity |
| Form layout | Same field order, same labels, same helper text, same validation messages |
| Table columns | Same column order, same column headers, same row actions |
| Dialog flow | Same step count, same primary/secondary actions, same "destructive" confirmations |
| Keyboard shortcuts | Same bindings (Alt+R refresh, Alt+L logs/deployments, etc.) |
| Responsive breakpoints | Same `sm`/`md`/`lg`/`xl` behavior |

What can differ:

- Reactivity primitives: Svelte 5 runes (`$state`, `$derived`, `$effect`) instead of React `useState`/`useMemo`/`useEffect`.
- Data fetching: TanStack Query for Svelte instead of tRPC client hooks.
- Form management: TanStack Form for Svelte + zod instead of react-hook-form + zod.
- Routing: svelte-spa-router instead of Next.js file-based routing (URL paths must remain identical — see `docs/parity-matrix.md` admin section).
- Component library: shadcn-svelte (built on bits-ui) instead of shadcn (built on Radix). The components are intentionally API-parallel; same names, same variant prop names.

---

## Where Dokploy's UI lives (vendored reference)

| Concern | Path |
|---|---|
| Pages (Next.js routes) | `dokploy/apps/dokploy/pages/` |
| Reusable components | `dokploy/apps/dokploy/components/` |
| shadcn primitives | `dokploy/apps/dokploy/components/ui/` |
| Forms | `dokploy/apps/dokploy/components/dashboard/.../*Form.tsx` |
| Tables | `dokploy/apps/dokploy/components/dashboard/.../*Table.tsx` (or inline using `@tanstack/react-table`) |
| Dialogs | `dokploy/apps/dokploy/components/dashboard/.../*Dialog.tsx` |
| Layouts | `dokploy/apps/dokploy/components/layouts/` |
| Tailwind config | `dokploy/apps/dokploy/tailwind.config.ts` |
| Global CSS | `dokploy/apps/dokploy/styles/globals.css` |
| `components.json` (shadcn config) | `dokploy/apps/dokploy/components.json` |

When implementing an Oxploy admin page, open the Dokploy file alongside it. Translation is mechanical:

| Dokploy (React) | Oxploy (Svelte 5) |
|---|---|
| `import { Button } from "@/components/ui/button"` | `import { Button } from "$lib/components/ui/button"` |
| `<Button variant="outline" onClick={fn}>` | `<Button variant="outline" onclick={fn}>` |
| `useState<string>("")` | `let value = $state("")` |
| `useMemo(() => derive(x), [x])` | `const v = $derived(derive(x))` |
| `useEffect(() => { ... }, [dep])` | `$effect(() => { ... ; dep })` |
| `useForm({ resolver: zodResolver(schema) })` | `createForm({ defaultValues, validators: { onChange: schema } })` (TanStack Form) |
| `useQuery({ queryKey, queryFn })` | `createQuery({ queryKey, queryFn })` (TanStack Query Svelte) |
| `useMutation({ mutationFn })` | `createMutation({ mutationFn })` |
| `<Dialog open={o} onOpenChange={fn}>` | `<Dialog.Root bind:open={o}>` (bits-ui idiom) |

Class names (Tailwind) copy verbatim — they are framework-agnostic.

---

## Required tooling (Hermes-native)

This project runs on **Hermes Agent + ZAI provider** (see `docs/runtime-hermes.md`). The verification workflow uses Hermes-native tools — not bigmodel.cn's platform tools, which are unreachable through this integration.

### 1. Browser tools (Hermes `browser_*`)

The Hermes browser toolset drives a real Chromium instance:

| Tool | Use for |
|---|---|
| `browser_navigate` | Go to a URL (Dokploy page or Oxploy admin route) |
| `browser_snapshot` | Take a full-page screenshot — saves the PNG locally |
| `browser_get_images` | Pull down image assets / icons referenced by the page |
| `browser_vision` | Send the current viewport directly to a vision model in one step |
| `browser_click`, `browser_type`, `browser_press` | Capture interaction states (hover, focus, click, keyboard) |
| `browser_scroll` | Reach below-the-fold content before snapshotting |
| `browser_back` | Restore prior route after exploratory navigation |
| `browser_console` | Inspect console errors / warnings during the snapshot |

Workflow per page:

1. Open Dokploy locally (vendored `dokploy/` dev server) — `browser_navigate` to its route.
2. `browser_snapshot` → save as `dokploy-{viewport}.png`.
3. Open the corresponding Oxploy admin page (running via `bun -C admin run dev`) — `browser_navigate` to its route.
4. `browser_snapshot` → save as `oxploy-{viewport}.png`.
5. Repeat for every viewport breakpoint Dokploy supports (`sm`, `md`, `lg`, `xl`, `2xl`).
6. Capture interaction states (hover, focus, active, disabled, error, loading, empty) by chaining `browser_click` / `browser_type` / `browser_press` before each `browser_snapshot`.

### 2. Vision diff (Hermes `vision_analyze`)

Hand both PNGs to `vision_analyze`. The model must:

1. Identify *structural* deltas: region positions, component selection, variant choice, spacing scale.
2. Identify *pixel-level* deltas: font weight, color shade, icon variant, border radius.
3. Produce a written checklist of differences (saved as `delta.md`).
4. Iterate the Svelte component until `vision_analyze` reports zero structural deltas and only acceptable rasterization differences (minor anti-aliasing variance between Chromium versions is fine).

> `browser_vision` is a one-shot alternative that combines snapshot + vision query against the live viewport — useful for quick checks but does not produce the persisted PNG that the parity artifact requires. Prefer `browser_snapshot` + `vision_analyze` for the official verification.

### 3. Concrete tool-call sequence

```
# Start both dev servers in the background
terminal (background): pnpm --filter=dokploy dev   # in dokploy/
terminal (background): bun -C admin run dev        # in admin/

# Per route, per viewport:
browser_navigate     → http://localhost:3000{dokploy-route}
browser_snapshot     → admin/__visual_parity__/{page}/dokploy-{viewport}.png
browser_navigate     → http://localhost:5173/#{oxploy-route}
browser_snapshot     → admin/__visual_parity__/{page}/oxploy-{viewport}.png

# Diff
vision_analyze       → both PNGs, prompt: "list structural/variant/spacing/icon/color deltas"
write_file           → admin/__visual_parity__/{page}/delta.md

# If deltas exist:
patch                → admin/src/pages/{page}.svelte
# (re-run snapshot + vision_analyze loop)

# Commit the artifacts (PNGs + delta.md) together with the .svelte change
```

For multi-page batches, consider `delegate_task` with up to 3 parallel subagents, each scoped to one page (toolsets `["browser", "vision", "file"]`). See `docs/runtime-hermes.md` for delegation rules.

### Workflow summary

```
For each admin page or component being ported:

  1. Open the Dokploy upstream file (dokploy/apps/dokploy/...).
  2. Identify shadcn components used and their variants.
  3. Open the equivalent shadcn-svelte component in admin/src/lib/components/ui/.
     Add it via `bunx shadcn-svelte add <name>` if missing.
  4. Translate the JSX to Svelte 5 runes following the table above.
     Copy Tailwind class strings verbatim.
  5. Ensure both dev servers are running (terminal, background).
  6. browser_navigate + browser_snapshot for both URLs at all breakpoints.
  7. vision_analyze → diff. Iterate until clean.
  8. Save artifacts under admin/__visual_parity__/{page}/
     (dokploy-*.png + oxploy-*.png + delta.md).
  9. Commit the parity artifacts with the component change.
```

The `__visual_parity__` directory is checked into git so reviewers can compare without re-running the screenshot pipeline.

---

## When Dokploy UI is wrong

Sometimes Dokploy ships a UI bug or a confusing interaction. Two options:

1. **Replicate the bug, file an upstream issue, fix it later in lockstep.** Default choice. Maintains parity; lets us merge upstream improvements.
2. **Fix it in Oxploy with a divergence note.** Only acceptable if the Dokploy behavior is actively user-hostile (data loss, irreversible destructive action without confirmation). Document the divergence in `docs/ui-divergence.md` (created on first divergence) with: Dokploy file path, Dokploy line numbers, Oxploy fix description, screenshot of both.

Option 1 is the strong default. "I think this looks better" is not a reason to diverge.

---

## Component coverage table (seed)

This is the list of shadcn-svelte components the admin needs, derived from Dokploy's `components/ui/` directory. Each must be installed via `bunx shadcn-svelte add <name>` before its first use.

| Component | Dokploy file | shadcn-svelte name |
|---|---|---|
| Button | `dokploy/apps/dokploy/components/ui/button.tsx` | `button` |
| Card | `card.tsx` | `card` |
| Dialog | `dialog.tsx` | `dialog` |
| AlertDialog | `alert-dialog.tsx` | `alert-dialog` |
| Sheet | `sheet.tsx` | `sheet` |
| Drawer | `drawer.tsx` | `drawer` |
| Popover | `popover.tsx` | `popover` |
| HoverCard | `hover-card.tsx` | `hover-card` |
| Tooltip | `tooltip.tsx` | `tooltip` |
| DropdownMenu | `dropdown-menu.tsx` | `dropdown-menu` |
| ContextMenu | `context-menu.tsx` | `context-menu` |
| NavigationMenu | `navigation-menu.tsx` | `navigation-menu` |
| Menubar | `menubar.tsx` | `menubar` |
| Tabs | `tabs.tsx` | `tabs` |
| Accordion | `accordion.tsx` | `accordion` |
| Collapsible | `collapsible.tsx` | `collapsible` |
| Form | `form.tsx` | (provided by TanStack Form integration) |
| Input | `input.tsx` | `input` |
| Textarea | `textarea.tsx` | `textarea` |
| Select | `select.tsx` | `select` |
| Combobox / Command | `command.tsx` | `command` |
| Checkbox | `checkbox.tsx` | `checkbox` |
| RadioGroup | `radio-group.tsx` | `radio-group` |
| Switch | `switch.tsx` | `switch` |
| Slider | `slider.tsx` | `slider` |
| Toggle / ToggleGroup | `toggle.tsx`, `toggle-group.tsx` | `toggle`, `toggle-group` |
| Label | `label.tsx` | `label` |
| Badge | `badge.tsx` | `badge` |
| Avatar | `avatar.tsx` | `avatar` |
| Separator | `separator.tsx` | `separator` |
| Skeleton | `skeleton.tsx` | `skeleton` |
| Progress | `progress.tsx` | `progress` |
| ScrollArea | `scroll-area.tsx` | `scroll-area` |
| Resizable | `resizable.tsx` | `resizable` |
| AspectRatio | `aspect-ratio.tsx` | `aspect-ratio` |
| Calendar / DatePicker | `calendar.tsx` | `calendar` (uses `@internationalized/date`) |
| Pagination | `pagination.tsx` | `pagination` |
| Breadcrumb | `breadcrumb.tsx` | `breadcrumb` |
| Alert | `alert.tsx` | `alert` |
| Toast / Sonner | `sonner.tsx` | `sonner` |
| Table | `table.tsx` | `table` (header components; rows wired via TanStack Table) |
| Sidebar | `sidebar.tsx` | `sidebar` |

Add new rows when Dokploy adds new components.

---

## Verification gates

A PR that touches `admin/src/` must include:

1. The `__visual_parity__/{page-name}/` directory with both screenshots and the delta markdown.
2. A note in the PR description: "Visual parity verified against `dokploy/apps/dokploy/pages/{path}` at viewports sm/md/lg/xl/2xl."
3. Zero structural deltas reported by the vision MCP comparison.
4. `bun -C admin run check` clean.
5. `bun -C admin run lint` clean.

Reviewers spot-check by:
1. Opening the two screenshots side by side.
2. Diffing the new Svelte component against the Dokploy `.tsx` file (Tailwind classes should be near-identical).
3. Running the local admin and Dokploy dev servers and clicking through.

---

## Anti-patterns

- "I removed this section because it seemed redundant." Reject.
- "I added a quick filter at the top because users might want it." Reject.
- "I changed `Sheet` to `Dialog` because it felt better on mobile." Reject — Dokploy's choice stands.
- "I used a different icon because Lucide doesn't have it." Investigate first; the icon almost certainly exists. If genuinely missing, raise it before substituting.
- "The screenshot pipeline is annoying so I skipped it." Reject; the workflow is the gate.

---

## Out of scope (this rule does NOT cover)

- The marketing website (`website/`) — that's a separate Astro project with its own design.
- Third-party dashboards we embed (Traefik dashboard, Grafana panels) — those keep their native UI.
- Email templates — the rendering target is mail clients, not the admin SPA.
- The CLI (`oxploy ...`) — text UI, not graphical.
