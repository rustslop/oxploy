//! Panel routes (P09.S15, S18, S21, S22, S23): the panel's nip.io
//! address follows the server IP, a panel domain saved with
//!
//! certificate type `none` is served over plain HTTP, `PATCH
//! /settings` serves the panel as it stores, a switch to Caddy is
//! refused while the panel names no certificate (and goes through
//! once one is named, leaving the panel routed through Caddy).

use futures_util::future::BoxFuture;
use serde_json::json;

use super::steps::{self_signed_cert, upload_cert};
use crate::Failure;
use crate::env::Env;

fn panel_file(env: &Env, proxy: &str) -> std::path::PathBuf {
    if proxy == "caddy" {
        env.data_dir().join("caddy").join("sites").join("oxploy-panel.caddy")
    } else {
        env.data_dir().join("traefik").join("dynamic").join("oxploy-panel.yml")
    }
}

fn read_panel(env: &Env, proxy: &str) -> String {
    std::fs::read_to_string(panel_file(env, proxy)).unwrap_or_default()
}

/// The scenario.
pub fn run(env: &mut Env) -> BoxFuture<'_, Result<(), Failure>> {
    Box::pin(async move {
        let api = env.api()?;
        let initial_proxy = env.proxy().to_owned();
        let organization_id = api
            .organizations()
            .await
            .ok()
            .and_then(|page| page.data.into_iter().next())
            .map_or_else(String::new, |org| org.id);

        env.section("The nip.io address follows the server IP (S23)");
        let ip1 = api.post("settings/server-ip", json!({ "server_ip": "1.2.3.4" })).await?;
        env.is(
            "POST /settings/server-ip answers without error",
            (200..300).contains(&ip1.code()) && !ip1.body.contains("\"error\""),
            || ip1.body.clone(),
        );
        // The panel routes are also written by the startup reconcile a
        // minute after boot; poll for the file to name the address.
        let mut text = read_panel(env, &initial_proxy);
        for _ in 0..90 {
            if text.contains("1.2.3.4.nip.io") {
                break;
            }
            tokio::time::sleep(std::time::Duration::from_secs(2)).await;
            text = read_panel(env, &initial_proxy);
        }
        let dump_traefik = read_panel(env, "traefik");
        let dump_caddy = read_panel(env, "caddy");
        env.is(
            "the panel file names the new nip.io address",
            text.contains("1.2.3.4.nip.io"),
            || {
                format!(
                    "panel file: {}; traefik: {}; caddy: {}",
                    text.lines().take(6).collect::<Vec<_>>().join(" | "),
                    dump_traefik.lines().take(4).collect::<Vec<_>>().join(" / "),
                    dump_caddy.lines().take(4).collect::<Vec<_>>().join(" / ")
                )
            },
        );
        let ip2 = api.patch("settings", json!({ "server_ip": "1.2.3.5" })).await?;
        env.is(
            "PATCH /settings with server_ip answers without error",
            !ip2.body.contains("\"error\""),
            || ip2.body.clone(),
        );
        let text = read_panel(env, &initial_proxy);
        env.is(
            "the panel file now names the second nip.io address alone",
            text.contains("1.2.3.5.nip.io") && !text.contains("1.2.3.4.nip.io"),
            || text.lines().take(8).collect::<Vec<_>>().join(" | "),
        );

        env.section("Certificate type none is plain HTTP (S15/S22)");
        let panel_host = "panel.e2e.test";
        let assigned = api
            .post(
                "settings/assign-domain",
                json!({ "host": panel_host, "https": true, "certificate_type": "none" }),
            )
            .await?;
        env.is(
            "assigning the panel domain is accepted",
            (200..300).contains(&assigned.code()),
            || assigned.problem(),
        );
        let current = api.get("settings/panel-domain").await?;
        env.is(
            "the panel is reported served over plain HTTP with type none",
            current.body.contains(panel_host)
                && !current.body.contains("\"https\":true")
                && !current.body.contains("\"https\": true"),
            || current.body.clone(),
        );
        let patched = api.patch("settings", json!({ "https": false })).await?;
        env.is(
            "PATCH /settings https false answers without error",
            !patched.body.contains("\"error\""),
            || patched.body.clone(),
        );

        env.section("Uploaded certificate for the panel (S18)");
        let (chain, key, _fp) = self_signed_cert(env, "panel-cert", panel_host)?;
        let cert_id = upload_cert(&api, &organization_id, "panel-cert", &chain, &key).await?;
        let custom = api
            .post(
                "settings/panel-domain",
                json!({
                    "host": panel_host,
                    "https": true,
                    "certificate_type": "custom",
                    "certificate_id": cert_id,
                }),
            )
            .await?;
        env.is(
            "naming an uploaded certificate for the panel is accepted",
            (200..300).contains(&custom.code()),
            || custom.problem(),
        );

        if initial_proxy == "traefik" {
            env.section("Switch to Caddy is refused without a certificate (S21)");
            // Reaching the refusing state needs the custom-no-cert state,
            // which only a Traefik host can store: clear the certificate
            // by moving the panel with type custom and no id on Traefik.
            let cleared = api
                .post(
                    "settings/panel-domain",
                    json!({ "host": panel_host, "https": true, "certificate_type": "custom", "certificate_id": "" }),
                )
                .await?;
            let _ = cleared;
            let switched = api
                .post("servers/local/proxy", json!({ "proxy_type": "caddy", "confirm": true }))
                .await?;
            env.eq(
                "the switch to Caddy is refused with 422 while no certificate is named",
                &switched.code(),
                &422,
            );
            let still = api.get("servers/local/proxy").await?;
            env.is(
                "Traefik is still the proxy after the refusal",
                still.body.contains("traefik"),
                || still.body.clone(),
            );
            // Name the certificate again: the switch now goes through.
            let named = api
                .post(
                    "settings/panel-domain",
                    json!({
                        "host": panel_host,
                        "https": true,
                        "certificate_type": "custom",
                        "certificate_id": cert_id,
                    }),
                )
                .await?;
            env.is(
                "naming the certificate again is accepted",
                (200..300).contains(&named.code()),
                || named.problem(),
            );
            let switched = api
                .post("servers/local/proxy", json!({ "proxy_type": "caddy", "confirm": true }))
                .await?;
            env.is(
                "the switch to Caddy goes through once a certificate is named",
                (200..300).contains(&switched.code()),
                || switched.problem(),
            );
        }

        env.section("Panel routed through the current proxy (S15)");
        let now_proxy = if initial_proxy == "traefik" { "caddy" } else { initial_proxy.as_str() };
        let text = read_panel(env, now_proxy);
        let panel_detail = format!(
            "{}: {}",
            panel_file(env, now_proxy).display(),
            text.lines().take(6).collect::<Vec<_>>().join(" | ")
        );
        env.is(
            "the panel file of the current proxy names the panel host",
            text.contains(panel_host),
            || panel_detail.clone(),
        );
        if now_proxy == "caddy" {
            env.is(
                "the Caddy panel site names the uploaded certificate",
                text.contains(&format!("/etc/oxploy/certificates/{cert_id}/chain.crt")),
                || text.lines().take(8).collect::<Vec<_>>().join(" | "),
            );
            let traefik_file = panel_file(env, "traefik");
            env.is(
                "no Traefik panel file is left after the switch",
                !traefik_file.exists(),
                || traefik_file.display().to_string(),
            );
        }
        Ok(())
    })
}
