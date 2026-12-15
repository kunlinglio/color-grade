//! A simple linear algebra library for 3 dimension vector and matrix operations.

/// Row-major 3x3 matrix in double precision
pub type Mat3 = [[f64; 3]; 3];
/// Row-major 3x3 matrix in single precision
pub type Mat3F = [[f32; 3]; 3];

#[inline(always)]
pub const fn mul3(a: Mat3, b: Mat3) -> Mat3 {
    let mut out = [[0.0; 3]; 3];
    let mut i = 0;
    while i < 3 {
        let mut j = 0;
        while j < 3 {
            out[i][j] = a[i][0] * b[0][j] + a[i][1] * b[1][j] + a[i][2] * b[2][j];
            j += 1;
        }
        i += 1;
    }
    out
}

#[inline(always)]
pub const fn mul3_vec(m: Mat3, v: [f64; 3]) -> [f64; 3] {
    [
        m[0][0] * v[0] + m[0][1] * v[1] + m[0][2] * v[2],
        m[1][0] * v[0] + m[1][1] * v[1] + m[1][2] * v[2],
        m[2][0] * v[0] + m[2][1] * v[1] + m[2][2] * v[2],
    ]
}

#[inline(always)]
pub const fn inverse3(m: Mat3) -> Mat3 {
    let c00 = m[1][1] * m[2][2] - m[1][2] * m[2][1];
    let c01 = m[1][2] * m[2][0] - m[1][0] * m[2][2];
    let c02 = m[1][0] * m[2][1] - m[1][1] * m[2][0];
    let c10 = m[0][2] * m[2][1] - m[0][1] * m[2][2];
    let c11 = m[0][0] * m[2][2] - m[0][2] * m[2][0];
    let c12 = m[0][1] * m[2][0] - m[0][0] * m[2][1];
    let c20 = m[0][1] * m[1][2] - m[0][2] * m[1][1];
    let c21 = m[0][2] * m[1][0] - m[0][0] * m[1][2];
    let c22 = m[0][0] * m[1][1] - m[0][1] * m[1][0];
    let det = m[0][0] * c00 + m[0][1] * c01 + m[0][2] * c02;
    if det == 0.0 {
        panic!("inverse3: singular matrix");
    }
    let inv = 1.0 / det;
    [
        [c00 * inv, c10 * inv, c20 * inv],
        [c01 * inv, c11 * inv, c21 * inv],
        [c02 * inv, c12 * inv, c22 * inv],
    ]
}

#[inline(always)]
pub fn mat3_to_mat3f(m: Mat3) -> Mat3F {
    let mut out = [[0.0f32; 3]; 3];
    for (i, row) in out.iter_mut().enumerate() {
        for (j, cell) in row.iter_mut().enumerate() {
            *cell = m[i][j] as f32;
        }
    }
    out
}

#[inline(always)]
pub fn apply_mat3f(m: &Mat3F, v: [f32; 3]) -> [f32; 3] {
    [
        m[0][0] * v[0] + m[0][1] * v[1] + m[0][2] * v[2],
        m[1][0] * v[0] + m[1][1] * v[1] + m[1][2] * v[2],
        m[2][0] * v[0] + m[2][1] * v[1] + m[2][2] * v[2],
    ]
}

#[inline(always)]
pub fn mat3f_to_mat4(m: &Mat3F) -> [f64; 16] {
    [
        m[0][0] as f64,
        m[0][1] as f64,
        m[0][2] as f64,
        0.0,
        m[1][0] as f64,
        m[1][1] as f64,
        m[1][2] as f64,
        0.0,
        m[2][0] as f64,
        m[2][1] as f64,
        m[2][2] as f64,
        0.0,
        0.0,
        0.0,
        0.0,
        1.0,
    ]
}
