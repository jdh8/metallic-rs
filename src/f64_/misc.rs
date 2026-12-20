use super::double::{DoubleDouble, fast_ldexp, fast_sum, round_general64};
use crate::Sign;
use core::num::FpCategory;

/// Rounds half-way cases away from zero
#[must_use]
#[inline]
pub fn round(x: f64) -> f64 {
    let r = x.abs();
    let i = r.trunc();

    (i + f64::from(r - i >= 0.5)).copysign(x)
}

/// The cube root
#[must_use]
#[inline]
pub fn cbrt(x: f64) -> f64 {
    let (_, Magnitude::Normalized(magnitude)) = normalize(x) else {
        return x; // 0, ±inf, nan (sign and NaN payload preserved)
    };

    // Reduce `|x| = z·2ᵉ` with `z ∈ [1, 2)`, then split `e = 3·et + it` (floor
    // division, `it ∈ {0,1,2}`) so `cbrt(x) = cbrt(z·2^it)·2^et` with `z·2^it ∈
    // [1, 8)`.  Working on the *mantissa* keeps every intermediate `O(1)` — no
    // overflow of `y³` for huge `x`, no precision loss for tiny `x`, and (unlike the
    // old full-magnitude inverse-seed path) no magnitude-scaling branch to mispredict
    // on the full-range benchmark.  `normalize` folds subnormals into a virtual
    // exponent, so this one reduction covers the whole domain.
    let (it, et) = cbrt_exponents(magnitude);
    let z = f64::from_bits((magnitude as u64 & MANTISSA_MASK) | 0x3ff0_0000_0000_0000);
    let zz = f64::from_bits(z.to_bits() + ((it as u64) << EXP_SHIFT)); // z·2^it ∈ [1, 8)

    // Forward seed: a degree-3 minimax of `z^(1/3)` on `[1, 2)` then a cubic Newton
    // step.  The reciprocal `1/z` is issued here
    // so its latency overlaps the polynomial — the instruction-level parallelism the
    // purely serial division-free inverse-seed chain could not expose.
    let r = 1.0 / z;
    let y = crate::fast_mul_add(
        z * z,
        crate::fast_mul_add(z, CBRT_C[3], CBRT_C[2]),
        crate::fast_mul_add(z, CBRT_C[1], CBRT_C[0]),
    );
    // Not FMA sites: `y·y`, `y·r`, and `h·y` overlap in the OoO window, and the
    // certified error budget assumes these exact roundings — fusing would
    // serialize the chain and re-open the certification for no measured gain.
    #[allow(clippy::suboptimal_flops)]
    let h = (y * y) * (y * r) - 1.0;
    #[allow(clippy::suboptimal_flops)]
    let y = y - (h * y) * crate::fast_mul_add(-CBRT_U1, h, CBRT_U0);
    let y = y * CBRT_ESCALE[it]; // y ≈ (z·2^it)^(1/3) = zz^(1/3) ∈ [1, 2)

    // One linear Newton step against the exact cube `y³` (≈106-bit via two FMAs),
    // division-free using `rr ≈ 1/zz`: the fast leg's double-double result `y1 + low`.
    let y2 = y * y;
    let y2l = crate::fma(y, y, -y2);
    let y3 = y2 * y;
    let y3l = fast_mul_add(y, y2l, crate::fma(y, y2, -y3)); // y³ + y3l ≈ y³ to ≈106 bits
    let rr = r * CBRT_RSC[it]; // (1/z)·2⁻ⁱᵗ = 1/zz
    let h = ((y3 - zz) + y3l) * rr;
    let dy = h * (y * CBRT_U0);
    let y1 = y - dy;
    let low = (y - y1) - dy; // residual: zz^(1/3) ≈ y1 + low

    // Ziv gate (round-to-nearest): one linear Newton from the ≈2⁻⁴⁰ seed lands the
    // leg at ≈2⁻⁷⁷, so `2⁻⁷³` bounds it with margin while the straddle rate stays
    // ≈2⁻²⁰; on a straddle the accurate leg rounds correctly.  The `2^et` scale is
    // exact, so gating the unscaled pair is equivalent.
    let err = CBRT_ZIV_EPS * y1; // y1 ∈ [1, 2) > 0
    let lo = y1 + (low - err);
    let hi = y1 + (low + err);
    if lo == hi {
        return fast_ldexp(lo, et).copysign(x);
    }

    // Accurate leg: one double-double cube-root Newton `(2·y1 + zz/y1²)/3` from the
    // ≈1-ulp `y1`, then the subnormal-safe general rounder scales by `2^et` (the
    // result is always normal, so `et ≥ −1022`).  `cbrt(x) = cbrt(|x|)·sign(x)`.
    let quotient = DoubleDouble::from_quotient(zz, y1) / y1; // zz / y1²
    let sum = fast_sum(2.0 * y1, quotient.high);
    let sum = DoubleDouble {
        high: sum.high,
        low: quotient.low + sum.low,
    } / 3.0;
    round_general64(sum, et).copysign(x)
}

