use crate::common;

#[test]
fn test_parser() {
    assert!(common::parse_case_file("powf.wc", common::parse_f32_pair).count() == 404_160);
}

#[test]
fn test_powf() {
    common::test_bivariate_cases(
        metallic::powf,
        core_math::powf,
        common::parse_case_file("powf.wc", common::parse_f32_pair),
    );
}

/// Every binary32 `(x, y)` whose exact `xʸ` is a rounding tie (issue #14):
/// 25-bit odd results in the normal range and odd multiples of `2⁻¹⁵⁰` in the
/// subnormal one.  No finite-precision fallback can decide these; they gate
/// the exact-case detector.  Regenerate with `python3 tools/gen_powf_ties.py`.
#[test]
fn test_powf_ties() {
    let cases: Vec<[f32; 2]> =
        common::parse_case_file("f32_powf.wc", common::parse_f32_pair).collect();
    assert_eq!(
        cases.len(),
        229_826,
        "corpus size changed; update this count"
    );
    common::test_bivariate_cases(metallic::powf, core_math::powf, cases.into_iter());
}

/// A NaN exponent slips past the fast leg's range checks and its Ziv gate, so
/// it reaches the double-double leg's unchecked float-to-integer conversion
/// unless that leg rejects it: undefined behaviour, and a trap on WebAssembly.
#[test]
fn test_powf_nan_exponent() {
    for x in [f32::MIN_POSITIVE, 0.5, 2.0, 3.0, 1e30, f32::MAX] {
        for y in [f32::NAN, -f32::NAN] {
            assert!(metallic::powf(x, y).is_nan(), "powf({x:e}, {y})");
            assert!(metallic::compoundf(x, y).is_nan(), "compoundf({x:e}, {y})");
        }
    }
}
