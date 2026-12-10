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
| ENV-004 | Team and server level variables | C | 🟡 | Implemented in the commit of P15.S01 on 2026-12-09: `EnvScopes` has `team` and `server` maps, `${{team.X}}` and `${{server.X}}` resolve, and a bare name takes the first of service, environment, project, server, team (`core/crates/oxploy-domain/src/env.rs`); a deploy of an application merges the variables of its team (the organization of its project) and of the server it runs on (`resolve_app_env` in `core/crates/oxploy-jobs/src/deploy.rs`), and the routes `/organizations/{id}/env-vars` and `/servers/{id}/env-vars` answer every write and the list with `affected`, the applications that take a changed key from the scope, and set `application.needs_redeploy` on each of them (migration `m20261209_000002`), which the next deploy of the application that succeeds clears: nothing redeploys by itself. A compose reads no shared variable: its `.env` file holds its own blob alone, as it held no variable of a project or of an environment. Not yet verified: that is the final pass (D-21). | P15.S01 |
| ENV-005 | Build-time and runtime flags per variable | C | 🟡 | Implemented in the commit of P15.S02 on 2026-12-09: an `env_var` record carries `build_time` and `runtime`, and a deploy of an application hands a variable to the build alone, to the container alone or to both (`resolve_app_env` in `core/crates/oxploy-jobs/src/deploy.rs`). The flags are those of the variables of an application: the variables of a project and of an environment, and those of a compose, are still built and run with everything. Not yet verified: that is the final pass (D-21). | P15.S02 |
| ENV-006 | Multiline and literal values | C | 🟡 | Implemented in the commit of P15.S02 on 2026-12-09: `oxploy_domain::env::parse_env_text` reads a double-quoted value that runs over several lines and a single-quoted one as literal, `format_env_text` writes both back, a record says whether it is multiline or literal, and a deploy leaves a literal value as written. `POST …/env-vars/import` takes a value with line breaks; the older `save-environment` route still refuses one. Not yet verified: that is the final pass (D-21). | P15.S02 |
| ENV-007 | Variable-level API with bulk update | C | 🟡 | Implemented in the commit of P15.S02 on 2026-12-09: `/applications/{id}/env-vars` and `/compose/{id}/env-vars` list and add, `/{var_id}` changes and removes (`?confirm=true`), and `/bulk`, `/import` (paste as `.env`) and `/export` complete them; the forward migration `m20261209_000001` makes a sealed record of each line of the old blobs of applications, of their `preview_env` and of composes. The database engines, projects and environments keep their blob alone. Not yet verified: that is the final pass (D-21). | P15.S02 |
| ENV-008 | Hide values from logs | C | 🟡 | Implemented in the commit of P15.S03 on 2026-12-09: an application deploy, a compose deploy and a run of a build resource run inside `oxploy_jobs::redact::scope`, and every line of their log passes through `append_log` (`core/crates/oxploy-jobs/src/deploy.rs`), which replaces a value before the file is written; the WS and the logs route read that file alone. A registry password or a clone token is replaced from its first byte, a value of the environment from 8 bytes, and each log file is read as one stream, so a value printed across two writes is found too (`Stream::push` in `core/crates/oxploy-jobs/src/redact.rs`). Not yet verified: that is the final pass (D-21). | P15.S03 |
| ENV-009 | Sort and show or hide secrets | C | 🟡 | Implemented in the commit of P15.S02 on 2026-12-09: a record has `sort_order`, add, change and bulk move a variable, `GET …/env-vars?order=alpha` lists by name, and a caller whose token cannot read sensitive values gets every value as `********` there and from the older `environment` route, which now masks a value with line breaks as a whole. The alphabetical order is asked for per request: there is no instance-wide setting. Not yet verified: that is the final pass (D-21). | P15.S02 |
| ENV-010 | `.env` file written for builds | DC | ✅ | `create_env_file`: `core/crates/oxploy-jobs/src/build.rs:98` | — |
| ENV-011 | Instance-wide variables and secrets with `[[NAME]]` interpolation | K | 🟡 | Implemented in the commit of P15.S06 on 2026-12-09: the `instance_variable` table (migration `m20261209_000004`) holds a name, a sealed value and a `secret` flag, which only an admin reads and writes under `/settings/instance-variables` with the value of a secret never answered, and a deploy of an application (`resolve_app_env` in `core/crates/oxploy-jobs/src/deploy.rs`) or of a compose (`core/crates/oxploy-jobs/src/instance.rs`) puts each value in place of `[[NAME]]` in the environment, in the compose file and in its `.env` file before it reads any other reference or writes anything. A name that is not an instance variable, and one whose value is empty, fail the deploy there; a secret is locked out of the log from its first byte and a rollback snapshot keeps the reference in place of the value. Not yet verified: that is the final pass (D-21). | P15.S06 |
| ENV-012 | Prefill variables from `.env.example` | T | 🟡 | Implemented in the commit of P15.S06 on 2026-12-09: `POST /applications/{id}/env-vars/prefill` and `POST /compose/{id}/env-vars/prefill` (`core/crates/oxploy-api/src/routers/preset.rs`) clone the repository and read the first `.env.example`-style file directly inside the directory of the resource (`read_env_example` in `core/crates/oxploy-domain/src/env_example.rs`, adapted from Temps with credit in NOTICE), and answer each name with the value the file holds, its comment and whether the resource already has it; nothing is stored until the variables are saved. The button that calls them is on the variable table of the application and of the compose since P17.S09 (UI-019). Not yet verified: that is the final pass (D-21). | P15.S06 |
| SEC-001 | Encryption at rest | DC | ✅ | AES-256-GCM: `core/crates/oxploy-api/src/crypto.rs`; 2FA, registry and DB passwords | — |
| SEC-002 | Rotate the encryption key | O | ✅ | `oxploy migrate-secret`: `core/crates/oxploy-cli/src/main.rs:75` | — |
| SEC-003 | Audit which secret fields are encrypted | O | 🟡 | Implemented in the commit of P15.S03 on 2026-12-09: `core/crates/oxploy-infra/tests/sensitive-columns.txt` lists the 100 entity columns whose name looks sensitive, and `sensitive_columns_tests.rs` beside it fails when such a column has no line, when a line names no column, and when a line is not yet a decision. 30 columns are read (encrypted, hashed, public or a reference), each with the line of code that says so; 70 are `unconfirmed`, each with what to read, so `no_column_is_unconfirmed` fails until the audit is finished. Not yet verified: that is the final pass (D-21). | P15.S03 |
| SEC-004 | Secret manager records | D | ✅ | `core/crates/oxploy-api/src/routers/vault_provider.rs:80`: create, list, test | — |
| SEC-005 | List secret names | D | 🟡 | Implemented in the commit of P15.S04 on 2026-12-09: `GET /vault-providers/{id}/secrets` answers `names` for all seven managers, sorted and without a double, and each name is a reference that `fetch` reads (`path:field` where one secret holds several values). A refusal of a manager is an error, never an empty list, and the admin's Secrets page reads `names` as it always did. Not yet verified: that is the final pass (D-21). | P15.S04 |
| SEC-006 | Use manager secrets at deploy | DC | 🟡 | Implemented in the commit of P15.S05 on 2026-12-09: a variable refers to a secret as `${{vault.<provider>/<name>}}` (`VaultReference` in `core/crates/oxploy-domain/src/env.rs`), and a deploy of an application (`resolve_app_env` in `core/crates/oxploy-jobs/src/deploy.rs`) or of a compose (`compose_env` in `core/crates/oxploy-jobs/src/vault.rs`) reads every secret it needs from the providers of the organization of the resource before it builds or starts anything; one that is missing, a reference that names no provider there and a manager that cannot be asked fail the deploy there. The value lives in the memory of the deploy alone, is kept out of the log from its first byte, and a rollback snapshot records the reference in its place. Not yet verified: that is the final pass (D-21). | P15.S05 |
| SEC-007 | HashiCorp Vault, Infisical, Doppler | DC | 🟡 | Implemented in the commit of P15.S04 on 2026-12-09: the `Hashicorp`, `Infisical` and `Doppler` clients in `core/crates/oxploy-providers/src/vault` test their connection (`auth/token/lookup-self`, a login and a read, and a download of the config), list the names of their secrets and fetch the values of references, with read access alone (`docs/configuration.md`). Infisical asks `/api/v4/secrets` first and `/api/v3/secrets/raw` when that is not there. Not yet verified: that is the final pass (D-21). | P15.S04 |
| SEC-008 | AWS, Azure, Scaleway, Phase | D | 🟡 | Implemented in the commit of P15.S04 on 2026-12-09: the `Aws`, `Azure`, `Scaleway` and `Phase` clients in `core/crates/oxploy-providers/src/vault` answer the same three calls, and AWS signs each request as Signature Version 4. No manager answers `501` from `test-connection` or `secrets` any more. Not yet verified: that is the final pass (D-21). | P15.S04 |
| SEC-009 | Link and import per resource | C | 🟡 | Implemented in the commit of P15.S05 on 2026-12-09: `secret_manager_link` (migration `m20261209_000003`) joins an application or a compose to one vault provider of its organization, and `/applications/{id}/secret-manager` and `/compose/{id}/secret-manager` link (`PUT`), read (`GET`), remove (`DELETE`), list the names of its secrets (`/secrets`) and add a reference variable for each secret that has no variable of that name (`/import`); deleting a provider removes its links. Not yet verified: that is the final pass (D-21). | P15.S05 |
| SEC-010 | Recover encrypted data after a changed master key | P | 🟡 | Implemented in the commit of P15.S07 on 2026-12-09: `oxploy recover-secrets` (`core/crates/oxploy-cli/src/recover_secrets.rs`) takes older keys (`--old-key`, repeatable, or `OXPLOY_OLD_DATA_KEYS`, comma-separated) and the current one (`OXPLOY_DATA_KEY` or `--current-key`), reads from the catalog of Postgres every text, varchar, char, JSON and JSONB column of every table, and tries on each `enc:` value inside them (a whole value, a string of JSON or a line of a `.env` blob) the current key and then each older key: what an older key opens is sealed again under the current key in one transaction, and what none opens is listed with its table, primary key, column and place, left as it is, and makes the command fail. Nothing calls it but the operator, and the older keys are never logged or written anywhere. Not yet verified: that is the final pass (D-21), and no SQL of it has run. | P15.S07 |
| SEC-011 | The rotation walks every sealed value | O | 🟡 | Implemented in the commit of P15.S09 on 2026-12-09: after the 14 tables it names are re-encrypted through their entities, `oxploy migrate-secret` reads the catalog of Postgres as `oxploy recover-secrets` does (`rotate_other_columns` and `rotate_table` in `core/crates/oxploy-cli/src/migrate_secret.rs`, on `sealed_rows` and `write_row` that `recover_secrets.rs` now shares) and seals again under the new key every `enc:` value in every other text, varchar, char, JSON and JSONB column of the schema, wherever it stands: a whole value (`env_var.value`, `instance_variable.value`, `registry.password`), a string of JSON or a line of a `.env` blob. The columns the 14 functions walk are taken from their entities (`rootPassword`, `password`), so that the walk leaves them alone; all of it is one transaction that stops at the first value the old key cannot open, naming its table, row, column and place, and leaves every row under the old key. Not yet verified: that is the final pass (D-21), and none of its SQL has run. | P15.S09 |
| ENV-013 | A sealed value of a compose comes back as it was sealed | O | 🟡 | Implemented in the commit of P15.S08 on 2026-12-09: a save that keeps a value of the environment of a compose sealed seals the value itself, not the line that encodes it (`sealed_env_text` in `core/crates/oxploy-api/src/routers/compose.rs`, in place of `keep_env_encryption`), and every reader of the blob (`reveal_env` beside it, `decrypt_env_values` in `core/crates/oxploy-jobs/src/compose_builder.rs`, the list of variables and the readers of magic variables and of databases) reads a sealed text that is a quoted `.env` value as the value it encodes (`sealed_env_value` in `core/crates/oxploy-domain/src/env.rs`), so a blob written before is read without its quotes too. The `.env` file of a deploy writes a sealed value as an unsealed line of the same blob is written, where it wrote the sealed text single-quoted. A value that is itself a quoted text from end to end is sealed as its `.env` text, which no reader can tell from it, so it comes back whole as well. Not yet verified: that is the final pass (D-21). | P15.S08 |