/// Split the normalized exponent `e = 3·et + it`, with `it ∈ {0,1,2}`.
/// Bias by 1074 (a multiple of three) so even the smallest subnormal has a
/// nonnegative exponent. The biased exponent lies in `0..=2097`, so unsigned
/// division needs no signed quotient/remainder corrections; subtracting 358
/// from the quotient removes the bias exactly.
#[inline]
fn cbrt_exponents(magnitude: i64) -> (usize, i64) {
    let e = ((magnitude >> EXP_SHIFT) + 51) as u32;
    ((e % 3) as usize, i64::from(e / 3) - 358)
}

/// Ziv gate for `cbrt`'s fast leg, a *relative* bound on the result.  The forward
/// seed (degree-3 minimax + cubic Newton, ≈2⁻⁴⁰) plus one linear Newton against the
/// exact cube lands the leg at ≈2⁻⁷⁷; `2⁻⁷³` bounds it with a ≈16× margin (certified
/// by `ziv_soundness::cbrt_fast_leg_is_sound`).  On a straddle the accurate
/// double-double leg (≈2⁻¹⁰⁴) rounds correctly.
const CBRT_ZIV_EPS: f64 = crate::exp2i(-73);

/// Low 52 mantissa bits of an `f64`.
const MANTISSA_MASK: u64 = (1 << EXP_SHIFT) - 1;

/// Degree-3 minimax of `z^(1/3)` on `[1, 2]`, max error <9.2e-5.  Generated
/// with `ratapprox --function="x^(1/3)" --dom="[1,2]" --type=[3,0]
/// --numF=[D]`.
const CBRT_C: [f64; 4] = [
    0.552_823_329_771_969_7,
    0.587_114_382_765_949_4,
    -0.162_969_661_087_699_84,
    0.023_104_946_291_676_684,
];
/// Cubic-Newton coefficients `1/3` and `2/9` for the seed-refinement step.
const CBRT_U0: f64 = 1.0 / 3.0;
const CBRT_U1: f64 = 2.0 / 9.0;
/// `2^(it/3)` for `it ∈ {0,1,2}`: folds the `e mod 3` remainder into the mantissa root.
const CBRT_ESCALE: [f64; 3] = [1.0, 1.259_921_049_894_873_2, 1.587_401_051_968_199_6];
/// `2^(−it)` to turn `1/z` into `1/zz` for the linear Newton residual.
const CBRT_RSC: [f64; 3] = [1.0, 0.5, 0.25];

