use std::ffi::{CStr, CString, c_char, c_int};
use std::path::Path;

use anyhow::Context;
use libraw_sys::LIBRAW_OPTIONS_NO_DATAERR_CALLBACK;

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

    #[cfg(not(windows))]
    fn open(&mut self, path: &Path) -> anyhow::Result<()> {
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

pub fn probe(path: &Path) -> Option<(String, (u32, u32))> {
    let mut img = LibRawImage::new();
    img.open(path).ok()?;
    let make = img.get_make();
    let model = img.get_model();
    let dimensions = img.dimensions();
    Some((format!("{make} {model}"), dimensions))
}
