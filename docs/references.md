# Reference projects

These live in `ref/`, which git ignores. Run `scripts/sync_refs.sh` to get them at the pinned commits. They are for reading only: never build or run them from this repo.

**Not legal advice.** These rules are a sensible engineering default. Get a lawyer's view before selling Oxploy.

| Project | Pinned commit | Date | Language | License | What we may do |
|---|---|---|---|---|---|
| [Dokploy](https://github.com/Dokploy/dokploy) | `fe9ae2a7db` | 2026-11-04 | TypeScript | Apache-2.0, except `/proprietary` | Reuse with attribution outside `/proprietary`. **`/proprietary` is source-available: do not read it to copy or translate** |
| [Coolify](https://github.com/coollabsio/coolify) | `8cbc55b3ca` | 2026-11-04 | PHP | Apache-2.0 | Reuse with attribution, including service templates |
| [Temps](https://github.com/gotempsh/temps) | `46aa31f3f1` | 2026-11-04 | Rust | MIT or Apache-2.0 | Reuse with attribution |
| [Ployer](https://github.com/nusendra/ployer) | `4fba4409f5` | 2026-10-30 | Rust | MIT (per `Cargo.toml`; no LICENSE file) | Ideas now. Confirm the license before copying code |
| [Komodo](https://github.com/moghtech/komodo) | `780ac68b99` | 2026-09-01 | Rust | GPL-3.0 | **Ideas only. No code** |
| [Pier](https://github.com/joveptesg/Pier) | `cc613fb416` | 2026-10-24 | Rust | AGPL-3.0 | **Ideas only. No code or templates** |

Dokploy's `/proprietary` directories are `apps/dokploy/server/api/routers/proprietary`, `apps/dokploy/components/proprietary` and `packages/server/src/services/proprietary`. They cover audit logs, custom roles, forward auth, license keys, SCIM, SSO and whitelabel. See [D-12](decisions.md#locked-decisions).

## What each project teaches

| Project | Size | Take from it | Do not take |
|---|---|---|---|
| **Dokploy** | 647 tRPC procedures, 58 tables | The primary feature list. Swarm options, Traefik layout, per-procedure surface | Its four-app design (Next.js, Hono API, schedules, Go monitoring). One binary is simpler |
| **Coolify** | 338 API routes, 102 actions, 72 jobs, 74 models, 353 service templates | Standalone Docker runtime, destinations, magic variables, cloud provisioning, log drains, DNS management, secret managers, status reconciliation | Laravel's job design, or its PHP-heavy deploy job as a single file |
| **Temps** | About 2M lines, 100+ crates | Features in P20 to P26: analytics, errors, traces, status pages, email, KV, blob, flags, edge rules, sandboxes, AI. Importers for P18 and P22. `temps-mcp-server` for P16. Its feature maturity labels | Its own proxy on the request path, unless [O-8](decisions.md#open-decisions) changes. Its ClickHouse dependency, unless [O-7](decisions.md#open-decisions) changes |
| **Ployer** | About 16k lines, 8 crates | Proof that small works. Its Caddy and Cloudflare handling, `nip.io` fallback, TLS ask endpoint and health monitor | Nothing further: its features are all mapped |
| **Komodo** | About 70k lines, plus 35k of client types | The features of P20: procedures, actions, resource sync. The outbound agent model in P21. Builds as a resource, user groups, global variables | Its code (GPL) |
| **Pier** | About 72k lines | Features in P21 and P22: mesh, federation, data editor, npm registry. Emergency export. Its 20 to 40 MB idle RAM target, as a budget. Builder memory warnings. The panel self-update design | Its code and templates (AGPL). SQLite, see [D-09](decisions.md#locked-decisions) |

**Features are not code.** Building a feature because Komodo or Pier has one is fine. Copying or translating their code is not. For these two, design from public docs and API names, and write the code from scratch.

## Updating

1. Run `scripts/sync_refs.sh --latest`.
2. Run `python3 scripts/check_plan.py`. It lists any reference unit that is not yet mapped.
3. For each one, add a row to [upstream-coverage.md](status/upstream-coverage.md) and a feature row in the right plan.
4. Update the pinned commits in this file and in `scripts/sync_refs.sh`.

Upstream moves daily, so do this before each release (P18.S08) and at least monthly.