/// Hypotenuse of a right-angled triangle with sides `x` and `y`
///
/// Computes `√(x² + y²)` correctly rounded.  The larger leg is scaled into
/// `[1, 2)` (exact, scale-invariant) so neither square over- nor underflows;
/// `big² + small²` is then accumulated as a double-double, its square root is
/// refined by one Newton step to ≈2⁻¹⁰⁵, and the subnormal-safe rounder finishes.
#[must_use]
#[inline]
pub fn hypot(x: f64, y: f64) -> f64 {
    let ax = x.abs();
    let ay = y.abs();

    // ±∞ in either argument ⇒ +∞, even when the other is NaN (IEEE 754 hypot).
    if ax == f64::INFINITY || ay == f64::INFINITY {
        return f64::INFINITY;
    }
    // Any remaining non-finite is NaN; `ax + ay` propagates it.
    if ax.is_nan() || ay.is_nan() {
        return ax + ay;
    }

    let big = ax.max(ay);
    let small = ax.min(ay);

    // `small == 0` (and possibly `big == 0`) ⇒ the result is exactly `big`.
    if small == 0.0 {
        return big;
    }

    // Negligible smaller leg: when `small < big·2⁻²⁷` the correction
    // `small²/(2·big) < ½ ulp(big)`, so `√(big² + small²)` rounds to `big`.  This
    // skips the square root for the common case of disparate magnitudes.
    const SMALL_RATIO: f64 = 7.450_580_596_923_828e-9; // 2⁻²⁷
    if small < big * SMALL_RATIO {
        return big;
    }

    // Overflow guard.  When `big` sits in the top binade the result can exceed
    // `f64::MAX`; rounding it through the bit-level reconstruction below would
    // lose the `MAX`-vs-`∞` distinction.  Scale both legs down by 4 (exact),
    // recurse once (the scaled `big ≤ MAX/8` cannot re-enter here), and scale the
    // result back up with `ldexp`, which saturates to `+∞` correctly and, being an
    // exact power of two, preserves correct rounding.
    if big > f64::MAX * 0.5 {
        return ldexp(hypot(big * 0.25, small * 0.25), 2);
    }

    // Scale so the larger leg lands in [1, 2): the result is then
    // `√(big_s² + small_s²) · 2ᵉ` where `e` is the unbiased exponent of `big`.
    // When `big` is normal (the overwhelmingly common case) the scale is just an
    // exponent rewrite; only a subnormal `big` (both legs subnormal) needs the
    // `frexp`/`ldexp` normalization.  `small_s` always goes through `ldexp`, which
    // stays correct when `small ≪ big` underflows it toward zero (whereupon the
    // double-double simply returns `big`).
    let bits = big.to_bits();
    let (big_s, small_s, e) = if bits >= f64::MIN_POSITIVE.to_bits() {
        let e = (bits >> EXP_SHIFT) as i32 - (f64::MAX_EXP - 1);
        let big_s = f64::from_bits(bits & (f64::MIN_POSITIVE.to_bits() - 1) | (0x3ff << EXP_SHIFT));
        (big_s, ldexp(small, -e), e)
    } else {
        let (_, n) = frexp(big);
        (ldexp(big, 1 - n), ldexp(small, 1 - n), n - 1)
    };

    // `big_s² + small_s²` in double-double, each square exact via the FMA in
    // `from_product`.  Because `big_s ≥ small_s`, the high words are ordered
    // (`x2.high ≥ y2.high`), so the accumulated high sum `r2` needs only a
    // Fast2Sum residual `(x2.high − r2) + y2.high` (plus the two square low
    // words) — cheaper than the generic unordered `DoubleDouble + DoubleDouble`,
    // and `r2` is fed straight to the square root without a renormalizing pass.
    let x2 = DoubleDouble::from_product(big_s, big_s);
    let y2 = DoubleDouble::from_product(small_s, small_s);
    let r2 = x2.high + y2.high;
    let dr2 = ((x2.high - r2) + y2.high) + (x2.low + y2.low);

    // One Newton step `h + (r2 + dr2 − h²)/(2h)` on `h = √r2`.  The reciprocal
    // `0.5/r2` is issued before the square root — both depend only on `r2` and
    // are long-latency, so they execute concurrently rather than the divide
    // stalling on the sqrt — and the Newton scale `0.5/h` is recovered as the
    // multiply `h·ir2 = h·0.5/r2` (≈1.5 ulp, ample for the ≈2⁻¹⁰⁴ correction).
    // The residual `r2 + dr2 − h²` collapses to one fused `dr2 − fma(h,h,−r2)`,
    // since `fma(h,h,−r2) = h² − r2` is exact (CORE-MATH's `dz`/`rsqrt`).
    let ir2 = 0.5 / r2;
    let h = r2.sqrt();
    let residual = dr2 - crate::fma(h, h, -r2);
    let corrected = fast_sum(h, residual * (h * ir2));

    // `corrected ∈ [1, 2√2)`; normalize into [1, 2) for the subnormal-safe rounder,
    // folding the binade into the exponent `e`.  `big ≤ MAX/2` here, so the result
    // is finite and the rounder never sees overflow.
    let (value, exponent) = if corrected.high >= 2.0 {
        (corrected * 0.5, e + 1)
    } else {
        (corrected, e)
    };

    // Ziv gate: the double-double sqrt is good to ≈2⁻¹⁰⁴; if its `±eps` interval
    // does not straddle a rounding boundary, round it directly.  The few inputs
    // that straddle — CORE-MATH's hard-to-round corpus — are resolved exactly by
    // the integer [`hypot_hard`].  That exact resolver rounds to 53 bits assuming
    // a normal result, so restrict it to a normal `big` (where the result, being
    // ≥ `big`, is itself normal); a subnormal `big` keeps the dd round.
    let eps = value.high * HYPOT_ZIV_EPS;
    let lo = value.high + (value.low - eps);
    let hi = value.high + (value.low + eps);
    if lo != hi && bits >= f64::MIN_POSITIVE.to_bits() {
        return ldexp(hypot_hard(big_s, small_s), e);
    }
    round_general64(value, i64::from(exponent))
}

/// Relative half-width of the `hypot` Ziv gate; the double-double sqrt is good to
/// ≈2⁻¹⁰⁴, so `2⁻⁹⁹` keeps a comfortable margin while deferring only genuine
/// near-ties to the exact resolver.
const HYPOT_ZIV_EPS: f64 = 1.577_721_810_442_023_6e-30; // 2⁻⁹⁹

