//! Generated configuration reference (PLT-021, P16.S03).
//!
//! One generated document — `docs/configuration.md` — lists every CLI flag,
//! environment variable and default. The flag tables are generated straight
//! from the `clap` definitions in this crate, so a flag that is added without
//! regenerating the document fails CI
//! (`config_reference_matches_committed_file`). The runtime-variable table
//! is curated here and machine-checked against the sources: every env var
//! read with a literal name in the workspace must have an entry
//! (`config_reference_covers_every_env_var_read_in_code`). The prose sections
//! are held here too, so nothing is added to the committed file by hand.
//!
//! Regenerate with `cargo run -p oxploy-cli -- config --markdown >
//! docs/configuration.md` from the repository root.

#![deny(missing_docs)]

/// Path of the committed reference, relative to the repository root.
pub const COMMITTED_REFERENCE: &str = "docs/configuration.md";

/// One curated environment variable that is not a clap argument.
pub struct RuntimeEnvVar {
    /// Variable name; may contain a `{PROVIDER}` placeholder for families.
    pub name: &'static str,
    /// Default when unset.
    pub default: &'static str,
    /// Short description including where it is read.
    pub description: &'static str,
}

/// Environment variables read outside clap (runtime, proxy, entrypoint,
/// installer, test harness). Grouped by section, rendered in order.
pub const RUNTIME_ENV_VARS: &[(&str, &[RuntimeEnvVar])] = &[
    (
        "Server runtime (read by the API and job scheduler)",
        &[
            RuntimeEnvVar {
                name: "OXPLOY_DATA_KEY",
                default: "unset (at-rest encryption disabled for new secrets; AI provider \
                          keys and the credentials of a GitHub App made through the manifest \
                          flow are refused until a key is set)",
                description: "Hex AES-256-GCM key for secrets at rest; rotate it with \
                              `oxploy migrate-secret` (state.rs, backup.rs, sso.rs)",
            },
            RuntimeEnvVar {
                name: "OXPLOY_PG_BIN_DIR",
                default: "unset (the database's container, else PATH)",
                description: "Directory of `pg_dump` and `pg_restore` for the backup and `oxploy restore` \\
                              of the panel's database",
            },
            RuntimeEnvVar {
                name: "OXPLOY_API_URL",
                default: "unset (panel admin URL with a loopback host rewritten to \
                          host.docker.internal)",
                description: "Base URL scripted actions call the panel at from their \
                              container (automation.rs); set it when the panel listens on a \
                              non-loopback address the container can reach directly",
            },
            RuntimeEnvVar {
                name: "OXPLOY_SANDBOXES_ENABLED",
                default: "unset (disabled)",
                description: "Set to true on a dedicated node to allow creating Docker and Firecracker sandboxes (sandboxes router, P26)",
            },
            RuntimeEnvVar {
                name: "OXPLOY_FIRECRACKER_BIN",
                default: "unset (Firecracker unavailable)",
                description: "Path to the Firecracker binary for Firecracker sandboxes; /dev/kvm is required too (sandboxes router, P26)",
            },
            RuntimeEnvVar {
                name: "DOCKER_HOST",
                default: "local socket",
                description: "Docker daemon endpoint used by bollard (setup.rs)",
            },
            RuntimeEnvVar {
                name: "RUST_LOG",
                default: "oxploy=debug,tower_http=debug",
                description: "tracing subscriber filter (main.rs EnvFilter)",
            },
            RuntimeEnvVar {
                name: "OXPLOY_TEMPLATES_DIR",
                default: "{data_dir}/templates",
                description: "Service-template catalog directory (templates router)",
            },
            RuntimeEnvVar {
                name: "OXPLOY_RELEASE_TAG",
                default: "v{crate version}",
                description: "Release tag reported by GET /settings/release-tag (settings router)",
            },
            RuntimeEnvVar {
                name: "OXPLOY_RELEASES_URL",
                default: "https://api.github.com/repos/hmziqrs/oxploy/releases",
                description: "Releases API read for update checks and the changelog \
                              (oxploy-infra update, via the settings update routers); point it at a \
                              fork mirror to follow that fork's releases",
            },
            RuntimeEnvVar {
                name: "OXPLOY_GITHUB_TOKEN",
                default: "unset (unauthenticated; the host IP's hourly API allowance)",
                description: "Token for the releases API in oxploy-infra update (Bearer), so a \
                              panel behind a busy NAT is not rate-limited; needs only read \
                              access to the releases API it points at",
            },
            RuntimeEnvVar {
                name: "OXPLOY_UPDATE_IMAGE_REPOSITORY",
                default: "ghcr.io/hmziqrs/oxploy",
                description: "Container image repository panel updates pull (oxploy-infra \
                              update::image_for); point it at a fork mirror together with \
                              OXPLOY_RELEASES_URL",
            },
            RuntimeEnvVar {
                name: "OXPLOY_WEBHOOK_ALLOW_UNSIGNED",
                default: "unset (fail closed)",
                description: "Emergency opt-in to unsigned git webhooks (git_provider router)",
            },
            RuntimeEnvVar {
                name: "OXPLOY_THRESHOLD_RECEIVER_TOKEN",
                default: "unset",
                description: "Shared secret for the monitoring threshold receiver \
                              (notification router)",
            },
            RuntimeEnvVar {
                name: "OXPLOY_CLOUD_IPS",
                default: "unset (empty list)",
                description: "Cloud egress IP allowlist override (settings router)",
            },
            RuntimeEnvVar {
                name: "OXPLOY_EDGE_FORWARD_AUTH_URL",
                default: "http://oxploy-panel:3000/api/v1/edge/forward-auth",
                description: "Address the proxy asks for edge decisions (P25); override it when \
                              the panel is not reachable from the proxy containers under the \
                              oxploy-panel alias (oxploy-proxy edge_panel)",
            },
            RuntimeEnvVar {
                name: "OXPLOY_EDGE_CACHE_ORIGIN_URL",
                default: "unset (oxploy-traefik service DNS, then host-mapped proxy)",
                description: "Proxy base URL the edge cache endpoint fetches uncached assets \
                              through when the origin service DNS is unreachable, such as an \
                              e2e panel running on the host (edge router cache)",
            },
            RuntimeEnvVar {
                name: "OXPLOY_PUBLIC_URL",
                default: "unset (same-host edge entry used)",
                description: "Public base URL of the panel (scheme and host); used as the edge \
                              entry address in the Caddy forward-auth sign-in redirect of \
                              edge-protected domains (proxy_routes.rs)",
            },
            RuntimeEnvVar {
                name: "OXPLOY_AGENT_IMAGE",
                default: "ghcr.io/oxploy/agent:latest",
                description: "Image the metrics agent of a server runs from, as a stand-in \
                              on a test bed is (server/agent.rs)",
            },
            RuntimeEnvVar {
                name: "OXPLOY_OTEL_COLLECTOR_IMAGE",
                default: "ghcr.io/open-telemetry/opentelemetry-collector-releases/\
                          opentelemetry-collector-contrib:0.131.0",
                description: "Image the telemetry collector of a server runs from, as a \
                              stand-in on a test bed is (server/telemetry.rs)",
            },
            RuntimeEnvVar {
                name: "OXPLOY_OAUTH_{PROVIDER}_CLIENT_ID",
                default: "unset",
                description: "OAuth client id per provider, e.g. OXPLOY_OAUTH_GITHUB_CLIENT_ID \
                              (auth router)",
            },
            RuntimeEnvVar {
                name: "OXPLOY_OAUTH_{PROVIDER}_CLIENT_SECRET",
                default: "unset",
                description: "OAuth client secret per provider (auth router)",
            },
            RuntimeEnvVar {
                name: "STRIPE_WEBHOOK_SECRET",
                default: "unset",
                description: "Stripe webhook signature secret (billing router; billing is \
                              scheduled for removal at 1.0, decision O-2)",
            },
            RuntimeEnvVar {
                name: "OXPLOY_SMTP_ALLOW_PLAIN",
                default: "unset (STARTTLS required)",
                description: "Set to 1/true/yes to allow notification email over a plain \
                              unencrypted SMTP relay (notifications email channel)",
            },
            RuntimeEnvVar {
                name: "OXPLOY_TELEGRAM_API_BASE",
                default: "https://api.telegram.org",
                description: "Base URL of the Telegram Bot API for notification channels, or \
                              of a stand-in in tests (notifications telegram channel)",
            },
            RuntimeEnvVar {
                name: "TZ",
                default: "container default (UTC)",
                description: "Inherited by child processes for their own formatting. The \
                              instance-level timezone for cron and display is the \
                              `instance_timezone` setting (P16.S03), not this variable",
            },
            RuntimeEnvVar {
                name: "OXPLOY_RUNTIME_TARGET",
                default: "swarm",
                description: "What the local server runs on, `swarm` or `standalone`; anything \
                              else is the default (server/context.rs)",
            },
            RuntimeEnvVar {
                name: "OXPLOY_SSH_POOL_IDLE_SECS",
                default: "300",
                description: "Seconds a connection of the SSH pool no one uses stays open, a \
                              whole number above 0 (ssh/pool.rs)",
            },
            RuntimeEnvVar {
                name: "OXPLOY_FORWARD_AUTH_IMAGE",
                default: "quay.io/oauth2-proxy/oauth2-proxy:v7.15.6",
                description: "Image the forward-auth service of a proxy is made from \
                              (oxploy-proxy lib.rs)",
            },
            RuntimeEnvVar {
                name: "OXPLOY_DNS_API_BASE",
                default: "https://api.cloudflare.com/client/v4",
                description: "Base URL of the Cloudflare API for DNS records and tunnels, or of \
                              a stand-in in tests (state.rs; managed_dns router)",
            },
            RuntimeEnvVar {
                name: "OXPLOY_TAILSCALE_BIN",
                default: "tailscale",
                description: "Tailscale CLI command the server delivery check runs for a Tailscale \
                              Funnel connector, or a stand-in in tests (delivery router)",
            },
            RuntimeEnvVar {
                name: "OXPLOY_NGROK_API_BASE",
                default: "http://127.0.0.1:4040",
                description: "Base URL of the ngrok local agent API the server delivery check \
                              reads for an ngrok connector, or a stand-in in tests (delivery router)",
            },
            RuntimeEnvVar {
                name: "OXPLOY_SES_API_BASE",
                default: "unset (AWS regional SES endpoint)",
                description: "Base URL of the SES v2 API for sending transactional email, or \
                              of a stand-in in tests (state.rs; app_services router)",
            },
            RuntimeEnvVar {
                name: "OXPLOY_NPM_UPSTREAM_URL",
                default: "https://registry.npmjs.org",
                description: "Base URL of the npm upstream the registry proxies when its \
                              settings row is first made (npm_registry router)",
            },
            RuntimeEnvVar {
                name: "PATH",
                default: "unset (not passed to plugin child processes)",
                description: "Process path the panel inherits, passed to plugin child \
                              processes when set (plugins router)",
            },
            RuntimeEnvVar {
                name: "HOSTNAME",
                default: "unset (the hostname is read from /etc/hostname)",
                description: "Hostname of the container the server runs in, read where \
                              /etc/hostname cannot be; 12 hex digits name that container to the \
                              daemon (proxy_ops router)",
            },
        ],
    ),
    (
        "Proxy and TLS (read when the reverse proxy is configured)",
        &[
            RuntimeEnvVar {
                name: "TRAEFIK_PORT",
                default: "80",
                description: "Traefik HTTP entrypoint port (setup.rs)",
            },
            RuntimeEnvVar {
                name: "TRAEFIK_SSL_PORT",
                default: "443",
                description: "Traefik HTTPS entrypoint port (setup.rs)",
            },
            RuntimeEnvVar {
                name: "TRAEFIK_HTTP3_PORT",
                default: "443",
                description: "Traefik HTTP/3 UDP port (setup.rs)",
            },
            RuntimeEnvVar {
                name: "TRAEFIK_VERSION",
                default: "v3 track",
                description: "Traefik image tag prefix (setup.rs)",
            },
            RuntimeEnvVar {
                name: "OXPLOY_DISABLE_TRAEFIK_ME",
                default: "unset",
                description: "Set to `true` to disable traefik.me domain generation (domain router)",
            },
        ],
    ),
    (
        "Container entrypoint (core/entrypoint.sh)",
        &[
            RuntimeEnvVar {
                name: "OXPLOY_DB_PASSWORD",
                default: "oxploy",
                description: "Postgres password when DATABASE_URL is not set",
            },
            RuntimeEnvVar {
                name: "PGHOST",
                default: "oxploy-postgres",
                description: "Postgres host for the readiness probe",
            },
            RuntimeEnvVar {
                name: "PGPORT",
                default: "5432",
                description: "Postgres port for the readiness probe",
            },
            RuntimeEnvVar {
                name: "POSTGRES_WAIT_TIMEOUT",
                default: "60",
                description: "Database wait budget in seconds",
            },
            RuntimeEnvVar {
                name: "POSTGRES_WAIT_RETRY",
                default: "2",
                description: "Database poll interval in seconds",
            },
        ],
    ),
    (
        "Installer (install.sh)",
        &[
            RuntimeEnvVar {
                name: "OXPLOY_IMAGE",
                default: "ghcr.io/hmziqrs/oxploy:<RELEASE_TAG>",
                description: "Container image to install/update",
            },
            RuntimeEnvVar {
                name: "RELEASE_TAG",
                default: "latest",
                description: "Image tag to install or update to",
            },
            RuntimeEnvVar {
                name: "OXPLOY_PORT",
                default: "3000",
                description: "Host port publishing the server",
            },
            RuntimeEnvVar {
                name: "OXPLOY_VOLUME_DIR",
                default: "/var/lib/oxploy",
                description: "Host state directory",
            },
            RuntimeEnvVar {
                name: "POSTGRES_USER",
                default: "oxploy",
                description: "Compose-mode Postgres bootstrap user",
            },
            RuntimeEnvVar {
                name: "POSTGRES_PASSWORD",
                default: "generated",
                description: "Compose-mode Postgres bootstrap password",
            },
            RuntimeEnvVar {
                name: "POSTGRES_DB",
                default: "oxploy",
                description: "Compose-mode Postgres bootstrap database",
            },
            RuntimeEnvVar {
                name: "PG_PASSWORD",
                default: "generated",
                description: "Alias of POSTGRES_PASSWORD used by the Postgres image",
            },
        ],
    ),
    (
        "Test harness (not read in production builds)",
        &[
            RuntimeEnvVar {
                name: "OXPLOY_TEST_DATABASE_URL",
                default: "unset (a Docker testcontainer is started instead)",
                description: "Point database-backed tests at a live Postgres \
                          (oxploy-test-support)",
            },
            RuntimeEnvVar {
                name: "OXPLOY_TEST_REQUIRE_DATABASE",
                default: "unset (such tests go unrun where there is no database)",
                description: "Set to make a missing test database fail the tests instead",
            },
            RuntimeEnvVar {
                name: "OXPLOY_BIN",
                default: "the `oxploy` built next to the runner",
                description: "The binary under test (oxploy-e2e)",
            },
            RuntimeEnvVar {
                name: "OXPLOY_E2E_WORK_ROOT",
                default: "~/.cache/oxploy-e2e",
                description: "Under it every E2E run gets its own work directory",
            },
            RuntimeEnvVar {
                name: "OXPLOY_E2E_KEEP_WORK_DIR",
                default: "unset (the work directory goes when the run ends)",
                description: "Set to any value to keep the E2E work directory",
            },
            RuntimeEnvVar {
                name: "OXPLOY_E2E_ADMIN_DIR",
                default: "unset (the product looks for the SPA where it does for anyone)",
                description: "The built admin SPA the E2E server under test serves",
            },
            RuntimeEnvVar {
                name: "OXPLOY_E2E_RUNTIME",
                default: "unset (Swarm)",
                description: "`swarm` or `standalone`: the runtime the scenarios deploy on \
                              (P04.S04)",
            },
            RuntimeEnvVar {
                name: "OXPLOY_E2E_BIND",
                default: "unset (a free loopback port)",
                description: "Where the E2E server under test listens, such as 0.0.0.0:3000; an \
                              address other machines reach exposes its admin console to them, in \
                              front of a privileged Docker host",
            },
            RuntimeEnvVar {
                name: "OXPLOY_E2E_SOAK_MINUTES",
                default: "30",
                description: "How many minutes the soak scenario loops (P18.S04); 1440 on the test bed",
            },
            RuntimeEnvVar {
                name: "OXPLOY_E2E_SMTP_HOST",
                default: "127.0.0.1",
                description: "SMTP host the transactional_email E2E scenario uses for the in-process sink (P24.S01)",
            },
            RuntimeEnvVar {
                name: "HOME",
                default: "/home/axent when unset",
                description: "Home directory of the user the runner runs as; the real-host \
                              scenarios (real_host.rs, server_security_tools.rs) append their \
                              temporary key to `$HOME/.ssh/authorized_keys`",
            },
        ],
    ),
    (
        "Metrics agent (read by `oxploy-agent` in its container; `POST /servers/{id}/agent/install` \
         sets the first three)",
        &[
            RuntimeEnvVar {
                name: "OXPLOY_AGENT_PANEL_URL",
                default: "required",
                description: "Where the server reaches the panel; the agent posts to \
                              `{panel_url}/api/v1/agent/servers/{id}/metrics` (agent/config.rs)",
            },
            RuntimeEnvVar {
                name: "OXPLOY_AGENT_SERVER_ID",
                default: "required",
                description: "The server as its row is known to the panel (agent/config.rs)",
            },
            RuntimeEnvVar {
                name: "OXPLOY_AGENT_TOKEN",
                default: "required",
                description: "The token of the server the agent pushes with; shown once when \
                              issued (agent/config.rs)",
            },
            RuntimeEnvVar {
                name: "OXPLOY_AGENT_INTERVAL_SECS",
                default: "10",
                description: "Seconds between two readings of the host and its containers, from \
                              2 to 3600 (agent/config.rs)",
            },
            RuntimeEnvVar {
                name: "OXPLOY_AGENT_BUFFER_DIR",
                default: "/var/lib/oxploy-agent",
                description: "Where the agent keeps what it read until the panel has taken it \
                              (agent/config.rs)",
            },
            RuntimeEnvVar {
                name: "OXPLOY_AGENT_BUFFER_TICKS",
                default: "2160",
                description: "The most readings the buffer keeps: six hours at the default \
                              interval; the oldest go past it (agent/config.rs)",
            },
            RuntimeEnvVar {
                name: "OXPLOY_AGENT_BUFFER_MAX_MB",
                default: "64",
                description: "The most the buffer takes on disk; the oldest readings go past it \
                              (agent/config.rs)",
            },
            RuntimeEnvVar {
                name: "OXPLOY_AGENT_CA_FILE",
                default: "unset (the roots the agent ships with)",
                description: "PEM file with a certificate to trust the panel with, where it is \
                              not signed by a known root (agent/push.rs)",
            },
        ],
    ),
];

