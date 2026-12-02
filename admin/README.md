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

## Browser tests

`e2e/` holds one Playwright smoke per page group of the SPA (P01.S05). The suite is small on purpose: the frontend is meant to stay simple, and a new page group gets one spec of its own.

```bash
bunx playwright install        # once: the browser the suite runs in
bunx playwright test           # all of them, against a clean Oxploy the suite starts itself
bunx playwright test compose   # the specs whose file name contains the word
```

The suite does not use the dev server. `bunx playwright test` starts the E2E stack itself, through `just e2e --stack`: a clean install of the real server on a throwaway Docker-in-Docker host, with an admin, a project and the built SPA. So it needs Docker, `just`, `cargo` (or `CARGO`) and `bun`. The specs have five minutes (`globalTimeout` in `playwright.config.ts`), and CI caps their step at the same.

- `e2e/stack.ts`: where the stack is and how to sign in, from the line the runner printed when the stack was ready. A spec that is run without a stack says so.
- `e2e/setup.ts`: signs the admin in once; every other spec starts signed in.
- `e2e/service.ts`: opens a service's page the way a user does, from the projects page.
- `tests/e2e-stack.test.ts`: keeps the config's regex to the line the runner prints.
- `tests/e2e-sign-in.test.ts`: keeps a sign-in's wait whole. A spec that types the password holds, when it waits for the dashboard, the config's whole timeout besides the wait, and waits 30 s.