/// Exact integer resolution of the `hypot` inputs the double-double sqrt cannot
/// correctly round (≈2⁻¹⁰⁴ leaves them on the wrong side of a midpoint).
///
/// Port of CORE-MATH's `as_hypot_hard` (round-to-nearest only).  With both legs
/// scaled so `big_s ∈ [1, 2)`, it forms `m2 = (bm·2ᴮˢ)² + (lm·2ˡˢ)²` exactly as a
/// 128-bit integer (a sticky bit absorbs the smaller leg's shifted-out tail),
/// integer-searches the sqrt mantissa from just below the `f64` estimate, then
/// breaks the midpoint tie to even.  Returns √(big_s²+small_s²) ∈ [1, 2√2).
fn hypot_hard(big_s: f64, small_s: f64) -> f64 {
    let xi = big_s.to_bits();
    let yi = small_s.to_bits();
    let bm = (xi & (!0u64 >> 12)) | (1u64 << 52);
    let lm = (yi & (!0u64 >> 12)) | (1u64 << 52);
    let be = (xi >> EXP_SHIFT) as i64;
    let le = (yi >> EXP_SHIFT) as i64;

    const BS: i64 = 2;
    // A plain `f64` sqrt estimate to seed the integer search — not `hypot`, whose
    // extra accuracy is exactly what the integer refinement supplies.
    #[allow(clippy::imprecise_flops)]
    let ri = (big_s * big_s + small_s * small_s).sqrt().to_bits();
    let mut rm = (ri & (!0u64 >> 12)) | (1u64 << 52);
    let mut re = (ri >> EXP_SHIFT) as i64 - 0x3ff;
    // rm -= 3, borrowing across the binade so the search starts safely below √.
    for _ in 0..3 {
        if rm == 1u64 << 52 {
            rm = !0u64 >> 11;
            re -= 1;
        } else {
            rm -= 1;
        }
    }

    let bm = bm << BS;
    let mut m2 = u128::from(bm) * u128::from(bm);
    let ls = BS - (be - le);
    if ls >= 0 {
        let lm = lm << ls;
        m2 += u128::from(lm) * u128::from(lm);
    } else {
        let lm2 = u128::from(lm) * u128::from(lm);
        let shift = (-ls * 2) as u32;
        m2 += lm2 >> shift;
        if lm2 << (128 - shift) != 0 {
            m2 |= 1; // sticky bit for the shifted-out tail
        }
    }

    let k = (BS + re) as u32;
    let mut d: i128;
    loop {
        rm += 1 + u64::from(rm >= (1u64 << 53));
        let tm = rm << k;
        d = m2 as i128 - (u128::from(tm) * u128::from(tm)) as i128;
        if d <= 0 {
            break;
        }
    }
    if d != 0 {
        // `rm² > m2`: compare `m2` against the midpoint half a step below `rm`.
        let half = 1u64 << (k - u32::from(rm <= (1u64 << 53)));
        let tm = (rm << k) - half;
        let dmid = m2 as i128 - (u128::from(tm) * u128::from(tm)) as i128;
        if dmid != 0 {
            rm = (rm as i64 + (dmid >> 127) as i64) as u64; // round down if below midpoint
        } else {
            // Exact midpoint → round to even.  Above 2⁵³ the search steps by 2,
            // so the last kept bit is bit 1, not bit 0.
            rm -= rm & (1 << (1 - u64::from(rm <= (1u64 << 53))));
        }
    }
    if rm >= (1u64 << 53) {
        rm >>= 1;
        re += 1;
    }

    // big_s ∈ [1, 2) gives biased exponent 0x3ff; `rm ∈ [2⁵², 2⁵³)`, so its
    // implicit bit carries into the exponent field: result = ((0x3fe+re)<<52) + rm.
    f64::from_bits((((0x3fe + re) as u64) << EXP_SHIFT) + rm)
}

/// The reciprocal square root
///
/// Computes `1/√x` correctly rounded, mirroring CORE-MATH's `cr_rsqrt`.  The
/// seed `(1/x)·√x` issues the division and the square root together so the
/// pair costs one long-latency slot, one FMA-based Newton step lands the fast
/// leg at ≈2⁻¹⁰⁴ relative, and a bit-pattern window defers the rare
/// hard-to-round residuals to the exact integer refinement.  The result is
/// never subnormal (outputs span ≈[2⁻⁵¹², 2⁵³⁷]), so plain rounding suffices.
#[must_use]
#[inline]
pub fn rsqrt(x: f64) -> f64 {
    let ix = x.to_bits();

    let r = if ix < 1 << 52 {
        // Positive subnormal or +0: `1/x` would overflow, but `√x/x` stays finite.
        if ix == 0 {
            return f64::INFINITY; // pole at +0
        }
        x.sqrt() / x
    } else if ix >= 0x7ff << 52 {
        // +NaN, +∞, and every sign-bit-set input.
        return if ix == 1 << 63 {
            f64::NEG_INFINITY // pole at −0, sign preserved like 1/−0
        } else if x.is_nan() {
            x + x // quiet NaN, payload preserved
        } else if x == f64::INFINITY {
            0.0
        } else {
            f64::NAN // x < 0
        };
    } else if ix > 0x7fd << 52 {
        // x > 2¹⁰²²: `1/x` would spuriously underflow; fold the scaling exactly.
        (4.0 / x) * (0.25 * x.sqrt())
    } else {
        (1.0 / x) * x.sqrt()
    };

    // One Newton step with the products kept exact: `h ≈ r²x − 1` from the
    // FMA residuals, `rf + dr` is the refined double-double result, and after
    // the exact `r − rf` swap `dr` is the residual beyond `rf`'s rounding.
    let rx = r * x;
    let drx = crate::fma(r, x, -rx);
    let h = fast_mul_add(r, drx, crate::fma(r, rx, -1.0));
    let dr = (r * 0.5) * h;
    let rf = r - dr;
    let dr = dr - (r - rf);

    // Ziv gate on bit patterns (CORE-MATH's shape, re-derived window): `aidr`
    // is `|dr|` rebased to the top of `rf`'s binade, so 0x3c9… ≙ a residual of
    // exactly half an ulp — the round-to-nearest tie.  A residual within ±64
    // bit-units of that midpoint (`mid == 0`, a ≥2⁻¹⁰¹-of-the-binade window;
    // CORE-MATH's ±16 is thinner than the leg's measured ≈2⁻¹⁰¹·⁷ slip, so the
    // window is widened to restore the 2× margin certified by
    // `ziv_soundness::rsqrt_fast_leg_is_sound` — refine rate stays ≈2⁻⁴⁵), an
    // implausibly large one, or a vanishing one (an exact result rebased out
    // of range) cannot be certified and takes the exact refinement.
    let aidr = (dr.to_bits() & (u64::MAX >> 1))
        .wrapping_sub(rf.to_bits() & (0x7ff << 52))
        .wrapping_add(0x3fe << 52);
    let mid = aidr.wrapping_sub(0x3c90_0000_0000_0000 - 64) >> 7;
    if mid == 0 || !(0x39b << 52..=(0x3ca << 52) - 0x80).contains(&aidr) {
        return rsqrt_refine(rf, x);
    }
    rf
}

