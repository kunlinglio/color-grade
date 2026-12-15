//! Fast `exp2`/`log2` for x86-64 (elsewhere we fall back to libm).
//!
//! On x86-64 the libm `exp2f`/`log2f` are slow software routines, so we use
//! the Rust `libm` crate's implementations (a musl port) instead

#[inline(always)]
pub fn exp2(x: f32) -> f32 {
    #[cfg(target_arch = "x86_64")]
    {
        libm::exp2f(x)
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
        libm::log2f(x)
    }
    #[cfg(not(target_arch = "x86_64"))]
    {
        x.log2()
    }
}
