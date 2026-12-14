//! The registry of feature maturity labels (PLT-026, P16.S08).
//!
//! One table, [`FEATURE_MATURITY`], says of each user-facing feature what it
//! promises, [`Maturity::Stable`], [`Maturity::Beta`] or
//! [`Maturity::Experimental`], and why. [`get_feature_maturity`] serves it at
//! `GET /settings/feature-maturity` and `oxploy features` prints it, so the
//! API and the CLI read the same words.
//!
//! A feature is Stable only where a scenario of the E2E suite
//! (`core/crates/oxploy-e2e`) that must pass covers it. [`sound`] holds the
//! half that is known at compile time, and `tests/feature_maturity_tests.rs`
//! holds the other: a Stable feature whose scenario is not in the suite, or is
//! still waiting for its plan step, fails that test.
//!
//! A feature that is not built is not in the table. It has no surface to make
//! a promise about, and the API answers 501 for it.

use axum::Json;
use oxploy_domain::permissions::{Action, ResourceType};
use serde::Serialize;
use tracing::instrument;
use utoipa::ToSchema;

use crate::error::ApiError;
use crate::extractors::AuthUser;

/// What a feature promises about its surface.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, ToSchema)]
#[serde(rename_all = "lowercase")]
pub enum Maturity {
    /// A scenario of the E2E suite that must pass covers the feature, and its surface is meant to stay as it is.
    Stable,
    /// Built, and no scenario that must pass covers it yet, or its surface is still growing.
    Beta,
    /// Off until an administrator turns it on, or its contract is still moving.
    Experimental,
}

impl Maturity {
    /// The label as the API writes it.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Stable => "stable",
            Self::Beta => "beta",
            Self::Experimental => "experimental",
        }
    }
}

/// One feature of the registry.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, ToSchema)]
pub struct FeatureMaturity {
    /// The feature, as `kebab-case`.
    pub key: &'static str,
    /// What the feature promises.
    pub maturity: Maturity,
    /// Why the feature has that label.
    pub reason: &'static str,
    /// The scenarios of the E2E suite (`just e2e <name>`) that cover the feature, each one that must pass. Empty for a feature that is not Stable.
    pub scenarios: &'static [&'static str],
}

/// What `GET /settings/feature-maturity` answers.
#[derive(Debug, Serialize, ToSchema)]
pub struct FeatureMaturityList {
    /// Every feature of the registry, the Stable ones first.
    pub features: &'static [FeatureMaturity],
}

const fn feature(
    key: &'static str,
    maturity: Maturity,
    reason: &'static str,
    scenarios: &'static [&'static str],
) -> FeatureMaturity {
    FeatureMaturity { key, maturity, reason, scenarios }
}

const fn beta(key: &'static str, reason: &'static str) -> FeatureMaturity {
    feature(key, Maturity::Beta, reason, &[])
}

const fn experimental(key: &'static str, reason: &'static str) -> FeatureMaturity {
    feature(key, Maturity::Experimental, reason, &[])
}