/// Exact integer refinement of the [`rsqrt`] inputs whose fast-leg residual
/// sits too close to a rounding boundary.
///
/// Port of CORE-MATH's `as_rsqrt_refine`, round-to-nearest arm only.  With the
/// input's exponent parity folded into a shift, `r = 1/√x` rounds correctly
/// iff `(rm ∓ n)²·am` brackets `2¹²⁷`; the walk is carried in wrapping 128-bit
/// fixed point, and a final midpoint test `(rm + ½)²·am < 2¹²⁷` settles the
/// nearest neighbour.  `rsqrt(4ᵏ)` is exact and returns immediately.
#[cold]
#[allow(clippy::cast_possible_truncation)]
fn rsqrt_refine(rf: f64, x: f64) -> f64 {
    let mut ia = x.to_bits();
    if ia < 1 << 52 {
        // Normalize a subnormal input onto a virtual biased exponent: only its
        // *parity* matters below — the magnitude already lives in `rf`.
        let nz = u64::from(ia.leading_zeros());
        ia = (ia << (nz - 11)) & (u64::MAX >> 12) | (nz - 12) << 52;
    }
    if ia << 11 == 1 << 63 {
        return rf; // x = 4ᵏ: mantissa 0, even exponent — `rf` is already exact
    }

    let mut ir = rf.to_bits();
    let e = (ia >> 52) & 1;
    let rm = (ir << 11 | 1 << 63) >> 11;
    let am = ((ia & (u64::MAX >> 12)) | 1 << 52) << (5 - e);

    // rrt = rm²·am − 2¹²⁷ in wrapping fixed point; its sign bit tells whether
    // the candidate `rf` sits below or above 1/√x.
    let rt = u128::from(rm) * u128::from(am);
    let low = u128::from(rt as u64) * u128::from(rm);
    let t1 = ((low >> 64) as u64).wrapping_add(((rt >> 64) as u64).wrapping_mul(rm));
    let mut rrt = u128::from(t1) << 64 | u128::from(low as u64);

    let s = (rrt >> 127) as u64;
    let dd = 1u64.wrapping_sub(2 * s); // ±1-ulp step toward the root
    let rts = ((rt << 1) ^ 0u128.wrapping_sub(u128::from(s))).wrapping_add(u128::from(s));
    let am2 = am << 1;
    let mut am20 = 0u64.wrapping_sub(am);
    // Walk `ir` one ulp at a time, updating rm²·am incrementally by the exact
    // difference `±2·rm·am − (2n − 1)·am`, until the residual changes sign.
    let mut prrt;
    loop {
        ir = ir.wrapping_sub(dd);
        prrt = rrt;
        am20 = am20.wrapping_add(am2);
        rrt = rrt.wrapping_sub(rts.wrapping_sub(u128::from(am20)));
        if (prrt ^ rrt) >> 127 != 0 {
            break;
        }
    }
    // Keep the bracketing value below the root and its candidate `ir`.
    let below = rrt >> 127 != 0;
    ir = ir.wrapping_add(if below { 0 } else { dd });
    let rrt = if below { rrt } else { prrt };

    // Round to nearest: bump `ir` iff the midpoint `(rm + ½)²·am` is still
    // below 2¹²⁷, i.e. `rrt + rm·am + am/4` keeps the sign bit set.
    let rm = (ir << 11 | 1 << 63) >> 11;
    let rt = u128::from(rm) * u128::from(am);
    let rrt = rrt.wrapping_add(u128::from(am >> 2)).wrapping_add(rt);
    f64::from_bits(ir.wrapping_add((rrt >> 127) as u64))
}

