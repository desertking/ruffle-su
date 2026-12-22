use std::sync::atomic::{AtomicU32, AtomicU64, Ordering};

static READBACKS: AtomicU32 = AtomicU32::new(0);
static READBACK_MICROS: AtomicU64 = AtomicU64::new(0);
static CPU_DRAWS: AtomicU32 = AtomicU32::new(0);

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct PerfCounters {
    pub readbacks: u32,
    pub readback_micros: u64,
    pub cpu_draws: u32,
}

pub fn record_readback(micros: u64) {
    READBACKS.fetch_add(1, Ordering::Relaxed);
    READBACK_MICROS.fetch_add(micros, Ordering::Relaxed);
}

pub fn record_cpu_draw() {
    CPU_DRAWS.fetch_add(1, Ordering::Relaxed);
}

pub fn snapshot() -> PerfCounters {
    PerfCounters {
        readbacks: READBACKS.load(Ordering::Relaxed),
        readback_micros: READBACK_MICROS.load(Ordering::Relaxed),
        cpu_draws: CPU_DRAWS.load(Ordering::Relaxed),
    }
}