/// One section of prose: what the database holds and the API sets, which no
/// flag and no environment variable carries.
pub struct ProseSection {
    /// Heading of the section, after `##`.
    pub heading: &'static str,
    /// Paragraphs and tables in order; a blank line goes between two.
    pub blocks: &'static [&'static str],
}

/// Prose sections, printed after the tables in this order (P15.S05, P15.S06).
pub const PROSE_SECTIONS: &[ProseSection] = &[
    ProseSection {
        heading: "Instance variables (database, set through `/settings/instance-variables`)",
        blocks: &[
            "An instance variable is a name, a value and a `secret` flag, and it belongs to no \
            team: every application and every compose of the instance reads the same ones. Where a \
            value is to go, write the name in double brackets: \
            `DATABASE_URL=postgres://[[DB_USER]]:[[DB_PASSWORD]]@db:5432/app`. `GET \
            /settings/instance-variables` lists them, `POST` adds one, `PATCH \
            /settings/instance-variables/{id}` changes the fields the body sets and `DELETE \
            /settings/instance-variables/{id}?confirm=true` removes one. Only an admin of the \
            instance reads and writes them. The value of a secret is never answered, not to an \
            admin (`********` stands in its place), and it is stored sealed: with no \
            `OXPLOY_DATA_KEY` a secret is refused.",
            "A deploy puts the values in before anything is built, written or started, and before \
            it reads any other reference, so an instance variable can be part of a \
            `${{project.VAR}}` value. They go into the environment of an application (in every \
            value that is not in single quotes), into the compose file and the compose files \
            listed after it, and into the `.env` file a compose writes from its environment. A \
            name that is not an instance variable, and one whose value is empty, fail the deploy \
            with a message that names the variable, so a container never gets `[[NAME]]` as text \
            or an empty value. A value is data: no `$`, `${{…}}` or `[[…]]` inside it is read, and \
            in the environment of an application and in a compose file a `$` of it is written \
            `$$`, which the resolver and Docker Compose each give back as `$`.",
            "The value of a variable marked secret is kept out of the deploy log from its first \
            byte, and a rollback snapshot records `[[NAME]]` where the value was, so the value is \
            never stored with a deployment. A rollback puts the variable in again, and fails like \
            a deploy when the name is gone. A preview of a public pull request gets no instance \
            variable, secret or not (PRV-015). In raw mode a compose file listed after the main \
            one cannot refer to one: raw mode hands those files to Docker as they are in the \
            compose directory.",
            "Nothing is deployed when an instance variable changes or is removed: deploy the \
            resources that refer to it again.",
            "To prefill the variables of a resource from its repository, `POST \
            /applications/{id}/env-vars/prefill` (with an optional `buildPath`) and `POST \
            /compose/{id}/env-vars/prefill` clone the repository and read the first of \
            `.env.example`, `.env.sample`, `.env.dist`, `.env.template`, `.env.defaults`, \
            `env.example`, `env.sample`, `example.env` and `sample.env` that is directly inside \
            the directory of the resource: the build path of an application, or the directory of \
            the compose file. The answer names the file, and each variable with the value the file \
            holds, the comment written above it and whether the resource already has a variable of \
            that name. Nothing is stored: the names fill the form until the variables are saved.",
        ],
    },
    ProseSection {
        heading: "Secret managers (database, set through `/vault-providers`)",
        blocks: &[
            "Oxploy only reads from a secret manager: `POST /vault-providers/{id}/test-connection` \
            asks whether the stored credentials are accepted, `GET /vault-providers/{id}/secrets` \
            lists the names of the secrets they reach, and a deploy reads a value when a variable \
            refers to one. Nothing is created, changed or deleted there, so a credential that may \
            **read alone is enough**: give each manager the least access below, and never one that \
            may write. The fields are the keys of a provider's `config`; every value of it is \
            encrypted at rest and masked in every answer.",
            "| Type | Fields | Read access that is enough |\n\
            |---|---|---|\n\
            | `hashicorp` | `url`, `token`, `mount` (`secret` by default), `namespace` (optional) \
            | A token whose policy allows reading `auth/token/lookup-self`, `<mount>/data/<path>`, \
            and listing `<mount>/metadata/` for the names to be listed |\n\
            | `infisical` | `site_url` (`https://app.infisical.com` by default), `client_id`, \
            `client_secret`, `project_id`, `environment_slug`, `secret_path` (`/` by default) | A \
            machine identity (universal auth) that may read the secrets of that project and \
            environment |\n\
            | `aws` | `region`, `access_key_id`, `secret_access_key`, `endpoint` (optional: the \
            region's own address by default) | `secretsmanager:ListSecrets` and \
            `secretsmanager:GetSecretValue` |\n\
            | `doppler` | `service_token`, `project` and `config` (optional) | A service token \
            with read access to the config |\n\
            | `azure` | `vault_uri`, `tenant_id`, `client_id`, `client_secret`, `login_url` \
            (optional: `https://login.microsoftonline.com` by default) | A service principal with \
            `get` and `list` on the secrets of the vault |\n\
            | `scaleway` | `project_id`, `secret_key`, `region` (`fr-par` by default), `api_url` \
            (optional) | An API key that may read the secrets of the project |\n\
            | `phase` | `token`, `app_id`, `env`, `path` (`/` by default), `api_url` (optional) | \
            A service account token of the app, on an app that has Server-side Encryption on, \
            which the REST secrets API needs |",
            "A listed name is a reference a deploy reads. Where one secret holds several values, \
            the name ends in `:field`: `path:field` for Vault, `name:field` for AWS Secrets \
            Manager and `folder/name:field` for Scaleway. Infisical, Doppler and Phase list a key, \
            Azure Key Vault a name.",
            "A variable refers to a secret as `${{vault.<provider>/<name>}}`. `<provider>` is the \
            `id` of a vault provider of the organization of the application or of the compose, or \
            its `name` when no other provider of that organization bears the same one. `<name>` is \
            a listed name; a `#` may be written for its `:`, so \
            `${{vault.prod/myapp/prod#DB_PASSWORD}}` reads `myapp/prod:DB_PASSWORD`. The reference \
            is all that is stored. A deploy of an application or of a compose reads every secret \
            it needs before it builds or starts anything, and from the providers of that \
            organization alone: a secret that is missing, a reference that names no provider \
            there, and a manager that cannot be asked fail the deploy, and the version that runs \
            keeps running. The value lives in the memory of the deploy alone. It is kept out of \
            the log, and a rollback snapshot records the reference. A variable in single quotes is \
            left as written, as it is for every other reference, except in a compose: a value its \
            stored environment keeps sealed comes back in single quotes, so a reference in it is \
            resolved.",
            "`PUT /applications/{id}/secret-manager` and `PUT /compose/{id}/secret-manager` with \
            `{\"vault_provider_id\": \"…\"}` link the resource to a provider of its organization. \
            `GET` on the same path says which provider is linked, and `DELETE` removes the link. \
            `GET …/secret-manager/secrets` lists the names of its secrets, and `POST \
            …/secret-manager/import` adds a variable for each of them that no variable of the \
            resource has a name for, with a reference to the secret as its value. The variable \
            takes the name of the field of a secret that holds several values, and else of the \
            last part of the secret's name; a name that is not a variable name is skipped. The \
            import writes the id of the provider, which a rename cannot break. The link is for the \
            page and the import alone: a deploy reads every reference that names a provider of the \
            organization, linked or not.",
        ],
    },
];

