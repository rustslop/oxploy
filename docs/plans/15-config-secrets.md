# P15 — Environment variables and secrets

**Depends on:** P00, P01, P02, P03

**Goal:** variables at every level, kept secret, with outside secret managers as an option.

**Done means:** a secret from an external manager reaches a running container and never appears in a log.

## Feature status

| ID | Feature | Src | Status | Evidence / gap | Step |
|---|---|---|---|---|---|
| ENV-001 | Project, environment and service variables | DC | ✅ | Live on Linux in scripts/smoke.sh at service level. Project and environment levels merge in `core/crates/oxploy-jobs/src/deploy.rs`, and are covered by code and tests only | — |
| ENV-002 | References with cycle detection | D | ✅ | `${{project.X}}`, `${{environment.X}}`, `${{X}}` in the same file | — |
| ENV-003 | Preview-only variables | DC | ✅ | `preview_env` column | — |
| ENV-004 | Team and server level variables | C | ✅ | `cargo test -p oxploy-domain env_` passes 11 tests including `env_team_and_server_scoped_references`, `env_bare_name_precedence_service_environment_project_server_team` and `env_cycle_across_team_and_server_scopes`; on real Postgres `env_var_affected_lists_team_and_server_apps_and_marks_redeploy` passes, proving a changed server variable lists its applications, a team variable is hidden by the server variable of the same key, and the redeploy mark is set and cleared. The page that lists who is affected is P17.S09. | — |
| ENV-005 | Build-time and runtime flags per variable | C | ✅ | `just e2e env_flags` passes on the Docker test bed: the build-only value is in the built page and absent from the service environment, the runtime-only value reaches the container and not the build, the shared value both, and the neither-flagged value nowhere. | — |
| ENV-006 | Multiline and literal values | C | ✅ | `env_multiline_and_literal_values_survive_a_round_trip` passes in oxploy-domain (double-quoted multiline and single-quoted literal round-trip through `parse_env_text` and `format_env_text`), and the sealed-blob tests in oxploy-infra pass on real Postgres. | — |
| ENV-007 | Variable-level API with bulk update | C | ✅ | `env_var_migration_round_trips_application_and_compose_blobs` passes on real Postgres: `m20261209_000001` turns application, preview and compose blob lines into sealed records in order. The routes are exercised by `compose_env_seal_space_and_quote_values_round_trip`, the showstopper import tests and the E2E scenarios. | — |
| ENV-008 | Hide values from logs | C | ✅ | `cargo test -p oxploy-jobs redact_` passes 9 tests including `redact_stream_writes_safe_text_now_and_holds_only_a_partial_value`, `redact_stream_finds_a_value_split_at_every_point` and `redact_scope_log_file_hides_the_secret_from_the_first_line`; the streaming tests failed before the `holds_from` fix with an empty log file during the deploy. | — |
| ENV-009 | Sort and show or hide secrets | C | ✅ | `env_var` records carry `sort_order` (the migration test asserts the stored order), `GET …/env-vars?order=alpha` sorts by name, and masked callers receive `********` from the list and environment routes. | — |
| ENV-010 | `.env` file written for builds | DC | ✅ | `create_env_file`: `core/crates/oxploy-jobs/src/build.rs:98` | — |
| ENV-011 | Instance-wide variables and secrets with `[[NAME]]` interpolation | K | ✅ | `just e2e global_variables` passes on the Docker test bed: `[[GREETING]]` and a secret instance variable interpolate into an application container and a compose container, a secret is never answered by the settings route and never appears in the deploy log, and an unknown `[[NAME]]` fails the deploy with nothing created. | — |
| ENV-012 | Prefill variables from `.env.example` | T | ✅ | The same E2E scenario creates a git application from a repository carrying `.env.example` and `POST /applications/{id}/env-vars/prefill` answers its name with the example value, storing nothing. | — |
| SEC-001 | Encryption at rest | DC | ✅ | AES-256-GCM: `core/crates/oxploy-api/src/crypto.rs`; 2FA, registry and DB passwords | — |
| SEC-002 | Rotate the encryption key | O | ✅ | `oxploy migrate-secret`: `core/crates/oxploy-cli/src/main.rs:75` | — |
| SEC-003 | Audit which secret fields are encrypted | O | ✅ | `cargo test -p oxploy-infra --test sensitive_columns_tests` passes 4 tests over the 100 columns of `sensitive-columns.txt`: every sensitive-looking column has a line, no line is stale, and none is unconfirmed. | — |
| SEC-004 | Secret manager records | D | ✅ | `core/crates/oxploy-api/src/routers/vault_provider.rs:80`: create, list, test | — |
| SEC-005 | List secret names | D | ✅ | `cargo test -p oxploy-providers vault_` passes 14 tests; each manager fake lists its secret names sorted through `list_secret_names`, and each listed name reads back through `fetch`. | — |
| SEC-006 | Use manager secrets at deploy | DC | ✅ | `just e2e vault_secret_deploy` passes on the Docker test bed: a fake Vault secret reaches an application container and a compose container through `${{vault.fake-vault/myapp/prod:DB_PASSWORD}}`, the stored variable stays the reference, the value is absent from the deploy log, and a missing secret fails the deploy while the old version keeps serving. | — |
| SEC-007 | HashiCorp Vault, Infisical, Doppler | DC | ✅ | The `vault_` tests drive the HashiCorp, Infisical and Doppler clients against wiremock fakes through test-connection, listing and fetch success cases and auth-refusal cases returning `VaultError::Auth`. | — |
| SEC-008 | AWS, Azure, Scaleway, Phase | D | ✅ | The `vault_` tests drive the AWS, Azure, Scaleway and Phase clients the same way; the AWS fake recomputes the SigV4 signature of the captured request, which caught and fixed the lowercase `secretsmanager.` X-Amz-Target value. | — |
| SEC-009 | Link and import per resource | C | ✅ | The same E2E scenario links the provider to the application (`PUT /applications/{id}/secret-manager`), lists names through it and deploys through the reference; link, unlink, list and import routes are implemented in `secret_manager.rs`. | — |
| SEC-010 | Recover encrypted data after a changed master key | P | ✅ | `cargo test -p oxploy-cli key_recovery` passes on real Postgres: `key_recovery_reseals_old_key_rows_and_lists_unopened` proves an `env_var` row and an application `.env` blob line sealed with an older key open under the current key after recovery, a row sealed with an ungiven key is listed (`env_var id=… value -`) and left byte for byte, and a current-key row is untouched. | — |
| SEC-011 | The rotation walks every sealed value | O | ✅ | `cargo test -p oxploy-cli migrate_secret_` passes on real Postgres: `migrate_secret_walk_rotates_uncovered_tables_and_rolls_back` proves `env_var`, `instance_variable`, `registry` and an application `.env` blob line rotate from the old key to the new with none still opening under the old, and a value the old key cannot open fails the whole rotation leaving every row unchanged. | — |
| ENV-013 | A sealed value of a compose comes back as it was sealed | O | ✅ | `cargo test -p oxploy-api compose_env_seal` passes on real Postgres: a value with a space and one with a quote, added through `POST /compose/{id}/env-vars`, read back whole from the variable list and from `GET /compose/{id}/environment`, are sealed in the stored blob and the `env_var` rows, and a pre-P15.S08 blob sealing the encoded text still reads as the value. | — |
| ENV-014 | Comments in .env.example are not read as values | O | 🟡 | Implemented in `ee7c5757b`, not yet verified on a clean install. Tests: `inline_comments_and_quotes_are_read_apart`. | P15.S10 |
| ENV-015 | Saving a masked environment keeps the real values | O | 🟡 | Implemented in `c80fb6f6a`, not yet verified on a clean install. Tests: `a_masked_value_sent_back_keeps_the_stored_one`, `a_database_extra_variable_sent_as_the_mask_keeps_the_stored_one`. | P15.S10 |
| ENV-016 | Environment names are validated and unique in a project | O | 🟡 | Implemented in `8e772b631`, not yet verified on a clean install. Tests: `an_environment_name_is_clean_and_unique_in_its_project`, `a_name_is_trimmed_and_holds_no_hidden_characters`. | P15.S10 |
| SEC-012 | Delete BuildKit history after builds with secret build arguments | T | 🟡 | Implemented in `43a59445e`, not yet verified on a clean install. Tests: `a_build_with_secrets_is_named_and_its_record_is_found`. Dockerfile and static builds only; the other builders keep their history. | P15.S10 |
| SEC-013 | Log masking leaves ordinary words readable | O | 🟡 | Implemented in `d381cc264`, not yet verified on a clean install. Unit test in `core/crates/oxploy-jobs/src/redact.rs`. | P15.S10 |

