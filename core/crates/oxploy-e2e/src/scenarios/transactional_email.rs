//! Transactional email (P24.S01, SVC-001/002).
//!
//! A project enables email, generates a DKIM key, sends a message to a
//! local SMTP sink (the message must arrive with a DKIM-Signature header),
//! tracking adds a pixel only when enabled, and a bounce event updates the
//! record.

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
    let listener = TcpListener::bind("0.0.0.0:0").await.map_err(|e| Failure::new(format!("smtp sink bind: {e}")))?;
    let addr = listener.local_addr().map_err(|e| Failure::new(format!("smtp sink addr: {e}")))?;
    let messages: Arc<Mutex<Vec<String>>> = Arc::new(Mutex::new(Vec::new()));
    let store = messages.clone();
    tokio::spawn(async move {
        loop {
            let Ok((socket, _)) = listener.accept().await else { break; };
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
                    let Ok(n) = reader.read_line(&mut line).await else { break; };
                    if n == 0 { break; }
                    if data {
                        if line == ".\r\n" || line == ".\n" { 
                            if let Ok(mut m) = store.lock() { m.push(buf.clone()); }
                            let _ = write.write_all(b"250 ok\r\n").await;
                            data = false; buf.clear();
                        } else {
                            let l = line.trim_end_matches(['\r','\n']);
                            let l = l.strip_prefix('.').unwrap_or(l);
                            buf.push_str(l);
                            buf.push_str("\n");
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

pub fn run(env: &Env) -> BoxFuture<'static, Result<(), Failure>> {
    let env = env.clone();
    Box::pin(async move {
        let out = &mut env.out();
        let api = env.api().await?;

        // SMTP sink reachable from the oxploy container. On the docker host the
        // runner publishes 0.0.0.0:port which is reachable as host.docker.internal.
        let (addr, messages) = start_smtp_sink().await?;
        let smtp_host = std::env::var("OXPLOY_E2E_SMTP_HOST").unwrap_or_else(|_| "host.docker.internal".to_owned());
        let smtp_port = addr.port() as i64;

        let proj = project(out, &api).await?;

        // Enable services + email
        let settings: Value = api.put(&format!("projects/{proj}/services"), json!({
            "enabled": true,
            "email_enabled": true,
            "email_provider": "smtp",
            "smtp_host": smtp_host,
            "smtp_port": smtp_port,
            "smtp_use_tls": false,
            "from_email": "sender@example.test",
            "from_name": "Oxploy Test",
            "email_domain": "example.test",
            "dkim_selector": "test",
            "tracking_enabled": false,
            "rotate_token": true
        })).await?.decode().map_err(|e| env.abort(format!("settings: {e}")))?;
        let token = settings["service_token"].as_str().unwrap_or_default().to_owned();
        if token.is_empty() { return Err(env.abort(format!("no service token: {settings}"))); }

        // Generate DKIM
        let dkim: Value = api.post(&format!("projects/{proj}/services/email/dkim/generate"), json!({}))
            .await?.decode().map_err(|e| env.abort(format!("dkim: {e}")))?;
        let dns_name = dkim["dns_name"].as_str().unwrap_or_default();
        let dns_value = dkim["dns_value"].as_str().unwrap_or_default();
        if !dns_name.contains("_domainkey.example.test") {
            return Err(env.abort(format!("bad dkim dns name: {dns_name}")));
        }
        if !dns_value.contains("v=DKIM1") || !dns_value.contains("p=") {
            return Err(env.abort(format!("bad dkim dns value: {dns_value}")));
        }

        // Send message (tracking off)
        let sent: Value = api.post(&format!("projects/{proj}/services/email/messages"), json!({
            "to": "rcpt@example.test",
            "subject": "hello",
            "text": "plain body",
            "html": "<p>hello</p>"
        })).await?.decode().map_err(|e| env.abort(format!("send: {e}")))?;
        let status = sent["status"].as_str().unwrap_or_default();
        let msg_id = sent["id"].as_str().unwrap_or_default().to_owned();
        if status != "sent" { return Err(env.abort(format!("message not sent: {sent}"))); }

        // Confirm sink received it and DKIM header present
        tokio::time::sleep(std::time::Duration::from_millis(500)).await;
        let captured = messages.lock().map(|m| m.clone()).unwrap_or_default();
        let all = captured.join("\n---\n");
        if !all.contains("DKIM-Signature:") { return Err(env.abort(format!("missing DKIM-Signature in captured mail: {all}"))); }
        if !all.contains("v=DKIM1") { return Err(env.abort(format!("DKIM-Signature not valid looking: {all}"))); }
        // no tracking pixel when tracking disabled
        if all.contains("/track/open/") { return Err(env.abort("tracking pixel present when tracking disabled".to_owned())); }

        // Enable tracking and send another
        let _ : Value = api.put(&format!("projects/{proj}/services"), json!({"tracking_enabled": true}))
            .await?.decode().map_err(|e| env.abort(format!("enable tracking: {e}")))?;
        let _sent2: Value = api.post(&format!("projects/{proj}/services/email/messages"), json!({
            "to": "rcpt2@example.test",
            "subject": "tracked",
            "html": "<p>tracked</p>"
        })).await?.decode().map_err(|e| env.abort(format!("send2: {e}")))?;
        tokio::time::sleep(std::time::Duration::from_millis(500)).await;
        let captured2 = messages.lock().map(|m| m.clone()).unwrap_or_default();
        let all2 = captured2.join("\n---\n");
        if !all2.contains("/track/open/") { return Err(env.abort("tracking pixel missing when tracking enabled".to_owned())); }

        // Bounce event updates record
        let _ev: Value = api.post(&format!("projects/{proj}/services/email/messages/{msg_id}/events"), json!({
            "kind": "bounced",
            "meta": {"reason": "mailbox full"}
        })).await?.decode().map_err(|e| env.abort(format!("bounce: {e}")))?;
        let msgs: Value = api.get(&format!("projects/{proj}/services/email/messages")).await?.decode().map_err(|e| env.abort(format!("list: {e}")))?;
        let items = msgs["items"].as_array().cloned().unwrap_or_default();
        let bounced = items.iter().find(|m| m["id"].as_str() == Some(&msg_id));
        let Some(bounced) = bounced else { return Err(env.abort("message missing after bounce".to_owned())); };
        if bounced["status"].as_str() != Some("bounced") { return Err(env.abort(format!("bounce did not update status: {bounced}"))); }

        out.ok("transactional email: DKIM signed, tracking gated, bounce updates record");
        Ok(())
    })
}
