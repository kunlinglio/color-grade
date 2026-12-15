use serde::{Deserialize, Serialize};
use strum::EnumIter;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default, EnumIter, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Rotation {
    #[default]
    None,
    Deg90,
    Deg180,
    Deg270,
}

impl Rotation {
    pub fn degrees(self) -> u16 {
        match self {
            Self::None => 0,
            Self::Deg90 => 90,
            Self::Deg180 => 180,
            Self::Deg270 => 270,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct CropRect {
    pub x: u32,
    pub y: u32,
    pub width: u32,
    pub height: u32,
}

impl Default for CropRect {
    fn default() -> Self {
        Self {
            x: 0,
            y: 0,
            width: u32::MAX,
            height: u32::MAX,
        }
    }
}

impl CropRect {
    /// Clamp to the image bounds and return the effective `(x, y, width, height)`.
    /// Returns `None` when the crop is empty or covers the whole image (identity).
    #[inline(always)]
    pub fn apply_to(self, img_w: u32, img_h: u32) -> Option<(u32, u32, u32, u32)> {
        let x = self.x.min(img_w);
        let y = self.y.min(img_h);
        let width = self.width.min(img_w - x);
        let height = self.height.min(img_h - y);
        if width == 0 || height == 0 {
            return None;
        }
        if x == 0 && y == 0 && width == img_w && height == img_h {
            return None;
        }
        Some((x, y, width, height))
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct MediaTransform {
    // NOTE: Crop goes before rotation
    pub crop: Option<CropRect>,
    pub rotation: Rotation,
}

impl MediaTransform {
    pub fn output_size(&self, in_w: usize, in_h: usize) -> (usize, usize) {
        let (_, _, w, h) = self.crop(in_w, in_h);
        match self.rotation {
            Rotation::None | Rotation::Deg180 => (w, h),
            Rotation::Deg90 | Rotation::Deg270 => (h, w),
        }
    }

    /// True when the transform is a no-op (no crop, no rotation).
    #[inline]
    pub fn is_identity(self) -> bool {
        self.rotation == Rotation::None && self.crop.is_none()
    }

    /// Map an output pixel back to the source pixel it came from.
    #[inline(always)]
    pub fn map(&self, out_x: usize, out_y: usize, in_w: usize, in_h: usize) -> (usize, usize) {
        let (crop_x, crop_y, cw, ch) = self.crop(in_w, in_h);
        let (cx, cy) = match self.rotation {
            Rotation::None => (out_x, out_y),
            Rotation::Deg90 => (out_y, ch - 1 - out_x),
            Rotation::Deg180 => (cw - 1 - out_x, ch - 1 - out_y),
            Rotation::Deg270 => (cw - 1 - out_y, out_x),
        };
        (crop_x + cx, crop_y + cy)
    }

    #[inline(always)]
    fn crop(&self, in_w: usize, in_h: usize) -> (usize, usize, usize, usize) {
        match self
            .crop
            .and_then(|crop| crop.apply_to(in_w as u32, in_h as u32))
        {
            Some((x, y, w, h)) => (x as usize, y as usize, w as usize, h as usize),
            None => (0, 0, in_w, in_h),
        }
    }
}
