use crate::math::{compile_time, linalg};

/// CIE xy -> XYZ. CIE 15:2004 Colorimetry.
/// See https://cie.co.at/publications/colorimetry-3rd-edition.
#[inline(always)]
pub const fn xy_to_xyz(x: f64, y: f64) -> [f64; 3] {
    [x / y, 1.0, (1.0 - x - y) / y]
}

/// Normalized primary matrix (linear RGB -> XYZ). SMPTE RP 177-1993.
/// See https://doi.org/10.5594/SMPTE.RP177.1993.
#[inline(always)]
pub const fn rgb_to_xyz(
    red: (f64, f64),
    green: (f64, f64),
    blue: (f64, f64),
    white: (f64, f64),
) -> linalg::Mat3 {
    let r = xy_to_xyz(red.0, red.1);
    let g = xy_to_xyz(green.0, green.1);
    let b = xy_to_xyz(blue.0, blue.1);
    // Columns are the primaries' XYZ coordinates.
    let primaries = [[r[0], g[0], b[0]], [r[1], g[1], b[1]], [r[2], g[2], b[2]]];
    let scale = linalg::mul3_vec(linalg::inverse3(primaries), xy_to_xyz(white.0, white.1));
    let mut m = primaries;
    let mut i = 0;
    while i < 3 {
        let mut j = 0;
        while j < 3 {
            m[i][j] *= scale[j];
            j += 1;
        }
        i += 1;
    }
    m
}

/// CIE 1960 UCS (u, v). CIE 15:2004 Colorimetry.
/// See https://cie.co.at/publications/colorimetry-3rd-edition.
#[inline(always)]
const fn xy_to_uv(x: f64, y: f64) -> (f64, f64) {
    let den = -2.0 * x + 12.0 * y + 3.0;
    (4.0 * x / den, 6.0 * y / den)
}

#[inline(always)]
const fn uv_to_xy(u: f64, v: f64) -> (f64, f64) {
    let den = 2.0 * u - 8.0 * v + 4.0;
    (3.0 * u / den, 2.0 * v / den)
}

// Krystek (1985) Planckian locus approximation, valid 1000 K < T < 15000 K.
// See https://doi.org/10.1002/col.5080100109.
pub const PLANCKIAN_MIN_CCT: f64 = 1000.0;
pub const PLANCKIAN_MAX_CCT: f64 = 15_000.0;

/// Bradford chromatic adaptation. Lam (1985); ICC.1 Annex E.
/// See https://www.color.org/ICC1-V41.pdf.
#[inline(always)]
pub fn adaption_under_bradford(source: [f64; 3], target: [f64; 3]) -> linalg::Mat3 {
    const BRADFORD: linalg::Mat3 = [
        [0.8951, 0.2664, -0.1614],
        [-0.7502, 1.7135, 0.0367],
        [0.0389, -0.0685, 1.0296],
    ];
    const BRADFORD_INV: linalg::Mat3 = linalg::inverse3(BRADFORD);

    let source_cone = linalg::mul3_vec(BRADFORD, source);
    let target_cone = linalg::mul3_vec(BRADFORD, target);
    let scale = [
        [target_cone[0] / source_cone[0], 0.0, 0.0],
        [0.0, target_cone[1] / source_cone[1], 0.0],
        [0.0, 0.0, target_cone[2] / source_cone[2]],
    ];
    linalg::mul3(BRADFORD_INV, linalg::mul3(scale, BRADFORD))
}

/// Krystek (1985) Planckian locus coefficients.
/// See https://doi.org/10.1002/col.5080100109.
#[inline(always)]
const fn planckian_uv(cct: f64) -> (f64, f64) {
    const PLANCKIAN_U_NUM: [f64; 3] = [0.860117757, 1.54118254e-4, 1.28641212e-7];
    const PLANCKIAN_U_DEN: [f64; 3] = [1.0, 8.42420235e-4, 7.08145163e-7];
    const PLANCKIAN_V_NUM: [f64; 3] = [0.317398726, 4.22806245e-5, 4.20481691e-8];
    const PLANCKIAN_V_DEN: [f64; 3] = [1.0, -2.89741816e-5, 1.61456053e-7];
    (
        compile_time::poly2(PLANCKIAN_U_NUM, cct) / compile_time::poly2(PLANCKIAN_U_DEN, cct),
        compile_time::poly2(PLANCKIAN_V_NUM, cct) / compile_time::poly2(PLANCKIAN_V_DEN, cct),
    )
}

/// Unit normal of the Planckian locus, oriented towards green (+v).
#[inline(always)]
const fn green_normal(cct: f64) -> (f64, f64) {
    const STEP: f64 = 0.5;
    let (u1, v1) = planckian_uv(cct - STEP);
    let (u2, v2) = planckian_uv(cct + STEP);
    let (du, dv) = (u2 - u1, v2 - v1);
    let len = compile_time::sqrt(du * du + dv * dv);
    let (nu, nv) = (-dv / len, du / len);
    if nv < 0.0 { (-nu, -nv) } else { (nu, nv) }
}

#[inline(always)]
pub fn white_point_to_xy(cct: f64, duv: f64) -> (f64, f64) {
    let cct = cct.clamp(PLANCKIAN_MIN_CCT, PLANCKIAN_MAX_CCT);
    let (u, v) = planckian_uv(cct);
    let (nu, nv) = green_normal(cct);
    uv_to_xy(u + nu * duv, v + nv * duv)
}

/// Return (cct, duv)
#[inline(always)]
pub const fn xy_to_white_point(x: f64, y: f64) -> (f64, f64) {
    const STEP: f64 = 10.0;

    let (u0, v0) = xy_to_uv(x, y);

    // Scan whole Planckian curve to found nearest point
    let mut best_cct = PLANCKIAN_MIN_CCT;
    let mut best_dist = f64::INFINITY;
    let mut cct = PLANCKIAN_MIN_CCT;
    while cct <= PLANCKIAN_MAX_CCT {
        let (u, v) = planckian_uv(cct);
        let dist = (u - u0) * (u - u0) + (v - v0) * (v - v0);
        if dist < best_dist {
            best_dist = dist;
            best_cct = cct;
        }
        cct += STEP;
    }

    // Ternary Search to find the accurate answer
    let mut lo = best_cct - STEP;
    if lo < PLANCKIAN_MIN_CCT {
        lo = PLANCKIAN_MIN_CCT;
    }
    let mut hi = best_cct + STEP;
    if hi > PLANCKIAN_MAX_CCT {
        hi = PLANCKIAN_MAX_CCT;
    }
    while hi - lo > 1e-4 {
        let m1 = lo + (hi - lo) / 3.0;
        let m2 = hi - (hi - lo) / 3.0;
        let (u1, v1) = planckian_uv(m1);
        let (u2, v2) = planckian_uv(m2);
        let d1 = (u1 - u0) * (u1 - u0) + (v1 - v0) * (v1 - v0);
        let d2 = (u2 - u0) * (u2 - u0) + (v2 - v0) * (v2 - v0);
        if d1 < d2 {
            hi = m2;
        } else {
            lo = m1;
        }
    }
    let cct = (lo + hi) / 2.0;

    let (u, v) = planckian_uv(cct);
    let (nu, nv) = green_normal(cct);
    (cct, nu * (u0 - u) + nv * (v0 - v))
}