## Steps

### P15.S01 — Shared variables
- **Features:** ENV-004
- **Depends on:** P15.S02
- **Refs:** `ref/coolify/app/Models/SharedEnvironmentVariable.php`, `ref/coolify/app/Livewire/SharedVariables`
- **Do:** Add team and server scopes to the resolver, and references such as `${{team.X}}` and `${{server.X}}`. Define the order: service, environment, project, server, team. Changing a shared variable lists the affected resources and marks them for redeploy, but never redeploys on its own.
- **Acceptance:** Table tests cover precedence and cycles. A changed shared variable applies after redeploy, and the UI lists who is affected.
- **Verify:** `cargo test -p oxploy-domain env_`
- **Size:** M
- **Implemented:** 2026-12-09. Verification is deferred to the final pass (D-21). Check first the table tests of precedence and cycles of the Acceptance line in `oxploy-domain`, then that a deploy of an application takes `${{team.X}}` and a variable of its server, and that a write on `/organizations/{id}/env-vars` answers `affected` and sets `needs_redeploy` without starting a job. The page that lists who is affected is P17.S09's (UI-019).

### P15.S02 — Per-variable records
- **Features:** ENV-005, ENV-006, ENV-007, ENV-009
- **Depends on:** P01.S01
- **Refs:** `ref/coolify/app/Models/EnvironmentVariable.php`
- **Do:** Add an `env_var` table: key, encrypted value, build-time and runtime flags, multiline, literal, preview, sort order. Migrate existing blobs with a forward migration, and keep a "paste as `.env`" import and export for both. Add list, create, update, delete and bulk routes.
- **Acceptance:** Migration round-trips the old blobs, proven with test data. Build-only variables are absent at runtime. Multiline values survive. Values are encrypted in the database.
- **Verify:** `cargo test -p oxploy-infra env_var_ && just e2e env_flags`
- **Size:** L
- **Implemented:** 2026-12-09. Verification is deferred to the final pass (D-21). Check first, on a real PostgreSQL with `OXPLOY_DATA_KEY` set: that `m20261209_000001` turns the lines of an application's old blob, of its `preview_env` and of a compose into sealed `env_var` records, and that a deploy of an application whose variable is `runtime: false` leaves it out of the environment of the container while the build still gets it.

