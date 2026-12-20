use std::ffi::{CStr, c_char, c_float, c_int};
use std::path::Path;

use anyhow::Context;
use libraw_sys::LIBRAW_OPTIONS_NO_DATAERR_CALLBACK;
use serde::{Deserialize, Serialize};
use strum::EnumIter;

use crate::math::linalg;

use super::DecodedImage;
use super::decoded::ColorProfile;

/// TODO: Support adjust white balance, this will need to read camera WB
///       data from RAW file.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct RawDecodeOptions {
    pub half_size: bool,
    pub highlight: HighlightClip,
    pub fbdd_denoise: FbddMode,
    /// Must > 0
    pub wavelet_denoise_threshold: WaveletDenoiseLevel,
    pub demosaic: DemosaicMode,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, EnumIter, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FbddMode {
    Off = 0,
    Low = 1,
    High = 2,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, EnumIter, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum WaveletDenoiseLevel {
    Off = 0,
    Low = 100,
    Mid = 200,
    High = 400,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, EnumIter, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum HighlightClip {
    Clip = 0,
    Unclip = 1,
    Blend = 2,
    /// Rebuild is in 3 ~ 9 in LibRaw
    RebuildLow = 3,
    RebuildMid = 5,
    RebuildHigh = 7,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, EnumIter, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DemosaicMode {
    Auto = -1,
    Linear = 0,
    VNG = 1,
    PPG = 2,
    AHD = 3,
    DCB = 4,
    DHT = 11,
    AAHD = 12,
}

impl Default for RawDecodeOptions {
    fn default() -> Self {
        Self {
            half_size: false,
            highlight: HighlightClip::Clip,
            fbdd_denoise: FbddMode::Off,
            wavelet_denoise_threshold: WaveletDenoiseLevel::Off,
            demosaic: DemosaicMode::Auto,
        }
    }
}

struct LibRawImage {
    data: *mut libraw_sys::libraw_data_t,
}

impl LibRawImage {
    fn new() -> Self {
        let data = unsafe { libraw_sys::libraw_init(LIBRAW_OPTIONS_NO_DATAERR_CALLBACK) };
        if data.is_null() {
            panic!("Failed to alloc libraw data")
        }
        Self { data }
    }

    fn config(&mut self, options: RawDecodeOptions) {
        unsafe {
            // Unconigurable options
            libraw_sys::libraw_sys_set_use_camera_wb(self.data, true as c_int);
            libraw_sys::libraw_set_output_bps(self.data, 16 as c_int);
            libraw_sys::libraw_set_output_color(self.data, 0 as c_int);
            libraw_sys::libraw_set_no_auto_bright(self.data, true as c_int);
            libraw_sys::libraw_set_gamma(self.data, 0, 1.0);
            libraw_sys::libraw_set_gamma(self.data, 1, 1.0);
            libraw_sys::libraw_set_adjust_maximum_thr(self.data, 0.0);
            libraw_sys::libraw_sys_set_camera_wb_fallback_to_daylight(self.data);
            libraw_sys::libraw_sys_set_med_passes(self.data, 0 as c_int);
            // Configurable options
            libraw_sys::libraw_sys_set_half_size(self.data, options.half_size as c_int);
            libraw_sys::libraw_set_highlight(self.data, options.highlight as c_int);
            libraw_sys::libraw_set_fbdd_noiserd(self.data, options.fbdd_denoise as c_int);
            libraw_sys::libraw_sys_set_threshold(
                self.data,
                options.wavelet_denoise_threshold as c_int as c_float,
            );
            libraw_sys::libraw_set_demosaic(self.data, options.demosaic as c_int);
        }
    }

    #[cfg(not(windows))]
    fn open(&mut self, path: &Path) -> anyhow::Result<()> {
        use std::ffi::CString;
        use std::os::unix::ffi::OsStrExt;

        let c_path = CString::new(path.as_os_str().as_bytes()).context("Invalid Path String")?;

        let code = unsafe { libraw_sys::libraw_open_file(self.data, c_path.as_ptr()) };
        Self::check_error(code)?;
        Ok(())
    }

    #[cfg(windows)]
    fn open(&mut self, path: &Path) -> anyhow::Result<()> {
        use std::os::windows::ffi::OsStrExt;
        let wide: Vec<u16> = path.as_os_str().encode_wide().chain(Some(0)).collect();

        let code = unsafe { libraw_sys::libraw_open_wfile(self.data, wide.as_ptr()) };
        Self::check_error(code)?;
        Ok(())
    }

    fn unpack(&mut self) -> anyhow::Result<()> {
        let code = unsafe { libraw_sys::libraw_unpack(self.data) };
        Self::check_error(code)
    }

    fn process(&mut self) -> anyhow::Result<()> {
        let code = unsafe { libraw_sys::libraw_sys_process(self.data) };
        Self::check_error(code)
    }

    fn dump(&self) -> anyhow::Result<LibRawProcessedImage> {
        let mut code: c_int = 0;
        let processed_image =
            unsafe { libraw_sys::libraw_dcraw_make_mem_image(self.data, &mut code) };
        Self::check_error(code)?;
        assert!(!processed_image.is_null());
        Ok(LibRawProcessedImage {
            data: processed_image,
        })
    }

    fn get_model(&self) -> String {
        let mut buffer = [0 as c_char; 128];
        let n = unsafe {
            libraw_sys::libraw_sys_get_model(self.data, buffer.as_mut_ptr().cast(), buffer.len())
        };
        let bytes = unsafe { std::slice::from_raw_parts(buffer.as_ptr().cast::<u8>(), n) };
        String::from_utf8_lossy(bytes).into_owned()
    }

    fn get_make(&self) -> String {
        let mut buffer = [0 as c_char; 128];
        let n = unsafe {
            libraw_sys::libraw_sys_get_make(self.data, buffer.as_mut_ptr().cast(), buffer.len())
        };
        let bytes = unsafe { std::slice::from_raw_parts(buffer.as_ptr().cast::<u8>(), n) };
        String::from_utf8_lossy(bytes).into_owned()
    }

    fn dimensions(&self) -> (u32, u32) {
        let w = unsafe { libraw_sys::libraw_get_iwidth(self.data) };
        let h = unsafe { libraw_sys::libraw_get_iheight(self.data) };
        (w as u32, h as u32)
    }

    fn camera_matrix(&self) -> linalg::Mat3F {
        let mut m = [[0.0f32; 3]; 3];
        for (i, row) in m.iter_mut().enumerate() {
            for (j, v) in row.iter_mut().enumerate() {
                *v = unsafe { libraw_sys::libraw_get_rgb_cam(self.data, i as c_int, j as c_int) };
            }
        }
        m
    }

    fn check_error(code: c_int) -> anyhow::Result<()> {
        if code == 0 {
            return Ok(());
        }
        let ptr = unsafe { libraw_sys::libraw_strerror(code) };
        let cstr = unsafe { CStr::from_ptr(ptr) };
        anyhow::bail!(cstr.to_str().unwrap_or("Unknown error"))
    }
}

impl Drop for LibRawImage {
    fn drop(&mut self) {
        if !self.data.is_null() {
            unsafe { libraw_sys::libraw_close(self.data) };
        }
    }
}

unsafe impl Send for LibRawImage {}

struct LibRawProcessedImage {
    data: *mut libraw_sys::libraw_processed_image_t,
}

impl LibRawProcessedImage {
    fn slice(&self) -> &[u16] {
        let img = unsafe { &*self.data };
        assert_eq!(img.bits, 16);
        assert_eq!(img.data_size % 2, 0);
        let len = img.data_size as usize / 2;
        unsafe { std::slice::from_raw_parts(img.data.as_ptr().cast::<u16>(), len) }
    }

    fn to_rgba16(&self) -> anyhow::Result<(usize, usize, Vec<u16>)> {
        let img = unsafe { &*self.data };
        assert_eq!(img.type_, libraw_sys::LIBRAW_IMAGE_BITMAP);

        let w = img.width as usize;
        let h = img.height as usize;
        let colors = img.colors as usize;
        let samples = self.slice(); // &[u16]，len = w * h * colors
        assert_eq!(samples.len(), w * h * colors);

        let mut rgba = Vec::with_capacity(w * h * 4);
        match colors {
            1 => {
                for &v in samples {
                    rgba.extend_from_slice(&[v, v, v, u16::MAX]);
                }
            }
            3 => {
                for px in samples.chunks_exact(3) {
                    rgba.extend_from_slice(&[px[0], px[1], px[2], u16::MAX]);
                }
            }
            // TODO: We need to support 4 colors raw in the future.
            4 => {
                anyhow::bail!("4-color CFA image is not supported yet");
            }
            n => anyhow::bail!("unexpected channel count: {n}"),
        }
        Ok((w, h, rgba))
    }
}

impl Drop for LibRawProcessedImage {
    fn drop(&mut self) {
        unsafe {
            libraw_sys::libraw_dcraw_clear_mem(self.data);
        }
    }
}

pub fn probe(path: &Path) -> Option<(String, (u32, u32))> {
    let mut img = LibRawImage::new();
    img.open(path).ok()?;
    let make = img.get_make();
    let model = img.get_model();
    let dimensions = img.dimensions();
    Some((format!("{make} {model}"), dimensions))
}

pub fn decode(path: &Path, options: RawDecodeOptions) -> anyhow::Result<DecodedImage> {
    let mut img = LibRawImage::new();
    img.config(options);
    img.open(path)
        .with_context(|| format!("Failed to open Raw file {}", path.display()))?;
    img.unpack()
        .with_context(|| format!("Failed to unpack Raw file {}", path.display()))?;
    img.process()
        .with_context(|| format!("Failed to process Raw file {}", path.display()))?;
    let processed = img
        .dump()
        .with_context(|| format!("Failed to dump Raw file {}", path.display()))?;
    let to_linear_srgb = img.camera_matrix();
    let color_profile = ColorProfile::Camera { to_linear_srgb };
    let (width, height, rgba) = processed
        .to_rgba16()
        .with_context(|| format!("Failed to convert Raw file {} to RGBA16", path.display()))?;
    Ok(DecodedImage {
        width,
        height,
        rgba,
        color_profile,
    })
}
