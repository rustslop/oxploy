# Test Parity Matrix — Dokploy → Oxploy (Rust)

> Every Dokploy `__test__/**/*.test.ts` file maps to a Rust test target. Implementers must port each test case-for-case, then add the property/fuzz/integration tests in section 2 to clear the 110 % bar.
>
> Path conventions: same as `parity-matrix.md`.

---

## 1. Direct mapping (48 tests)

### Compose subsystem (24 tests)

| Dokploy test | Rust target | Crate | Kind |
|---|---|---|---|
| `dokploy:apps/dokploy/__test__/compose/compose.test.ts` | `compose::root::tests` | `oxploy-domain` | unit |
| `dokploy:apps/dokploy/__test__/compose/config/config.test.ts` | `compose::configs::tests::main` | `oxploy-domain` | unit |
| `dokploy:apps/dokploy/__test__/compose/config/config-root.test.ts` | `compose::configs::tests::root` | `oxploy-domain` | unit |
| `dokploy:apps/dokploy/__test__/compose/config/config-service.test.ts` | `compose::configs::tests::service` | `oxploy-domain` | unit |
| `dokploy:apps/dokploy/__test__/compose/domain/host-rule-format.test.ts` | `traefik::domain::tests::host_rule` | `oxploy-traefik` | unit |
| `dokploy:apps/dokploy/__test__/compose/domain/labels.test.ts` | `traefik::application::tests::labels` | `oxploy-traefik` | unit |
| `dokploy:apps/dokploy/__test__/compose/domain/network-root.test.ts` | `compose::root_network::tests::with_domain` | `oxploy-domain` | unit |
| `dokploy:apps/dokploy/__test__/compose/domain/network-service.test.ts` | `compose::network::tests::with_domain` | `oxploy-domain` | unit |
| `dokploy:apps/dokploy/__test__/compose/network/network.test.ts` | `compose::network::tests::main` | `oxploy-domain` | unit |
| `dokploy:apps/dokploy/__test__/compose/network/network-root.test.ts` | `compose::root_network::tests::main` | `oxploy-domain` | unit |
| `dokploy:apps/dokploy/__test__/compose/network/network-service.test.ts` | `compose::network::tests::service` | `oxploy-domain` | unit |
| `dokploy:apps/dokploy/__test__/compose/secrets/secret.test.ts` | `compose::secrets::tests::main` | `oxploy-domain` | unit |
| `dokploy:apps/dokploy/__test__/compose/secrets/secret-root.test.ts` | `compose::secrets::tests::root` | `oxploy-domain` | unit |
| `dokploy:apps/dokploy/__test__/compose/secrets/secret-services.test.ts` | `compose::secrets::tests::services` | `oxploy-domain` | unit |
| `dokploy:apps/dokploy/__test__/compose/service/service.test.ts` | `compose::service::tests::main` | `oxploy-domain` | unit |
| `dokploy:apps/dokploy/__test__/compose/service/service-container-name.test.ts` | `compose::service::tests::container_name` | `oxploy-domain` | unit |
| `dokploy:apps/dokploy/__test__/compose/service/service-depends-on.test.ts` | `compose::service::tests::depends_on` | `oxploy-domain` | unit |
| `dokploy:apps/dokploy/__test__/compose/service/service-extends.test.ts` | `compose::service::tests::extends` | `oxploy-domain` | unit |
| `dokploy:apps/dokploy/__test__/compose/service/service-links.test.ts` | `compose::service::tests::links` | `oxploy-domain` | unit |
| `dokploy:apps/dokploy/__test__/compose/service/service-names.test.ts` | `compose::service::tests::names` | `oxploy-domain` | unit |
| `dokploy:apps/dokploy/__test__/compose/service/service-volumes-from.test.ts` | `compose::service::tests::volumes_from` | `oxploy-domain` | unit |
| `dokploy:apps/dokploy/__test__/compose/volume/volume.test.ts` | `compose::volume::tests::main` | `oxploy-domain` | unit |
| `dokploy:apps/dokploy/__test__/compose/volume/volume-2.test.ts` | `compose::volume::tests::edge_cases` | `oxploy-domain` | unit |
| `dokploy:apps/dokploy/__test__/compose/volume/volume-root.test.ts` | `compose::volume::tests::root` | `oxploy-domain` | unit |
| `dokploy:apps/dokploy/__test__/compose/volume/volume-services.test.ts` | `compose::volume::tests::services` | `oxploy-domain` | unit |