### P15.S03 — Redaction and secret audit
- **Features:** ENV-008, SEC-003
- **Depends on:** P15.S02
- **Do:** Filter deploy and build logs, replacing known secret values before they reach disk or the WS. Handle values split across chunks. List every sensitive column and confirm that each is encrypted or that the exception is written down. Add a test that fails if a new column looks sensitive by name and has no decision recorded.
- **Acceptance:** A build that prints a secret shows `***` in the log file and the stream. The table of sensitive columns is complete.
- **Verify:** `cargo test -p oxploy-jobs redact_`
- **Size:** M
- **Implemented:** 2026-12-09. Verification is deferred to the final pass (D-21). Check first that a build printing a value of its environment of 8 bytes or more shows `***` in the log file and on `/ws/listen-deployment/{id}`, and one printing it across two writes as well. Not done yet, from the step's time limit: 70 of the 100 sensitive-looking columns in `core/crates/oxploy-infra/tests/sensitive-columns.txt` are `unconfirmed`, so `no_column_is_unconfirmed` fails until each is read and its line says encrypted, hashed, public, reference or plain with the exception written down.

### P15.S04 — Finish provider clients
- **Features:** SEC-005, SEC-007, SEC-008
- **Depends on:** P01.S01
- **Refs:** `ref/coolify/app/Services/VaultService.php`, `ref/coolify/app/Services/InfisicalService.php`, `ref/coolify/app/Services/DopplerService.php`, `ref/coolify/app/Services/SecretManagers`, `ref/dokploy/apps/dokploy/server/api/routers/vault-provider.ts`
- **Do:** Implement test connection, list and fetch for all seven providers, tested against fake servers. Remove the "not implemented" branches. Read-only access is enough; say so in the docs.
- **Acceptance:** Each provider passes success and auth-failure tests.
- **Verify:** `cargo test -p oxploy-providers vault_`
- **Size:** L
- **Implemented:** 2026-12-09. Verification is deferred to the final pass (D-21). Check first that the `vault_` tests against fake servers exist, since this phase writes none, and that each of the seven clients in `core/crates/oxploy-providers/src/vault` passes a success and an auth-failure case for `test_connection` and `list_secret_names` and reads a reference through `fetch`, including the SigV4 signature the fake AWS endpoint receives.

