//! A compile time math library.

/// `f64::sqrt` is not `const` on stable Rust, so use Newton iteration.
/// 60 iterations is far more than enough to reach `f64` precision.
const SQRT_ITERS: usize = 60;

pub const fn sqrt(x: f64) -> f64 {
    if x <= 0.0 {
        return 0.0;
    }
    let mut guess = x;
    let mut iteration = 0;
    while iteration < SQRT_ITERS {
        guess = 0.5 * (guess + x / guess);
        iteration += 1;
    }
    guess
}

pub const fn poly2(coefficients: [f64; 3], t: f64) -> f64 {
    coefficients[0] + coefficients[1] * t + coefficients[2] * t * t
}
