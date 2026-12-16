//! Repeatable rendering: replacements for the two libstdc++ functions through which libprojectM
//! reads time and randomness.
//!
//! libprojectM 4.2 takes the animation time from `projectm_set_frame_time`, but still reads
//! `std::chrono::system_clock::now()` (animation start, noise-texture seeds) and
//! `std::random_device` (per-preset random values). These definitions are exported from the
//! executable (see build.rs), so the dynamic linker binds libprojectM's calls to them instead of
//! libstdc++'s. Only the renderer does this; the live player keeps the real clock.
//!
//! `rand()` from the C library needs nothing: libprojectM never seeds it, so it's already
//! repeatable within a fresh process.

use std::ffi::c_void;
use std::sync::atomic::{AtomicI64, AtomicU64, Ordering};

/// Virtual wall clock in nanoseconds since the epoch. Starts at a fixed point.
static VIRTUAL_NANOS: AtomicI64 = AtomicI64::new(START_NANOS);
const START_NANOS: i64 = 1_000_000_000_000; // 1000 s after the epoch, like the C++ prototype

/// State of the deterministic stand-in for `std::random_device`.
static RNG_STATE: AtomicU64 = AtomicU64::new(0x50_52_4f_4a_45_43_54_58); // fixed seed (spells "PROJECTX", the project's first name); kept so clips stay reproducible

/// Moves the virtual clock forward.
pub fn advance(seconds: f64) {
    VIRTUAL_NANOS.fetch_add((seconds * 1e9).round() as i64, Ordering::Relaxed);
}

/// `std::chrono::_V2::system_clock::now()`: returns a `time_point` (one i64 of nanoseconds,
/// returned in a register like a plain integer).
#[unsafe(no_mangle)]
pub extern "C" fn _ZNSt6chrono3_V212system_clock3nowEv() -> i64 {
    VIRTUAL_NANOS.load(Ordering::Relaxed)
}

/// `std::random_device::_M_getval()`: what `random_device::operator()` returns.
/// SplitMix64 over a fixed starting state, so the sequence is the same on every run.
#[unsafe(no_mangle)]
pub extern "C" fn _ZNSt13random_device9_M_getvalEv(_this: *mut c_void) -> u32 {
    let mut z = RNG_STATE.fetch_add(0x9E37_79B9_7F4A_7C15, Ordering::Relaxed).wrapping_add(0x9E37_79B9_7F4A_7C15);
    z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    (z ^ (z >> 31)) as u32
}
