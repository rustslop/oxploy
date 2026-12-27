//! Transactional email (P24.S01, SVC-001/002).
//!
//! A project enables email, generates a DKIM key, sends a message to a
//! local SMTP sink (the message must arrive with a DKIM-Signature header),
//! tracking adds a pixel only when enabled, and a bounce event updates the
//! record. DKIM DNS TXT is auto-created via P09 DNS provider when linked,
//! and SES API send works against a local fake SES endpoint.

use std::net::SocketAddr;
use std::sync::{Arc, Mutex};

use futures_util::future::BoxFuture;
use serde_json::{Value, json};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::net::TcpListener;

use super::steps::project;
use crate::Failure;
use crate::env::Env;

async fn start_smtp_sink() -> Result<(SocketAddr, Arc<Mutex<Vec<String>>>), Failure> {
    let listener = TcpListener::bind("0.0.0.0:0")
        .await
        .map_err(|e| Failure::new(format!("smtp sink bind: {e}")))?;
    let addr = listener.local_addr().map_err(|e| Failure::new(format!("smtp sink addr: {e}")))?;
    let messages: Arc<Mutex<Vec<String>>> = Arc::new(Mutex::new(Vec::new()));
    let store = messages.clone();
    tokio::spawn(async move {
        loop {
            let Ok((socket, _)) = listener.accept().await else {
                break;
            };
            let store = store.clone();
            tokio::spawn(async move {
                let (read, mut write) = socket.into_split();
                let mut reader = BufReader::new(read);
                let _ = write.write_all(b"220 localhost ESMTP\r\n").await;
                let mut line = String::new();
                let mut data = false;
                let mut buf = String::new();
                loop {
                    line.clear();
                    let Ok(n) = reader.read_line(&mut line).await else {
                        break;
                    };
                    if n == 0 {
                        break;
                    }
                    if data {
                        if line == ".\r\n" || line == ".\n" {
                            if let Ok(mut m) = store.lock() {
                                m.push(buf.clone());
                            }
                            let _ = write.write_all(b"250 ok\r\n").await;
                            data = false;
                            buf.clear();
                        } else {
                            let l = line.trim_end_matches(['\r', '\n']);
                            let l = l.strip_prefix('.').unwrap_or(l);
                            buf.push_str(l);
                            buf.push('\n');
                        }
                        continue;
                    }
                    let cmd = line.to_ascii_uppercase();
                    if cmd.starts_with("EHLO") || cmd.starts_with("HELO") {
                        let _ = write.write_all(b"250-localhost\r\n250 OK\r\n").await;
                    } else if cmd.starts_with("MAIL FROM") || cmd.starts_with("RCPT TO") {
                        let _ = write.write_all(b"250 ok\r\n").await;
                    } else if cmd.starts_with("DATA") {
                        data = true;
                        let _ = write.write_all(b"354 go ahead\r\n").await;
                    } else if cmd.starts_with("QUIT") {
                        let _ = write.write_all(b"221 bye\r\n").await;
                        break;
                    } else {
                        let _ = write.write_all(b"250 ok\r\n").await;
                    }
                }
            });
        }
    });
    Ok((addr, messages))
}