/// Multiply `x` by 2 raised to the power `n`
#[must_use]
#[inline]
pub const fn ldexp(x: f64, n: i32) -> f64 {
    // Scale in up to two steps per direction so the whole exponent range is
    // covered while the final multiply rounds at most once (into the subnormals).
    let mut x = x;
    let mut n = n;

    if n > 1023 {
        x *= crate::exp2i(1023);
        n -= 1023;
        if n > 1023 {
            x *= crate::exp2i(1023);
            n -= 1023;
            if n > 1023 {
                n = 1023;
            }
        }
    } else if n < -1022 {
        // 2^-969 keeps `x` normal while shedding most of a large negative `n`.
        x *= crate::exp2i(-969);
        n += 969;
        if n < -1022 {
            x *= crate::exp2i(-969);
            n += 969;
            if n < -1022 {
                n = -1022;
            }
        }
    }

    x * f64::from_bits(((0x3ff + n) as u64) << EXP_SHIFT)
}

/// Decompose into a significand and an exponent
///
/// The absolute value of the significand is in the range of [0.5, 1) for
/// nonzero finite `x` for historical reasons.  This function also explains how
/// [`f64::MAX_EXP`] and [`f64::MIN_EXP`] are defined.
#[must_use]
#[inline]
pub const fn frexp(x: f64) -> (f64, i32) {
    let (sign, Magnitude::Normalized(magnitude)) = normalize(x) else {
        return (x, 0);
    };

    let mask = f64::MIN_POSITIVE.to_bits() - 1;
    let significand = magnitude as u64 & mask | 0.5f64.to_bits();

    #[allow(clippy::cast_possible_truncation)]
    (
        f64::from_bits(u64_sign_bit(sign) | significand),
        f64::MIN_EXP - 1 + (magnitude >> EXP_SHIFT) as i32,
    )
}

/// Explicitly stored significand bits in [`prim@f64`]
///
/// This constant is usually used as a shift to access the exponent bits.
pub const EXP_SHIFT: u32 = f64::MANTISSA_DIGITS - 1;

/// Magnitude of `f64`
///
/// Nonzero subnormal numbers are normalized to have an implicit leading bit.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Magnitude {
    /// NaN, see [`FpCategory::Nan`]
    Nan,

    /// Infinity, see [`FpCategory::Infinite`]
    Infinite,

    /// Zero, see [`FpCategory::Zero`]
    ///
    /// Zero cannot be normalized.  A normalized magnitude has an implicit
    /// leading bit.
    Zero,

    /// Normalized magnitude
    ///
    /// The layout of the bits is the same as a normal positive `f64`.  For
    /// subnormal numbers, the stored exponent becomes zero or negative while
    /// the significand is normalized to have an implicit leading bit.
    Normalized(i64),
}

/// Break a `f64` into its sign and magnitude
#[inline]
pub const fn normalize(x: f64) -> (Sign, Magnitude) {
    let sign = if x.is_sign_negative() {
        Sign::Negative
    } else {
        Sign::Positive
    };
    let magnitude = x.abs().to_bits() as i64;

    match x.classify() {
        FpCategory::Nan => (sign, Magnitude::Nan),
        FpCategory::Infinite => (sign, Magnitude::Infinite),
        FpCategory::Zero => (sign, Magnitude::Zero),
        FpCategory::Normal => (sign, Magnitude::Normalized(magnitude)),
        FpCategory::Subnormal => {
            const EXPONENT_DIGITS: u32 = 64 - f64::MANTISSA_DIGITS;
            let shift = magnitude.leading_zeros() as i64 - EXPONENT_DIGITS as i64;
            let magnitude = (magnitude << shift) - (shift << EXP_SHIFT);
            (sign, Magnitude::Normalized(magnitude))
        }
    }
}

/// Sign bit of an `f64`, placed at bit 63
const fn u64_sign_bit(sign: Sign) -> u64 {
    match sign {
        Sign::Positive => 0,
        Sign::Negative => 1 << 63,
    }
}

/// Fast multiply-add
///
/// This function picks the faster way to compute `x * y + a` depending on the
/// target architecture.  The FMA instruction is used if available.  Otherwise,
/// it falls back to `x * y + a` that is faster but gives less accurate results
/// than a true FMA.
///
/// # Not an error-free transform
///
/// Because the fallback path rounds the product *before* the addition, this
/// helper is **not** fused on every target.  Do not use it where correctness
/// depends on the single rounding of a true FMA — error-free transforms,
/// residual tests, and high-precision compensation must use
/// [`fma`].  Reserve this for hot polynomial-style spots where a lost low bit
/// is absorbed by later rounding.
// Not `const`: the hardware path calls the non-const `f64::mul_add`.
#[allow(
    unreachable_code,
    clippy::missing_const_for_fn,
    clippy::disallowed_methods
)]
#[inline]
pub fn fast_mul_add(x: f64, y: f64, a: f64) -> f64 {
    #[cfg(feature = "_no_fma")]
    #[allow(clippy::suboptimal_flops)]
    return x * y + a;

    // x86/x86_64 without compile-time FMA: runtime dispatch.
    // `is_x86_feature_detected!` caches via an AtomicU8 (one-time CPUID cost),
    // so subsequent calls pay only an atomic load plus a branch the predictor
    // always gets right.
    #[cfg(any(target_arch = "x86", target_arch = "x86_64"))]
    #[cfg(not(target_feature = "fma"))]
    {
        #[target_feature(enable = "fma")]
        unsafe fn force_fma(x: f64, y: f64, a: f64) -> f64 {
            x.mul_add(y, a)
        }

        if std::is_x86_feature_detected!("fma") {
            // SAFETY: runtime check confirmed FMA is available on this CPU.
            return unsafe { force_fma(x, y, a) };
        }

        #[allow(clippy::suboptimal_flops)]
        return x * y + a;
    }

    // Either rounding of `relaxed_madd` is acceptable here, so it needs no
    // probe.
    #[cfg(all(target_arch = "wasm32", target_feature = "relaxed-simd"))]
    return crate::wasm_relaxed_madd::madd(x, y, a);

    // Every other target (compile-time FMA, aarch64 where fp-armv8 is
    // baseline, wasm32 without relaxed SIMD, …): delegate to Rust's
    // `mul_add`, which LLVM lowers correctly.
    x.mul_add(y, a)
}