### Deploy paths (4 tests)

| Dokploy test | Rust target | Crate | Kind |
|---|---|---|---|
| `dokploy:apps/dokploy/__test__/deploy/application.command.test.ts` | `core:crates/oxploy-jobs/tests/deploy_application_command.rs` | `oxploy-jobs` | integration |
| `dokploy:apps/dokploy/__test__/deploy/application.real.test.ts` | `core:crates/oxploy-jobs/tests/deploy_application_real.rs` | `oxploy-jobs` | integration (testcontainers: Postgres + dind) |
| `dokploy:apps/dokploy/__test__/deploy/github.test.ts` | `core:crates/oxploy-providers/tests/github_clone.rs` | `oxploy-providers` | integration (wiremock against `api.github.com`) |
| `dokploy:apps/dokploy/__test__/deploy/soft-serve.test.ts` | `core:crates/oxploy-providers/tests/soft_serve.rs` | `oxploy-providers` | integration (testcontainers: `charmcli/soft-serve`) |

### Cluster (1 test)

| Dokploy test | Rust target | Crate | Kind |
|---|---|---|---|
| `dokploy:apps/dokploy/__test__/cluster/upload.test.ts` | `core:crates/oxploy-infra/src/cluster/upload_tests.rs` | `oxploy-infra` | unit |

### Drop / zip-upload (1 test)

| Dokploy test | Rust target | Crate | Kind |
|---|---|---|---|
| `dokploy:apps/dokploy/__test__/drop/drop.test.ts` | `core:crates/oxploy-infra/tests/drop_zip_upload.rs` | `oxploy-infra` | integration (uses fixture zips under `tests/fixtures/zips/`) |

### Environment resolver (4 tests)

| Dokploy test | Rust target | Crate | Kind |
|---|---|---|---|
| `dokploy:apps/dokploy/__test__/env/environment.test.ts` | `env_resolver::tests::main` | `oxploy-domain` | unit |
| `dokploy:apps/dokploy/__test__/env/environment-access-fallback.test.ts` | `env_resolver::tests::access_fallback` | `oxploy-domain` | unit |
| `dokploy:apps/dokploy/__test__/env/shared.test.ts` | `env_resolver::tests::shared` | `oxploy-domain` | unit |
| `dokploy:apps/dokploy/__test__/env/stack-environment.test.ts` | `env_resolver::tests::stack` | `oxploy-domain` | unit |

### Permissions (4 tests)

| Dokploy test | Rust target | Crate | Kind |
|---|---|---|---|
| `dokploy:apps/dokploy/__test__/permissions/check-permission.test.ts` | `permissions::tests::check` | `oxploy-domain` | unit |
| `dokploy:apps/dokploy/__test__/permissions/enterprise-only-resources.test.ts` | `permissions::tests::enterprise` | `oxploy-domain` | unit |
| `dokploy:apps/dokploy/__test__/permissions/resolve-permissions.test.ts` | `permissions::tests::resolve` | `oxploy-domain` | unit |
| `dokploy:apps/dokploy/__test__/permissions/service-access.test.ts` | `permissions::tests::service_access` | `oxploy-domain` | unit |

### Requests (1 test)

| Dokploy test | Rust target | Crate | Kind |
|---|---|---|---|
| `dokploy:apps/dokploy/__test__/requests/request.test.ts` | `core:crates/oxploy-api/tests/api_request.rs` | `oxploy-api` | integration (axum `TestServer`) |

### Server (1 test)

| Dokploy test | Rust target | Crate | Kind |
|---|---|---|---|
| `dokploy:apps/dokploy/__test__/server/mechanizeDockerContainer.test.ts` | `core:crates/oxploy-infra/tests/mechanize_container.rs` | `oxploy-infra` | integration (testcontainers: dind) |

