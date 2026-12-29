use lcms2::{
    CIExyY, CIExyYTRIPLE, Intent, Locale, MLU, Profile, ProfileClassSignature, Tag, TagSignature,
    ToneCurve,
};

use super::cie;
use crate::math::{compile_time, fast, linalg};

// ACEScct: AMPAS S-2016-001
// See https://docs.acescentral.com/encodings/acescct/.
const LOG_DENOMINATOR: f32 = 17.52;
const LOG_OFFSET_RAW: f32 = 9.72;

const LOG_SLOPE: f32 = 1.0 / LOG_DENOMINATOR;
const LOG_OFFSET: f32 = LOG_OFFSET_RAW / LOG_DENOMINATOR;

const LINEAR_BREAK: f32 = compile_time::pow2i(-7) as f32;

const TOE_SLOPE: f32 = LOG_SLOPE / (LINEAR_BREAK * std::f32::consts::LN_2);
const LOG_BREAK: f32 = LOG_SLOPE * compile_time::log2(LINEAR_BREAK as f64) as f32 + LOG_OFFSET;
const TOE_OFFSET: f32 = LOG_BREAK - TOE_SLOPE * LINEAR_BREAK;

/// 18% gray
pub(crate) const MIDDLE_GRAY: f32 = LOG_SLOPE * compile_time::log2(0.18) as f32 + LOG_OFFSET;

#[inline(always)]
pub(crate) fn to_linear(y: f32) -> f32 {
    if y <= LOG_BREAK {
        (y - TOE_OFFSET) / TOE_SLOPE
    } else {
        fast::exp2((y - LOG_OFFSET) / LOG_SLOPE)
    }
}

#[inline(always)]
pub(crate) fn from_linear(x: f32) -> f32 {
    if x <= LINEAR_BREAK {
        TOE_SLOPE * x + TOE_OFFSET
    } else {
        LOG_SLOPE * fast::log2(x) + LOG_OFFSET
    }
}

// ACES white point D60. SMPTE ST 2065-1:2021.
// See https://docs.acescentral.com/encodings/acescg/.
const ACES_WHITE_XY: (f64, f64) = (0.32168, 0.33767);

// AP1 primaries (ACEScg). ACES S-2014-004.
// See https://docs.acescentral.com/encodings/acescg/.
const AP1_RED_XY: (f64, f64) = (0.713, 0.293);
const AP1_GREEN_XY: (f64, f64) = (0.165, 0.830);
const AP1_BLUE_XY: (f64, f64) = (0.128, 0.044);

const AP1_TO_XYZ: linalg::Mat3 =
    cie::rgb_to_xyz(AP1_RED_XY, AP1_GREEN_XY, AP1_BLUE_XY, ACES_WHITE_XY);
const XYZ_TO_AP1: linalg::Mat3 = linalg::inverse3(AP1_TO_XYZ);

pub(crate) fn icc_profile() -> anyhow::Result<Vec<u8>> {
    const CURVE_INTERVALS: u16 = 4096;
    // FIXME: Preserve scene-linear values outside [0, 1] in the ACEScct ICC.
    let bounded_samples: Vec<_> = (0..=CURVE_INTERVALS)
        .map(|sample| {
            let linear = to_linear(f32::from(sample) / f32::from(CURVE_INTERVALS));
            (linear.clamp(0.0, 1.0) * f32::from(u16::MAX)).round() as u16
        })
        .collect();
    let bounded_curve = ToneCurve::new_tabulated(&bounded_samples);

    let xy = |(x, y)| CIExyY { x, y, Y: 1.0 };
    let primaries = CIExyYTRIPLE {
        Red: xy(AP1_RED_XY),
        Green: xy(AP1_GREEN_XY),
        Blue: xy(AP1_BLUE_XY),
    };

    let mut profile = Profile::new_rgb(
        &xy(ACES_WHITE_XY),
        &primaries,
        &[&bounded_curve, &bounded_curve, &bounded_curve],
    )?;
    profile.set_device_class(ProfileClassSignature::InputClass);
    profile.set_header_rendering_intent(Intent::RelativeColorimetric);
    let mut description = MLU::new(1);
    anyhow::ensure!(description.set_text_ascii("ACEScct", Locale::new("en_US")));
    anyhow::ensure!(profile.write_tag(TagSignature::ProfileDescriptionTag, Tag::MLU(&description)));
    Ok(profile.icc()?)
}

const LUMA: [f32; 3] = [
    AP1_TO_XYZ[1][0] as f32,
    AP1_TO_XYZ[1][1] as f32,
    AP1_TO_XYZ[1][2] as f32,
];

#[inline(always)]
pub(crate) fn luma(r: f32, g: f32, b: f32) -> f32 {
    LUMA[0] * r + LUMA[1] * g + LUMA[2] * b
}

/// Non-constant luminance YCbCr. ITU-R BT.709.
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

pub(crate) const fn cct_from_stops(stops: f32) -> f32 {
    MIDDLE_GRAY + stops * LOG_SLOPE
}

/// ACES white point D60 in XYZ, Y = 1.
const ACES_WHITE_XYZ: [f64; 3] = cie::xy_to_xyz(ACES_WHITE_XY.0, ACES_WHITE_XY.1);
/// (cct, duv)
pub const ACES_WHITE_POINT: (f64, f64) = cie::xy_to_white_point(ACES_WHITE_XY.0, ACES_WHITE_XY.1);

/// Compile a white balance matrix in linear AP1.
#[inline(always)]
pub(crate) fn white_balance_matrix(temperature: f32, tint: f32) -> linalg::Mat3F {
    let target_xy = cie::white_point_to_xy(temperature as f64, tint as f64);
    let target_xyz = cie::xy_to_xyz(target_xy.0, target_xy.1);
    let adaptation = cie::adaption_under_bradford(ACES_WHITE_XYZ, target_xyz);
    linalg::mat3_to_mat3f(linalg::mul3(
        XYZ_TO_AP1,
        linalg::mul3(adaptation, AP1_TO_XYZ),
    ))
}

/// Apply a white balance matrix to linear AP1 RGB.
#[inline(always)]
pub(crate) fn apply_white_balance_matrix(matrix: &linalg::Mat3F, rgb: [f32; 3]) -> [f32; 3] {
    linalg::apply_mat3f(matrix, rgb)
}
