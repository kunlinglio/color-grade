//! Fast `exp2`/`log2` for x86-64 (elsewhere we fall back to libm).
//!
//! On x86-64 the libm `exp2f`/`log2f` are slow software routines, so we inline
//! the Rust `libm` crate's implementations (a musl port) instead:
//! <https://docs.rs/libm/0.2.16/src/libm/math/exp2f.rs.html>
//! <https://docs.rs/libm/0.2.16/src/libm/math/log2f.rs.html>

// exp2f — origin: FreeBSD /usr/src/lib/msun/src/s_exp2f.c
// Copyright (c) 2005 David Schultz <das@FreeBSD.ORG>
// All rights reserved.
//
// Redistribution and use in source and binary forms, with or without
// modification, are permitted provided that the following conditions are met:
// 1. Redistributions of source code must retain the above copyright notice,
//    this list of conditions and the following disclaimer.
// 2. Redistributions in binary form must reproduce the above copyright notice,
//    this list of conditions and the following disclaimer in the documentation
//    and/or other materials provided with the distribution.
//
// THIS SOFTWARE IS PROVIDED BY THE AUTHOR AND CONTRIBUTORS ``AS IS'' AND ANY
// EXPRESS OR IMPLIED WARRANTIES, INCLUDING, BUT NOT LIMITED TO, THE IMPLIED
// WARRANTIES OF MERCHANTABILITY AND FITNESS FOR A PARTICULAR PURPOSE ARE
// DISCLAIMED. IN NO EVENT SHALL THE AUTHOR OR CONTRIBUTORS BE LIABLE FOR ANY
// DIRECT, INDIRECT, INCIDENTAL, SPECIAL, EXEMPLARY, OR CONSEQUENTIAL DAMAGES
// (INCLUDING, BUT NOT LIMITED TO, PROCUREMENT OF SUBSTITUTE GOODS OR SERVICES;
// LOSS OF USE, DATA, OR PROFITS; OR BUSINESS INTERRUPTION) HOWEVER CAUSED AND
// ON ANY THEORY OF LIABILITY, WHETHER IN CONTRACT, STRICT LIABILITY, OR TORT
// (INCLUDING NEGLIGENCE OR OTHERWISE) ARISING IN ANY WAY OUT OF THE USE OF THIS
// SOFTWARE, EVEN IF ADVISED OF THE POSSIBILITY OF SUCH DAMAGE.

#[cfg(target_arch = "x86_64")]
const TBLSIZE: usize = 16;

#[cfg(target_arch = "x86_64")]
static EXP2FT: [u64; TBLSIZE] = [
    0x3fe6a09e667f3bcd,
    0x3fe7a11473eb0187,
    0x3fe8ace5422aa0db,
    0x3fe9c49182a3f090,
    0x3feae89f995ad3ad,
    0x3fec199bdd85529c,
    0x3fed5818dcfba487,
    0x3feea4afa2a490da,
    0x3ff0000000000000,
    0x3ff0b5586cf9890f,
    0x3ff172b83c7d517b,
    0x3ff2387a6e756238,
    0x3ff306fe0a31b715,
    0x3ff3dea64c123422,
    0x3ff4bfdad5362a27,
    0x3ff5ab07dd485429,
];

#[cfg(target_arch = "x86_64")]
#[inline(always)]
fn exp2_impl(mut x: f32) -> f32 {
    let redux = f32::from_bits(0x4b400000) / TBLSIZE as f32;
    let p1 = f32::from_bits(0x3f317218);
    let p2 = f32::from_bits(0x3e75fdf0);
    let p3 = f32::from_bits(0x3d6359a4);
    let p4 = f32::from_bits(0x3c1d964e);
    let x1p127 = f32::from_bits(0x7f000000);

    let ui = x.to_bits();
    let ix = ui & 0x7fffffff;
    if ix > 0x42fc0000 {
        /* |x| > 126 */
        if ix > 0x7f800000 {
            return x; /* NaN */
        }
        if (0x43000000..0x80000000).contains(&ui) {
            x *= x1p127; /* x >= 128: overflow */
            return x;
        }
        if ui >= 0x80000000 {
            if ui >= 0xc3160000 || (ui & 0x0000ffff != 0) {
                let _ = f32::from_bits(0x80000001) / x; /* raise underflow */
            }
            if ui >= 0xc3160000 {
                return 0.0; /* x < -150: underflow */
            }
        }
    } else if ix <= 0x33000000 {
        return 1.0 + x; /* |x| <= 0x1p-25 */
    }

    /* Reduce x, computing z, i0, and k. */
    let ui = (x + redux).to_bits();
    let mut i0 = ui;
    i0 += TBLSIZE as u32 / 2;
    let k = i0 / TBLSIZE as u32;
    let ukf = f64::from_bits(((0x3ff + k) as u64) << 52);
    i0 &= TBLSIZE as u32 - 1;
    let mut uf = f32::from_bits(ui);
    uf -= redux;
    let z: f64 = (x - uf) as f64;
    /* Compute r = exp2(y) = exp2ft[i0] * p(z). */
    let r: f64 = f64::from_bits(EXP2FT[i0 as usize]);
    let t: f64 = r * z;
    let r: f64 =
        r + t * (p1 as f64 + z * p2 as f64) + t * (z * z) * (p3 as f64 + z * p4 as f64);

    /* Scale by 2**k. */
    (r * ukf) as f32
}