### Templates (2 tests)

| Dokploy test | Rust target | Crate | Kind |
|---|---|---|---|
| `dokploy:apps/dokploy/__test__/templates/config.template.test.ts` | `templates::tests::config` | `oxploy-templates` | unit |
| `dokploy:apps/dokploy/__test__/templates/helpers.template.test.ts` | `templates::tests::helpers` | `oxploy-templates` | unit |

### Traefik (2 tests)

| Dokploy test | Rust target | Crate | Kind |
|---|---|---|---|
| `dokploy:apps/dokploy/__test__/traefik/traefik.test.ts` | `core:crates/oxploy-traefik/tests/generator.rs` | `oxploy-traefik` | unit + insta snapshots |
| `dokploy:apps/dokploy/__test__/traefik/server/update-server-config.test.ts` | `core:crates/oxploy-traefik/tests/update_server_config.rs` | `oxploy-traefik` | unit + insta snapshots |

### Utils (1 test)

| Dokploy test | Rust target | Crate | Kind |
|---|---|---|---|
| `dokploy:apps/dokploy/__test__/utils/backups.test.ts` | `core:crates/oxploy-jobs/tests/backups.rs` | `oxploy-jobs` | unit |

### WebSocket (2 tests)

| Dokploy test | Rust target | Crate | Kind |
|---|---|---|---|
| `dokploy:apps/dokploy/__test__/wss/readValidDirectory.test.ts` | `ws::util::tests::read_valid_directory` | `oxploy-api` | unit |
| `dokploy:apps/dokploy/__test__/wss/utils.test.ts` | `ws::util::tests::main` | `oxploy-api` | unit |

### Vitest setup file (not a test, but a parity reference)

| Dokploy file | Rust analogue |
|---|---|
| `dokploy:apps/dokploy/__test__/setup.ts` | `core:crates/oxploy-test-support/src/setup.rs` (testcontainers fixtures, env defaults) |
| `dokploy:apps/dokploy/__test__/vitest.config.ts` | (no analogue — `cargo test` uses `Cargo.toml` `[dev-dependencies]` and `[test]` sections) |

**Total mapped: 48 ✓** (matches `find dokploy/apps/dokploy/__test__ -name '*.test.ts' | wc -l`).

---

## 2. Added beyond Dokploy (the +10 %)

These are net-new tests Rust enables that the TS suite does not have. Each is mandatory for the 110 % bar.

### A1. Compose YAML round-trip (proptest)
`oxploy-domain::compose::tests::roundtrip_proptest`. Property: for any non-pathological `Compose` value generated by `proptest`, `serde_yaml::from_str(serde_yaml::to_string(&c)?)? == c`. Catches asymmetric serializers and silent field drops.

### A2. Env resolver termination & cycle detection (proptest)
`oxploy-domain::env_resolver::tests::termination_proptest`. Property: any reference graph without a cycle terminates in ≤ N steps where N is the number of vars; any graph with a cycle returns `EnvResolverError::Cycle`. Random graph generation via `proptest::sample::Index`.

### A3. Traefik file snapshot tests (insta)
`oxploy-traefik/tests/snapshots/`. One `assert_yaml_snapshot!` per representative app archetype: HTTPS with Let's Encrypt, HTTPS with custom cert, HTTP-only with redirect-to-HTTPS, basicAuth-protected, IP-allowlisted, multi-domain, multi-router, compose-with-many-services. Snapshots are reviewed in PRs.

### A4. Provider HTTP recordings (wiremock)
`oxploy-providers/tests/recorded/`. Frozen request-response pairs for every API call we make against GitHub, GitLab, Gitea, Bitbucket. Generated by hitting real APIs once with `wiremock::MockServer::start()` capture, then committed. Refresh quarterly.

### A5. End-to-end deploy (testcontainers)
`oxploy-jobs/tests/e2e_nixpacks_deploy.rs`. Spins Postgres + Docker-in-Docker, runs migrations, seeds an org/project/server, enqueues a `DeployJob` for a tiny Nixpacks app (`https://github.com/railwayapp/nixpacks-rust-rocket-example`), waits for the Swarm task to reach `Running`, asserts an HTTP 200 via the Traefik file router. ~60 s wall time; gated behind `cargo test --features e2e`.

