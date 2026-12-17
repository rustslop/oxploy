//! Edge rules (P25.S01, EDG-001/EDG-002).
//!
//! A bad rule is a 422; a good rule blocks through the live proxy
//! exactly as the dry run predicts; the signature table blocks in block
//! mode and logs-and-allows in log-only mode.

use futures_util::future::BoxFuture;
use serde_json::json;

use super::steps::{WHOAMI, create_domain_raw, deploy, edge_proxy_request, image_app};
use crate::Failure;
use crate::env::Env;

/// The scenario.
pub fn run(env: &mut Env) -> BoxFuture<'_, Result<(), Failure>> {
    Box::pin(async move {
        let api = env.api()?;
        let project = api.create_project("edgerules").await?;
        let app = image_app(env, &api, &project.id, "edgeapp", WHOAMI).await?;
        env.section("Deploy the app and give it a domain");
        let status = deploy(env, &api, &app).await?;
        env.eq("app deploys", status.as_str(), "done");
        let _ = env.wait_service(&app.service(), "1/1", 30).await?;
        let domain = create_domain_raw(
            &api,
            json!({
                "host": app.host(),
                "https": false,
                "port": 80,
                "certificate_type": "none",
                "application_id": app.id,
            }),
        )
        .await?;
        env.is("the domain is accepted", (200..300).contains(&domain.code()), || domain.problem());

        env.section("A bad rule is refused");
        let bad = api
            .post(
                &format!("projects/{}/edge-rules", project.id),
                json!({
                    "name": "bad cidr",
                    "expression": {"id":"root","combinator":"all","children":[
                        {"kind":"condition","id":"c1","field":"ip","op":"in_cidr","values":["999.0.0.0/24"]}
                    ]},
                    "action": {"type":"block","status":403},
                }),
            )
            .await?;
        env.eq("a bad CIDR answers 422", &bad.code(), &422);

        env.section("A rule blocks live, as the dry run predicts");
        let created = api
            .post(
                &format!("projects/{}/edge-rules", project.id),
                json!({
                    "name": "no admin path",
                    "expression": {"id":"root","combinator":"all","children":[
                        {"kind":"condition","id":"c1","field":"path","op":"starts_with","values":["/admin"]}
                    ]},
                    "action": {"type":"block","status":403,"body":"Nope."},
                }),
            )
            .await?;
        env.is("the rule is created", (200..300).contains(&created.code()), || created.problem());
        let dry_blocked = api
            .post(
                &format!("projects/{}/edge-rules/evaluate", project.id),
                json!({"sample": {"host": app.host(), "path": "/admin/panel", "method": "GET"}}),
            )
            .await?;
        env.is(
            "dry run blocks /admin",
            dry_blocked.body.contains("\"Block\"") || dry_blocked.body.contains("\"block\""),
            || dry_blocked.problem(),
        );
        let dry_allowed = api
            .post(
                &format!("projects/{}/edge-rules/evaluate", project.id),
                json!({"sample": {"host": app.host(), "path": "/hello", "method": "GET"}}),
            )
            .await?;
        env.is(
            "dry run allows /hello",
            dry_allowed.body.contains("\"Allow\"") || dry_allowed.body.contains("\"allow\""),
            || dry_allowed.problem(),
        );

        env.section("The proxy enforces the same decisions");
        let mut blocked = false;
        let mut allowed = false;
        let mut last_admin = String::new();
        let mut last_hello = String::new();
        for _ in 0..15 {
            let admin =
                edge_proxy_request(env, "GET", &app.host(), "/admin", &[], &[], None).await?;
            blocked = admin.status == 403 && admin.body.contains("Nope");
            last_admin =
                format!("{} {}", admin.status, admin.body.chars().take(120).collect::<String>());
            let hello =
                edge_proxy_request(env, "GET", &app.host(), "/hello", &[], &[], None).await?;
            allowed = hello.status == 200;
            last_hello =
                format!("{} {}", hello.status, hello.body.chars().take(120).collect::<String>());
            if blocked && allowed {
                break;
            }
            tokio::time::sleep(std::time::Duration::from_secs(2)).await;
        }
        env.is("GET /admin is blocked by the rule", blocked, || last_admin.clone());
        env.is("GET /hello reaches the app", allowed, || last_hello.clone());

        env.section("A rewrite rule delivers the rewrite headers to the origin");
        let rewrite = api
            .post(
                &format!("projects/{}/edge-rules", project.id),
                json!({
                    "name": "rewrite me",
                    "expression": {"id":"root","combinator":"all","children":[
                        {"kind":"condition","id":"c1","field":"path","op":"starts_with","values":["/rewrite-me"]}
                    ]},
                    "action": {"type":"rewrite","target_path":"/rewritten","headers":{"x-rewritten":"yes"}},
                }),
            )
            .await?;
        env.is("the rewrite rule is created", (200..300).contains(&rewrite.code()), || {
            rewrite.problem()
        });
        let mut saw_rewrite = false;
        let mut last_rewrite = String::new();
        for _ in 0..15 {
            let answer =
                edge_proxy_request(env, "GET", &app.host(), "/rewrite-me", &[], &[], None).await?;
            saw_rewrite = answer.status == 200
                && answer.body.to_ascii_lowercase().contains("x-oxploy-rewrite-path")
                && answer.body.to_ascii_lowercase().contains("x-oxploy-rewrite-headers");
            last_rewrite =
                format!("{} {}", answer.status, answer.body.chars().take(400).collect::<String>());
            if saw_rewrite {
                break;
            }
            tokio::time::sleep(std::time::Duration::from_secs(2)).await;
        }
        env.is("rewrite headers reach the origin through the proxy hook", saw_rewrite, || {
            last_rewrite.clone()
        });

        env.section("Country rules evaluate (GeoIP facts)");
        let country_rule = api
            .post(
                &format!("projects/{}/edge-rules", project.id),
                json!({
                    "name": "no NL",
                    "expression": {"id":"root","combinator":"all","children":[
                        {"kind":"condition","id":"c1","field":"country","op":"in","values":["NL"]}
                    ]},
                    "action": {"type":"block","status":451},
                }),
            )
            .await?;
        env.is("the country rule is created", (200..300).contains(&country_rule.code()), || {
            country_rule.problem()
        });
        let dry_country = api
            .post(
                &format!("projects/{}/edge-rules/evaluate", project.id),
                json!({"sample": {"host": app.host(), "path": "/hello", "method": "GET", "country": "nl"}}),
            )
            .await?;
        env.is("dry run blocks a NL visitor", dry_country.body.contains("451"), || {
            dry_country.problem()
        });

        env.section("Live country matching uses the operator GeoIP file");
        let geoip_nl = env.work_dir().join("geo-nl.csv");
        std::fs::write(&geoip_nl, "0.0.0.0/0,NL,EU,0,false\n")
            .map_err(|e| Failure::new(format!("geoip file: {e}")))?;
        let settings = api
            .put(
                &format!("projects/{}/edge-settings", project.id),
                json!({"geoip_path": geoip_nl.to_string_lossy()}),
            )
            .await?;
        env.is("the geoip path is stored", (200..300).contains(&settings.code()), || {
            settings.problem()
        });
        let mut country_blocked = false;
        let mut last_country = String::new();
        for _ in 0..15 {
            let answer =
                edge_proxy_request(env, "GET", &app.host(), "/hello", &[], &[], None).await?;
            country_blocked = answer.status == 451;
            last_country =
                format!("{} {}", answer.status, answer.body.chars().take(120).collect::<String>());
            if country_blocked {
                break;
            }
            tokio::time::sleep(std::time::Duration::from_secs(2)).await;
        }
        env.is(
            "live country rule blocks a visitor matched by the GeoIP file",
            country_blocked,
            || last_country.clone(),
        );
        // Restore: point at a US-mapping file so the NL rule no longer matches
        // and the rest of this scenario (signatures) can reach the app.
        let geoip_us = env.work_dir().join("geo-us.csv");
        std::fs::write(&geoip_us, "0.0.0.0/0,US,NA,0,false\n")
            .map_err(|e| Failure::new(format!("geoip file: {e}")))?;
        let _ = api
            .put(
                &format!("projects/{}/edge-settings", project.id),
                json!({"geoip_path": geoip_us.to_string_lossy()}),
            )
            .await?;

        env.section("Signatures block, then log");
        let settings = api
            .put(
                &format!("projects/{}/edge-settings", project.id),
                json!({"signature_mode": "block"}),
            )
            .await?;
        env.is("signature mode is block", (200..300).contains(&settings.code()), || {
            settings.problem()
        });
        let mut sig_blocked = false;
        for _ in 0..15 {
            let probe =
                edge_proxy_request(env, "GET", &app.host(), "/.env", &[], &[], None).await?;
            sig_blocked = probe.status == 403;
            if sig_blocked {
                break;
            }
            tokio::time::sleep(std::time::Duration::from_secs(2)).await;
        }
        env.is("GET /.env is blocked by signature", sig_blocked, || "want a 403".to_owned());
        let settings = api
            .put(
                &format!("projects/{}/edge-settings", project.id),
                json!({"signature_mode": "log_only"}),
            )
            .await?;
        env.is("signature mode is log_only", (200..300).contains(&settings.code()), || {
            settings.problem()
        });
        let mut logged = false;
        for _ in 0..15 {
            let probe =
                edge_proxy_request(env, "GET", &app.host(), "/.env", &[], &[], None).await?;
            if probe.status == 200 {
                let hits = api.get(&format!("projects/{}/edge-hits?limit=30", project.id)).await?;
                logged = hits.body.contains("env-file");
                if logged {
                    break;
                }
            }
            tokio::time::sleep(std::time::Duration::from_secs(2)).await;
        }
        env.is("log-only logs the probe and allows it", logged, || {
            "want a recorded env-file hit".to_owned()
        });

        env.section("A failing rule service follows the fail-open/fail-closed setting");
        // Controllable fault injection (P25.S01, EDG-001): the hook behaves as
        // if the rule service failed. fail_open=true => allow through, fail_open=false => 503.
        let fail_open_on = api
            .put(
                &format!("projects/{}/edge-settings", project.id),
                json!({"fault_inject": "load_error", "fail_open": true}),
            )
            .await?;
        env.is(
            "fail-open + fault injected is stored",
            (200..300).contains(&fail_open_on.code()),
            || fail_open_on.problem(),
        );
        let mut saw_fail_open = false;
        let mut last_fail_open = String::new();
        for _ in 0..15 {
            let answer =
                edge_proxy_request(env, "GET", &app.host(), "/hello", &[], &[], None).await?;
            saw_fail_open = answer.status == 200;
            last_fail_open =
                format!("{} {}", answer.status, answer.body.chars().take(120).collect::<String>());
            if saw_fail_open {
                break;
            }
            tokio::time::sleep(std::time::Duration::from_secs(2)).await;
        }
        env.is("fail-open allows the request when the rule service fails", saw_fail_open, || {
            last_fail_open.clone()
        });

        let fail_closed = api
            .put(&format!("projects/{}/edge-settings", project.id), json!({"fail_open": false}))
            .await?;
        env.is("fail-closed is stored", (200..300).contains(&fail_closed.code()), || {
            fail_closed.problem()
        });
        let mut saw_fail_closed = false;
        let mut last_fail_closed = String::new();
        for _ in 0..15 {
            let answer =
                edge_proxy_request(env, "GET", &app.host(), "/hello", &[], &[], None).await?;
            saw_fail_closed = answer.status == 503;
            last_fail_closed =
                format!("{} {}", answer.status, answer.body.chars().take(120).collect::<String>());
            if saw_fail_closed {
                break;
            }
            tokio::time::sleep(std::time::Duration::from_secs(2)).await;
        }
        env.is("fail-closed blocks with 503 when the rule service fails", saw_fail_closed, || {
            last_fail_closed.clone()
        });

        // Clear the fault injection and confirm normal service resumes.
        let cleared = api
            .put(
                &format!("projects/{}/edge-settings", project.id),
                json!({"fault_inject": "", "fail_open": true, "signature_mode": "off"}),
            )
            .await?;
        env.is("fault injection cleared", (200..300).contains(&cleared.code()), || {
            cleared.problem()
        });

        env.section("Edge hook latency is under the recorded budget");
        // O-8 budget: evaluator p99 < 10ms for 100 rules (unit test). The full
        // forward-auth hook adds one Docker-network round trip; measure it end to
        // end through the proxy and record p50/p99. Budget for the full hook path
        // in this DinD e2e: p99 < 500ms (generous; the evaluator itself is <10ms).
        let mut samples_ms: Vec<f64> = Vec::new();
        for _ in 0..40 {
            let start = std::time::Instant::now();
            let _ = edge_proxy_request(env, "GET", &app.host(), "/hello", &[], &[], None).await?;
            samples_ms.push(start.elapsed().as_secs_f64() * 1000.0);
        }
        samples_ms.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
        let p50 = samples_ms[samples_ms.len() / 2];
        let p99 = samples_ms[samples_ms.len() * 99 / 100];
        eprintln!(
            "edge hook latency (40 requests through proxy, live rules active): p50={p50:.2}ms p99={p99:.2}ms"
        );
        env.is(&format!("edge hook p99 {p99:.2}ms is under 500ms budget"), p99 < 500.0, || {
            format!("p50={p50:.2}ms p99={p99:.2}ms")
        });
        Ok(())
    })
}
