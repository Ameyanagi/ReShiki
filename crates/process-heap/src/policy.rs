//! Operational budgets, independent of chemistry and structural admission rules.
//! Regular requests use a memory snapshot refreshed at most once per second.
//! A small, bounded lookup probe
//! measures this executable's effective throughput; processor count is not used.
#[cfg(not(target_arch = "wasm32"))]
use std::time::Instant;
#[cfg(any(not(target_arch = "wasm32"), feature = "browser"))]
use std::{collections::BTreeMap, hint::black_box, sync::Mutex};
use std::{
    sync::{
        Arc, OnceLock,
        atomic::{AtomicBool, AtomicUsize, Ordering},
    },
    time::Duration,
};
#[cfg(all(target_arch = "wasm32", feature = "browser"))]
use web_time::Instant;

#[cfg(any(not(target_arch = "wasm32"), feature = "browser", test))]
mod platform;

pub const MIB: usize = 1024 * 1024;
pub const MIN_HEAP_BYTES: usize = 64 * MIB;
pub const MAX_HEAP_BYTES: usize = 512 * MIB;
pub const MIN_WORK_UNITS: usize = 5_000_000;
pub const MAX_WORK_UNITS: usize = 200_000_000;
const FALLBACK_MEMORY: u64 = 1024 * MIB as u64;
const REFERENCE_RATE: u64 = 5_000_000;
const MAX_POOL_BYTES: usize = 1280 * MIB;
const HEAP_SHARE_DIVISOR: u64 = 4;
const POOL_SHARE_DIVISOR: u64 = 2;
const MIN_GEOMETRY_SECONDS: u64 = 60;
const MAX_GEOMETRY_SECONDS: u64 = 120;
const ANALYSIS_TIMEOUT: Duration = Duration::from_secs(10);
const WORK_UNITS_PER_RATE: u64 = 10;

/// An optional wall-clock deadline. Plain Wasm hosts have no clock imports;
/// their callers must retain work/memory limits and any host fuel budget.
#[derive(Clone, Copy, Debug)]
pub struct Deadline {
    #[cfg(any(not(target_arch = "wasm32"), feature = "browser"))]
    at: Instant,
}

impl Deadline {
    pub fn after(duration: Duration) -> Option<Self> {
        #[cfg(any(not(target_arch = "wasm32"), feature = "browser"))]
        {
            Instant::now().checked_add(duration).map(|at| Self { at })
        }
        #[cfg(all(target_arch = "wasm32", not(feature = "browser")))]
        {
            let _ = duration;
            None
        }
    }

    pub fn is_expired(&self) -> bool {
        #[cfg(any(not(target_arch = "wasm32"), feature = "browser"))]
        {
            Instant::now() >= self.at
        }
        #[cfg(all(target_arch = "wasm32", not(feature = "browser")))]
        {
            false
        }
    }
}

/// Injectable machine observations. Missing observations use the historical
/// 256 MiB heap (`FALLBACK_MEMORY / HEAP_SHARE_DIVISOR`), 60 s geometry timeout
/// (`MIN_GEOMETRY_SECONDS` at `REFERENCE_RATE`), and 50 million work unit defaults
/// (`REFERENCE_RATE * WORK_UNITS_PER_RATE`). Observed exhausted memory denies
/// reservations; a missing or zero throughput sample uses the reference rate.
#[derive(Clone, Copy, Debug)]
pub struct Capabilities {
    pub memory_headroom_bytes: Option<u64>,
    pub lookup_operations_per_second: Option<u64>,
}
impl Capabilities {
    /// Take a fresh reading at job boundaries, without a throughput probe.
    /// Between CLI startup and model load Metal can release the previous
    /// process's buffers, and the new model's weights become resident.
    #[cfg(any(not(target_arch = "wasm32"), feature = "browser"))]
    pub fn memory_headroom() -> Option<u64> {
        platform::memory_headroom()
    }