/// Render the full configuration reference.
#[must_use]
pub fn generate() -> String {
    use clap::CommandFactory;
    use std::fmt::Write as _;

    let mut out = String::new();
    let _ = writeln!(
        out,
        "<!-- Generated by `oxploy config --markdown` (P16.S03); committed as \
         {COMMITTED_REFERENCE}. Do not edit by hand: regenerate and commit, or `cargo test -p \
         oxploy-cli config_reference` fails. -->"
    );
    let _ = writeln!(out);
    let _ = writeln!(out, "# Oxploy configuration reference");
    let _ = writeln!(out);
    let _ = writeln!(
        out,
        "Every CLI flag, environment variable and default in one place. The flag tables are \
         generated from the clap definitions, so they cannot drift from the binary; the \
         environment-variable tables list everything the runtime, entrypoint and installer \
         read. Live resolved values: `oxploy config`."
    );
    let _ = writeln!(out);
    let _ = writeln!(out, "## CLI flags");
    let _ = writeln!(out);
    let _ = writeln!(out, "| Command | Flag | Env var | Default | Required | Description |");
    let _ = writeln!(out, "|---|---|---|---|---|---|");

    let mut cmd = crate::Cli::command();
    cmd.build();
    for sub in cmd.get_subcommands() {
        for arg in sub.get_arguments() {
            let Some(long) = arg.get_long() else { continue };
            let env =
                arg.get_env().map_or_else(|| "-".to_owned(), |e| e.to_string_lossy().into_owned());
            let defaults = if arg.get_default_values().is_empty() {
                "-".to_owned()
            } else {
                arg.get_default_values()
                    .iter()
                    .map(|v| v.to_string_lossy().into_owned())
                    .collect::<Vec<_>>()
                    .join(" ")
            };
            let required = if arg.is_required_set() { "required" } else { "-" };
            let help = arg.get_help().map_or_else(String::new, |h| {
                h.to_string().lines().next().unwrap_or_default().to_owned()
            });
            let _ = writeln!(
                out,
                "| {} | --{long} | {env} | {} | {required} | {} |",
                sub.get_name(),
                escape_md(&defaults),
                escape_md(&help),
            );
        }
    }

    let _ = writeln!(out);
    let _ = writeln!(out, "## Environment variables");
    for (section, vars) in RUNTIME_ENV_VARS {
        let _ = writeln!(out);
        let _ = writeln!(out, "### {section}");
        let _ = writeln!(out);
        let _ = writeln!(out, "| Variable | Default | Description |");
        let _ = writeln!(out, "|---|---|---|");
        for var in *vars {
            let _ = writeln!(
                out,
                "| {} | {} | {} |",
                var.name,
                escape_md(var.default),
                escape_md(var.description),
            );
        }
    }

    let _ = writeln!(out);
    let _ = writeln!(out, "## Instance settings (database, not environment)");
    let _ = writeln!(out);
    let _ = writeln!(out, "| Setting | Default | Description |");
    let _ = writeln!(out, "|---|---|---|");
    let _ = writeln!(
        out,
        "| instance_timezone | UTC | IANA timezone used by cron scheduling and schedule display \
         (PLT-019); set via PATCH /settings |"
    );
    let _ = writeln!(out);
    let _ = writeln!(
        out,
        "Not implemented (upstream-only): PORT (use OXPLOY_HOST), BETTER_AUTH_SECRET \
         (use OXPLOY_SECRET)."
    );
    for section in PROSE_SECTIONS {
        let _ = writeln!(out);
        let _ = writeln!(out, "## {}", section.heading);
        for block in section.blocks {
            let _ = writeln!(out);
            let _ = writeln!(out, "{block}");
        }
    }
    out
}