## Steps

### P15.S01 — Shared variables
- **Features:** ENV-004
- **Depends on:** P15.S02
- **Refs:** `ref/coolify/app/Models/SharedEnvironmentVariable.php`, `ref/coolify/app/Livewire/SharedVariables`
- **Do:** Add team and server scopes to the resolver, and references such as `${{team.X}}` and `${{server.X}}`. Define the order: service, environment, project, server, team. Changing a shared variable lists the affected resources and marks them for redeploy, but never redeploys on its own. Done, 2026-12-11: the domain precedence and cycle tests pass (`cargo test -p oxploy-domain env_`, 11 tests) and the affected-and-mark test passes on real Postgres; the UI list is P17.S09.
- **Acceptance:** Table tests cover precedence and cycles. A changed shared variable applies after redeploy, and the UI lists who is affected.
- **Verify:** `cargo test -p oxploy-domain env_`
- **Size:** M

### P15.S02 — Per-variable records
- **Features:** ENV-005, ENV-006, ENV-007, ENV-009
- **Depends on:** P01.S01
- **Refs:** `ref/coolify/app/Models/EnvironmentVariable.php`
- **Do:** Add an `env_var` table: key, encrypted value, build-time and runtime flags, multiline, literal, preview, sort order. Migrate existing blobs with a forward migration, and keep a "paste as `.env`" import and export for both. Add list, create, update, delete and bulk routes. Done, 2026-12-11: the migration round-trip test passes on real Postgres after fixing literal backslash continuations in the migration INSERT raw string, the multiline domain test passes, and `just e2e env_flags` passes on the Docker test bed.
- **Acceptance:** Migration round-trips the old blobs, proven with test data. Build-only variables are absent at runtime. Multiline values survive. Values are encrypted in the database.
- **Verify:** `cargo test -p oxploy-infra env_var_ && just e2e env_flags`
- **Size:** L

