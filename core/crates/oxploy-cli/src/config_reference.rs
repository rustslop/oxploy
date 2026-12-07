//! Generated configuration reference (PLT-021, P16.S03).
//!
//! One generated document — `docs/configuration.md` — lists every CLI flag,
//! environment variable and default. The flag tables are generated straight
//! from the `clap` definitions in this crate, so a flag that is added without
//! regenerating the document fails CI
//! (`config_reference_matches_committed_file`). The runtime-variable table
//! is curated here and machine-checked against the sources: every env var
//! read with a literal name in the workspace must have an entry
//! (`config_reference_covers_every_env_var_read_in_code`).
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
                name: "OXPLOY_AGENT_IMAGE",
                default: "ghcr.io/oxploy/agent:latest",
                description: "Image the metrics agent of a server runs from, as a stand-in \
                              on a test bed is (server/agent.rs)",
            },
            RuntimeEnvVar {
                name: "OXPLOY_OTEL_COLLECTOR_IMAGE",
                default: "ghcr.io/open-telemetry/opentelemetry-collector-contrib/\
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
                name: "TZ",
                default: "container default (UTC)",
                description: "Inherited by child processes for their own formatting. The \
                              instance-level timezone for cron and display is the \
                              `instance_timezone` setting (P16.S03), not this variable",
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
                name: "OXPLOY_E2E_BIND",
                default: "unset (a free loopback port)",
                description: "Where the E2E server under test listens, such as 0.0.0.0:3000; an \
                              address other machines reach exposes its admin console to them, in \
                              front of a privileged Docker host",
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
