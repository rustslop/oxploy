//! Waiting for whoever started the runner to stop it.

/// Resolve at the next Ctrl-C or SIGTERM, and say which it was.
pub async fn signal() -> &'static str {
    #[cfg(unix)]
    {
        let terminate = async {
            match tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate()) {
                Ok(mut signal) => {
                    signal.recv().await;
                }
                Err(_) => std::future::pending::<()>().await,
            }
        };
        // Both arms are cancel safe: a signal that arrives while nothing waits for it stays queued.
        tokio::select! {
            _ = tokio::signal::ctrl_c() => "by an interrupt",
            () = terminate => "by a termination signal",
        }
    }
    #[cfg(not(unix))]
    {
        let _ = tokio::signal::ctrl_c().await;
        "by an interrupt"
    }
}