/// Escape pipe characters so table cells stay one cell.
fn escape_md(text: &str) -> String {
    text.replace('|', "\\|")
}

/// Absolute path of the committed reference file (test harness).
#[cfg(test)]
#[must_use]
pub fn committed_path() -> std::path::PathBuf {
    std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../..").join(COMMITTED_REFERENCE)
}

/// Collect env var names read via a string literal anywhere under
/// `core/crates/*/src` (hand-rolled scan: no new dependencies for this).
#[cfg(test)]
fn env_literals_read_in_code() -> Vec<String> {
    let crates_dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../");
    let mut found: Vec<String> = Vec::new();
    let mut stack: Vec<(std::path::PathBuf, bool)> = vec![(crates_dir, false)];
    while let Some((dir, in_src)) = stack.pop() {
        let Ok(entries) = std::fs::read_dir(&dir) else { continue };
        for entry in entries.flatten() {
            let path = entry.path();
            let name = entry.file_name().to_string_lossy().into_owned();
            if path.is_dir() {
                // Descend freely inside crates/, but only collect files under
                // a `src` subtree: <crate>/src/**.
                stack.push((path, in_src || name == "src"));
            } else if in_src
                && std::path::Path::new(&name)
                    .extension()
                    .is_some_and(|ext| ext.eq_ignore_ascii_case("rs"))
            {
                collect_env_literals(&path, &mut found);
            }
        }
    }
    found.sort();
    found.dedup();
    found
}

