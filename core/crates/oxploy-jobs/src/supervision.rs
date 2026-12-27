//! Keeping background loops alive, and saying which of them keeps crashing.

use std::any::Any;
use std::collections::BTreeMap;
use std::future::Future;
use std::panic::AssertUnwindSafe;
use std::sync::{Mutex, PoisonError};
use std::time::{Duration, Instant};

use futures::FutureExt as _;
use tracing::error;

const WINDOW: Duration = Duration::from_secs(600);
const CRASHES_TO_DEGRADE: usize = 3;
const FIRST_BACKOFF: Duration = Duration::from_secs(1);
const LONGEST_BACKOFF: Duration = Duration::from_secs(60);

static CRASHES: Mutex<BTreeMap<&'static str, Vec<Instant>>> = Mutex::new(BTreeMap::new());

/// What a panic said.
pub(crate) fn panic_text(payload: &(dyn Any + Send)) -> String {
    payload
        .downcast_ref::<&str>()
        .map(|text| (*text).to_owned())
        .or_else(|| payload.downcast_ref::<String>().cloned())
        .unwrap_or_else(|| "no message".to_owned())
}

fn record_crash(name: &'static str, payload: &(dyn Any + Send)) {
    error!(task = name, panic = %panic_text(payload), "a background task crashed");
    let now = Instant::now();
    let mut crashes = CRASHES.lock().unwrap_or_else(PoisonError::into_inner);
    let times = crashes.entry(name).or_default();
    times.retain(|at| now.duration_since(*at) < WINDOW);
    times.push(now);
    drop(crashes);
}

/// The background tasks that crashed repeatedly in the last ten minutes.
#[must_use]
pub fn crash_looping() -> Vec<&'static str> {
    let now = Instant::now();
    let crashes = CRASHES.lock().unwrap_or_else(PoisonError::into_inner);
    crashes
        .iter()
        .filter(|(_, times)| {
            times.iter().filter(|at| now.duration_since(**at) < WINDOW).count()
                >= CRASHES_TO_DEGRADE
        })
        .map(|(name, _)| *name)
        .collect()
}

/// Run one pass of a periodic task, recording a panic instead of letting it
/// through.
pub async fn guarded<F: Future>(name: &'static str, pass: F) -> Option<F::Output> {
    match AssertUnwindSafe(pass).catch_unwind().await {
        Ok(output) => Some(output),
        Err(payload) => {
            record_crash(name, payload.as_ref());
            None
        }
    }
}

/// Run a background loop, and start it again with a growing pause whenever it
/// panics. Returns what the loop returns.
pub async fn restarting<T, F, Fut>(name: &'static str, mut make: F) -> T
where
    F: FnMut() -> Fut,
    Fut: Future<Output = T>,
{
    let mut backoff = FIRST_BACKOFF;
    loop {
        let started = Instant::now();
        if let Some(output) = guarded(name, make()).await {
            return output;
        }
        if started.elapsed() >= WINDOW {
            backoff = FIRST_BACKOFF;
        }
        tokio::time::sleep(backoff).await;
        backoff = (backoff * 2).min(LONGEST_BACKOFF);
    }
}

#[cfg(test)]
#[allow(clippy::panic)]
mod tests {
    use std::sync::Arc;
    use std::sync::atomic::{AtomicUsize, Ordering};

    use super::*;

    #[tokio::test(start_paused = true)]
    async fn a_crashing_loop_is_restarted_and_named() {
        let runs = Arc::new(AtomicUsize::new(0));
        let counted = Arc::clone(&runs);
        let result = restarting("test loop that crashes", move || {
            let runs = Arc::clone(&counted);
            async move {
                let run = runs.fetch_add(1, Ordering::SeqCst);
                assert!(run >= 3, "crash {run}");
                run
            }
        })
        .await;
        assert_eq!(result, 3);
        assert!(crash_looping().contains(&"test loop that crashes"));
    }

    #[tokio::test]
    async fn one_crash_does_not_degrade() {
        assert!(guarded("test pass that crashes once", async { panic!("boom") }).await.is_none());
        assert!(!crash_looping().contains(&"test pass that crashes once"));
    }
}