### P15.S03 — Redaction and secret audit
- **Features:** ENV-008, SEC-003
- **Depends on:** P15.S02
- **Do:** Filter deploy and build logs, replacing known secret values before they reach disk or the WS. Handle values split across chunks. List every sensitive column and confirm that each is encrypted or that the exception is written down. Add a test that fails if a new column looks sensitive by name and has no decision recorded. Done, 2026-12-11: `redact_` tests pass including values split across writes and live log-file streaming, after fixing `Stream::holds_from` to return the whole text when no partial value ends it; `sensitive_columns_tests` pass on the completed ledger.
- **Acceptance:** A build that prints a secret shows `***` in the log file and the stream. The table of sensitive columns is complete.
- **Verify:** `cargo test -p oxploy-jobs redact_`
- **Size:** M

### P15.S04 — Finish provider clients
- **Features:** SEC-005, SEC-007, SEC-008
- **Depends on:** P01.S01
- **Refs:** `ref/coolify/app/Services/VaultService.php`, `ref/coolify/app/Services/InfisicalService.php`, `ref/coolify/app/Services/DopplerService.php`, `ref/coolify/app/Services/SecretManagers`, `ref/dokploy/apps/dokploy/server/api/routers/vault-provider.ts`
- **Do:** Implement test connection, list and fetch for all seven providers, tested against fake servers. Remove the "not implemented" branches. Read-only access is enough; say so in the docs. Done, 2026-12-11: `vault_` tests pass for all seven managers against fake servers, success and auth failure each, with the AWS SigV4 signature recomputed from the captured request.
- **Acceptance:** Each provider passes success and auth-failure tests.
- **Verify:** `cargo test -p oxploy-providers vault_`
- **Size:** L

