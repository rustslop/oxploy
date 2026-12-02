# Engineering rules

Short on purpose. CI should enforce these wherever it can.

## Definition of done

A feature is ✅ only when all of these are true:

1. The route, job and infrastructure code exist and are wired together.
2. A test proves the behaviour against the real thing: real Postgres, and real Docker for anything touching containers.
3. Its E2E scenario passes, if it has one.
4. It works on a clean install, not only on a machine with leftover state.
5. It can be used from the UI, or the UI step is recorded in [P17](plans/17-frontend.md).
6. Its row in the plan is updated, in the same PR.

## Order of work: implement first, verify at the end

Until the first full verification pass, the steps are implemented first and verified afterwards ([D-21](decisions.md#locked-decisions)). This changes the order of work, not what ✅ means.

1. Implement the step's **Do** text. Where it asks for a failing test first, a live run or a proof, leave that part for the verification pass.
2. Before committing, the whole workspace must compile, with every test target, and pass clippy: `cargo check --workspace --all-targets` and `cargo clippy --workspace --all-targets -- -D warnings`.
3. Mark each feature the step delivers 🟡 with the gap "implemented in `<commit>`, not yet verified", and add one line to the step's section:

```markdown
- **Implemented:** 2026-12-02. Verification is deferred to the final pass (D-21).
```

4. Steps that depend on an implemented step can start. `python3 scripts/next_steps.py --implemented` lists what the verification pass still owes.

In the verification pass, each implemented step gets its failing test, its **Verify** command on the real thing, and its fix. Only then does its row become ✅ and the line go away.

## Working through a plan

1. Pick the next step whose dependencies are all done, following the order in the [master index](README.md).
2. Until the verification pass, follow [the order above](#order-of-work-implement-first-verify-at-the-end) instead of the next two points.
3. Write the failing test from its **Acceptance** line first.
4. Build it, and run its **Verify** command.
5. Change the feature rows to ✅, with evidence and `—` as the step.
6. Run `python3 scripts/check_plan.py --write`, and commit the result with the code.

If you find a bug or a missing upstream feature along the way, add a row. Do not leave it in a chat or a TODO comment.

### Blocked steps

A step can need something the machine doing the work does not have: Docker, push access, a server. When only part of a step is stuck, finish the rest and move the stuck part into a new small step with its own row. Then mark the step that is stuck with one line in its plan section:

```markdown
- **Blocked:** docker: the E2E runner has never run against a real Docker daemon
```

The category comes first (`docker`, `push`, `stashes`, `hardware`), so a change can be matched to the steps it unblocks. `scripts/check_plan.py` ignores the line. `python3 scripts/next_steps.py` lists the `ready` steps, the `blocked` ones with their reason, and the `relaxed` ones: steps that wait only on blocked steps, so they can be built ahead of them and re-verified later.

## Rust

- `#![deny(unsafe_code)]` in every crate.
- `thiserror` in libraries. `anyhow` only in `oxploy-cli`.
- Handlers return `Result<T, ApiError>`, which becomes RFC 9457 problem+json. Internal details never reach the client.
- No `unwrap` or `expect` outside tests and startup.
- Use enums and `match` for closed sets: builders, runtimes, proxies, cloud providers, database engines.
- Keep `oxploy-domain` pure. No I/O in it.
- `#[instrument]` on public async functions, with structured fields.
- Explicit `db.begin()` for multi-table writes.
- Comment the cancellation safety of each `select!` arm.
- Migrations are append-only.
- A dependency that no target loads fails the build: `cargo::unused_dependencies` is `deny` in the workspace `[lints]`, and the `check` job of CI runs `scripts/unused_dependencies.py`, which reads rustc's own list for what that lint cannot see: a dependency another dependency already pulls in, and `[dev-dependencies]` (P00.S16, REP-027; P00.S20, REP-033). A crate lists what its own code uses.

## API

- Mutating requests use `#[serde(deny_unknown_fields)]`.
- Unimplemented work returns `501`, never a fake success.
- Long work returns `202` with a job id.
- Every route has an OpenAPI annotation and a permission check, or is on the public allow-list.
- Keep JSON field names in `snake_case`. Enum values are lowercase strings.

## Security

- User input reaches a process only through `Command::arg`.
- Paths go through `SafePath`.
- New secret columns are encrypted, or the exception is written down (P15.S03).
- Never log tokens, passwords, keys or env values.
- Destructive actions need an explicit confirm field in the request.

## Tests

- A bug fix starts with a failing test.
- Tests run on Postgres, not SQLite.
- A flaky test is a bug. Quarantine it with `#[ignore]` and an issue link; never just re-run it.
- Test against behaviour, not against the shape of a struct. A test that only proves a request deserializes does not count as evidence for a feature.
- A database test begins with `if skip_without_database().await { return; }`. Where there is no database it goes unrun and the run says why on stderr, instead of failing. CI sets `OXPLOY_TEST_REQUIRE_DATABASE=1`, so there it fails instead.

## Frontend

See the rules in [P17](plans/17-frontend.md). In short: one table and one form from shared components, with no new dependencies and no parity work.

## Reference code

See [references](references.md). Never copy GPL, AGPL or Dokploy `/proprietary` code. Credit reused Apache or MIT code in `NOTICE`.

## Commands

```bash
just dev          # website + core + admin
just test         # cargo test + admin tests
just check        # clippy -D warnings + fmt --check + admin check
```

```bash
just e2e smoke    # end-to-end check on a throwaway Docker-in-Docker host
```

```bash
python3 scripts/check_plan.py          # validate the plan
```

```bash
python3 scripts/check_plan.py --write  # regenerate the scoreboard
```

```bash
python3 scripts/next_steps.py          # ready, blocked and relaxed steps
```

```bash
scripts/sync_refs.sh                   # clone reference projects into ref/
```