/// Run the transactional email scenario (P24.S01).
pub fn run(env: &mut Env) -> BoxFuture<'_, Result<(), Failure>> {
    Box::pin(async move {
        let api = env.api()?;

        let (addr, messages) = start_smtp_sink().await?;
        let smtp_host = std::env::var("OXPLOY_E2E_SMTP_HOST")
            .ok()
            .filter(|host| !host.trim().is_empty())
            .unwrap_or_else(|| "127.0.0.1".to_owned());
        let smtp_port = i64::from(addr.port());

        let proj = project(env, &api, "email").await?;
        let proj_row: Value = api
            .get(&format!("projects/{proj}"))
            .await?
            .decode()
            .map_err(|e| env.abort(format!("project: {e}")))?;
        let org_id = proj_row["organizationId"]
            .as_str()
            .or_else(|| proj_row["organization_id"].as_str())
            .unwrap_or_default()
            .to_owned();
        env.is("project has org", !org_id.is_empty(), || format!("{proj_row}"));

        // Link a Cloudflare DNS provider (fake in e2e stack) so DKIM TXT can be auto-created via P09.
        let dns_provider: Value = api
            .post(
                "dns-providers",
                json!({
                    "name": "e2e-cloudflare",
                    "provider_type": "cloudflare",
                    "config": { "dnsApiToken": "fake-token" },
                    "organization_id": org_id
                }),
            )
            .await?
            .decode()
            .map_err(|e| env.abort(format!("dns provider: {e}")))?;
        let dns_provider_id = dns_provider["id"].as_str().unwrap_or_default().to_owned();
        env.is("dns provider created", !dns_provider_id.is_empty(), || format!("{dns_provider}"));

        let settings: Value = api
            .put(
                &format!("projects/{proj}/services"),
                json!({
                    "enabled": true,
                    "email_enabled": true,
                    "email_provider": "smtp",
                    "smtp_host": smtp_host,
                    "smtp_port": smtp_port,
                    "smtp_use_tls": false,
                    "from_email": "sender@e2e.test",
                    "from_name": "Oxploy Test",
                    "email_domain": "e2e.test",
                    "dkim_selector": "test",
                    "email_dns_provider_id": dns_provider_id,
                    "tracking_enabled": false,
                    "rotate_token": true
                }),
            )
            .await?
            .decode()
            .map_err(|e| env.abort(format!("settings: {e}")))?;
        let token = settings["service_token"].as_str().unwrap_or_default().to_owned();
        env.is("service token issued", !token.is_empty(), || format!("{settings}"));

        let dkim: Value = api
            .post(&format!("projects/{proj}/services/email/dkim/generate"), json!({}))
            .await?
            .decode()
            .map_err(|e| env.abort(format!("dkim: {e}")))?;
        let dns_name = dkim["dns_name"].as_str().unwrap_or_default();
        let dns_value = dkim["dns_value"].as_str().unwrap_or_default();
        env.is("dkim dns name", dns_name.contains("_domainkey.e2e.test"), || dns_name.to_owned());
        env.is("dkim dns value", dns_value.contains("v=DKIM1") && dns_value.contains("p="), || {
            dns_value.to_owned()
        });
        let dns_record = &dkim["dns_record"];
        env.is(
            "dkim dns record auto-created",
            dns_record["action"].as_str() == Some("created")
                || dns_record["action"].as_str() == Some("updated"),
            || format!("{dkim}"),
        );
        env.is("dkim dns record name", dns_record["name"].as_str() == Some(dns_name), || {
            format!("{dkim}")
        });

        let sent: Value = api
            .post(
                &format!("projects/{proj}/services/email/messages"),
                json!({
                    "to": "rcpt@e2e.test",
                    "subject": "hello",
                    "text": "plain body",
                    "html": "<p>hello</p>"
                }),
            )
            .await?
            .decode()
            .map_err(|e| env.abort(format!("send: {e}")))?;
        let status = sent["status"].as_str().unwrap_or_default();
        let msg_id = sent["id"].as_str().unwrap_or_default().to_owned();
        env.is("message sent", status == "sent", || format!("{sent}"));

        tokio::time::sleep(std::time::Duration::from_millis(500)).await;
        let captured = messages.lock().map_or_default(|m| m.clone());
        let all = captured.join("\n---\n");
        env.is("DKIM-Signature present", all.contains("DKIM-Signature:"), || all.clone());
        env.is(
            "DKIM-Signature looks valid",
            all.contains("v=1;") && all.contains("a=rsa-sha256;") && all.contains("b="),
            || all.clone(),
        );
        env.is("no tracking pixel when disabled", !all.contains("/track/open/"), || all.clone());

        let _: Value = api
            .put(&format!("projects/{proj}/services"), json!({"tracking_enabled": true}))
            .await?
            .decode()
            .map_err(|e| env.abort(format!("enable tracking: {e}")))?;
        let _sent2: Value = api
            .post(
                &format!("projects/{proj}/services/email/messages"),
                json!({
                    "to": "rcpt2@e2e.test",
                    "subject": "tracked",
                    "html": "<p>tracked</p>"
                }),
            )
            .await?
            .decode()
            .map_err(|e| env.abort(format!("send2: {e}")))?;
        tokio::time::sleep(std::time::Duration::from_millis(500)).await;
        let captured2 = messages.lock().map_or_default(|m| m.clone());
        let all2 = captured2.join("\n---\n").replace("=\r\n", "").replace("=\n", "");
        env.is("tracking pixel present when enabled", all2.contains("/track/open/"), || {
            all2.clone()
        });

        // SES provider send via fake SES endpoint (OXPLOY_SES_API_BASE in e2e stack).
        let _: Value = api
            .put(
                &format!("projects/{proj}/services"),
                json!({
                    "email_provider": "ses",
                    "ses_region": "us-east-1",
                    "ses_access_key_id": "AKIAFAKE",
                    "ses_secret_key": "fake-secret",
                    "tracking_enabled": false
                }),
            )
            .await?
            .decode()
            .map_err(|e| env.abort(format!("ses settings: {e}")))?;
        let ses_sent: Value = api
            .post(
                &format!("projects/{proj}/services/email/messages"),
                json!({
                    "to": "ses@e2e.test",
                    "subject": "hello ses",
                    "text": "ses body"
                }),
            )
            .await?
            .decode()
            .map_err(|e| env.abort(format!("ses send: {e}")))?;
        env.is("SES message sent", ses_sent["status"].as_str() == Some("sent"), || {
            format!("{ses_sent}")
        });
        env.is(
            "SES provider message id",
            ses_sent["provider_message_id"].as_str().is_some(),
            || format!("{ses_sent}"),
        );

        let _: Value = api
            .post(
                &format!("projects/{proj}/services/email/messages/{msg_id}/events"),
                json!({
                    "kind": "bounced",
                    "meta": {"reason": "mailbox full"}
                }),
            )
            .await?
            .decode()
            .map_err(|e| env.abort(format!("bounce: {e}")))?;
        let msgs: Value = api
            .get(&format!("projects/{proj}/services/email/messages"))
            .await?
            .decode()
            .map_err(|e| env.abort(format!("list: {e}")))?;
        let items = msgs["items"].as_array().cloned().unwrap_or_default();
        let bounced = items.iter().find(|m| m["id"].as_str() == Some(&msg_id));
        env.is("bounced message found", bounced.is_some(), || format!("{msgs}"));
        if let Some(b) = bounced {
            env.is("bounce updates status", b["status"].as_str() == Some("bounced"), || {
                format!("{b}")
            });
        }

        Ok(())
    })
}
