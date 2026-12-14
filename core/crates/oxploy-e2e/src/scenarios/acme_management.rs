//! ACME certificate management (P09.S07): issued certificates are
//! listed without key material, a snapshot is taken, a corrupted
//! `acme.json` is restored from it, one certificate is deleted while
//! its sibling survives with `0600` permissions, and a certificate
//! expiring inside 14 days raises the expiry alert path.

use base64::Engine as _;
use futures_util::future::BoxFuture;
use serde_json::json;

use super::steps::self_signed_cert;
use crate::Failure;
use crate::env::Env;

fn b64(pem: &str) -> String {
    base64::engine::general_purpose::STANDARD.encode(pem)
}

/// The scenario (Traefik environments only).
pub fn run(env: &mut Env) -> BoxFuture<'_, Result<(), Failure>> {
    Box::pin(async move {
        let api = env.api()?;
        env.section("Seed acme.json");
        let acme_path = env.data_dir().join("traefik").join("dynamic").join("acme.json");
        let mut entries = Vec::new();
        for name in ["acme-a", "acme-b"] {
            let domain = format!("{name}.e2e.test");
            let (chain, key, _fp) = self_signed_cert(env, name, &domain)?;
            entries.push(json!({
                "domain": { "main": domain, "sans": [] },
                "certificate": b64(&chain),
                "key": b64(&key),
                "Store": "default",
            }));
        }
        let seeded = json!({
            "letsencrypt": {
                "Account": { "Email": "ops@example.com" },
                "Certificates": entries,
            }
        });
        std::fs::write(&acme_path, seeded.to_string())?;
        env.pass("acme.json seeded with two certificates");

        env.section("List without keys");
        let listed = api.get("servers/local/proxy/acme/certificates").await?;
        env.is("listing certificates is accepted", (200..300).contains(&listed.code()), || {
            listed.problem()
        });
        env.is(
            "both seeded certificates are listed",
            listed.body.contains("acme-a.e2e.test") && listed.body.contains("acme-b.e2e.test"),
            || listed.body.clone(),
        );
        env.is(
            "no private key material is in the list answer",
            !listed.body.contains("PRIVATE KEY") && !listed.body.contains("key\":"),
            || listed.body.clone(),
        );
        let certs: Vec<serde_json::Value> = serde_json::from_str::<serde_json::Value>(&listed.body)
            .ok()
            .and_then(|v| v.get("certificates").and_then(|c| c.as_array()).cloned())
            .unwrap_or_default();
        let first_id = certs
            .iter()
            .find(|c| {
                c.get("domain").and_then(|d| d.get("main")).and_then(|m| m.as_str())
                    == Some("acme-a.e2e.test")
            })
            .and_then(|c| c.get("id").and_then(|v| v.as_str()))
            .unwrap_or_default()
            .to_owned();
        env.is("the first certificate carries an id", !first_id.is_empty(), || listed.body.clone());

        env.section("Snapshot, corrupt, restore");
        let created = api.post("servers/local/proxy/acme/snapshots", json!({})).await?;
        env.is("creating a snapshot is accepted", (200..300).contains(&created.code()), || {
            created.problem()
        });
        let snapshot_name = serde_json::from_str::<serde_json::Value>(&created.body)
            .ok()
            .and_then(|v| {
                v.get("snapshot")
                    .and_then(|s| s.get("name"))
                    .and_then(|n| n.as_str())
                    .map(ToOwned::to_owned)
            })
            .unwrap_or_default();
        env.is("the snapshot is named", !snapshot_name.is_empty(), || created.body.clone());
        std::fs::write(&acme_path, "this is not json")?;
        let restored = api
            .post(
                &format!("servers/local/proxy/acme/snapshots/{snapshot_name}/restore"),
                json!({ "confirm": true }),
            )
            .await?;
        env.is("restoring the snapshot is accepted", (200..300).contains(&restored.code()), || {
            restored.problem()
        });
        let relisted = api.get("servers/local/proxy/acme/certificates").await?;
        env.is(
            "both certificates are back after the restore",
            relisted.body.contains("acme-a.e2e.test") && relisted.body.contains("acme-b.e2e.test"),
            || relisted.body.clone(),
        );

        env.section("Delete one, sibling survives");
        let deleted = api
            .send(
                reqwest::Method::DELETE,
                &format!("servers/local/proxy/acme/certificates/{first_id}"),
                Some(json!({ "confirm": true }).to_string()),
                std::time::Duration::from_secs(60),
            )
            .await?;
        env.is(
            "deleting one certificate is accepted",
            (200..300).contains(&deleted.code()),
            || deleted.problem(),
        );
        let after = api.get("servers/local/proxy/acme/certificates").await?;
        env.is(
            "the sibling certificate survives the delete",
            after.body.contains("acme-b.e2e.test") && !after.body.contains("acme-a.e2e.test"),
            || after.body.clone(),
        );
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode =
                std::fs::metadata(&acme_path).map(|m| m.permissions().mode() & 0o777).unwrap_or(0);
            env.is("acme.json keeps 0600 permissions", mode == 0o600, || format!("mode {mode:o}"));
        }

        env.section("Expiry check");
        let report = api.post("settings/certificates/check-expiry", json!({})).await?;
        env.is("the expiry check runs", (200..300).contains(&report.code()), || report.problem());
        let alert_path = env.data_dir().join("traefik").join("cert-expiry-alerts.json");
        let alerts = std::fs::read_to_string(&alert_path).unwrap_or_default();
        env.is(
            "an expiry alert is recorded for the seeded certificate",
            alerts.contains("acme-b.e2e.test") || report.body.contains("acme-b"),
            || format!("alerts file: {alerts}; report: {}", report.body),
        );
        Ok(())
    })
}
