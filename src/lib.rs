#![doc = include_str!("../README.md")]
#![cfg_attr(feature = "f128", feature(f128))]
#![warn(clippy::pedantic, clippy::nursery)]
#![warn(missing_docs)]
// FMA discipline: never call the builtin `mul_add` directly and never hand-write
// a raw `a * b + c`.  Use `crate::fma`/`crate::fmaf` for exact (error-free)
// transforms, or `crate::fast_mul_add` for hot polynomial spots.
#![deny(clippy::suboptimal_flops, clippy::disallowed_methods)]
// `!(x <= bound)` / `!(x >= bound)` are deliberate NaN-propagating domain
// guards — unlike `x > bound`, they route NaN down the reject branch.
#![allow(clippy::neg_cmp_op_on_partial_ord)]
use fast_polynomial::poly_array as poly;

#[cfg(feature = "f128")]
mod f128_;
mod f32_;
mod f64_;
#[cfg(all(target_arch = "wasm32", target_feature = "relaxed-simd"))]
mod wasm_relaxed_madd;

// Flat libm-style public API: `f64` keeps the bare C name, `f32` gets the `f`
// suffix.  Implementation modules use the same names directly.
pub use f64_::{
    acos, acosh, acospi, asin, asinh, asinpi, atan, atan2, atan2pi, atanh, atanpi, cbrt, cos, cosh,
    cospi, erf, erfc, exp, exp2, exp2m1, exp10, exp10m1, expm1, fma, frexp, hypot, ldexp, lgamma,
    log, log1p, log2, log2p1, log10, log10p1, round, rsqrt, sin, sincos, sinh, sinpi, tan, tanh,
    tanpi, tgamma,
};

/// To avoid name collisions with the module [`f64_::pow`].
pub use f64_::pow::{compound, pow};

pub use f32_::{
    acosf, acoshf, acospif, asinf, asinhf, asinpif, atan2f, atan2pif, atanf, atanhf, atanpif,
    cbrtf, compoundf, cosf, coshf, cospif, erfcf, erff, exp2f, exp2m1f, exp10f, exp10m1f, expf,
    expm1f, fmaf, frexpf, hypotf, ldexpf, lgammaf, log1pf, log2f, log2p1f, log10f, log10p1f, logf,
    powf, roundf, rsqrtf, sincosf, sinf, sinhf, sinpif, tanf, tanhf, tanpif, tgammaf,
};

#[cfg(feature = "f128")]
pub use f128_::{
    acoshq, acospiq, acosq, asinhq, asinpiq, asinq, atan2piq, atan2q, atanhq, atanpiq, atanq,
    cbrtq, compoundq, coshq, cospiq, cosq, erfcq, erfq, exp2m1q, exp2q, exp10m1q, exp10q, expm1q,
    expq, fmaq, frexpq, hypotq, ldexpq, lgammaq, log1pq, log2p1q, log2q, log10p1q, log10q, logq,
    powq, roundq, rsqrtq, sincosq, sinhq, sinpiq, sinq, sqrtq, tanhq, tanpiq, tanq, tgammaq,
};

/// MPFR bridges for testing binary128 functions.
#[cfg(all(feature = "f128", feature = "mpfr"))]
#[doc(hidden)]
pub use f128_::mpfr as f128_mpfr;

// Crate-internal `f64` primitives, reached as `crate::exp2i` / `crate::fast_mul_add`
// from both precision trees (private re-export, like `poly` above).
use f64_::{exp2i, fast_mul_add};

/// Explicit sign rather than a `bool`
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Sign {
    /// Positive
    Positive,

    /// Negative
    Negative,
}
