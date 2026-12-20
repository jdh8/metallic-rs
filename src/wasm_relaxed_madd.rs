//! Hardware multiply-add on WebAssembly through relaxed SIMD.
//!
//! WebAssembly has no scalar FMA instruction.  Relaxed SIMD's `relaxed_madd`
//! is its only hardware multiply-add, and the engine decides whether it rounds
//! once (fused) or twice (multiply, then add) — in practice fused exactly when
//! the host CPU has an FMA unit.  The relaxed SIMD specification requires that
//! choice to be the same for every execution of the instruction on a given
//! host, so one probe per precision, cached after the first call, decides
//! whether `relaxed_madd` can stand in for a correctly rounded FMA.

use core::arch::wasm32::{
    f32x4_extract_lane, f32x4_relaxed_madd, f32x4_splat, f64x2_extract_lane, f64x2_relaxed_madd,
    f64x2_splat,
};
use core::hint::black_box;
use core::sync::atomic::{AtomicU8, Ordering};

const UNKNOWN: u8 = 0;
const FUSED: u8 = 1;
const UNFUSED: u8 = 2;

// Relaxed ordering suffices: every probe stores the same answer, so a race
// between first calls only repeats the probe.
static F64_STATE: AtomicU8 = AtomicU8::new(UNKNOWN);
static F32_STATE: AtomicU8 = AtomicU8::new(UNKNOWN);

/// `x * y + a` by `f64x2.relaxed_madd`, rounded once or twice as the engine chooses
#[inline]
pub fn madd(x: f64, y: f64, a: f64) -> f64 {
    let v = f64x2_relaxed_madd(f64x2_splat(x), f64x2_splat(y), f64x2_splat(a));
    f64x2_extract_lane::<0>(v)
}

/// `x * y + a` by `f32x4.relaxed_madd`, rounded once or twice as the engine chooses
#[inline]
pub fn maddf(x: f32, y: f32, a: f32) -> f32 {
    let v = f32x4_relaxed_madd(f32x4_splat(x), f32x4_splat(y), f32x4_splat(a));
    f32x4_extract_lane::<0>(v)
}

/// Whether [`madd`] rounds once on this engine
#[inline]
pub fn is_fused() -> bool {
    match F64_STATE.load(Ordering::Relaxed) {
        FUSED => true,
        UNFUSED => false,
        _ => probe(),
    }
}

/// Whether [`maddf`] rounds once on this engine
#[inline]
pub fn is_fusedf() -> bool {
    match F32_STATE.load(Ordering::Relaxed) {
        FUSED => true,
        UNFUSED => false,
        _ => probef(),
    }
}

// (1 + ε)² = 1 + 2ε + ε², and ε² is below half an ulp of the product, so a
// rounded product cancels against -(1 + 2ε) to exactly zero while a fused one
// leaves ε².  `black_box` keeps LLVM from folding the probe at compile time.
#[cold]
#[inline(never)]
fn probe() -> bool {
    let x = black_box(f64::from_bits(0x3FF0_0000_0000_0001));
    let a = black_box(f64::from_bits(0xBFF0_0000_0000_0002));
    let fused = madd(x, x, a) != 0.0;
    F64_STATE.store(if fused { FUSED } else { UNFUSED }, Ordering::Relaxed);
    fused
}

#[cold]
#[inline(never)]
fn probef() -> bool {
    let x = black_box(f32::from_bits(0x3F80_0001));
    let a = black_box(f32::from_bits(0xBF80_0002));
    let fused = maddf(x, x, a) != 0.0;
    F32_STATE.store(if fused { FUSED } else { UNFUSED }, Ordering::Relaxed);
    fused
}
