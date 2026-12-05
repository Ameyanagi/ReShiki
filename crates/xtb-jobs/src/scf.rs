//! SCF settings for xTB jobs.

#[cfg(not(target_arch = "wasm32"))]
use reshiki_xtb_worker::protocol::{ScfRetry, ScfSettings};
use std::ops::RangeInclusive;

pub const ACCURACY: (RangeInclusive<f64>, &str) =
    (1e-4..=1e3, "Accuracy must be a number from 0.0001 to 1000");
pub const TEMPERATURE: (RangeInclusive<f64>, &str) = (
    0.0..=1e5,
    "Electronic temperature must be from 0 to 100000 K",
);
pub const ITERATIONS: (RangeInclusive<u32>, &str) = (
    1..=10_000,
    "Max SCF iterations must be a whole number from 1 to 10000",
);

pub fn check<T: PartialOrd>(
    value: Option<T>,
    (range, error): (RangeInclusive<T>, &'static str),
) -> Result<Option<T>, &'static str> {
    if value.as_ref().is_none_or(|value| range.contains(value)) {
        Ok(value)
    } else {
        Err(error)
    }
}

/// The xTB worker uses the same SCF retry implementation for these settings
/// as it does for single-point calculations.
#[cfg(not(target_arch = "wasm32"))]
pub fn ts_settings(mut settings: ScfSettings) -> ScfSettings {
    if settings.retries.is_empty() {
        let initial_temperature = settings.electronic_temperature_k.unwrap_or_default();
        let max_iterations = settings.max_iterations.unwrap_or_default().max(1000);
        // Keep the original settings for the first attempt and use a fresh
        // SCF at each rung. Respect overrides above the automatic retry values.
        let temperatures = [1000.0_f64, 3000.0].map(|value| value.max(initial_temperature));
        settings.retries = temperatures
            .into_iter()
            .take(if temperatures[0] == temperatures[1] {
                1
            } else {
                2
            })
            .map(|temperature| ScfRetry {
                electronic_temperature_k: Some(temperature),
                max_iterations: Some(max_iterations),
            })
            .collect();
    }
    settings
}