### P15.S05 — Use manager secrets at deploy
- **Features:** SEC-006, SEC-009
- **Depends on:** P15.S02, P15.S04
- **Refs:** `ref/coolify/app/Models/SecretManagerLink.php`
- **Do:** Add a reference syntax, for example `${{vault.provider/path#key}}`. Resolve during deploy, and fail with a clear error and no partial deploy when a secret is missing. Do not store resolved values. Add link and import per resource. Redact resolved values with P15.S03.
- **Acceptance:** A secret from a fake Vault reaches a container. A missing secret fails the deploy and the old version keeps serving. The value never appears in the database or the logs.
- **Verify:** `just e2e vault_secret_deploy`
- **Size:** M
- **Implemented:** 2026-12-09. Verification is deferred to the final pass (D-21). Check first that a secret of a fake Vault reaches the container of an application and of a compose through `${{vault.<provider>/<name>}}`, that a missing one fails the deploy before anything is written, that neither the log nor `rollback.full_context` holds the value, and that a rollback to a snapshot whose variable read a secret reads it again.

### P15.S06 — Global variables and prefill
- **Features:** ENV-011, ENV-012
- **Depends on:** P15.S02
- **Do:** Add instance-level variables, marked secret or not, that are interpolated at deploy into env and compose files. An unknown name fails the deploy, and never deploys an empty value. Secret values are redacted from logs. Prefill names from a repository's `.env.example`.
- **Acceptance:** An interpolated value reaches the container. An unknown name fails with a clear message. The secret never appears in deploy logs.
- **Verify:** `just e2e global_variables`
- **Size:** M
- **Implemented:** 2026-12-09. Verification is deferred to the final pass (D-21). Check first that `[[NAME]]` reaches the container of an application and of a compose, that an unknown name fails the deploy before anything is written, and that a secret of the instance printed by a build shows `***` in the log.

