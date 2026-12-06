//! PCHIP (Fritsch–Carlson) monotone cubic interpolation for tone curves.

use std::sync::Arc;

use crate::color::aces_cct;

/// A control point `[x, y]` in normalized [0, 1] × [0, 1] curve space.
pub type CurvePoint = [f32; 2];

/// Compute a Hermite tangent at every point using the Fritsch–Carlson rule.
pub fn fc_tangents(points: &[CurvePoint]) -> Vec<f32> {
    let n = points.len();
    let mut m = vec![0.0; n];
    if n < 2 {
        return m;
    }

    // secant for every neighbour points
    let mut d = Vec::with_capacity(n - 1);
    // delta x for every neighbour points
    let mut h = Vec::with_capacity(n - 1);
    for i in 0..n - 1 {
        let dx = points[i + 1][0] - points[i][0];
        h.push(dx);
        d.push(if dx != 0.0 {
            (points[i + 1][1] - points[i][1]) / dx
        } else {
            0.0
        });
    }

    for i in 0..n {
        if i == 0 {
            m[i] = d[0];
        } else if i == n - 1 {
            m[i] = d[n - 2];
        } else if d[i - 1] * d[i] <= 0.0 {
            m[i] = 0.0;
        } else {
            let w0 = 2.0 * h[i] + h[i - 1];
            let w1 = h[i] + 2.0 * h[i - 1];
            m[i] = (w0 + w1) / (w0 / d[i - 1] + w1 / d[i]);
        }
    }
    m
}

/// Evaluate the cubic Hermite spline at `x` using precomputed [`fc_tangents`].
pub fn hermite(points: &[CurvePoint], tangents: &[f32], x: f32) -> f32 {
    assert_eq!(points.len(), tangents.len());
    match points.len() {
        0 => return x,
        1 => return points[0][1],
        _ => {}
    }

    let n = points.len();
    let mut i = n - 2;
    for k in 0..n - 1 {
        if x <= points[k + 1][0] {
            i = k;
            break;
        }
    }

    let p0 = points[i];
    let p1 = points[i + 1];
    let dx = p1[0] - p0[0];
    if dx <= 0.0 {
        return p0[1];
    }

    let t = ((x - p0[0]) / dx).clamp(0.0, 1.0);
    let t2 = t * t;
    let t3 = t2 * t;
    (2.0 * t3 - 3.0 * t2 + 1.0) * p0[1]
        + (t3 - 2.0 * t2 + t) * dx * tangents[i]
        + (-2.0 * t3 + 3.0 * t2) * p1[1]
        + (t3 - t2) * dx * tangents[i + 1]
}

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
pub fn bake(points: &[CurvePoint], size: usize) -> Arc<[f32]> {
    assert!(size >= 2, "LUT size must be at least 2");
    let (min, max) = domain();
    let m = fc_tangents(points);
    let lut: Vec<f32> = (0..size)
        .map(|i| {
            let x = i as f32 / (size - 1) as f32;
            let y = hermite(points, &m, x);
            min + y * (max - min)
        })
        .collect();
    lut.into()
}
