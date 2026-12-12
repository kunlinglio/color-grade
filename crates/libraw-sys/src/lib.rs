#![allow(non_camel_case_types)]

use core::ffi::{c_char, c_int, c_uint, c_ushort};
use std::ffi::c_float;

#[repr(C)]
pub struct libraw_data_t {
    _private: [u8; 0],
}

/// Mirrored from `libraw_types.h`.
#[repr(C)]
pub struct libraw_processed_image_t {
    pub type_: c_int,
    pub height: c_ushort,
    pub width: c_ushort,
    pub colors: c_ushort,
    pub bits: c_ushort,
    pub data_size: c_uint,
    pub data: [u8; 1],
}

pub const LIBRAW_SUCCESS: c_int = 0;
pub const LIBRAW_IMAGE_BITMAP: c_int = 2;

pub const LIBRAW_OPTIONS_NO_DATAERR_CALLBACK: c_uint = 1 << 1;

unsafe extern "C" {
    pub fn libraw_init(flags: c_uint) -> *mut libraw_data_t;
    pub fn libraw_close(lr: *mut libraw_data_t);

    #[cfg(not(windows))]
    pub fn libraw_open_file(lr: *mut libraw_data_t, path: *const c_char) -> c_int;
    #[cfg(windows)]
    pub fn libraw_open_wfile(lr: *mut libraw_data_t, path: *const u16) -> c_int;

    pub fn libraw_unpack(lr: *mut libraw_data_t) -> c_int;

    pub fn libraw_dcraw_make_mem_image(
        lr: *mut libraw_data_t,
        errc: *mut c_int,
    ) -> *mut libraw_processed_image_t;
    pub fn libraw_dcraw_clear_mem(img: *mut libraw_processed_image_t);

    pub fn libraw_strerror(code: c_int) -> *const c_char;

    pub fn libraw_get_iwidth(lr: *mut libraw_data_t) -> c_int;
    pub fn libraw_get_iheight(lr: *mut libraw_data_t) -> c_int;
    pub fn libraw_get_rgb_cam(lr: *mut libraw_data_t, i: c_int, j: c_int) -> f32;

    pub fn libraw_set_output_bps(lr: *mut libraw_data_t, value: c_int);
    pub fn libraw_set_output_color(lr: *mut libraw_data_t, value: c_int);
    pub fn libraw_set_no_auto_bright(lr: *mut libraw_data_t, value: c_int);
    pub fn libraw_set_gamma(lr: *mut libraw_data_t, index: c_int, value: f32);
    pub fn libraw_set_demosaic(lr: *mut libraw_data_t, value: c_int);
    pub fn libraw_set_highlight(lr: *mut libraw_data_t, value: c_int);
    pub fn libraw_set_fbdd_noiserd(lr: *mut libraw_data_t, value: c_int);
    pub fn libraw_set_adjust_maximum_thr(lr: *mut libraw_data_t, value: c_float);

    // libraw-sys wrappers
    pub fn libraw_sys_process(lr: *mut libraw_data_t) -> c_int;
    pub fn libraw_sys_get_make(lr: *mut libraw_data_t, out: *mut c_char, len: usize) -> usize;
    pub fn libraw_sys_get_model(lr: *mut libraw_data_t, out: *mut c_char, len: usize) -> usize;

    pub fn libraw_sys_set_use_camera_wb(lr: *mut libraw_data_t, value: c_int);
    pub fn libraw_sys_set_half_size(lr: *mut libraw_data_t, value: c_int);
    pub fn libraw_sys_set_threshold(lr: *mut libraw_data_t, value: c_float);
    pub fn libraw_sys_set_med_passes(lr: *mut libraw_data_t, value: c_int);
    pub fn libraw_sys_set_camera_wb_fallback_to_daylight(lr: *mut libraw_data_t);

}