/// Correctly-rounded fused multiply-add (f64)
///
/// Always computes `x * y + a` as a single fused operation.  On `x86`/`x86_64`
/// without a compile-time `+fma` target feature the FMA instruction is
/// selected at runtime.  On `wasm32` built with `+relaxed-simd`, the first
/// call checks whether the engine fuses `f64x2.relaxed_madd` and uses it if
/// so.  Where no fused instruction is available it falls back to the
/// platform's software `fma` implementation.
///
/// Use this instead of `x.mul_add(y, a)` for error-free transforms, residual
/// tests, and double-double compensation, where the single rounding of a true
/// FMA is required for correctness.  For polynomial hot paths where a lost low
/// bit is acceptable, prefer `fast_mul_add`, which avoids the software `fma`
/// fallback cost on old hardware.
// Not `const`: the hardware path calls the non-const `f64::mul_add`.
#[must_use]
#[allow(
    unreachable_code,
    clippy::missing_const_for_fn,
    clippy::disallowed_methods
)]
#[inline]
pub fn fma(x: f64, y: f64, a: f64) -> f64 {
    // x86/x86_64 without compile-time FMA: runtime dispatch to the hardware
    // FMA instruction; fall back to the software `fma` for old CPUs.
    #[cfg(any(target_arch = "x86", target_arch = "x86_64"))]
    #[cfg(not(target_feature = "fma"))]
    {
        #[target_feature(enable = "fma")]
        unsafe fn force_fma(x: f64, y: f64, a: f64) -> f64 {
            x.mul_add(y, a)
        }

        if std::is_x86_feature_detected!("fma") {
            // SAFETY: runtime check confirmed FMA is available on this CPU.
            return unsafe { force_fma(x, y, a) };
        }
    }

    #[cfg(all(target_arch = "wasm32", target_feature = "relaxed-simd"))]
    if crate::wasm_relaxed_madd::is_fused() {
        return crate::wasm_relaxed_madd::madd(x, y, a);
    }

    x.mul_add(y, a)
}

/// Const evaluation of 2<sup>`n`</sup>
#[inline]
pub const fn exp2i(n: i64) -> f64 {
    let bits = match n + 1023 {
        2047.. => return f64::INFINITY,
        s @ 1..=2046 => s << EXP_SHIFT,
        s @ -63..=0 => 1 << (EXP_SHIFT - 1) >> -s,
        _ => 0,
    };
    #[allow(clippy::cast_sign_loss)]
    f64::from_bits(bits as u64)
}

#[allow(clippy::float_cmp)]
const _: () = {
    let (mut n, mut x) = (0, 1.0);

    while n < 1100 {
        assert!(exp2i(n) == x);
        x *= 2.0;
        n += 1;
    }

    (n, x) = (0, 1.0);

    while n > -1100 {
        assert!(exp2i(n) == x);
        x *= 0.5;
        n -= 1;
    }
};

/// MPFR-certified soundness of `cbrt`'s fast-leg Ziv gate.  The gate may only
/// confirm a rounding when its half-width [`CBRT_ZIV_EPS`] truly exceeds the
/// fast leg's error; otherwise a confident `lo == hi` could certify a value on
/// the wrong side of a boundary.  Run with `--features mpfr`.
#[cfg(all(test, feature = "mpfr"))]
mod ziv_soundness {
    use super::*;
    use rug::Float;

    fn mix(i: u64) -> u64 {
        let mut z = i.wrapping_mul(0x2545_F491_4F6C_DD1D);
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }

