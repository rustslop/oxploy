//! Brings a clean environment up and tears it down again: proof that the
//! harness itself works on this machine, in a few minutes.

use futures_util::future::BoxFuture;

use crate::Failure;
use crate::env::Env;

/// The runner has already brought the environment up and recorded the install
/// and admin checks. What is left to prove is that it answers.
pub fn run(env: &mut Env) -> BoxFuture<'_, Result<(), Failure>> {
    Box::pin(async move {
        env.section("Environment");
        let status = env.route("whoami.smoke.test").await;
        env.is("the proxy answers the throwaway host's published port", status != 0, || {
            format!("nothing answered on the proxy port (status {status})")
        });
        Ok(())
    })
}