// log2f — origin: FreeBSD /usr/src/lib/msun/src/e_log2f.c
// Copyright (C) 1993 by Sun Microsystems, Inc. All rights reserved.
// Developed at SunPro, a Sun Microsystems, Inc. business.
// Permission to use, copy, modify, and distribute this software is freely
// granted, provided that this notice is preserved.

#[cfg(target_arch = "x86_64")]
const IVLN2HI: f32 = 1.4428710938e+00;
#[cfg(target_arch = "x86_64")]
const IVLN2LO: f32 = -1.7605285393e-04;
#[cfg(target_arch = "x86_64")]
const LG1: f32 = 0.66666662693;
#[cfg(target_arch = "x86_64")]
const LG2: f32 = 0.40000972152;
#[cfg(target_arch = "x86_64")]
const LG3: f32 = 0.28498786688;
#[cfg(target_arch = "x86_64")]
const LG4: f32 = 0.24279078841;

#[cfg(target_arch = "x86_64")]
#[inline(always)]
fn log2_impl(mut x: f32) -> f32 {
    let x1p25f = f32::from_bits(0x4c000000); // 2^25

    let mut ui: u32 = x.to_bits();
    let hfsq: f32;
    let f: f32;
    let s: f32;
    let z: f32;
    let r: f32;
    let w: f32;
    let t1: f32;
    let t2: f32;
    let mut hi: f32;
    let lo: f32;
    let mut ix: u32;
    let mut k: i32;

    ix = ui;
    k = 0;
    if ix < 0x00800000 || (ix >> 31) > 0 {
        /* x < 2**-126 */
        if ix << 1 == 0 {
            return -1.0 / (x * x); /* log(+-0) = -inf */
        }
        if (ix >> 31) > 0 {
            return (x - x) / 0.0; /* log(-#) = NaN */
        }
        /* subnormal: scale up */
        k -= 25;
        x *= x1p25f;
        ui = x.to_bits();
        ix = ui;
    } else if ix >= 0x7f800000 {
        return x;
    } else if ix == 0x3f800000 {
        return 0.0;
    }

    /* reduce x into [sqrt(2)/2, sqrt(2)] */
    ix += 0x3f800000 - 0x3f3504f3;
    k += (ix >> 23) as i32 - 0x7f;
    ix = (ix & 0x007fffff) + 0x3f3504f3;
    ui = ix;
    x = f32::from_bits(ui);

    f = x - 1.0;
    s = f / (2.0 + f);
    z = s * s;
    w = z * z;
    t1 = w * (LG2 + w * LG4);
    t2 = z * (LG1 + w * LG3);
    r = t2 + t1;
    hfsq = 0.5 * f * f;

    hi = f - hfsq;
    ui = hi.to_bits();
    ui &= 0xfffff000;
    hi = f32::from_bits(ui);
    lo = f - hi - hfsq + s * (hfsq + r);
    (lo + hi) * IVLN2LO + lo * IVLN2HI + hi * IVLN2HI + k as f32
}

#[inline(always)]
pub fn exp2(x: f32) -> f32 {
    #[cfg(target_arch = "x86_64")]
    {
        exp2_impl(x)
    }
    #[cfg(not(target_arch = "x86_64"))]
    {
        x.exp2()
    }
}

#[inline(always)]
pub fn log2(x: f32) -> f32 {
    #[cfg(target_arch = "x86_64")]
    {
        log2_impl(x)
    }
    #[cfg(not(target_arch = "x86_64"))]
    {
        x.log2()
    }
}

#[inline(always)]
pub fn ln(x: f32) -> f32 {
    #[cfg(target_arch = "x86_64")]
    {
        log2(x) * std::f32::consts::LN_2
    }
    #[cfg(not(target_arch = "x86_64"))]
    {
        x.ln()
    }
}