### A6. Argon2 verify timing (constant-time)
`oxploy-auth/tests/argon2_timing.rs`. Measures wall-clock variance of `verify_password(stored, candidate)` across 10 000 candidates; asserts the standard deviation is below the per-iteration cost. Catches accidental short-circuit branches.

### A7. Session token entropy
`oxploy-auth/tests/session_entropy.rs`. Generates 1 000 000 session tokens, asserts byte-frequency distribution is within 0.1 % of uniform via chi-square test. Catches a downgraded `rand::thread_rng()` swap.

### A8. Path-traversal fuzz
`oxploy-domain/tests/path_fuzz.rs`. `proptest` generates strings; asserts `DokployPath::parse(s)` rejects any string containing `..`, `\0`, `\x00`, or escaping its allowed root.

### A9. Concurrent deploy advisory lock
`oxploy-jobs/tests/concurrent_deploy_lock.rs`. Spawns N (default 8) workers racing for the same `server_id`. Asserts exactly one is in `running` state at any time and that all N eventually complete in serial.

### A10. RBAC matrix (snapshot)
`oxploy-auth/tests/rbac_matrix.rs`. Generates the cartesian product of `Role × Action × ResourceKind` (~3 × ~30 × ~10 = ~900 cases), serializes the allow/deny verdict, snapshots it via `insta::assert_yaml_snapshot!`. Any unintended permission widening or narrowing causes a snapshot diff in PRs.

---

## 3. Test infra & conventions

- **Framework**: `cargo test` is the baseline. `cargo nextest run --workspace` for parallel execution and JUnit output.
- **Fixtures**: `core:crates/oxploy-test-support/` exposes `TestDb`, `TestServer`, `FakeDocker`, seed builders. dev-dep only; never reachable from production binaries.
- **testcontainers**: Postgres (`postgres:16-alpine`), dind (`docker:dind`), soft-serve (`charmcli/soft-serve`). Container reuse via `TESTCONTAINERS_REUSE` is fine on a workstation; CI runs fresh.
- **wiremock**: `MockServer` per test; never global. Recorded fixtures stored as JSON under `tests/fixtures/recorded/{provider}/`.
- **insta**: snapshots reviewed via `cargo insta review` in the developer loop. CI is `cargo insta test --check`.
- **proptest**: default 256 cases, regression file checked in (`proptest-regressions/`).
- **Determinism**: all randomness in tests must be seeded. `rand::SeedableRng::seed_from_u64(test_seed())`. CI logs the seed on failure.
- **Coverage**: `cargo llvm-cov --workspace --html`. Target ≥ 85 % line coverage on `oxploy-domain` and `oxploy-auth`; ≥ 70 % elsewhere. Coverage is *not* the goal — parity is — but a falling number signals dropped tests.
- **No flaky tests**: a flake is a bug. Quarantine via `#[ignore]` with a tracking issue in the comment, not via "rerun".

---

## 4. CI gates

A green PR must pass:

```bash
cargo fmt --check
cargo clippy --workspace --all-targets -- -D warnings
cargo nextest run --workspace
cargo nextest run --workspace --features e2e   # gated, only on PRs touching deploy paths
cargo deny check
cargo audit
cargo udeps  # nightly-only; informational on stable
cargo insta test --check
bun -C admin run check
bun -C admin run lint
bun -C admin run test
```

Counts (verifiable):

```bash
find dokploy/apps/dokploy/__test__ -name '*.test.ts' | wc -l   # 48
```

The 10 added tests live under `core:crates/oxploy-*/tests/` and `core:crates/oxploy-domain/src/**/tests.rs`; counted via `grep -r '#\[test\]' core/crates/ | wc -l` they should sum to ≥ 48 (Dokploy parity) + 10 (added) = ≥ 58 distinct test functions, with parameterised `rstest` cases pushing the actual `cargo test` invocation count substantially higher.