/// Append every `env::var("…")` / `env::var_os("…")` literal in `file`.
#[cfg(test)]
fn collect_env_literals(file: &std::path::Path, found: &mut Vec<String>) {
    let Ok(source) = std::fs::read_to_string(file) else { return };
    for marker in ["env::var(\"", "env::var_os(\""] {
        let mut rest = source.as_str();
        while let Some(idx) = rest.find(marker) {
            let after = &rest[idx + marker.len()..];
            if let Some(end) = after.find('"') {
                let name = &after[..end];
                if name.chars().all(|c| c.is_ascii_uppercase() || c.is_ascii_digit() || c == '_')
                    && !name.is_empty()
                {
                    found.push(name.to_owned());
                }
            }
            rest = after;
        }
    }
}

// ---------------------------------------------------------------------------
// tests
// ---------------------------------------------------------------------------

#[cfg(test)]
#[allow(clippy::expect_used, clippy::panic)]
mod tests {
    use super::*;
    use clap::CommandFactory;

    /// Acceptance (P16.S03): the committed reference must equal what the
    /// current clap definitions generate — a new flag with no entry fails CI.
    #[test]
    fn config_reference_matches_committed_file() {
        let committed = std::fs::read_to_string(committed_path());
        let committed = match committed {
            Ok(text) => text,
            Err(e) => panic!(
                "cannot read {}: {e} — regenerate with `cargo run -p oxploy-cli -- config \
                 --markdown > docs/configuration.md` from the repository root",
                committed_path().display()
            ),
        };
        let generated = generate();
        assert!(
            committed == generated,
            "{} is stale ({} vs {} bytes). Regenerate with `cargo run -p oxploy-cli -- config \
             --markdown > docs/configuration.md` from the repository root and commit it.",
            COMMITTED_REFERENCE,
            committed.len(),
            generated.len(),
        );
    }