    /// Replicates [`cbrt`]'s positive-`x` fast leg (mantissa reduction → forward
    /// seed → cubic Newton → one linear Newton), returning the gated double-double
    /// scaled by the exact `2^et`.
    fn cbrt_fast_dd(x: f64) -> DoubleDouble {
        let magnitude = x.to_bits() as i64; // x > 0 in the test range
        let (it, et) = cbrt_exponents(magnitude);
        let z = f64::from_bits((magnitude as u64 & MANTISSA_MASK) | 0x3ff0_0000_0000_0000);
        let zz = f64::from_bits(z.to_bits() + ((it as u64) << EXP_SHIFT));
        let r = 1.0 / z;
        let y = crate::fast_mul_add(
            z * z,
            crate::fast_mul_add(z, CBRT_C[3], CBRT_C[2]),
            crate::fast_mul_add(z, CBRT_C[1], CBRT_C[0]),
        );
        let h = (y * y) * (y * r) - 1.0;
        let y = y - (h * y) * crate::fast_mul_add(-CBRT_U1, h, CBRT_U0);
        let y = y * CBRT_ESCALE[it];
        let y2 = y * y;
        let y2l = crate::fma(y, y, -y2);
        let y3 = y2 * y;
        let y3l = crate::fma(y, y2, -y3) + y * y2l;
        let rr = r * CBRT_RSC[it];
        let h = ((y3 - zz) + y3l) * rr;
        let dy = h * (y * CBRT_U0);
        let y1 = y - dy;
        let low = (y - y1) - dy;
        DoubleDouble {
            high: fast_ldexp(y1, et),
            low: fast_ldexp(low, et),
        }
    }

    /// Worst `|leg(x) − cbrt(x)| / (CBRT_ZIV_EPS · |result|)` over `[0.5, 4)` —
    /// one full period of the reduction (every mantissa × exponent mod 3, the
    /// only inputs the relative error depends on).  A ratio `< 0.5` certifies the
    /// 2× soundness margin.
    #[test]
    fn cbrt_fast_leg_is_sound() {
        let (lb, hb) = (0.5f64.to_bits(), 4.0f64.to_bits());
        let mut worst = 0.0f64;
        let mut worst_x = 0.5;
        for i in 0..30_000_000u64 {
            let x = f64::from_bits(lb + mix(i) % (hb - lb));
            let e = cbrt_fast_dd(x);
            let got = Float::with_val(250, e.high) + Float::with_val(250, e.low);
            let truth = Float::with_val(250, x).cbrt();
            let abs = Float::with_val(250, &got - &truth).abs().to_f64();
            let ratio = abs / (CBRT_ZIV_EPS * e.high.abs());
            if ratio > worst {
                worst = ratio;
                worst_x = x;
            }
        }
        println!("cbrt fast leg: worst |err|/gate = {worst:.4} at x={worst_x:e}");
        assert!(
            worst < 0.5,
            "cbrt gate covers only {:.2}× the slip at x={worst_x:e}",
            1.0 / worst
        );
    }

    /// Tight side of [`rsqrt`]'s bit-pattern tie window, relative to the *top*
    /// of the result's binade: `mid == 0` spans ±64 bit-units around the 2⁻⁵⁴
    /// midpoint, and just below the midpoint the unit is 2⁻¹⁰⁷, so the window
    /// certifies only errors under 64·2⁻¹⁰⁷ = 2⁻¹⁰¹.
    const RSQRT_GATE: f64 = crate::exp2i(-101);

    /// Worst `|leg(x) − 1/√x| / (2⁻¹⁰¹·2^(exp(rf)+1))` over `[1, 4)` — one full
    /// period of the exponent parity, the only input structure the relative
    /// error depends on.  The gate may only certify a rounding when the fast
    /// leg's error is smaller than the tie window it leaves unrefined (the leg
    /// slip is dominated by the dropped quadratic Newton term ≈⅜·h²·r), so a
    /// ratio `< 0.5` certifies the 2× soundness margin.
    #[test]
    fn rsqrt_fast_leg_is_sound() {
        let (lb, hb) = (1.0f64.to_bits(), 4.0f64.to_bits());
        let mut worst = 0.0f64;
        let mut worst_x = 1.0;
        for i in 0..30_000_000u64 {
            let x = f64::from_bits(lb + mix(i) % (hb - lb));
            // Replicate the fast leg: seed, exact-product Newton, residual swap.
            let r = (1.0 / x) * x.sqrt();
            let rx = r * x;
            let drx = crate::fma(r, x, -rx);
            let h = crate::fma(r, rx, -1.0) + r * drx;
            let dr = (r * 0.5) * h;
            let rf = r - dr;
            let dr = dr - (r - rf);
            let got = Float::with_val(250, rf) - Float::with_val(250, dr);
            let truth = Float::with_val(250, x).recip_sqrt();
            let abs = Float::with_val(250, &got - &truth).abs().to_f64();
            let scale = crate::exp2i((rf.to_bits() >> EXP_SHIFT) as i64 - 1022);
            let ratio = abs / (RSQRT_GATE * scale);
            if ratio > worst {
                worst = ratio;
                worst_x = x;
            }
        }
        println!("rsqrt fast leg: worst |err|/gate = {worst:.4} at x={worst_x:e}");
        assert!(
            worst < 0.5,
            "rsqrt gate covers only {:.2}× the slip at x={worst_x:e}",
            1.0 / worst
        );
    }
}