    pub fn detect() -> Self {
        #[cfg(all(target_arch = "wasm32", not(feature = "browser")))]
        {
            // Neither std's clock nor wasm-bindgen JavaScript imports exist
            // in hosts such as Typst. Resolve the established bounded defaults.
            Self {
                memory_headroom_bytes: None,
                lookup_operations_per_second: None,
            }
        }
        #[cfg(any(not(target_arch = "wasm32"), feature = "browser"))]
        {
            static RATE: OnceLock<Option<u64>> = OnceLock::new();
            static MEMORY: OnceLock<Mutex<(Instant, Option<u64>)>> = OnceLock::new();
            let observed =
                MEMORY.get_or_init(|| Mutex::new((Instant::now(), Self::memory_headroom())));
            let memory_headroom_bytes = observed.lock().ok().and_then(|mut snapshot| {
                if snapshot.0.elapsed() >= Duration::from_secs(1) {
                    *snapshot = (Instant::now(), Self::memory_headroom());
                }
                snapshot.1
            });
            Self {
                memory_headroom_bytes,
                lookup_operations_per_second: *RATE.get_or_init(calibrate),
            }
        }
    }
    pub fn resolve(self) -> Budget {
        let memory = self.memory_headroom_bytes.unwrap_or(FALLBACK_MEMORY);
        let rate = self
            .lookup_operations_per_second
            .filter(|&n| n > 0)
            .unwrap_or(REFERENCE_RATE);
        let heap_bytes = usize::try_from(memory / HEAP_SHARE_DIVISOR)
            .unwrap_or(MAX_HEAP_BYTES)
            .clamp(MIN_HEAP_BYTES, MAX_HEAP_BYTES);
        // The probe is a throughput proxy, not a claim about a molecule's solve
        // time. Work ceilings remain mandatory; hosts with clocks also use
        // independent wall-clock deadlines.
        // The historical reference timeout is also the minimum geometry timeout.
        let seconds = REFERENCE_RATE
            .saturating_mul(MIN_GEOMETRY_SECONDS)
            .checked_div(rate)
            .unwrap_or(MIN_GEOMETRY_SECONDS)
            .clamp(MIN_GEOMETRY_SECONDS, MAX_GEOMETRY_SECONDS);
        let work_units = usize::try_from(rate.saturating_mul(WORK_UNITS_PER_RATE))
            .unwrap_or(MAX_WORK_UNITS)
            .clamp(MIN_WORK_UNITS, MAX_WORK_UNITS);
        let pool_bytes = usize::try_from(memory / POOL_SHARE_DIVISOR)
            .unwrap_or(MAX_POOL_BYTES)
            .min(MAX_POOL_BYTES);
        Budget {
            heap_bytes,
            geometry_timeout: Duration::from_secs(seconds),
            analysis_timeout: ANALYSIS_TIMEOUT,
            work_units,
            pool_bytes,
        }
    }
}

/// Resolved once and immutable throughout an operation.
#[derive(Clone, Copy, Debug)]
pub struct Budget {
    heap_bytes: usize,
    geometry_timeout: Duration,
    analysis_timeout: Duration,
    work_units: usize,
    pool_bytes: usize,
}
impl Budget {
    pub fn heap_bytes(self) -> usize {
        self.heap_bytes
    }
    pub fn geometry_timeout(self) -> Duration {
        self.geometry_timeout
    }
    pub fn analysis_timeout(self) -> Duration {
        self.analysis_timeout
    }
    pub fn work_units(self) -> usize {
        self.work_units
    }
    pub fn reservation_ceiling(self) -> usize {
        self.pool_bytes
    }
    /// Reserve calculation memory plus overhead. This is admission accounting,
    /// not an allocator or a total-process memory measurement.
    pub fn try_reserve(self, bytes: usize) -> Option<Reservation> {
        static POOL: OnceLock<Arc<Pool>> = OnceLock::new();
        POOL.get_or_init(|| Arc::new(Pool::default()))
            .reserve(bytes, self.pool_bytes)
    }
}

#[derive(Default)]
struct Pool {
    used: AtomicUsize,
}
impl Pool {
    fn reserve(self: &Arc<Self>, bytes: usize, ceiling: usize) -> Option<Reservation> {
        if bytes == 0 || bytes > ceiling {
            return None;
        }
        if self
            .used
            .try_update(Ordering::AcqRel, Ordering::Acquire, |used| {
                used.checked_add(bytes).filter(|&n| n <= ceiling)
            })
            .is_err()
        {
            return None;
        }
        Some(Reservation {
            pool: Arc::clone(self),
            bytes,
        })
    }
}
pub struct Reservation {
    pool: Arc<Pool>,
    bytes: usize,
}
impl Drop for Reservation {
    fn drop(&mut self) {
        self.pool.used.fetch_sub(self.bytes, Ordering::AcqRel);
    }
}

#[derive(Clone, Debug, Default)]
pub struct Cancellation(Arc<AtomicBool>);
impl Cancellation {
    pub fn cancel(&self) {
        self.0.store(true, Ordering::Release);
    }
    pub fn is_cancelled(&self) -> bool {
        self.0.load(Ordering::Acquire)
    }
}

#[cfg(any(not(target_arch = "wasm32"), feature = "browser"))]
fn calibrate() -> Option<u64> {
    let table: BTreeMap<_, _> = (0u64..256).map(|n| (n * 17, n.rotate_left(7))).collect();
    let start = Instant::now();
    let mut operations = 0u64;
    let mut value = 0u64;
    for _ in 0..2048 {
        for n in 0u64..256 {
            value ^= table.get(&black_box(n * 17)).copied().unwrap_or(0);
        }
        operations += 256;
        black_box(value);
        if start.elapsed() >= Duration::from_millis(10) {
            break;
        }
    }
    let nanos = start.elapsed().as_nanos();
    if !(1_000_000..=100_000_000).contains(&nanos) {
        return None;
    }
    u64::try_from(u128::from(operations) * 1_000_000_000 / nanos).ok()
}

#[cfg(test)]
mod tests;