    /// A new flag with no entry in the reference fails CI — spot-check the
    /// generated content names flags, env vars and defaults together.
    #[test]
    fn config_reference_documents_every_clap_flag_with_env_and_default() {
        let doc = generate();
        let mut cmd = crate::Cli::command();
        cmd.build();
        let mut documented = 0;
        for sub in cmd.get_subcommands() {
            for arg in sub.get_arguments() {
                let Some(long) = arg.get_long() else { continue };
                let row = format!("| {} | --{long} ", sub.get_name());
                assert!(
                    doc.contains(&row),
                    "flag `{} --{long}` missing from the generated reference",
                    sub.get_name()
                );
                if let Some(env) = arg.get_env() {
                    let env = env.to_string_lossy();
                    assert!(
                        doc.contains(&format!("| {env} |")),
                        "env var {env} (flag --{long}) missing from the generated reference"
                    );
                }
                documented += 1;
            }
        }
        assert!(documented >= 20, "expected the real CLI surface, found {documented} flags");
    }

    /// The scan behind `config_reference_covers_every_env_var_read_in_code`
    /// must actually visit Rust sources: it used to collect only files whose
    /// whole name equals ".rs" (`name.eq_ignore_ascii_case(".rs")`), matched
    /// zero files, and made that coverage test pass vacuously over an empty
    /// list (final audit).
    #[test]
    fn env_literal_scan_visits_rust_sources() {
        let found = env_literals_read_in_code();
        for known in ["OXPLOY_DATA_KEY", "DOCKER_HOST", "STRIPE_WEBHOOK_SECRET"] {
            assert!(
                found.contains(&known.to_owned()),
                "env_literals_read_in_code() found {found:?}; it is not visiting \
                 core/crates/*/src/**/*.rs, so config_reference_covers_every_env_var_read_in_code \
                 checks nothing"
            );
        }
        assert!(
            found.len() >= 11,
            "expected the real literal surface (11 today), found only {}: {found:?}",
            found.len()
        );
    }

