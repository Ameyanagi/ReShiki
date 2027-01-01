//! Detached prediction work with process-wide admission and an outer timeout.
use reshiki::nmr::{self as engine, Nucleus, Report};
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::Semaphore;

static WORK: Semaphore = Semaphore::const_new(1);

/// Must exceed the engine's three-second `Environment::deadline()` work
/// deadline so an engine error normally arrives before this outer timeout.
pub(super) const PREDICTION_TIMEOUT: Duration = Duration::from_secs(6);

#[cfg(not(target_arch = "wasm32"))]
pub(super) async fn calculate(
    request: engine::Request,
    nucleus: Nucleus,
) -> Result<Arc<Report>, String> {
    run(&WORK, PREDICTION_TIMEOUT, move || {
        engine::predict(&request, nucleus).map(Arc::new)
    })
    .await
}

#[cfg(not(target_arch = "wasm32"))]
async fn run<T: Send + 'static>(
    work: &'static Semaphore,
    timeout: Duration,
    calculate: impl FnOnce() -> Result<T, String> + Send + 'static,
) -> Result<T, String> {
    let permit = work
        .try_acquire()
        .map_err(|_| "An NMR calculation is already running; try again shortly")?;
    let job = reshiki::task::spawn_blocking(move || {
        let _permit = permit;
        calculate()
    });
    tokio::time::timeout(timeout, job)
        .await
        .map_err(|_| "NMR prediction exceeded its time limit")?
        .map_err(|e| format!("NMR calculation failed: {e}"))?
}

#[cfg(target_arch = "wasm32")]
pub(super) async fn calculate(
    request: engine::Request,
    nucleus: Nucleus,
) -> Result<Arc<Report>, String> {
    use reshiki::browser_worker::{self, Failure};
    let _permit = WORK
        .try_acquire()
        .map_err(|_| "An NMR calculation is already running; try again shortly")?;
    crate::web::after_paint().await;
    if browser_worker::available() {
        let bytes = serde_json::to_vec(&(&request, nucleus)).map_err(|e| e.to_string())?;
        match browser_worker::exchange_send("nmr", &bytes, PREDICTION_TIMEOUT).await {
            Ok(reply) => {
                let result: Result<Report, String> = serde_json::from_slice(&reply)
                    .map_err(|e| format!("Invalid NMR response: {e}"))?;
                return result.map(Arc::new);
            }
            Err(Failure::Failed(reason)) => return Err(reason),
            Err(Failure::Cancelled) => return Err("NMR prediction canceled".into()),
            Err(Failure::Unavailable(_)) => {}
        }
    }
    engine::predict(&request, nucleus).map(Arc::new)
}

#[cfg(test)]
mod tests;
