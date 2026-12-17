# Threat model

Step P18.S01 (REL-001), written 2026-12-15 against the tree at
`e8ec0498` plus the fixes this review landed. It covers the panel
(`oxploy-api`), the job workers, `ServerContext` (the only route to a
server's Docker, shell and files), and every outbound call the panel
makes on a user's behalf.

How to read the severities: a finding is **open** only if it is listed
under Residual risk with a severity and no mitigation test. Four real
findings were found and fixed in this review (F1-F4 below); none is
open. Two residual risks are **design boundaries** already written in
`docs/architecture.md` (anyone who can deploy to a server is
root-equivalent on it; the panel container itself holds the host
Docker socket). They are recorded here as boundaries with operator
guidance, as `docs/architecture.md` states them — not as a new owner
sign-off, which this review does not claim. No outside review was
bought (the step's "if the budget allows"); this is an internal review
of the tree as it stands.

## Actors and trust boundaries

| Actor | Can reach | Trusted? |
|---|---|---|
| Platform admin / org owner | Everything in their organization, panel settings | Yes, for their org |
| Member with a resource permission (create/update/execute on apps, compose, databases) | Those resources in their org only | For those resources; not for the host or other tenants |
| Holder of a leaked API token or session | Whatever the token's scopes allow (T2) | No |
| The code a tenant deploys (app, build, compose service) | Its own containers and volumes | No |
| A hostile repository or compose file | The clone and build that read it | No |
| A remote server the panel manages | Its own workloads, the secrets sent to it, what it reports back | For its own workloads; no further |
| An internet client | Login, public webhooks, public pages | No |

Boundaries that carry the model: browser/session to API (scoped
tokens beside sessions), tenant to tenant (organization rows plus
RBAC, capability checks per resource), tenant code to host (containers,
mounts, privileged options), panel to server (SSH with host-key
verification, Docker only over that tunnel or the local socket), panel
to the internet (URLs a user configured).

## Threats

### T1 — A user who controls an app attacks the host or another tenant

Abuse cases: read another organization's app or secrets by guessing
an id; mount a host path (`/`, the Docker socket, the panel's data
directory) into their container; run a container privileged, on the
host network, or with host device access; read another tenant's
environment through env endpoints.

Mitigations:

- Every route carries a permission check, and resource capabilities
  (logs, terminal, env read) are checked against the resource's own
  organization. Cross-organization reads answer 404, not 403.
  Tested by `rbac_scoped_member_matrix_and_cross_org_404` in
  `core/crates/oxploy-api/tests/identity_p14_tests.rs` and the
  two-tenant SCIM tests in `core/crates/oxploy-api/tests/scim_api_tests.rs`.
- Privileged custom Docker run options (`--privileged`, `--device`,
  host namespaces, dangerous capabilities) are refused unless the
  instance setting `allow_privileged_container_options` (default off,
  admin-only) is on. Tested by
  `patch_gates_privileged_and_swarm_incompatible_container_options`
  in `core/crates/oxploy-api/tests/application_runtime_tests.rs`.
- Compose projects can refuse privileged services, host networking
  and host mounts per project (`ComposePolicy`, CMP-021), including
  variable-filled values and named volumes bound to host paths, which
  are refused as unverifiable rather than waved through. Pinned by
  the `security_compose_policy_*` tests in
  `core/crates/oxploy-domain/src/compose/policy.rs` and the
  `compose_policy` scenario in the E2E runner.
- Env values are masked unless the caller holds the update-level
  permission for that resource, and sealed at rest (T9).

Residual risk (design boundary, Medium): the compose policy is
**opt-in per project and off by default**, because single-operator
installations legitimately bind-mount host paths (media libraries,
photo archives). Anyone who can deploy a compose service into a
project without the policy on can mount host paths into a container
on that server — which is the documented boundary in
`docs/architecture.md`: treat anyone who can deploy as root on that
server. Multi-user operators should turn all three policy switches
on per project; the panel cannot tell a legitimate `/srv/media`
mount from a hostile one. No critical or high *open finding* is
claimed here: the switch exists, is tested, and the guidance is
this paragraph. Operators who need the host protected from their
own deployers need that default changed, which is a product
decision above this review.

### T2 — A leaked token or session

Abuse cases: a stolen API key used from elsewhere; a session cookie
replayed after logout, password reset or ban; a read-only token used
to mutate; a deploy-only token used to read secrets.

Mitigations:

- Sessions are stored hashed and expire (absolute, plus the 24-hour
  rolling window); password reset and admin bans revoke them. API
  keys carry scopes (read, read-sensitive, deploy, write, root
  ceiling at creation) with a defense-in-depth method guard so a
  read or deploy token gets 403 on mutating routes even where a
  handler forgets its own check. Tokens also carry expiry and an
  optional instance IP allow-list that fails closed when the client
  address cannot be determined or the list cannot be loaded.
  Tested by `token_scopes_read_deploy_masking_and_owner_ceiling`,
  `token_scopes_expiry_warning_fires_once` and
  `token_scopes_ip_allowlist_denies_and_cli_clear_recovers` in
  `core/crates/oxploy-api/tests/identity_s04_tests.rs`.
- WebSocket credentials are re-validated every 30 seconds for the
  life of the socket (session revocation, expiry, the rolling
  window, API-key validity), and the credential is taken from the
  `__Host-` cookie or the `Sec-WebSocket-Protocol: bearer.` header —
  never the URL, so it stays out of access logs. Unauthenticated and
  invalid-credential upgrades are refused on every endpoint; tested
  by the matrix in `core/crates/oxploy-api/tests/ws_auth_tests.rs`.
- Login throttling is per-account lockout (in `oxploy-auth`) on top
  of the HTTP governor.

Residual risk (Low): a leaked full-scope token is the account until
it is revoked or expires; scoping and the IP allow-list are the
mitigation, and both are opt-in per token. The HTTP governor keys
on `SmartIpKeyExtractor` (forwarded headers first), so a direct
client can rotate `X-Forwarded-For` to spread *password spraying*
across accounts; per-account lockout still binds each account. The
WebSocket limiter (T10) does not have this flaw.

### T3 — A hostile Git repository

Abuse cases: a repository URL or branch name that runs a command on
the panel (option injection, `ext::` transport); a pinned commit or
ref that is really a revision expression or a second refspec; a
submodule on another host harvesting the clone's credential; a token
in the URL echoed into the deploy log through git's own errors; a
repo whose build scripts run with the panel's privileges.

Mitigations:

- `clone_repository` in `core/crates/oxploy-infra/src/git/operations.rs`
  is the one boundary every clone crosses (git2, and the git CLI on
  the LFS path). Since this review it refuses, before anything is
  fetched: a URL starting with `-`, whitespace or control characters,
  the `<transport>::` syntax (`ext::sh -c ...` is a command to git),
  and schemes outside http, https, ssh, git and file. The branch is
  validated with the domain branch validator, which now also refuses
  a leading `-` or `.`, a `..` or empty component, and a trailing
  `/` or `.`. Pinned by `security_git_*` in the test module of
  `core/crates/oxploy-infra/src/git/operations.rs` (including
  that the `ext::` command does not run, and that a plain local clone
  of a named branch still works). Finding F2.
- The CLI clone passes `--` before the URL and the branch only as the
  value of `-b`; credentials travel in the child's environment to a
  helper that answers only for the clone's own host (and protocol),
  and the clone's token is locked into the deploy log redactor.
- Commit SHAs are validated to 4-64 hex digits and a commit ref must
  be a plain `refs/...` path of safe characters, so neither can be
  read as an option, a revision range or a second refspec.
- Submodules on another host than the clone are refused before
  anything is fetched from them (SRC-013): a clone gives its
  credential to its own host alone.
- User-facing deploys reach the clone only through URLs the deploy
  job built or accepted as its own (`is_own_url`: http, https, ssh
  or `git@`), so a `file://` or local-path URL typed into an
  application does not become a panel-local clone.

Residual risk (Low): scheme-less local paths stay legal at the
`clone_repository` boundary itself for internal callers (tests,
local mirrors); the user-facing gate above is what keeps a tenant
from using one. Build scripts in a hostile repo run inside the
build, as builds do; the panel's protection is that builds run in
Docker build containers, not on the panel host, and their output is
redacted (T9). Egress from builds is not restricted (Low).

### T4 — A hostile compose file

Covered with T1: the per-project policy, its refusal of
variable-filled mount/privileged values as unverifiable, of
`include:` and cross-file `extends:` when a switch is on, and of
named volumes bound to host paths through `driver_opts`.
Compose creation and deploy also validate the file before Docker
sees it (`core/crates/oxploy-api/tests/compose_create_validation_tests.rs`).

Residual risk: the same default-off boundary as T1 (Medium there).

### T5 — A compromised remote server

Abuse cases: a server impersonates a registered host and harvests
the SSH credential or the secrets the panel sends it; a compromised
server lies about container state or logs; a compromised server
uses its metrics-agent token against the panel.

Mitigations:

- SSH host keys are trust-on-first-use stored in the panel's
  `known_hosts`, and every later connection verifies against it; a
  mismatch is refused and logged as a possible MITM. The credential
  and the secrets for a deploy are sent only over that verified
  connection, only to the server the resource names (`ServerContext`
  resolution never falls back to local for a remote id).
- A server receives only what runs on it: its apps' env and build
  context at deploy time. It holds no panel secret that mints panel
  credentials; the agent ingest token is per-server and rate
  limited, and its surface is metrics pushes.
- Server-supplied text (logs, status) is data to the panel and is
  rendered as text by the admin; a lying server can falsify its own
  apps' reported state, which is why its state is not evidence
  about the panel.

Residual risk (Medium, boundary): the first connection to a new
host is trusted on first use, so an attacker who is already between
the panel and a not-yet-registered host at that moment wins that
host key. And a compromised server necessarily exposes the
workloads and secrets placed on it — that is the boundary in
`docs/architecture.md`. Do not place a server you do not control
in the panel and expect its secrets to stay yours.

### T6 — SSRF through webhooks, notification URLs and other outbound calls

Abuse cases: a user with notification permission points a webhook at
`http://169.254.169.254/latest/meta-data/`, at the panel's own API,
or at a LAN admin service, and the panel POSTs to it; a public
endpoint answers with a redirect to an internal address; an import
source URL is a name that resolves to a private address.

Mitigations (finding F3, fixed in this review):

- Every URL-taking notification sender (Slack, Discord, Teams, Lark,
  Mattermost, generic webhook, Gotify, ntfy) now validates its
  destination at construction in
  `core/crates/oxploy-notifications/src/channels/url_guard.rs`:
  http/https only, a host, no credentials in the URL, and no
  link-local, metadata (including the ECS address in 169.254.0.0/16
  and `metadata.google.internal`), unspecified or multicast literal
  address. The refusal error never echoes the URL, because a
  webhook URL is itself a credential. Pinned by
  `security_notification_url_*` in the url_guard module and
  `security_every_url_sender_*` in
  `core/crates/oxploy-notifications/tests/security_p18_tests.rs`.
- The dispatcher's default HTTP client follows **no redirects** and
  times out in 30 seconds, so a configured endpoint cannot bounce
  the panel to a refused address after construction. Pinned by
  `security_dispatcher_does_not_follow_redirect`.
- Healing the legitimate cases is deliberate: plain http to a
  loopback or LAN address (a self-hosted Gotify on the same
  network) and any port stay allowed.
- The other user-dialed surfaces were reviewed in place: the
  Dokploy/Coolify importer (`source_base` in
  `core/crates/oxploy-api/src/routers/import_source.rs`) requires
  https, or plain http only to a literal private or loopback
  address, refuses credentials/query/fragment in the URL, and
  follows no redirects; repository detection puts no credential in
  a `git ls-remote` argument and strips userinfo from the URL it
  accepts.

Residual risk (Low to Medium, stated plainly): a **hostname that
resolves** to a private, loopback or link-local address is still
dialed — for LAN notification servers that is the point, and DNS
pinning would break them. The precondition for aiming the panel at
such a name is notification-management or destination-create
permission, i.e. an operator-level grant in that organization. The
panel's answer bodies are not returned to the configurer (status
and a short excerpt ride in errors to the dispatcher log), so this
is blind SSRF with a fixed JSON POST, not a read primitive. Cloud
metadata over IMDSv2 needs a token PUT the senders never make.

### T7 — The Docker socket

Abuse cases: an app container reaches the host dockerd and creates
a privileged container; the network reaches a dockerd port; the
panel container, if escaped, owns the host.

Mitigations:

- The panel holds the local socket because deploys run through it
  (`install.sh` mounts it into the panel container); remote servers
  are reached through the SSH tunnel to their socket, which is
  never published on a network.
- Infrastructure containers the panel itself runs do not get the
  socket by default: Traefik mounts it read-only for discovery
  (pinned in `core/crates/oxploy-traefik`), Caddy mounts none
  (pinned by a test in `core/crates/oxploy-caddy`).
- Tenant containers get the socket only by an explicit host bind
  mount, which the compose policy (T1/T4) can refuse and which, with
  it off, is the documented deployer-is-root boundary.

Residual risk (boundary, Medium): compromise of the panel process
is compromise of every host it manages, because the panel is the
trusted computing base by design. Protecting the panel (T2, T10,
patching) protects the hosts; there is no design in which the
deployer-of-record cannot administer Docker.

### T8 — Path traversal

Abuse cases: a log-stream path of `../` reads files outside the
data directory; a symlink planted in the data directory is followed
out of it; an uploaded archive or a repo patch writes outside its
root; a backup restore extracts over the host.

Mitigations:

- The drawer-logs WebSocket (finding F4, fixed here) now refuses an
  absolute path or any `..` component lexically, and **re-resolves
  the canonical path on every read tick**: a file that did not exist
  at connect, or a symlink swapped in afterwards, is read only while
  it resolves inside the data directory. Previously a non-existent
  path skipped the check and was then read unchecked. Pinned by
  `security_drawer_path_stays_under_data_dir` and
  `security_drawer_symlink_escape_does_not_resolve_inside` in
  `core/crates/oxploy-api/src/ws.rs`.
- Repo patching resolves every file and directory through
  `contain_repo_file_path` / `contain_repo_dir_path` in
  `core/crates/oxploy-infra/src/git/patch.rs` (canonical root,
  canonical target, must stay under), and uploads through the
  extraction layer in `core/crates/oxploy-infra/src/upload.rs`,
  which canonicalizes the destination.
- The deployment-log socket reads the path stored on the deployment
  row by the job that wrote it, not client input.

Residual risk (Low): a time-of-check/time-of-use race remains
between the canonical check and the read for an attacker who can
write to the panel's data directory concurrently — that writer
already writes the panel's own files, so it is inside the boundary.

### T9 — Secrets in logs and at rest

Abuse cases: a deploy prints a token into its log file and the
WebSocket, log-download or notification carries it onward; git
echoes a credentialed URL into stderr; a chatty builder prints an
env value; a secret column lands in Postgres in plaintext.

Mitigations:

- Every deploy runs inside the stream redactor in
  `core/crates/oxploy-jobs/src/redact.rs`: locked values (clone
  tokens, registry passwords) are matched from the first byte, env
  values from 8 bytes, values split across writes are held back
  whole, and only redacted text reaches the log file the streams
  read. Pinned by the `redact_*` tests in that module. The git CLI
  clone keeps its credential in the environment (never argv) and
  strips URL passwords from anything it reports; clone errors
  deliberately omit the repository URL.
- New secret material is encrypted at rest (`enc:` AES-256-GCM
  under `OXPLOY_DATA_KEY`), and the sensitive-column inventory test
  in `core/crates/oxploy-infra/tests/sensitive_columns_tests.rs`
  fails when a secret-looking column appears without a written
  disposition. Env reads over HTTP are masked without the
  update-level permission (T1).
- This review's own additions log no secret: the WebSocket limiter
  logs client IPs and counts, the URL guard's errors name no URL,
  and the clone validation refuses without echoing the URL.

Residual risk (Low): env values shorter than 8 bytes are not hidden
(a documented trade-off — `3000` is on every build log); an
application's own stdout is its own responsibility, readable by
whoever holds that app's logs capability; a value that reaches a
log *before* the job learns it (locked late) is covered only from
then on.

### T10 — WebSocket abuse

Abuse cases: one address opens sockets without bound (each terminal
socket is a PTY or an exec on some server), exhausting panel file
descriptors and server sessions; a revoked session keeps its
terminal open forever; forwarded-header rotation dodges a per-IP
limit.

Mitigations (finding F1, fixed in this review):

- `ws_rate_limit.rs` from P00.S07 is taken with its wiring, hardened
  in two ways: the client address comes from the same trusted-peer
  extraction the API IP allow-list uses (forwarded headers are
  believed only from a loopback/private peer), so rotating a forged
  `X-Forwarded-For` from a public address lands in the peer's one
  bucket instead of a fresh one per header; and the slot counter is
  a synchronous mutex, so a guard's drop releases immediately
  instead of racing a spawned task. The extractor sits before the
  upgrade in all eight WebSocket handlers in
  `core/crates/oxploy-api/src/ws.rs` and answers 429 over the limit;
  the limit is 10 concurrent sockets per client IP. Pinned by the
  `security_ws_*` tests in
  `core/crates/oxploy-api/src/middleware/ws_rate_limit.rs`,
  including the spoofed-header bucket test.
- Authentication on every endpoint and 30-second re-validation are
  T2's; the 45-second ping bounds half-open sockets.

Residual risk (Low): the limit is per IP, so many users behind one
NAT share ten sockets, and one attacker with many addresses is
bounded only per address — both are the accepted shape of a
per-IP limiter. The limiter counts sockets, not bytes; a single
socket's traffic is the existing backpressure of the streams.

## Findings fixed by this review

| ID | Finding | Was | Fix and pin |
|---|---|---|---|
| F1 | No bound on concurrent WebSocket connections per client | Medium | `ws_rate_limit.rs` taken from P00.S07 with wiring; hardened IP extraction and synchronous release; `security_ws_*` tests |
| F2 | Git clone boundary trusted URL/branch shapes; the domain branch validator was never called, and `ext::` transport refusal depended on the host git's defaults | Medium | Validation at `clone_repository` for both clone paths; validator hardened; `security_git_*` tests |
| F3 | Notification/webhook URLs were dialed unchecked and redirects followed anywhere | Medium | `url_guard` in every URL sender; default dispatcher client follows no redirects, 30s timeout; `security_notification_*`, `security_every_url_sender_*`, `security_dispatcher_does_not_follow_redirect` tests |
| F4 | Drawer-logs skipped its containment check for a not-yet-existing path, then read that path unchecked — a later symlink escaped the data dir | Low | Lexical refusal plus per-tick canonical re-validation; `security_drawer_*` tests |

Also closed as coverage gaps (not bugs): the compose policy had no
unit tests, only the E2E scenario; it now has `security_compose_policy_*`
tests in `core/crates/oxploy-domain/src/compose/policy.rs`.

Nothing else in the named surfaces (command injection in Git URLs
and branch names beyond F2's class, tenant isolation, secrets in
logs) produced a finding: those controls were already in place and
are cited per threat above.

## Verification

- `cargo test --workspace security_` — every `security_*` test named
  above, plus the pre-existing `security_*` tests (server security
  tools, sealed security passwords). Run locally and in CI; the
  exact commands and run ids are recorded on the REL-001 row in
  `docs/plans/18-release.md`.
- The full test suite and clippy run in CI on this branch
  (`check` and `test` job groups), because the WS extractor touches
  every WebSocket handler and the git validation touches every
  clone. `just e2e smoke` was **not** run for this review: the
  shared E2E lock was held by the P18 24-hour soak, and nothing
  here touches the deploy path's runtime behavior beyond refusing
  shapes that already failed inside git. That is a stated gap, not
  a claim.

## Keeping this current

Re-run this review's pass when a new outbound surface (a URL the
panel dials, a process the panel spawns, a file path a client
names) appears: name its threat row, its mitigation and its
`security_*` test in the same change. The plan checker requires
the REL-001 row to cite the evidence, so a stale threat model
cannot silently stay green.