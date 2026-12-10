# P17 — Frontend, kept dead simple

**Depends on:** P00, P01, P03, P04, P05, P06, P07, P08, P09, P10, P11, P12, P13, P14, P15, P16

**Goal:** every backend feature can be used from the browser, with the least UI that works.

**The rules** (see [D-03](../decisions.md#locked-decisions)):

1. Keep the existing Svelte SPA. Do not rewrite it.
2. A new feature gets one table and one form, built from shared components.
3. No new npm dependencies without a written reason.
4. No charts, canvases, drag and drop, or animation in new work.
5. Matching Dokploy's look is **not** a goal. The old 1:1 visual parity rule is gone.
6. Backend first. A page is added only after its API passes tests.

**Done means:** a user can reach every ✅ feature from the UI, and a browser smoke test covers each page group.

## Feature status

| ID | Feature | Src | Status | Evidence / gap | Step |
|---|---|---|---|---|---|
| UI-001 | SPA builds and typechecks | O | ✅ | 0 errors, 18 warnings; 188 tests pass. See [evidence](../status/evidence.md) | — |
| UI-002 | Old visual-parity rule removed | O | ✅ | Removed by this docs reset; the screenshots go in P00.S03 | — |
| UI-003 | Shared table and form components | O | 🟡 | Implemented in the commit of P17.S01 on 2026-12-10: `admin/src/lib/components/shared/ResourceTable.svelte` and `ResourceForm.svelte` take a typed list (`Column<Row>[]` and `Field<Values>[]`, whose names must be keys of the values, of text, secret, number, toggle, select, code and list) and show loading, empty and error themselves, and the form shows under a field the reasons in the `errors` member of the API's problem+json answer, which `apiFetch` now keeps on the `ApiError` it throws and `useMutation` gives as `fields`. The S3 Destinations page is built from them (100 lines, from 120), and no new page has been written against the under-50-line acceptance yet. Not yet verified: that is the final pass (D-21) | P17.S01 |
| UI-004 | Simple navigation and fewer dependencies | O | 🟡 | Implemented in the commit of P17.S02 on 2026-12-10: `cmdk`, `formsnap`, `sveltekit-superforms` and `@internationalized/date` are gone, with the `ui/form` kit that alone imported the middle two, and `bun.lock` holds 238 packages, from 312; `chart.js` stays for the Monitoring page alone. The sidebar is three groups, Projects, Servers and Settings, from one list (`admin/src/lib/nav.ts`) that the breadcrumb and the tab title read too. Not yet verified: that is the final pass (D-21) | P17.S02 |
| UI-005 | Generated API client | O | 🟡 | Implemented in the commit of P17.S02 on 2026-12-10: 28 types of `admin/src/lib/api/client.ts` (`User`, `Project`, `Environment`, `Mount`, `Port`, `Destination`, …) are the schemas of `generated.ts` (`Schema<"UserResponse">`), so a field the document changes now fails the typecheck through them, and `client.ts` is 216 lines shorter. Still by hand: the other 41, the 9 of UI-028 (P17.S14) that read a field the API does not send, and the rest, whose answer the document types only as an object or under a name not matched yet. Not yet verified: that is the final pass (D-21) | P17.S02 |
| UI-006 | Applications: settings, source, builds, logs, terminal | DC | 🟡 | Implemented in the commit of P17.S03 on 2026-12-10: the application page (`admin/src/lib/pages/project/ApplicationDetail.svelte`) has form sections for the source (repository, branch, pinned commit, LFS, shallow clone, Docker image, registry URL), the builder (build type, build server, build registry, the build it follows), the build options (inline Dockerfile, three command overrides, static image, nginx configuration, three switches), the deploy commands, rollback (keep snapshots, rollback registry), and on the Advanced tab clone, move to an environment and move to a server. Each is a `SettingsForm` or a `ResourceForm` that saves with one request and shows the reason of the API under the field it refused. The builder versions that `save-build-type` takes are not there, because the application answer does not send them (UI-030). Not yet verified: that is the final pass (D-21) | P17.S03 |
| UI-007 | Runtime and Swarm settings | DC | 🟡 | Implemented in the commit of P17.S03 on 2026-12-10: the Resources tab holds three forms over the application, Limits (CPU and memory limit and reservation, swap, swappiness, CPU set, CPU shares), Container Options (run options from the allow-list, labels, network aliases, runtime, one container name) and GPU, and the Health Check and Swarm tabs hold one each, so the page writes what P04 made real. The ten Swarm JSON fields are code boxes sent as their text: the API reads the JSON and refuses it under the name of the field. The three disabled controls (restart policy, health-check path, privileged) are gone, and a limit left empty is now cleared, where the old form sent `null`, which the API took for no change. Not yet verified: that is the final pass (D-21) | P17.S03 |
| UI-008 | Preview deployments | DC | 🟡 | Implemented in the commit of P17.S03 on 2026-12-10: the Preview tab has a settings form (on or off, how many previews to keep, collaborators only, anyone's fork, URL template) and a Redeploy button on each preview, which calls `POST /applications/{id}/preview-deploy/{preview_id}/redeploy`. Not yet verified: that is the final pass (D-21) | P17.S03 |
| UI-009 | Compose and service catalog browser | DC | 🟡 | Implemented in the commit of P17.S04 on 2026-12-10: `admin/src/lib/pages/project/Templates.svelte` (Create Service, From a template) lists `GET /compose/templates` in the shared table with a search and a category filter, which it applies in the browser to the one listing because each call of the listing asks the registry when it has no cached list, and its Deploy form sends `POST /compose/templates/deploy` and then shows the values the deploy generated, read from `GET /compose/{id}/environment` and the domains of the compose. The Services tab of the compose page (`ComposeServices.svelte`) gives Start, Stop and Restart to each service of `GET /compose/{id}/converted-compose`, through `POST /compose/{id}/services/{service}/…`. A template still goes to the default environment alone, with no server, and under a name `POST /compose` would refuse (UI-033, UI-034). Not yet verified: that is the final pass (D-21) | P17.S04 |
| UI-010 | Databases: all engines, TLS, import, logical databases, users and query statistics | DC | 🟡 | Implemented in the commit of P17.S05 on 2026-12-10: `GET /database-engines` (`describe_engines` in `core/crates/oxploy-api/src/routers/database.rs`) answers every engine with what the one page needs (its label, image and port, and whether it takes a config, init scripts, TLS, a flush, an import, a backup, logical databases and users, and query statistics), and `DatabaseDetail.svelte` builds its tabs from it on one route, `…/{engine}/{id}`. The Advanced tab saves image, command, args, config and limits in a `SettingsForm` with the TLS switch and mode; the Import tab uploads a dump or names an S3 object; the Databases tab makes and drops logical databases and users, grants a privilege level on one database, sends a dump into one of them and lists the top queries. The environment page still lists and creates six engines alone (UI-035). Not yet verified: that is the final pass (D-21) | P17.S05 |
| UI-011 | Backups: history, replicas, download | DC | 🟡 | Implemented in the commit of P17.S05 on 2026-12-10: the Backups tab (`DatabaseBackups.svelte`) lists the backups of the database by its `app_name`, where the old tab sent a `service_id` that `GET /backups` ignores and so listed every backup of the instance; its form takes the schedule, the destination, a replica destination, the database, how many to keep and WAL archiving, and each row runs now, opens its history (every run, and the files of the destination, each with a download link) and restores, after which the log of the restore streams while it runs. The Compose page still lists every backup (UI-036). Not yet verified: that is the final pass (D-21) | P17.S05 |
| UI-012 | Domains, proxy, DNS | DC | 🟡 | Implemented in the commit of P17.S06 on 2026-12-10: the Proxy page (`admin/src/lib/pages/settings/Proxy.svelte` and `ServerProxy.svelte`) picks a server and switches its proxy behind a confirm that says what the switch rewrites, lists the certificates Let's Encrypt issued on it with a delete, and holds its Cloudflare Tunnel (a token, or one made through a Cloudflare DNS provider; update and disable) and forward auth (auth domain, base domain, the SSO provider, the certificate, the protected domains, the DNS warning of the deploy and a removal behind a confirm). The Certificates page is built from the shared table and form with the replace of DOM-005, and the DNS page sends each credential under the key the API reads (`dnsApiToken`, where it hinted `api_token`), syncs the zones and lists the records Oxploy tracks and those of a zone, with add, change and delete; the five routes of `dns_provider.rs` that named `api.cloudflare.com` by hand ask the stand-in the other routes ask. The Add Domain form of the application page sends the certificate type it asks for and a switch of forward auth, which it never sent, and both domain forms stay open to show the DNS pre-check of the host, what became of its record at a DNS provider and a link that makes the record where it is not Oxploy's to make; the switch, the primary and the certificate of a domain, the rebuild, the discovery, the wildcard domain and the snapshots are left for P17.S20. Not yet verified: that is the final pass (D-21) | P17.S06 |
| UI-013 | Git providers | DC | 🟡 | Implemented in the commit of P17.S06 on 2026-12-10: the Git Providers page is built from the shared table and form, with a Test button on each provider that shows what the host answered (`POST /git-providers/{id}/test`), and each GitHub provider gets its GitHub App section (`GithubApp.svelte`): Create GitHub App posts the manifest to GitHub from the browser (`POST /github/{id}/manifest`), the App's id, the permissions it lacks and when they were read come from `GET /github/{id}/permissions`, and Install opens the page that installs it (`GET /github/{id}/manifest/install`). GitHub sends the browser back to the API's two callbacks, which answer JSON, so the user lands on a document and comes back to the page by hand (UI-037). Not yet verified: that is the final pass (D-21) | P17.S06 |
| UI-014 | Servers: validate, security, patching, cloud | DC | 🟡 | Implemented in the commit of P17.S07 on 2026-12-10: the Servers page (`admin/src/lib/pages/settings/Servers.svelte`) lists the servers in the shared table and, for one picked, mounts `ServerDetail.svelte` with each check of `POST /servers/{id}/validate` and what it saw, the audit of SRV-005, fail2ban (its status, configuration, on and off, a ban and an unban), the ports open to the network, the settings of `sshd` and its keys, the sessions, the logins and the addresses that failed, the terminal controls, the updates with update one and update all, automatic security updates and a reboot; `CloudProviders.svelte` holds the tokens, the cloud-init scripts and the form that creates a server at a provider from its regions, sizes and images, and the log of each job streams while it runs. A deleted server, a reboot, an update of every package, a removed key, a token and a script wait for their text to be typed (`TypedConfirm.svelte`), and a server a cloud provider made is deleted there only where its dialog is ticked. Not yet verified: that is the final pass (D-21) | P17.S07 |
| UI-015 | Docker and Swarm tools | D | ✅ | `admin/src/lib/pages/Docker.svelte`, `admin/src/lib/pages/Swarm.svelte` | — |
| UI-016 | Monitoring, logs, drains | DC | 🟡 | Implemented in the commit of P17.S08 on 2026-12-10: the Log Drains page (`admin/src/lib/pages/settings/LogDrains.svelte` and `ServerLogDrain.svelte`, under Servers in the sidebar) picks a remote server, saves its drain through `PUT /servers/{id}/log-drain` from a form whose fields follow the kind (Axiom, New Relic Logs, CloudWatch Logs, a custom Fluent Bit config, or none), shows the settings as saved in the shared table, with each key as saved or not set, and the container in tiles of the shared `NumberTile`, and removes the drain through `DELETE /servers/{id}/log-drain`. The Telemetry page (`admin/src/lib/pages/settings/Telemetry.svelte`) lists the providers of `GET /telemetry/providers` in the shared table, makes and changes one from the kinds and fields of `GET /telemetry/providers/types`, tests a backend before and after it is saved (not AWS CloudWatch, which answers 501), and gives each server the providers it sends to through `PUT` and `DELETE /servers/{id}/telemetry`, in tiles and tables with no chart. The Monitoring page is unchanged, since its tiles, its tables and its four charts already stood; no page reaches the traffic analytics, the health monitor, the metrics agent, the alert thresholds and the run history of a schedule (UI-040). Not yet verified: that is the final pass (D-21) | P17.S08 |
| UI-017 | Notifications: all channels and events | DC | 🟡 | Implemented in the commit of P17.S08 on 2026-12-10: the Add Channel and the Edit Events dialogs of `admin/src/lib/pages/settings/Notifications.svelte` hold a toggle for each of the 25 events the API has a flag for (`EventFlags` of the generated client, so an event the API adds fails the typecheck until the page names it), the channel is created with them in one request as its `events`, a refusal of either dialog is shown in it, and each channel says how many events it has on. Until now the page sent the eight it showed as off and left the rest to the API, which gave a channel made from the page `container_status_changed` and `restart_limit_reached` alone: those two are still on when the dialog opens, now shown. The page has no form for the weekly digest, the routes and their coverage report, or the thread of an event on Telegram, and no Test all button (UI-041). Not yet verified: that is the final pass (D-21) | P17.S08 |
| UI-018 | Users, roles, tokens, SSO, audit | DC | 🟡 | Implemented in the commit of P17.S09 on 2026-12-10: the API Keys page is built from the shared table and form, makes a key with any of the five scopes (`read`, `read:sensitive`, `write`, `deploy`, `root`) as toggles, shows the scopes of each key and edits them, with the name, the switch and a new expiry, behind a form that also shows the `warning` of a key made before scopes, which holds `root`. The Authentication page (`Authentication.svelte` with `SsoProviders.svelte`, `OAuthProviders.svelte` and `ScimProviders.svelte`, under Settings) holds an SSO provider table and form for OpenID Connect and SAML 2.0 with the addresses to give the identity provider, the ten social OAuth providers with a form for the one picked and a Forget for the settings stored in the database, the SCIM providers with a token shown once and the base URL to give the identity provider, the trusted origins, and the switches of the passkeys and of the step-up confirmation; a passkey is added, renamed and removed in a section of the Profile page and the sign-in page offers it where the instance has it on, while the role of a member, the custom roles, the ban, the impersonation, the forced password reset, the removal of an account and the service users still have no page (UI-042). Not yet verified: that is the final pass (D-21) | P17.S09 |
| UI-019 | Variables and secret managers | DC | 🟡 | Implemented in the commit of P17.S09 on 2026-12-10: the Environment tab of the application and of the compose mounts `EnvVars.svelte`, a table of `GET …/env-vars` in which a variable of an application has its Build, Runtime and Literal flags changed where they stand, one is added, renamed, revalued and removed behind a typed confirm, the whole set is replaced from a pasted `.env` (`POST …/env-vars/import`) and shown as one (`…/export`), the preview deployments have their own set, and Fill from .env.example (`POST …/env-vars/prefill`, ENV-012) puts into the table, unsaved and with the comment of each, the names the file has and the resource lacks. Above the table `SecretManagerLink.svelte` links a secret manager, lists the names of its secrets and imports a reference for each (SEC-009), and the Shared Variables page (`SharedVariables.svelte`) picks a team or a server and lists under its table the applications that take a variable from it and which of them wait for a redeploy (ENV-004); the Secrets page is as it was. Not yet verified: that is the final pass (D-21) | P17.S09 |
| UI-020 | Settings, updates, onboarding, search, whitelabel branding | DC | 🟡 | Implemented in the commit of P17.S10 on 2026-12-10: the Updates page (`admin/src/lib/pages/settings/Updates.svelte`) shows the version the panel runs, checks for a newer release, starts the update behind a confirm that says what it does and follows it while the panel is replaced, holds the schedule of the automatic update and lists the releases with their notes, and the sidebar shows that version where it said `0.1.0`; the Branding page (`Branding.svelte`) holds the name, the three colors (a `color` field added to the shared `ResourceForm`) and the upload of a logo and of a favicon, which the sign-in pages and the sidebar show from `GET /whitelabel/public`; and the Instance page (`Instance.svelte`) holds the timezone, the limits, the length of the deployment queue, public sign-up, MCP writes and the addresses API tokens may be used from. The search box of the header opens a palette that finds a page, a project, an application, a compose, a database of any engine, a server or a domain by its name, and the home page shows onboarding as a list of four lines that each say whether they are done. Not yet verified: that is the final pass (D-21) | P17.S10 |
| UI-021 | Remove fake UI | O | 🟡 | Implemented in the commit of P17.S02 on 2026-12-10: a read of `client.ts` against the 11 routes that answer `501` to every request (the six of `/billing`, `/license/activate`, `/settings/gpu/setup`, `/github/refresh-token`, `/bitbucket/access-token`, `/bitbucket/refresh-token`) found no call to one, so no control was removed. The upload tab of the source picker still says it is unavailable, although the API serves an upload (UI-031); the restart-policy, privileged and health-check controls of the application page are gone since P17.S03, which put the health check in a form of its own and took the other two into the Swarm and run-option fields. Not yet verified: that is the final pass (D-21) | P17.S02 |
| UI-023 | Variable tabs load saved values, so saving does not wipe them | O | 🟡 | Implemented in the commit of P17.S09 on 2026-12-10: the variable tabs no longer hold an editor over the `environment` route; `EnvVars.svelte` lists the saved records of `GET /applications/{id}/env-vars` or of `GET /compose/{id}/env-vars` when the page opens, and a change is one request on the one record it names, so saving cannot replace the others with what was typed. The old editors and their `save-environment` calls are gone from both pages. Not yet verified: that is the final pass (D-21) | P17.S09 |
| UI-022 | Pages for the Rust reference features: builds, groups, terminals, alert history | KPTY | 🟡 | Implemented in the commit of P17.S11 on 2026-12-10: the Builds page (`admin/src/lib/pages/project/Builds.svelte`, from the header of an environment) makes, changes, runs and deletes a build from one form over every option of its source, builder, tag rules, registry and platforms, and lists the versions with the log of a run and the runs of a month (`/builds`); the Dependencies page (`Dependencies.svelte`) adds and removes the edges of a project from two selects of every service of its environments (`/projects/{id}/dependencies`); the compose page holds its deploy options (`ComposeOptions.svelte`: the compose files in order, the switch that starts nothing where nothing changed, the build command and the raw switch), a Run once form in its Services tab and a Commit to repository button on the file of a Git-backed compose; the Notifications page holds `AlertHistory.svelte` (by state and severity, a page at a time, closed with a note); the Groups page (`settings/Groups.svelte`) makes, changes and deletes a group and lists its members (`/organizations/{id}/groups`, `/capabilities`); the Shared Variables page holds `InstanceVariables.svelte` (`/settings/instance-variables`); and the Terminals page (`settings/Terminals.svelte`) starts, attaches to and ends a named session and runs one command (`/terminals`, `/terminals/execute`). Not yet verified: that is the final pass (D-21) | P17.S11 |
| UI-024 | The built admin SPA renders in a browser | O | 🟡 | Until P01.S05 the production build was a blank page: `manualChunks` in `admin/vite.config.ts` split the vendors into four chunks that import each other in a cycle, and Chromium stopped on `Cannot access 'Es' before initialization`. Nothing had loaded the built SPA in a browser: the old Playwright config used the dev server, and no scenario opens one. The split is gone, and Rollup's own chunking stands in. Measured in headless Chromium with the built files from a static server: the first page pulls 12 scripts, 688 KiB uncompressed, and shows the sign-in page; with the split it pulled 5 scripts, 1,405 KiB, and showed nothing. The suite's sign-in then passed against the product. Not done: on a clean install, which is the browser suite on the E2E stack, in P01.S10 | P01.S10 |
| UI-025 | Deployment queue page and its clean buttons | D | 🟡 | Implemented in the commit of P17.S12 on 2026-12-10: the Deployment queue page (`admin/src/lib/pages/DeploymentQueue.svelte`, route `/dashboard/deployments/queue`, in the sidebar under Projects) lists `GET /deployments/queue` in the shared table (kind, status, server, application or compose, deployment, queued at, started at) with server and application filters; per-row Clean queues and Clear deployments call the application or compose routes of the row and the global Clean deployment queue calls `POST /settings/clean-deployment-queue`, and each shows the counts its answer returns (`cleaned`; `cancelled` and `deleted`; `cancelled`). `bun run check` found 0 errors (17 warnings), `bun run test` passed 197 tests and `bun run build` passed. Not yet verified: `admin/e2e/queue.spec.ts` is written but was not run (no Docker on this machine); that is the final pass (D-21) | P17.S12 |
| UI-026 | The Requests page lists the requests of the access log | O | 🟡 | Implemented in the commit of P17.S13 on 2026-12-10: `Requests.svelte` no longer fetches the answer itself as an array; it reads `GET /monitoring/access-logs` through `accessLogsApi.list` as the Access Logs page does, unwrapping its `{ data, total_count }`, and lists the rows in the shared table with the method filter (kept in the client, because the endpoint takes no method parameter) and the status filter the endpoint takes, under the request-tracking switch and log-cleanup schedule it already held. `bun run check` found 0 errors (17 warnings), `bun run test` passed 197 tests and `bun run build` passed. Not yet verified: `admin/e2e/requests.spec.ts` is written but was not run (no Docker on this machine); that is the final pass (D-21) | P17.S13 |
| UI-028 | The client reads fields the API does not send | O | ✅ | `KNOWN_FIELDS` in `admin/scripts/check-api.ts` is empty. Each entry was fixed where its field was used: `Invitation` and `Server` are now the generated schemas (no page read the ten unsent server fields or an invitation's `created_at`); `build_secrets` moved from the `Application` answer to the `UpdateApplicationRequest` body that sends it; `Compose.project_id`, `Schedule.description`, `Registry.created_at` and `Backup.service_id`/`created_at`/`updated_at`, which no page read, are no longer declared, and the Overview backup table shows the sent `app_name` instead of the unsent service id and creation time; `Deployment.is_preview_deployment` is now `is_preview`, as the API names it; the web-server backup answers the generated `ManualBackupResponse` (`deployment_id`), where the schedule run keeps the `deploymentId` its route really sends; and `/cluster/status` is the generated `ClusterStatusResponse`, the Cluster page totalling managers and workers instead of a `nodes` count the API does not send. Verified 2026-12-10: `cd admin && bun run build` passes (its contract check: 475 calls, 34 held to the fields the API sends), and `bun run check` found 0 errors (17 warnings) and `bun run test` passed 197 tests. No browser or Docker run belongs to this step's Verify command | — |
| UI-030 | The application answer does not send what `save-build-type` accepts | O | ❌ | `POST /applications/{id}/save-build-type` writes `heroku_version`, `railpack_version`, `dockerfile`, `docker_context_path`, `docker_build_stage`, `publish_directory` and `is_static_spa`, and `ApplicationResponse` (`core/crates/oxploy-api/src/routers/application.rs`) sends none of them, so the Builder form of P17.S03 cannot show a saved value and leaves them out. Found while P17.S03 was implemented | P17.S16 |
| UI-031 | The Upload tab of the source picker says upload is unavailable, and the API serves it | O | ❌ | `admin/src/lib/components/SourceProviderForm.svelte` shows `Source upload is not available` on its Upload tab, and `POST /applications/{id}/upload` has deployed an application from an uploaded zip since P05.S04 (SRC-006), which makes `drop` the source type. Found while P17.S03 was implemented | P17.S16 |
| UI-032 | A health-check port and a Swarm stop grace period cannot be cleared | O | ❌ | `PATCH /applications/{id}` takes `health_check_port` and `stop_grace_period_swarm` as `Option`, and `null` means no change (`core/crates/oxploy-api/src/routers/application.rs`), so once either is set no request empties it; the form of P17.S03 says so under the field. Found while P17.S03 was implemented | P17.S16 |
| UI-027 | Approve a CLI sign-in in the browser, and confirm before a destructive action | PT | 🟡 | Implemented in the commit of P17.S09 on 2026-12-10: `/cli-login` (`CliLogin.svelte`) reads the request of the `user_code` of the link through `GET /auth/cli/request`, shows what asks, from where, with which scopes and for how long, and sends `POST /auth/cli/approve` or `/deny`; a reader not signed in is sent to the sign-in page and comes back through `?next=`, and `main.ts` turns the path the CLI opens, `/cli-login?user_code=…`, into the hash route. The `403` the API answers for a destructive action is caught once, in `request()` of `client.ts`, for `apiFetch` and `apiFetchRaw` alike: `StepUpPrompt.svelte` asks for the password or a 2FA code, sends `POST /auth/step-up`, and the held request goes again with the grant in `x-oxploy-step-up`, which the next requests carry for five minutes, while a dismissed dialog fails the action; the switch of `GET` and `PUT /settings/step-up` is on the Settings tab of the Authentication page. Not yet verified: that is the final pass (D-21) | P17.S09 |
| UI-029 | A change the API refuses is reported | O | ❌ | All 30 calls of `apiFetchRaw` in `admin/src/lib/api/client.ts` delete, revoke, remove or upload, and it never throws on a non-2xx answer, so `useMutation` takes the refusal for a success: it refetches, closes the dialog and leaves `error` empty, and the page says nothing (`client.test.ts` pins "delete uses apiFetchRaw"). The S3 Destinations page built in P17.S01 shows it too. Found while P17.S01 was implemented; `serversApi.delete` left the list in P17.S07, for the delete of a cloud server | P17.S15 |
| UI-033 | A template deploys to the default environment alone, and its values are made only as it runs | O | ❌ | `DeployTemplateRequest` (`core/crates/oxploy-api/src/routers/compose.rs`) takes no `environment_id` and no `server_id`, so the compose of a template deploy goes to the default environment of the project with no server, and its `SERVICE_*` values are made inside that request with no route to read them before, so the catalog page of P17.S04 shows them only after the deploy. Found while P17.S04 was implemented | P17.S17 |
| UI-034 | `POST /compose/templates/deploy` accepts a name that `POST /compose` refuses | O | ❌ | `deploy_template` (`core/crates/oxploy-api/src/routers/compose.rs`) does not call `validate_name_arg`, which `create_compose` applies to the same name, so a template is deployed under a name with spaces, capitals or a leading dash, and that name is the project its deploy hands to `docker compose -p` (`core/crates/oxploy-jobs/src/compose_builder.rs`). Found while P17.S04 was implemented | P17.S17 |
| UI-035 | The environment page lists and creates six engines alone | O | ❌ | `admin/src/lib/pages/project/Environment.svelte` reads six hard-coded listings, offers six engines in its create form and names six in its filter and labels, so a KeyDB, Dragonfly, ClickHouse, SQLite, Valkey, PostGIS, TimescaleDB or RustFS database can be neither created nor opened from the listing, although the database page opens on `…/{engine}/{id}` since P17.S05. Found while P17.S05 was implemented | P17.S18 |
| UI-036 | The Compose page lists every backup of the instance, and cannot create one | O | ❌ | `backupApi.listByService` (`admin/src/lib/api/client.ts`) calls `GET /backups?service_id=…`, and `ListBackupsQuery` (`core/crates/oxploy-api/src/routers/backup.rs`) takes `app_name` or `destination_id` alone, so the Backups tab of `ComposeDetail.svelte` shows every backup; its create dialog also sends no destination, which `create_backup` refuses. The database page asked the same until P17.S05. Found while P17.S05 was implemented | P17.S18 |
| UI-037 | The GitHub App flow sends the browser back to a JSON answer, not to a page | O | ❌ | The manifest of `POST /github/{id}/manifest` names `{panel}/api/v1/github/manifest/{id}/callback` as its `redirect_url` and `{panel}/api/v1/github/manifest/{id}/installed` as its `setup_url` (`core/crates/oxploy-api/src/routers/github_manifest.rs`), and both answer JSON to the browser GitHub sends there, so once the App is made, and again once it is installed, the user sees a document and goes back to the Git Providers page by hand to read what became of the App. Found while P17.S06 was implemented | P17.S19 |
| UI-038 | The domain and proxy pages still lack the switch, the primary, the certificate of a domain and the rebuild of the routes | O | ❌ | No page calls `POST /domains/{id}/toggle` (DOM-007), `POST` and `DELETE /domains/{id}/primary` (DOM-018), `POST /servers/{id}/proxy/reconcile` (PRX-020), the discovery and the import of the routers of a Traefik (PRX-021), the wildcard domain of a server (DOM-013), the snapshots of `acme.json` (DOM-011), `POST /settings/certificates/check-expiry` (DOM-012) or `POST /settings/proxy-version/check`, and the Add Domain forms of the application and of the compose send no `certificate_id`, so an uploaded certificate cannot be served to a domain made there, which is the only way Caddy serves one (PRX-023). The Do text of P17.S06 named none of them. Found while P17.S06 was implemented | P17.S20 |
| UI-039 | The Proxy page asks for its certificates again after every answer | O | ❌ | The `$effect` of `admin/src/lib/pages/settings/ServerProxy.svelte:101` calls `acme.refetch()` while the proxy is Traefik, and `refetch` reads `data` of `useQuery` before its first `await` (`admin/src/lib/api/use-query.svelte.ts`), so the effect depends on the state each answer sets and asks again as often as the server answers. Read in the source while P17.S07 was implemented; never seen in a browser. | P17.S21 |
| UI-040 | The observability pages lack the traffic analytics, the health monitor, the metrics agent, the alert thresholds and the runs of a schedule | O | ❌ | `admin/src/lib/api/client.ts` has no call to `GET` and `PUT /servers/{id}/traffic`, `GET /applications/{id}/traffic` or `GET /compose/{id}/traffic` (OBS-019), to `PUT`, `GET` and `DELETE /applications/{id}/health-monitor` and its `results` (OBS-023), to `GET` and `DELETE /servers/{id}/agent` and its `install`, `upgrade`, `token/rotate` and `token/revoke` (OBS-007, OBS-008), to `GET /schedules/{id}/executions` (OBS-022), or to `GET` and `PUT /monitoring/alert-thresholds`, `POST /monitoring/test-alert` and `POST /settings/clean-monitoring`. The Do text of P17.S08 named none of them. Found while P17.S08 was implemented | P17.S22 |
| UI-041 | The Notifications page has no form for the weekly digest, the routes and the thread of an event on Telegram | O | ❌ | `admin/src/lib/pages/settings/Notifications.svelte` has no call to `GET` and `PATCH /notifications/digest/settings`, `GET /notifications/digest/preview` or `POST /notifications/digest/send` (NTF-030), to `GET` and `POST /notifications/routes`, `PATCH` and `DELETE /notifications/routes/{id}` or `GET /notifications/routing/coverage` (NTF-031), to the `event_thread_ids` of `POST /notifications/telegram` and `PATCH /notifications/telegram/{id}` (NTF-026), or to `POST /notifications/test-all` (NTF-004). The Do text of P17.S08 named the event toggles alone. Found while P17.S08 was implemented | P17.S23 |
| UI-042 | The Users page has no control for the roles, for the lifecycle of an account, or for the service users | O | ❌ | `admin/src/lib/pages/settings/Users.svelte` lists, creates and deletes users and invites, and calls nothing else: no page calls `PATCH /organizations/{id}/members/{member_id}/role` (IAM-007; `organizationsApi.updateMemberRole` is in the client and unused), `/organizations/{id}/members/{member_id}/permissions` (IAM-009, IAM-031), `/custom-roles` (IAM-010), `POST /admin/users/{id}/ban`, `/unban`, `/impersonate` and `POST /admin/impersonation/stop` (IAM-023), `POST /admin/users/{id}/force-password-reset` (IAM-027), `/users/me/delete-account` and `DELETE /users/me` (IAM-022), or `/organizations/{id}/service-users` (IAM-034). The Do text of P17.S09 named the tokens, the sign-in settings and the passkeys. Found while P17.S09 was implemented | P17.S24 |
| UI-043 | The link of an invitation and of a password reset opens the sign-in page | O | ❌ | The panel sends `{admin_url}/accept-invitation?token=…` and `{admin_url}/reset-password?token=…` (`build_verification_url` in `core/crates/oxploy-auth/src/verification.rs`), which its static fallback answers with the SPA; the router picks the page by the hash of the address, so the browser opens the sign-in page, and under the hash route `window.location.search`, the only place `AcceptInvitation.svelte` and `ResetPassword.svelte` read the token, is empty. Read in the source while P17.S09 was implemented, which turns `/cli-login` into a hash route in `main.ts` for the same reason; never opened in a browser | P17.S25 |
| UI-044 | A logo or a favicon cannot be removed, and the branding cannot be reset | O | ❌ | `core/crates/oxploy-api/src/routers/whitelabel.rs` has `POST /whitelabel/logo` and `POST /whitelabel/favicon` and no route that removes one, and `configured` is only ever set to `true` (`update_whitelabel` and `store_image`), so once the branding is saved no request brings back the look of the panel. The Branding page of P17.S10 can only replace an image and send the colors the panel answers by default. Found while P17.S10 was implemented | P17.S26 |
| UI-045 | The Web Server page does not reach where the panel answers | O | ❌ | No page calls `GET` and `POST /settings/panel-domain` or `DELETE /settings/panel-domain/{host}`, so the addresses the panel was reached at before and its `nip.io` name (DOM-015, DOM-017), the certificate type and the uploaded certificate it is served with (DOM-020, DOM-021) cannot be seen or changed from the browser; `WebServer.svelte` saves the host, HTTPS and the email alone, through `PATCH /settings`. Found while P17.S10 was implemented | P17.S27 |
| UI-046 | `POST /settings/reload-server` answers `ok` whatever happened | O | ❌ | `reload_server` (`core/crates/oxploy-api/src/routers/settings.rs`) ignores whether the daemon could be reached and whether the container it restarts under the fixed name `oxploy` was restarted, then answers `{"status":"ok","message":"Server reload initiated"}`, so a panel that could not restart itself answers as one that did; no page calls it. Found while P17.S10 was implemented, reading the settings routes no page reached | P17.S28 |

## Steps

### P17.S01 — Shared table and form
- **Features:** UI-003
- **Depends on:** P16.S02
- **Do:** Build `ResourceTable` and `ResourceForm`, driven by a typed field list: text, secret, number, toggle, select, code, list. They handle loading, empty, error, and problem+json field errors. Convert one existing settings page as proof, and remove more lines than are added. All later steps use these.
- **Acceptance:** A new CRUD page takes under 50 lines. The converted page behaves the same.
- **Verify:** `cd admin && bun run check && bun run test`
- **Size:** M
- **Implemented:** 2026-12-10. Verification is deferred to the final pass (D-21). Check first, in the browser, the S3 Destinations page: that a create the API refuses with a 422 shows the reason under its field, and that the page behaves as before.

### P17.S02 — Simplify
- **Features:** UI-004, UI-005, UI-021
- **Depends on:** P17.S01
- **Do:** Remove unused dependencies. Keep `chart.js` only for the existing monitoring page. Switch to the generated client. Group navigation by Projects, Servers, Settings. Remove every UI control that leads to a 501, or show that it is unavailable, and remove them all by 1.0.
- **Acceptance:** `bun run build` passes with fewer packages. No visible control leads to a 501.
- **Verify:** `cd admin && bun run build`
- **Size:** S
- **Implemented:** 2026-12-10. Verification is deferred to the final pass (D-21). Check first that `bun run build` passes with the 238 packages of `bun.lock`, and that the sidebar shows the three groups and opens a page of each.

### P17.S03 — Application pages
- **Features:** UI-006, UI-007, UI-008
- **Depends on:** P17.S01, P04.S06, P05.S03, P05.S06, P05.S07
- **Do:** Add form sections for sources, builders, build options, limits, health checks, Swarm settings, hooks, previews, rollback, clone and move. Show JSON fields as a code box with server-side validation.
- **Acceptance:** Each option can be set from the UI, and the browser smoke confirms a saved value is applied at deploy.
- **Verify:** `cd admin && bunx playwright test applications`
- **Size:** L
- **Implemented:** 2026-12-10. Verification is deferred to the final pass (D-21). Check first that a limit, a health-check path and a Swarm JSON field saved from the browser are still shown after a reload, and that a malformed Swarm JSON box shows the API's reason under it; the builder versions are left for P17.S16.

### P17.S04 — Compose and catalog pages
- **Features:** UI-009
- **Depends on:** P17.S01, P06.S04
- **Do:** Add a searchable template list with a category filter, and a deploy form that shows generated values. Add per-service start, stop, restart. The list is plain text and icons, with no custom layout.
- **Acceptance:** Search and deploy a template in under a minute from the browser.
- **Verify:** `cd admin && bunx playwright test compose`
- **Size:** M
- **Implemented:** 2026-12-10. Verification is deferred to the final pass (D-21). Check first that a bundled template deployed from the page lists its generated `SERVICE_*` values and its domain, and that a Start, Stop or Restart on one service of the stack's compose leaves the other services' containers as they were.

### P17.S05 — Database and backup pages
- **Features:** UI-010, UI-011
- **Depends on:** P17.S01, P07.S05, P07.S07, P08.S04
- **Do:** Generate one detail page from the engine description so new engines add no page code. Add TLS, config, init scripts and import. Add the logical databases and users with their privileges, a dump restored into one of them, and the top queries, from the routes of P07.S07. Add backup history, replica destination, download and restore with live logs.
- **Acceptance:** All ten engines use one page. A restore from the UI shows live logs.
- **Verify:** `cd admin && bunx playwright test databases`
- **Size:** M
- **Implemented:** 2026-12-10. Verification is deferred to the final pass (D-21). Check first, in the browser, that a Postgres database shows the Import, Databases and Backups tabs, that a TLS switch saved on the Advanced tab is still shown after a reload, and that a dump sent into a logical database and a restore from the Backups tab each stream their log while they run.

### P17.S06 — Proxy, DNS and Git pages
- **Features:** UI-012, UI-013
- **Depends on:** P17.S01, P09.S08, P10.S02
- **Do:** Add a proxy choice per server, certificate list, DNS records, tunnels, and forward auth. Add Git provider test buttons and the GitHub App manifest flow. Show DNS warnings on the domain form.
- **Acceptance:** Create a domain with auto DNS from the browser against a fake provider. Create a GitHub App through the manifest flow against a fake GitHub.
- **Verify:** `cd admin && bunx playwright test proxy git`
- **Size:** M
- **Implemented:** 2026-12-10. Verification is deferred to the final pass (D-21). Check first that a domain added from the application page with HTTPS and Let's Encrypt, under a zone a fake Cloudflare holds, gets its record made and shows the DNS note on the form, and that the browser suite is given a stand-in for GitHub's page of the manifest before the GitHub App flow is run, since it has none.

### P17.S07 — Server pages
- **Features:** UI-014
- **Depends on:** P17.S01, P11.S03, P11.S04, P11.S08
- **Do:** Add per-check validation results, security tools, patching, cloud token and create-server forms. Destructive actions need a typed confirm.
- **Acceptance:** Add a server through a fake Hetzner from the browser. A ban and an unban work.
- **Verify:** `cd admin && bunx playwright test servers`
- **Size:** M
- **Implemented:** 2026-12-10. Verification is deferred to the final pass (D-21). Check first, against a stand-in for Hetzner (`OXPLOY_HETZNER_API_BASE`), that a token added on the page lists its regions, sizes and images and a server created from them ends `ready` with its log streaming, then that a ban and an unban change the banned addresses of a server with fail2ban; the `servers` spec the Verify line names is not written yet.

### P17.S08 — Observability and notification pages
- **Features:** UI-016, UI-017
- **Depends on:** P17.S01, P12.S05, P13.S03
- **Do:** Use number tiles and tables, except for the charts that already exist. Add drain and telemetry forms. Add all event toggles.
- **Acceptance:** Enable a drain and an event from the browser, and both take effect.
- **Verify:** `cd admin && bunx playwright test monitoring notifications`
- **Size:** S
- **Implemented:** 2026-12-10. Verification is deferred to the final pass (D-21). Check first, on the Log Drains page, that an Axiom drain saved to a server which reaches a fake HTTP sink starts its container and the page shows it running, then that a channel added with one event turned on receives that event alone and that the toggles still show it after a reload; the `notifications` spec the Verify line names is not written, and `e2e/monitoring.spec.ts` only opens the Monitoring page.

### P17.S09 — Identity and variable pages
- **Features:** UI-018, UI-019, UI-023, UI-027
- **Depends on:** P17.S01, P14.S04, P14.S08, P15.S05
- **Do:** Add token scopes, OAuth and SSO settings, SCIM tokens and passkeys. Add the page that approves or denies a CLI sign-in, the prompt that confirms a destructive action, and the switch of that setting. Add a per-variable table with flags, plus paste-as-`.env`, shared variables and secret manager links, and a button that fills the table from the repository's `.env.example` (`POST …/env-vars/prefill`, ENV-012).
- **Acceptance:** Create a scoped token, and it is limited as expected. Paste a `.env` and see correct rows. Reopen the page, and saved variables are still there.
- **Verify:** `cd admin && bunx playwright test identity variables`
- **Size:** M
- **Implemented:** 2026-12-10. Verification is deferred to the final pass (D-21). Check first that a key made on the API Keys page with the `read` scope alone is refused (`403`) when it sends a write, then that the variable table of an application lists what was saved after the page is reopened and that a pasted `.env` gives its rows.

### P17.S10 — Settings, updates, onboarding, search
- **Features:** UI-020
- **Depends on:** P17.S01, P16.S04
- **Do:** Add update controls with a changelog, a global search box, and the instance settings still missing, including whitelabel branding (name, colors, logo/favicon upload; API from P14.S09). Keep onboarding to a short checklist.
- **Acceptance:** A panel update works from the browser. Search finds a resource by name.
- **Verify:** `cd admin && bunx playwright test settings`
- **Size:** S
- **Implemented:** 2026-12-10. Verification is deferred to the final pass (D-21). Check first that an update started on the Updates page is followed to its outcome while the panel is replaced, then that the palette finds an application by name and opens its page in the right project.

### P17.S11 — Pages for the Rust reference features
- **Features:** UI-022
- **Depends on:** P17.S01, P05.S13, P06.S06, P11.S12, P13.S04, P14.S10, P15.S06
- **Do:** Add one table and one form each for builds, service dependencies, compose options, alert history, user groups, global variables, and terminal sessions. No new dependencies.
- **Acceptance:** Each feature can be used from the browser, and the browser smoke covers it.
- **Verify:** `cd admin && bunx playwright test rust_refs`
- **Size:** M
- **Implemented:** 2026-12-10. Verification is deferred to the final pass (D-21). Check first, in the browser, that a build made on the Builds page runs from its Run button and that its first version appears under the table with its log, and that a session started on the Terminals page is still listed, and attaches with its past, after the page is reopened; the `rust_refs` spec the Verify line names is not written.

### P17.S12 — Deployment queue page
- **Features:** UI-025
- **Depends on:** P17.S01, P02.S04
- **Do:** One table of `GET /deployments/queue` (kind, status, server, application or compose, deployment, queued at, started at) with the server and application filters, and buttons for `clean-queues`, `clear-deployments` and `settings/clean-deployment-queue` that show the counts each returns. No new dependencies.
- **Acceptance:** A queued deployment shows in the table and leaves it after Clean queues; a running one stays.
- **Verify:** `cd admin && bunx playwright test queue`
- **Size:** S
- **Implemented:** 2026-12-10. Verification is deferred to the final pass (D-21). The browser spec (`admin/e2e/queue.spec.ts`) exists but was not run: no Docker on this machine. Check first, in the browser, that a queued deployment shows in the table and leaves it after Clean queues while a running one stays.

### P17.S13 — The Requests page lists what the access log answers
- **Features:** UI-026
- **Depends on:** P17.S01, P12.S10
- **Do:** Make the Requests page read `GET /monitoring/access-logs` through the client as the Access Logs page does (the `data` of the answer), from the shared table, with the method and status filters the endpoint takes.
- **Acceptance:** With the access log on, a request to an application is listed on the Requests page.
- **Verify:** `cd admin && bunx playwright test requests`
- **Size:** S
- **Implemented:** 2026-12-10. Verification is deferred to the final pass (D-21). The browser spec (`admin/e2e/requests.spec.ts`) exists but was not run: no Docker on this machine. Check first, in the browser, that with request tracking on a request to an application is listed on the Requests page, and that the method and status filters narrow it.

### P17.S14 — The client reads only fields the API sends
- **Features:** UI-028
- **Depends on:** P16.S02
- **Do:** For every entry of `KNOWN_FIELDS` in `admin/scripts/check-api.ts`, send the field from the API where the page needs it, or stop the client declaring it, and delete the entry, until the list is empty.
- **Acceptance:** `KNOWN_FIELDS` is empty and `cd admin && bun run build` passes.
- **Verify:** `cd admin && bun run build`
- **Size:** S

### P17.S15 — A change the API refuses is reported
- **Features:** UI-029
- **Depends on:** P17.S01
- **Do:** Make the 30 calls of `apiFetchRaw` in `admin/src/lib/api/client.ts` throw an `ApiError` when the API refuses them, as `apiFetch` does, keeping the `Response` for the upload whose status a caller reads and for the logs that `ComposeDetail.svelte` reads as text, so that `useMutation` sets `error` and `fields` and the page shows the reason. No new dependencies.
- **Acceptance:** A delete the API refuses leaves the row in place and shows the reason, and no page takes a refusal for a success.
- **Verify:** `cd admin && bun run check && bun run test`
- **Size:** S

### P17.S16 — What the application page still lacks
- **Features:** UI-030, UI-031, UI-032
- **Depends on:** P17.S03
- **Do:** Add `heroku_version`, `railpack_version`, `dockerfile`, `docker_context_path`, `docker_build_stage`, `publish_directory` and `is_static_spa` to `ApplicationResponse`, regenerate both clients with `just gen-api`, and add the fields to the Builder form of the application page. Make the Upload tab of the source picker send the archive to `POST /applications/{id}/upload` instead of saying it is unavailable. Make `health_check_port` and `stop_grace_period_swarm` clearable, as the other nullable fields of the same request are, and drop the note under the two fields of the application page. No new dependencies.
- **Acceptance:** A Heroku version saved from the browser is still shown after a reload, and the build uses that builder image. A zip uploaded from the browser is deployed. A cleared health-check port is empty after a reload.
- **Verify:** `cd admin && bunx playwright test applications`
- **Size:** M

### P17.S17 — What a template deploy still lacks
- **Features:** UI-033, UI-034
- **Depends on:** P17.S04
- **Do:** Add `environment_id` and `server_id` to `DeployTemplateRequest`, so the deploy form of the catalog page chooses them, and a route that answers the values a template deploy would generate, so the form shows them before the deploy. Make `deploy_template` refuse a name `create_compose` refuses. No new dependencies.
- **Acceptance:** A template deployed into a chosen environment and server lands there, a value changed in the form is the one its container gets, and a name with a space is refused.
- **Verify:** `cd admin && bunx playwright test compose`
- **Size:** M

### P17.S18 — The environment and compose pages still name six engines and every backup
- **Features:** UI-035, UI-036
- **Depends on:** P17.S05
- **Do:** Make the environment page read `GET /database-engines`: its listings, its create form and its type filter cover every engine, so a database of any engine can be created there and opened on its page. Make the Compose page list its backups by `app_name`, and give its create form a destination and a replica destination. No new dependencies.
- **Acceptance:** A KeyDB database created from the environment page opens on the database page, and the Compose page lists its own backups alone.
- **Verify:** `cd admin && bunx playwright test databases compose`
- **Size:** S

### P17.S19 — The GitHub App flow lands on a page
- **Features:** UI-037
- **Depends on:** P17.S06, P10.S02
- **Do:** Have the two callbacks of the manifest flow answer a browser navigation with a redirect to the Git Providers page, where the section of the provider says what became of the App and of its installation, and keep the JSON answer for a client that asks for one.
- **Acceptance:** From Create GitHub App to an installed App, the browser shows no JSON document.
- **Verify:** `cd admin && bunx playwright test git`
- **Size:** S

### P17.S20 — What the domain and proxy pages still lack
- **Features:** UI-038
- **Depends on:** P17.S06
- **Do:** On the domain rows of the application and of the compose, add the switch of DOM-007 and the primary of DOM-018, and give both Add Domain forms the uploaded certificate that a `custom` domain names (PRX-023). On the Proxy page, add the rebuild of every route of the server (PRX-020), the discovery and the import of the routers of a Traefik (PRX-021), the wildcard domain of the server (DOM-013), the snapshots of `acme.json` with their restore and their delete (DOM-011) and the check of the expiry of the certificates run now (DOM-012). No new dependencies.
- **Acceptance:** A domain switched off answers 404, a disabled one is refused as primary, a domain that names an uploaded certificate is served with it on Caddy, and a snapshot is restored from the page.
- **Verify:** `cd admin && bunx playwright test proxy`
- **Size:** M

### P17.S21 — The Proxy page asks for its certificates once
- **Features:** UI-039
- **Depends on:** P17.S06
- **Do:** Make the certificates of the Proxy page be read once for a server that routes through Traefik, by keeping the call to `refetch` out of what its `$effect` reads (`untrack`, or a mutation, as the create-server form of P17.S07 does), so that an answer does not run the effect again. No new dependencies.
- **Acceptance:** With the Proxy page open on a server that routes through Traefik, the network log holds one request for the certificates, and one more after the proxy is switched.
- **Verify:** `cd admin && bunx playwright test proxy`
- **Size:** S

### P17.S22 — What the observability pages still lack
- **Features:** UI-040
- **Depends on:** P17.S08
- **Do:** Give the application page a Health Monitor tab: one form for the policy of `PUT /applications/{id}/health-monitor` and the table of `GET /applications/{id}/health-monitor/results`, with the removal behind a confirm. Give the Servers page the metrics agent of a server: its status, the install, the upgrade, and the rotation and the revocation of its token. Give the Monitoring page the alert thresholds of `GET` and `PUT /monitoring/alert-thresholds`, a Test alert button for `POST /monitoring/test-alert` and the cleanup of the history. Add one table and one form for the traffic analytics of a server (`GET` and `PUT /servers/{id}/traffic`) and one table each for those of an application and of a compose, and the table of the runs of a schedule from `GET /schedules/{id}/executions` on the Schedules page. No new dependencies.
- **Acceptance:** A policy saved from the browser restarts a failing application at its threshold and lists its checks. A server with analytics on shows the requests of an application. A schedule that fired lists its run.
- **Verify:** `cd admin && bunx playwright test monitoring applications schedules`
- **Size:** M

### P17.S23 — What the Notifications page still lacks
- **Features:** UI-041
- **Depends on:** P17.S08
- **Do:** On the Notifications page, add the weekly digest (the settings of `GET` and `PATCH /notifications/digest/settings`, the preview of `GET /notifications/digest/preview` and Send now for `POST /notifications/digest/send`), the routes (`GET` and `POST /notifications/routes`, `PATCH` and `DELETE /notifications/routes/{id}`) with the coverage report of `GET /notifications/routing/coverage` naming the events that reach no channel, the thread of each event on a Telegram channel (the `event_thread_ids` of `POST /notifications/telegram` and of `PATCH /notifications/telegram/{id}`), and a Test all button for `POST /notifications/test-all`, each as one table and one form from the shared components. No new dependencies.
- **Acceptance:** A route made from the browser sends its event to the channels of the route alone, the report lists an event that reaches no channel, and a message lands in the thread of its event on a fake Telegram.
- **Verify:** `cd admin && bunx playwright test notifications`
- **Size:** M
### P17.S24 — What the Users page still lacks
- **Features:** UI-042
- **Depends on:** P17.S09
- **Do:** On the Users page, list the members of the organization in the shared table with their role and the projects, environments and services each may reach, changed from a form through the role route and the permissions route, and give the custom roles their table and form (`/custom-roles`). On each user, add Ban, Unban, Force a password reset and Impersonate behind a confirm, with Stop impersonating in the layout, and on the Profile page the removal of the account with its emailed code behind a typed confirm. Give the service users of the organization a table and a form. No new dependencies.
- **Acceptance:** A member made admin from the browser can do what an admin does, a banned user cannot sign in, and an account removed from the Profile page is gone.
- **Verify:** `cd admin && bunx playwright test identity users`
- **Size:** M
### P17.S25 — The links of an invitation and of a password reset reach their pages
- **Features:** UI-043
- **Depends on:** P17.S09
- **Do:** In `main.ts`, turn `/accept-invitation` and `/reset-password` into their hash routes with the query, as P17.S09 does for `/cli-login`, and make both pages read the token from the query of the router, keeping the query of the path for a link that is opened as it is. No new dependencies.
- **Acceptance:** The link of an invitation mailed by the panel opens the invitation page with the invitation read, and the link of a password reset opens the page that sets the password.
- **Verify:** `cd admin && bunx playwright test auth`
- **Size:** S
### P17.S26 — What the branding still lacks
- **Features:** UI-044
- **Depends on:** P17.S10, P14.S09
- **Do:** In `routers/whitelabel.rs`, add `DELETE /whitelabel/logo` and `DELETE /whitelabel/favicon`, which remove the file under the data dir and the reference to it, and `DELETE /whitelabel`, which forgets the name, the colors and both images and answers the defaults with `configured` false; regenerate both clients with `just gen-api`, and give each slot of the Branding page a Remove button and the page a Reset behind a confirm. No new dependencies.
- **Acceptance:** A logo removed from the browser is gone from the sign-in pages after a reload, and a reset panel shows its own look again.
- **Verify:** `cargo test -p oxploy-api whitelabel_ && cd admin && bunx playwright test settings`
- **Size:** S
### P17.S27 — Where the panel answers, from the Web Server page
- **Features:** UI-045
- **Depends on:** P17.S10, P09.S12, P09.S18
- **Do:** On the Web Server page, show what `GET /settings/panel-domain` answers (the addresses the panel was reached at, its `nip.io` name and the certificate type) and move the panel to a domain through `POST /settings/panel-domain`, with the certificate type, the uploaded certificate Caddy serves and whether to make the DNS record, and remove an address through `DELETE /settings/panel-domain/{host}`, each from the shared form and behind a confirm where the address of the panel itself changes. No new dependencies.
- **Acceptance:** A panel moved to a domain from the browser answers at that domain, and its old address is gone from the list.
- **Verify:** `cd admin && bunx playwright test settings`
- **Size:** S
### P17.S28 — `POST /settings/reload-server` says what became of the restart
- **Features:** UI-046
- **Depends on:** P17.S10
- **Do:** Make `reload_server` (`core/crates/oxploy-api/src/routers/settings.rs`) find the container the panel runs in as the update of the panel does (`own_container`), answer the error of the daemon and of the restart as an `ApiError` instead of `ok`, and name the container it restarted; no page calls it. No new dependencies.
- **Acceptance:** With no daemon to ask, the route answers an error and not `ok`.
- **Verify:** `cargo test -p oxploy-api reload_server`
- **Size:** S