### P15.S05 — Use manager secrets at deploy
- **Features:** SEC-006, SEC-009
- **Depends on:** P15.S02, P15.S04
- **Refs:** `ref/coolify/app/Models/SecretManagerLink.php`
- **Do:** Add a reference syntax, for example `${{vault.provider/path#key}}`. Resolve during deploy, and fail with a clear error and no partial deploy when a secret is missing. Do not store resolved values. Add link and import per resource. Redact resolved values with P15.S03. Done, 2026-12-11: `just e2e vault_secret_deploy` passes on the Docker test bed for application and compose, with the missing-secret failure keeping the old version serving.
- **Acceptance:** A secret from a fake Vault reaches a container. A missing secret fails the deploy and the old version keeps serving. The value never appears in the database or the logs.
- **Verify:** `just e2e vault_secret_deploy`
- **Size:** M

### P15.S06 — Global variables and prefill
- **Features:** ENV-011, ENV-012
- **Depends on:** P15.S02
- **Do:** Add instance-level variables, marked secret or not, that are interpolated at deploy into env and compose files. An unknown name fails the deploy, and never deploys an empty value. Secret values are redacted from logs. Prefill names from a repository's `.env.example`. Done, 2026-12-11: `just e2e global_variables` passes on the Docker test bed: interpolation into application and compose, unknown-name failure before anything is deployed, secret redaction, and prefill from `.env.example`.
- **Acceptance:** An interpolated value reaches the container. An unknown name fails with a clear message. The secret never appears in deploy logs.
- **Verify:** `just e2e global_variables`
- **Size:** M

### P15.S07 — Master key recovery
- **Features:** SEC-010
- **Depends on:** P15.S03
- **Do:** Add a CLI command that takes older keys, tries each against encrypted rows, re-encrypts what it can with the current key, and reports what it could not. It never runs automatically or stores the old keys. Done, 2026-12-11: `key_recovery` tests pass on real Postgres; the run also fixed `seats()` skipping `KEY=enc:` blob lines because the assignment `=` counted as a base64 character.
- **Acceptance:** Rows encrypted with an old key become readable. Rows no key can open are listed and left unchanged.
- **Verify:** `cargo test -p oxploy-cli key_recovery`
- **Size:** S

### P15.S08 — Seal the plain value of a compose
- **Features:** ENV-013
- **Depends on:** P15.S02
- **Do:** When a save keeps a value of the environment of a compose sealed, seal the value itself and not the line that encodes it, so that the API and the `.env` file of a deploy read it back as it was written. A blob that holds the encoded text must still be read right. Done, 2026-12-11: `compose_env_seal` tests pass on real Postgres for space and quote values through the variable routes and the environment route, with sealed storage checked in the raw rows.
- **Acceptance:** A sealed value with a space or a quote is the same in the list of variables, in the API and in the `.env` file of a deploy.
- **Verify:** `cargo test -p oxploy-api compose_env_seal`
- **Size:** S

### P15.S09 — Rotate every sealed value
- **Features:** SEC-011
- **Depends on:** P15.S07
- **Do:** Make `oxploy migrate-secret` walk the database for every `enc:` value as `oxploy recover-secrets` does, over the columns that the 14 tables it names do not cover (`env_var`, `instance_variable`, `registry`, and each other table whose code seals with the data key). Keep the rotation one transaction that stops at the first value the old key cannot open. Done, 2026-12-11: `migrate_secret_` walk tests pass on real Postgres including the rollback case; the shared `seats()` fix from P15.S07 covers `.env` blob lines here too.
- **Acceptance:** After a rotation every sealed value opens under the new key and none under the old.
- **Verify:** `cargo test -p oxploy-cli migrate_secret_`
- **Size:** S

### P15.S10 — Environment input and secret handling
- **Features:** ENV-014, ENV-015, ENV-016, SEC-012, SEC-013
- **Depends on:** —
- **Do:** Parse inline comments, keep the stored value where the input equals the mask, validate environment names, delete the build history record after a build with a secret argument, and exempt common non-secret values from masking.
- **Acceptance:** Each case has a test.
- **Verify:** `cargo test -p oxploy-domain env`, `cargo test -p oxploy-api env_vars` and `cargo test -p oxploy-jobs redact`
- **Size:** M
- **Implemented:** 2026-12-25 (`ee7c5757b`, `c80fb6f6a`, `8e772b631`, `43a59445e`, `d381cc264`). Verification is deferred to the final pass (D-21).