### P15.S07 — Master key recovery
- **Features:** SEC-010
- **Depends on:** P15.S03
- **Do:** Add a CLI command that takes older keys, tries each against encrypted rows, re-encrypts what it can with the current key, and reports what it could not. It never runs automatically or stores the old keys.
- **Acceptance:** Rows encrypted with an old key become readable. Rows no key can open are listed and left unchanged.
- **Verify:** `cargo test -p oxploy-cli key_recovery`
- **Size:** S
- **Implemented:** 2026-12-09. Verification is deferred to the final pass (D-21). Check first, on a real PostgreSQL with `OXPLOY_DATA_KEY` set: that `recover-secrets` given an older key makes a row of `env_var` sealed with it readable again, lists and leaves byte for byte a row sealed with a key it was not given, and that its catalog queries and its `ctid` update run on this schema, since none of its SQL has run.

### P15.S08 — Seal the plain value of a compose
- **Features:** ENV-013
- **Depends on:** P15.S02
- **Do:** When a save keeps a value of the environment of a compose sealed, seal the value itself and not the line that encodes it, so that the API and the `.env` file of a deploy read it back as it was written. A blob that holds the encoded text must still be read right.
- **Acceptance:** A sealed value with a space or a quote is the same in the list of variables, in the API and in the `.env` file of a deploy.
- **Verify:** `cargo test -p oxploy-api compose_env_seal`
- **Size:** S
- **Implemented:** 2026-12-09. Verification is deferred to the final pass (D-21). Check first that `compose_env_seal` tests exist in `oxploy-api`, since this phase writes none: with `OXPLOY_DATA_KEY` set, a value with a space and one with a quote added through `POST /compose/{id}/env-vars` are the same from `GET /compose/{id}/env-vars`, from `GET /compose/{id}/environment` and in the text `decrypt_env_values` writes, and a container gets that value from the `.env` file of a deploy on Docker, since none of its quoting has run against Docker.

### P15.S09 — Rotate every sealed value
- **Features:** SEC-011
- **Depends on:** P15.S07
- **Do:** Make `oxploy migrate-secret` walk the database for every `enc:` value as `oxploy recover-secrets` does, over the columns that the 14 tables it names do not cover (`env_var`, `instance_variable`, `registry`, and each other table whose code seals with the data key). Keep the rotation one transaction that stops at the first value the old key cannot open.
- **Acceptance:** After a rotation every sealed value opens under the new key and none under the old.
- **Verify:** `cargo test -p oxploy-cli migrate_secret_`
- **Size:** S
- **Implemented:** 2026-12-09. Verification is deferred to the final pass (D-21). Check first, on a real PostgreSQL with `OXPLOY_DATA_KEY` set: that after `oxploy migrate-secret` a row of `env_var`, one of `instance_variable` and one of `registry` sealed with the old key open under the new one and no longer under the old, that a value the old key cannot open in any of them fails the whole rotation and leaves every row as it was, and that the catalog queries and the `ctid` update of the walk run on this schema, since none of their SQL has run; `migrate_secret_` tests of the walk are still to be written.