    /// Every env var the workspace reads with a literal name must appear in
    /// the reference — an env var with no entry fails CI.
    #[test]
    fn config_reference_covers_every_env_var_read_in_code() {
        let doc = generate();
        for name in env_literals_read_in_code() {
            assert!(
                doc.contains(&format!("| {name} |")),
                "env var {name} is read in code but has no row in the generated reference \
                 (add it to RUNTIME_ENV_VARS or give it a clap `env = ` attribute)",
            );
        }
    }

    /// Key flags carry their defaults into the reference.
    #[test]
    fn config_reference_carries_defaults_and_required_marks() {
        let doc = generate();
        assert!(doc.contains("--bind"));
        assert!(doc.contains("OXPLOY_HOST"));
        assert!(doc.contains("0.0.0.0:3000"));
        // setup-admin --email is required and has no default
        let email_row = doc.lines().find(|l| l.contains("--email") && l.contains("setup-admin"));
        let email_row = email_row.expect("setup-admin --email row");
        assert!(email_row.contains("required"), "row: {email_row}");
        // migrate-secret hides env values but still documents the vars
        assert!(doc.contains("OXPLOY_OLD_DATA_KEY"));
        assert!(doc.contains("OXPLOY_NEW_DATA_KEY"));
        // not-implemented upstream-only vars stay called out
        assert!(doc.contains("(upstream-only): PORT"));
        assert!(doc.contains("BETTER_AUTH_SECRET"));
    }
}
