//! SSH connection reuse (P03.S07): a hundred sequential commands against
//! node B open at most one new SSH connection, and a dead pooled
//! connection is evicted and re-dialed after its server comes back.

use futures_util::future::BoxFuture;
use serde_json::Value;

use crate::Failure;
use crate::env::Env;
use crate::nodes::Node;

/// How many `Accepted publickey` lines node B's sshd log holds, asked on
/// node B itself. `None` when the count could not be read.
async fn accepted_logins(env: &Env) -> Option<u64> {
    let container = env.remote_container()?;
    let result = env
        .host_exec(
            &container,
            &[],
            &["sh", "-c", "grep -c 'Accepted publickey' /var/log/sshd.log || true"],
        )
        .await
        .ok()?;
    result.stdout.trim().parse().ok()
}

/// The scenario: 100 prerequisites over one pooled connection, then kill
/// node B's sshd and watch the pool re-dial.
pub fn run(env: &mut Env) -> BoxFuture<'_, Result<(), Failure>> {
    Box::pin(async move {
        let api = env.api()?;
        let server = env.need("remote server id", env.remote_server())?;
        let b_container = env.remote_container().unwrap_or_default();
        let path = format!("servers/{}/prerequisites", server.id);

        env.section("One hundred sequential commands");
        let before = accepted_logins(env).await;
        let mut failures = 0_u32;
        for _ in 0..100 {
            let response = api.get(&path).await;
            match response {
                Ok(response) if response.code() == 200 => {}
                _ => failures += 1,
            }
        }
        env.is("100 sequential prerequisites are all answered", failures == 0, || {
            format!("{failures} of 100 were not answered")
        });
        let after = accepted_logins(env).await;
        let opened = after.zip(before).map(|(after, before)| after.saturating_sub(before));
        env.is(
            "they reuse one pooled SSH connection",
            opened.is_some_and(|opened| opened <= 1),
            || format!("node B sshd logged {before:?} logins before and {after:?} after"),
        );

        env.section("A dead pooled connection is evicted and re-dialed");
        let killed = env
            .host_exec(
                &b_container,
                &[],
                &["sh", "-c", "pkill sshd; sleep 1; /usr/sbin/sshd -E /var/log/sshd.log -o PermitRootLogin=prohibit-password -o PasswordAuthentication=no -o KbdInteractiveAuthentication=no -o AllowStreamLocalForwarding=yes -o AllowTcpForwarding=yes; echo restarted; sleep 1"],
            )
            .await;
        env.is(
            "node B's sshd was restarted under the pool",
            killed.as_ref().is_ok_and(|result| result.succeeded()),
            || match &killed {
                Err(error) => format!("the restart could not run: {error}"),
                Ok(result) => format!("exit {:?}: {}", result.exit_code, result.output()),
            },
        );
        let recovered = api.get(&path).await;
        let recovered_ok = recovered.as_ref().is_ok_and(|response| response.code() == 200);
        env.is("prerequisites answer again after the pooled connection died", recovered_ok, || {
            match &recovered {
                Err(error) => format!("the request could not be made: {error}"),
                Ok(response) => format!("status {}: {}", response.code(), response.problem()),
            }
        });
        let _ = recovered.map(|response| response.decode::<Value>());
        let reopened = accepted_logins(env).await;
        env.is(
            "a fresh SSH connection was dialed for the recovery",
            reopened.zip(after).is_some_and(|(now, before)| now > before),
            || {
                format!(
                    "node B sshd logged {after:?} logins before the kill and {reopened:?} after"
                )
            },
        );
        Ok(())
    })
}
