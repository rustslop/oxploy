# Oxploy

A self-hosted deployment platform in Rust: every feature of [Dokploy](https://dokploy.com) and [Coolify](https://coolify.io), then the features of [Komodo](https://komo.do), [Pier](https://pier.team), [Temps](https://temps.sh) and [Ployer](https://github.com/nusendra/ployer), in one binary, with a deliberately simple frontend.

> **Status: not ready for use.** A clean install can deploy an app on one server, but remote servers, resource limits and much else are not done. Start with the [master plan](docs/README.md), which shows exactly what works, what does not, and what comes next.

## Layout

| Path | Purpose |
|---|---|
| `core/` | Rust workspace: API, jobs, CLI |
| `admin/` | Svelte web UI, served as static files by the binary |
| `website/` | Marketing site (Astro), separate from the product |
| `docs/` | [Master plan](docs/README.md), sub-plans, decisions, evidence |
| `core/crates/oxploy-e2e/` | End-to-end runner and scenarios: `just e2e` (P01.S02, P01.S03) |
| `scripts/` | Plan checker, live smoke test, reference sync |
| `ref/` | Reference projects, ignored by git. Get them with `scripts/sync_refs.sh` |

## Develop

You need Rust (pinned in `core/rust-toolchain.toml`), [Bun](https://bun.sh), Docker and Python 3.

```bash
just install
```

```bash
just dev
```

```bash
just test
```

```bash
just check
```

Check the real binary end to end, on a throwaway Docker-in-Docker host:

```bash
cd core && cargo build -p oxploy-cli && cd .. && OXPLOY_BIN=core/target/debug/oxploy scripts/smoke.sh
```

Validate the plan, or see what is ready to work on:

```bash
python3 scripts/check_plan.py
```

```bash
python3 scripts/check_plan.py --next
```

## Contributing

Read the [engineering rules](docs/engineering.md). Work comes from the [master plan](docs/README.md), one step at a time. A feature is done when it works on a clean install, not when its route exists.

## License

[Apache-2.0](LICENSE). Parts of this software are translated from [Dokploy](https://github.com/Dokploy/dokploy); see [NOTICE](NOTICE).
