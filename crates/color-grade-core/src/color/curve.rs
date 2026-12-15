use std::sync::Arc;

use super::aces_cct;

use crate::math::spline;

/// The curve's x-axis spans `±MAX_STOPS` stops around middle gray.
pub const MAX_STOPS: f32 = 8.0;

/// The ACEScct range the curve's x-axis covers, as `(min, max)`.
pub fn domain() -> (f32, f32) {
    (
        aces_cct::cct_from_stops(-MAX_STOPS),
        aces_cct::cct_from_stops(MAX_STOPS),
    )
}

/// Bake the spline into a composite lookup table mapping ACEScct -> ACEScct over [`domain`]
pub fn bake(points: &[spline::CurvePoint], size: usize) -> Arc<[f32]> {
    assert!(size >= 2, "LUT size must be at least 2");
    let (min, max) = domain();
    let m = spline::fc_tangents(points);
    let lut: Vec<f32> = (0..size)
        .map(|i| {
            let x = i as f32 / (size - 1) as f32;
            let y = spline::hermite(points, &m, x);
            min + y * (max - min)
        })
        .collect();
    lut.into()
}
