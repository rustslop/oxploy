//! The first-run setup token as the panel shows it (IAM-037).

/// Show a setup token once, with what it is for. The server prints this when
/// it first starts on a fresh panel, so it lands in the container log.
pub fn show(token: &str) {
    println!();
    println!("  First-run setup token (shown once): {token}");
    println!();
    println!("  Only whoever holds it can create the first administrator.");
    println!("  Enter it on the setup page. If it is lost before then,");
    println!("  `oxploy setup-token` prints a new one, which replaces it.");
    println!();
}
