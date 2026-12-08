//! HSV is just a transform on RGB space, discarding actual meaning of RGB.
//! So it does not belong to any color space.

use std::f64::consts::TAU;

use crate::math::compile_time;

const SECTOR: f64 = TAU / 6.0;

/// (Hue, Saturation, Value) for six vertex colors.
/// Hue is always under rad
///
/// NOTE: We rotate it by 120 degree to match the Ycbcr used in scopes.
const VERTECS: [[f64; 3]; 6] = [
    [SECTOR * 0.0, 1.0, 1.0], // blue
    [SECTOR * 1.0, 1.0, 1.0], // magenta
    [SECTOR * 2.0, 1.0, 1.0], // red
    [SECTOR * 3.0, 1.0, 1.0], // yellow
    [SECTOR * 4.0, 1.0, 1.0], // green
    [SECTOR * 5.0, 1.0, 1.0], // cyan
];

/// (R, G, B) for six vertex colors.
const COLORS: [[f64; 3]; 6] = [
    [0.0, 0.0, 1.0], // blue
    [1.0, 0.0, 1.0], // magenta
    [1.0, 0.0, 0.0], // red
    [1.0, 1.0, 0.0], // yellow
    [0.0, 1.0, 0.0], // green
    [0.0, 1.0, 1.0], // cyan
];

fn hue_to_rgb(h: f32) -> [f32; 3] {
    let h = (h as f64).rem_euclid(TAU);
    // Find the nearest vertex
    let mut i = 0;
    while i < 5 && h >= VERTECS[i + 1][0] {
        i += 1;
    }
    let start = VERTECS[i][0];
    let end = if i == 5 {
        VERTECS[0][0] + TAU
    } else {
        VERTECS[i + 1][0]
    };
    // Linear interpolation
    let t = (h - start) / (end - start);
    let a = COLORS[i];
    let b = COLORS[(i + 1) % 6];
    [
        (a[0] + (b[0] - a[0]) * t) as f32,
        (a[1] + (b[1] - a[1]) * t) as f32,
        (a[2] + (b[2] - a[2]) * t) as f32,
    ]
}

#[inline(always)]
pub(crate) fn hsv_to_rgb(h: f32, s: f32, v: f32) -> [f32; 3] {
    const WHITE: [f32; 3] = [1.0, 1.0, 1.0];

    let hue = hue_to_rgb(h);
    let s = s.clamp(0.0, 1.0);
    let v = v.clamp(0.0, 1.0);
    [
        (hue[0] * s + WHITE[0] * (1.0 - s)) * v,
        (hue[1] * s + WHITE[1] * (1.0 - s)) * v,
        (hue[2] * s + WHITE[2] * (1.0 - s)) * v,
    ]
}

/// (x, y) -> (Hue, Saturation)
#[inline(always)]
pub(crate) fn offset_to_hue_sat(offset: [f32; 2]) -> (f32, f32) {
    let [x, y] = offset;
    let sat = (x * x + y * y).sqrt().min(1.0);
    let hue = (-y).atan2(x).rem_euclid(TAU as f32);
    (hue, sat)
}

/// (angle, length) -> (x, y)
const fn to_offset(angle: f64, length: f64) -> [f64; 2] {
    [
        (compile_time::cos(angle) * length),
        (compile_time::sin(angle) * length),
    ]
}

/// (x, y) -> (dR, dG, dB)
#[inline(always)]
pub(crate) fn offset_to_delta(offset: [f32; 2]) -> [f32; 3] {
    const RED_OFFSET: [f64; 2] = to_offset(VERTECS[2][0], VERTECS[2][1]);
    const GREEN_OFFSET: [f64; 2] = to_offset(VERTECS[4][0], VERTECS[4][1]);
    const BLUE_OFFSET: [f64; 2] = to_offset(VERTECS[0][0], VERTECS[0][1]);

    let dx = offset[0] as f64;
    let dy = -offset[1] as f64; // screen-down -> math-up
    let dot_offset = |axis: [f64; 2]| dx * axis[0] + dy * axis[1];
    [
        dot_offset(RED_OFFSET) as f32,
        dot_offset(GREEN_OFFSET) as f32,
        dot_offset(BLUE_OFFSET) as f32,
    ]
}
