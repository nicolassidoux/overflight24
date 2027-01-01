//! A logarithm, an exponential and an arctangent right to some seven digits, for the sound on the ground, which computes
//! them billions of times. Without a branch or a table, they let the compiler compute several cells at once; made of the
//! elementary operations only, they give the same bits on every computer.

use std::f32::consts::{FRAC_1_SQRT_2, FRAC_PI_2, LN_2, LOG10_2, LOG10_E, PI};

/// Where the exponent of a number begins in its bits.
const EXPONENT: u32 = 23;
/// 1.5 × 2^23: a whole number of any sign is in the last bits of its sum with it, which rounds.
const ROUNDING: f32 = 12_582_912.0;
/// ln 2 in two parts, the first of few digits: its product with a small whole number is exact.
const LN_2_FIRST: f32 = 0.693_359_4;
const LN_2_REST: f32 = -2.121_944_4e-4;

/// Of a number above 0, neither subnormal nor infinite.
#[inline(always)]
pub fn log10(x: f32) -> f32 {
    // x = m × 2^e, with m between √½ and √2.
    let bits = x.to_bits();
    let from_root = bits.wrapping_sub(FRAC_1_SQRT_2.to_bits());
    let e = from_root.cast_signed() >> EXPONENT;
    let m = f32::from_bits(bits.wrapping_sub((e << EXPONENT).cast_unsigned()));
    // ln m = 2 artanh s
    let s = (m - 1.0) / (m + 1.0);
    let z = s * s;
    let series = 1.0 + z * (1.0 / 3.0 + z * (1.0 / 5.0 + z * (1.0 / 7.0)));
    e as f32 * LOG10_2 + 2.0 * s * series * LOG10_E
}

/// Below -87 and above 87, the same as there.
#[inline(always)]
pub fn exp(x: f32) -> f32 {
    let x = if x > -87.0 { x } else { -87.0 };
    let x = if x < 87.0 { x } else { 87.0 };
    // x = k ln 2 + r, with k whole and r within ln 2 / 2.
    let k = x * (1.0 / LN_2) + ROUNDING;
    let whole = k - ROUNDING;
    let r = x - whole * LN_2_FIRST - whole * LN_2_REST;
    let series = 1.0 / 24.0 + r * (1.0 / 120.0 + r * (1.0 / 720.0));
    let power = 1.0 + r * (1.0 + r * (1.0 / 2.0 + r * (1.0 / 6.0 + r * series)));
    f32::from_bits(power.to_bits().wrapping_add(k.to_bits() << EXPONENT))
}

/// The polynomial of t² that gives atan(t) / t for t from 0 to 1, fitted at the nodes of Chebyshev; its first term is exact,
/// which keeps the small angles right.
const ARCTANGENT: [f32; 8] = [
    1.0,
    -0.333_332_67,
    0.199_934_68,
    -0.141_764_3,
    0.103_942_62,
    -0.066_890_81,
    0.029_852_263,
    -0.006_343_974,
];

/// The angle of a point seen from the origin, in radians; 0 for the origin.
#[inline(always)]
pub fn atan2(y: f32, x: f32) -> f32 {
    let (rise, run) = (y.abs(), x.abs());
    let is_steep = rise > run;
    let least = if is_steep { run } else { rise };
    let most = if is_steep { rise } else { run };
    let t = if most > 0.0 { least / most } else { 0.0 };
    let z = t * t;
    let angle = t * ARCTANGENT.iter().rev().fold(0.0, |sum, c| sum * z + c);
    let angle = if is_steep { FRAC_PI_2 - angle } else { angle };
    let angle = if x < 0.0 { PI - angle } else { angle };
    if y < 0.0 { -angle } else { angle }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::f64::consts::PI;

    /// Numbers from one to another, evenly spaced.
    fn between(from: f64, to: f64) -> impl Iterator<Item = f64> {
        (0..=100_000).map(move |i| from + (to - from) * f64::from(i) / 100_000.0)
    }

    #[test]
    fn the_logarithm_is_near_the_exact_one() {
        for x in between(-30.0, 30.0)
            .map(libm::exp10)
            .chain(between(0.4, 2.5))
        {
            let exact = libm::log10(f64::from(x as f32));
            let wrong = (f64::from(log10(x as f32)) - exact).abs();
            assert!(wrong < 2e-7 * exact.abs().max(1.0), "{x}");
        }
        assert_eq!(log10(1.0), 0.0);
    }

    #[test]
    fn the_exponential_is_near_the_exact_one() {
        for x in between(-87.0, 87.0).chain(between(-1.0, 1.0)) {
            let x = x as f32;
            let exact = libm::exp(f64::from(x));
            assert!((f64::from(exp(x)) / exact - 1.0).abs() < 1e-6, "{x}");
        }
        assert_eq!(exp(0.0), 1.0);
        assert_eq!((exp(-1e9), exp(1e9)), (exp(-87.0), exp(87.0)));
    }

    #[test]
    fn the_angle_is_near_the_exact_one_all_around() {
        for angle in between(-PI, PI) {
            let (y, x) = (3.0 * libm::sin(angle), 3.0 * libm::cos(angle));
            let found = f64::from(atan2(y as f32, x as f32));
            assert!((found - libm::atan2(y, x)).abs() < 1e-6, "{angle}");
        }
        assert_eq!((atan2(0.0, 0.0), atan2(0.0, 2.0)), (0.0, 0.0));
    }

    #[test]
    fn an_angle_is_upright_above_and_below_the_origin() {
        let upright = std::f32::consts::FRAC_PI_2;
        assert_eq!((atan2(2.0, 0.0), atan2(-2.0, 0.0)), (upright, -upright));
    }
}
