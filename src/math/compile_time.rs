//! Math helpers usable in constant expressions.

use std::f64::consts::{FRAC_PI_2, PI};

const TOLERANCE: f64 = 4.0 * f64::EPSILON;

pub const fn sqrt(x: f64) -> f64 {
    if x <= 0.0 {
        return 0.0;
    }
    let mut guess = x;
    loop {
        let next = 0.5 * (guess + x / guess);
        if (next - guess).abs() <= TOLERANCE * next {
            return next;
        }
        guess = next;
    }
}

pub const fn poly2(coefficients: [f64; 3], t: f64) -> f64 {
    coefficients[0] + coefficients[1] * t + coefficients[2] * t * t
}

pub const fn pow2i(exp: i32) -> f64 {
    let negative = exp < 0;
    let n = if negative { -exp } else { exp };
    let mut result = 1.0f64;
    let mut i = 0;
    while i < n {
        result *= 2.0;
        i += 1;
    }
    if negative { 1.0 / result } else { result }
}

pub const fn log2(x: f64) -> f64 {
    if x == 0.0 {
        return f64::NEG_INFINITY;
    }
    if x < 0.0 || x.is_nan() {
        return f64::NAN;
    }
    if x == f64::INFINITY {
        return f64::INFINITY;
    }

    // Decompose x = m * 2^e with m in [1, 2).
    let mut m = x;
    let mut e = 0i32;
    while m >= 2.0 {
        m *= 0.5;
        e += 1;
    }
    while m < 1.0 {
        m *= 2.0;
        e -= 1;
    }

    // ln(m) = 2 * (s + s^3/3 + s^5/5 + ...), s = (m-1)/(m+1).
    let s = (m - 1.0) / (m + 1.0);
    let s2 = s * s;
    let mut term = s;
    let mut sum = 0.0;
    let mut k = 0usize;
    loop {
        let contribution = term / (2 * k + 1) as f64;
        sum += contribution;
        term *= s2;
        k += 1;
        if contribution.abs() <= TOLERANCE * (1.0 + sum.abs()) {
            break;
        }
    }

    e as f64 + (2.0 * sum) / std::f64::consts::LN_2
}

const fn round_half_away(x: f64) -> f64 {
    if x >= 0.0 {
        (x + 0.5) as i64 as f64
    } else {
        (x - 0.5) as i64 as f64
    }
}

const fn sin_cos(x: f64) -> (f64, f64) {
    let k = round_half_away(x * (2.0 / PI)) as i64;
    let r = x - (k as f64) * FRAC_PI_2;
    let r2 = r * r;

    let s = r
        * (1.0
            + r2 * (-1.0 / 6.0
                + r2 * (1.0 / 120.0
                    + r2 * (-1.0 / 5040.0
                        + r2 * (1.0 / 362880.0
                            + r2 * (-1.0 / 39916800.0 + r2 * (1.0 / 6227020800.0)))))));

    let c = 1.0
        + r2 * (-1.0 / 2.0
            + r2 * (1.0 / 24.0
                + r2 * (-1.0 / 720.0
                    + r2 * (1.0 / 40320.0
                        + r2 * (-1.0 / 3628800.0
                            + r2 * (1.0 / 479001600.0 + r2 * (-1.0 / 87178291200.0)))))));

    match k.rem_euclid(4) {
        0 => (s, c),
        1 => (c, -s),
        2 => (-s, -c),
        _ => (-c, s),
    }
}

pub const fn sin(x: f64) -> f64 {
    sin_cos(x).0
}
pub const fn cos(x: f64) -> f64 {
    sin_cos(x).1
}
