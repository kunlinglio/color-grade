use lcms2::{CIExyY, CIExyYTRIPLE, Profile, ToneCurve};

use crate::math::linalg;

use super::cie;

// Display P3 (DCI-P3 primaries + D65 white). ICC Display P3 v1.0.
// See https://registry.color.org/rgb-registry/displayp3.
const P3_RED_XY: (f64, f64) = (0.680, 0.320);
const P3_GREEN_XY: (f64, f64) = (0.265, 0.690);
const P3_BLUE_XY: (f64, f64) = (0.150, 0.060);
const D65_WHITE_XY: (f64, f64) = (0.3127, 0.3290);

// Display P3 transfer function (sRGB). IEC 61966-2-1.
// See https://registry.color.org/rgb-registry/displayp3.
const P3_TRANSFER_EXPONENT: f64 = 2.4;
const P3_TRANSFER_SCALE: f64 = 1.055;
const P3_TRANSFER_OFFSET: f64 = 0.055;
const P3_TRANSFER_LINEAR_SLOPE: f64 = 12.92;
const P3_TRANSFER_ENCODED_BREAK: f64 = 0.04045;

const P3_TO_XYZ: linalg::Mat3 = cie::rgb_to_xyz(P3_RED_XY, P3_GREEN_XY, P3_BLUE_XY, D65_WHITE_XY);

const LUMA: [f32; 3] = [
    P3_TO_XYZ[1][0] as f32,
    P3_TO_XYZ[1][1] as f32,
    P3_TO_XYZ[1][2] as f32,
];

#[inline(always)]
pub(crate) fn luma(r: f32, g: f32, b: f32) -> f32 {
    LUMA[0] * r + LUMA[1] * g + LUMA[2] * b
}

/// Non-constant luminance YCbCr. ITU-R BT.709.
/// See https://www.itu.int/rec/R-REC-BT.709.
const CB_SCALE: f32 = 2.0 * (1.0 - LUMA[2]);
const CR_SCALE: f32 = 2.0 * (1.0 - LUMA[0]);

#[inline(always)]
pub(crate) fn to_cb_cr(r: f32, g: f32, b: f32) -> (f32, f32) {
    let y = luma(r, g, b);
    let cb = (b - y) / CB_SCALE;
    let cr = (r - y) / CR_SCALE;
    (cb, cr)
}

#[inline(always)]
pub(crate) fn from_cb_cr(y: f32, cb: f32, cr: f32) -> (f32, f32, f32) {
    let r = y + cr * CR_SCALE;
    let b = y + cb * CB_SCALE;
    let g = (y - LUMA[0] * r - LUMA[2] * b) / LUMA[1];
    (r, g, b)
}

pub(crate) fn icc_profile() -> anyhow::Result<Vec<u8>> {
    let xy = |(x, y)| CIExyY { x, y, Y: 1.0 };
    let primaries = CIExyYTRIPLE {
        Red: xy(P3_RED_XY),
        Green: xy(P3_GREEN_XY),
        Blue: xy(P3_BLUE_XY),
    };
    let trc = ToneCurve::new_parametric(
        4,
        &[
            P3_TRANSFER_EXPONENT,
            P3_TRANSFER_SCALE.recip(),
            P3_TRANSFER_OFFSET / P3_TRANSFER_SCALE,
            P3_TRANSFER_LINEAR_SLOPE.recip(),
            P3_TRANSFER_ENCODED_BREAK,
        ],
    )?;
    Ok(Profile::new_rgb(&xy(D65_WHITE_XY), &primaries, &[&trc, &trc, &trc])?.icc()?)
}
