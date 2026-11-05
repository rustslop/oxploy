# Oxploy admin

The web UI: a Vite and Svelte 5 single-page app, served as static files by the Oxploy binary.

It is deliberately simple. Read the rules in [`docs/plans/17-frontend.md`](../docs/plans/17-frontend.md) before adding to it.

```bash
bun install
bun run dev     # Vite on :5173; proxies /api and /ws to the core
bun run check   # typecheck
bun run test    # unit tests
bun run build
```
