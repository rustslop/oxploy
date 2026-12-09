//! `oxploy features`: the registry of feature maturity labels (PLT-026, P16.S08).
//!
//! It prints the table the panel answers at `GET /settings/feature-maturity`
//! (`oxploy_api::routers::feature_maturity`), read from this binary: no panel
//! is needed, and the CLI and the panel of one build say the same.

use clap::Args;
use oxploy_api::routers::feature_maturity::{FEATURE_MATURITY, FeatureMaturityList};

/// The width of the column of the labels, each of which is shorter.
const LABEL: usize = 12;

/// Arguments of `oxploy features`.
#[derive(Args, Debug)]
pub struct FeaturesArgs {
    /// Print the registry as JSON, the body `GET /settings/feature-maturity` answers.
    #[arg(long)]
    pub json: bool,
}

/// Print the registry: one line per feature, its label and its reason, and the
/// scenarios that cover it. As JSON, the body of the route, with `json`.
///
/// # Errors
///
/// Only when the registry does not serialize, which no value in it can cause.
pub fn run(json: bool) -> anyhow::Result<()> {
    if json {
        let list = FeatureMaturityList { features: FEATURE_MATURITY };
        println!("{}", serde_json::to_string_pretty(&list)?);
        return Ok(());
    }
    let key = FEATURE_MATURITY.iter().map(|entry| entry.key.len()).max().unwrap_or(0);
    for entry in FEATURE_MATURITY {
        println!("{:<key$}  {:<LABEL$}  {}", entry.key, entry.maturity.as_str(), entry.reason);
        if !entry.scenarios.is_empty() {
            println!("{:<key$}  {:<LABEL$}  covered by: {}", "", "", entry.scenarios.join(", "));
        }
    }
    Ok(())
}