/// Every feature of the registry, the Stable ones first.
pub const FEATURE_MATURITY: &[FeatureMaturity] = &[
    feature(
        "applications",
        Maturity::Stable,
        "An application deploys from an image or from a public Git repository with a \
         Dockerfile, answers through the proxy, is redeployed while a request loop sees no \
         failure, and is stopped, started and deleted without a Docker object left behind.",
        &[
            "app_image_deploy",
            "app_git_dockerfile",
            "app_redeploy_zero_downtime",
            "app_stop_start_delete",
        ],
    ),
    feature(
        "compose",
        Maturity::Stable,
        "A compose file deploys from raw YAML and its domain routes to it. Deploying from \
         Git and from a template have no scenario.",
        &["compose_raw_with_domain"],
    ),
    feature(
        "databases",
        Maturity::Stable,
        "Every engine is created, deployed, written to, redeployed, confirmed, changed and \
         deleted, a LibSQL replica serves the primary's data, and the data of PostgreSQL \
         survives a redeploy.",
        &["db_lifecycle", "db_postgres_persistence"],
    ),
    feature(
        "backups",
        Maturity::Stable,
        "A PostgreSQL database is backed up to S3 and restored from it. No scenario backs \
         up another engine, a compose volume or the whole instance.",
        &["backup_restore_postgres"],
    ),
    feature(
        "notifications",
        Maturity::Stable,
        "A deploy reaches a webhook channel. The other channels and events have no scenario.",
        &["notification_on_deploy"],
    ),
    feature(
        "remote-servers",
        Maturity::Stable,
        "A second node is registered over the API, and which node holds a service can be \
         told from the test. No scenario has the product deploy onto the second node.",
        &["two_node_smoke"],
    ),
    feature(
        "installer",
        Maturity::Stable,
        "A clean host is brought up, the product is installed in it and its administrator \
         is created.",
        &["doctor"],
    ),
    beta(
        "builds",
        "A Dockerfile build is covered by `app_git_dockerfile`. Nixpacks and Railpack have \
         no scenario that must pass: `app_git_nixpacks` is registered as waiting for P05.S01.",
    ),
    beta(
        "resource-limits",
        "CPU and memory limits are applied to a running service, but `app_limits_applied` is \
         registered as waiting for P04.S01, so no scenario that must pass covers them.",
    ),
    beta(
        "job-queue",
        "Deployments are queued and their logs are kept and streamed, but `crash_recovery` \
         is registered as waiting for P02.S06, so no scenario that must pass covers a queue \
         under a crash.",
    ),
    feature(
        "roles-and-permissions",
        Maturity::Stable,
        "Organizations, custom roles and API keys are built; a member narrowed to one \
         project is refused (404) on another project's page, applications and deploys, \
         and its project list leaves the other project out.",
        &["rbac_denied"],
    ),
    beta(
        "proxy-and-domains",
        "A domain routes to an application and to a compose, as the scenarios of those \
         show. Certificates, redirects, the load balancer file and managed DNS have no \
         scenario.",
    ),
    beta(
        "git-providers",
        "A repository of GitHub, GitLab, Gitea or Bitbucket is a source, and a public one \
         builds. No scenario deploys from a private repository or follows a webhook.",
    ),
    beta(
        "templates",
        "Compose templates are listed, previewed and deployed from the registry. No scenario \
         deploys one.",
    ),
    beta(
        "preview-deployments",
        "A preview deploys per pull request, with its own domain and a status comment. No \
         scenario opens a pull request.",
    ),
    beta(
        "schedules",
        "Schedules and scheduled backups run on the instance timezone. No scenario waits for \
         one to fire.",
    ),
    beta(
        "secrets-and-variables",
        "Environment variables, instance variables and secret managers are built. No \
         scenario deploys with one.",
    ),
    beta(
        "identity",
        "Single sign-on over OIDC and SAML, SCIM, passkeys and OAuth sign-in are built. No \
         scenario signs in with any of them.",
    ),
    beta(
        "monitoring",
        "Per-app monitoring, server metrics, alerts and log drains are built. No scenario \
         reads a metric or receives an alert.",
    ),
    beta(
        "ai",
        "AI providers, the analysis of logs and suggestions for a compose are built, each \
         with a provider the administrator configured. No scenario calls a provider.",
    ),
    beta(
        "openapi",
        "Every route is annotated and a test reads the source for one that is not. The \
         smoke scenario looks at the document but reports a problem there as a known bug \
         instead of failing.",
    ),
    beta(
        "cli",
        "`oxploy login`, `list`, `deploy`, `logs`, `exec` and `ssh` are built on the \
         generated Rust client and covered by `cli_everyday`; the surface is still growing, so it stays Beta.",
    ),
    beta(
        "deploy-api",
        "`POST /deploy` by resource id or by tag, `GET /resources` and `GET /search` are \
         built. No scenario calls them.",
    ),
    beta(
        "release-channel",
        "The latest release and its changelog are read from the releases of the project. The \
         changelog page is not built, and no scenario reads them.",
    ),
    experimental(
        "mcp",
        "`POST /mcp` answers an MCP client with tools read from the OpenAPI document. Its \
         write tool is off until an administrator turns it on, and the tools change with \
         the document.",
    ),
    experimental(
        "panel-updates",
        "The panel updates itself from a container of its own, by hand or inside a window \
         of the day. Neither update has been verified on a real install, and an install \
         made with compose keeps no data dir for it to read its status from (PLT-029).",
    ),
];

/// Whether two strings are the same text, compared by hand: a `str` cannot be compared in a
/// const context.
const fn same_text(a: &str, b: &str) -> bool {
    let (a, b) = (a.as_bytes(), b.as_bytes());
    if a.len() != b.len() {
        return false;
    }
    let mut i = 0;
    while i < a.len() {
        if a[i] != b[i] {
            return false;
        }
        i += 1;
    }
    true
}

/// Whether the registry holds where a compile can see it: a key names one feature, every
/// reason is written, and a Stable feature names a scenario. Whether that scenario is in the
/// E2E suite is `tests/feature_maturity_tests.rs`.
const fn sound(registry: &[FeatureMaturity]) -> bool {
    let mut i = 0;
    while i < registry.len() {
        let entry = &registry[i];
        if entry.reason.is_empty()
            || (matches!(entry.maturity, Maturity::Stable) && entry.scenarios.is_empty())
        {
            return false;
        }
        let mut j = 0;
        while j < i {
            if same_text(registry[j].key, entry.key) {
                return false;
            }
            j += 1;
        }
        i += 1;
    }
    true
}

const _: () = assert!(
    sound(FEATURE_MATURITY),
    "the feature maturity registry has a key twice, a feature without a reason, or a Stable feature without a scenario",
);

/// `GET /settings/feature-maturity`: the registry of this build, for a principal that may
/// read the settings.
#[instrument(skip_all)]
#[utoipa::path(
    get,
    path = "/settings/feature-maturity",
    operation_id = "feature_maturity_get_feature_maturity",
    tag = "settings",
    responses((status = OK, body = FeatureMaturityList)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn get_feature_maturity(auth: AuthUser) -> Result<Json<FeatureMaturityList>, ApiError> {
    auth.require_permission(Action::Read, ResourceType::Settings)?;
    Ok(Json(FeatureMaturityList { features: FEATURE_MATURITY }))
}
