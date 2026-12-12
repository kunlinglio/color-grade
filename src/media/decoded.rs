use std::path::PathBuf;
use std::sync::Arc;

use anyhow::Context;
use image::{DynamicImage, ImageDecoder};

use crate::math::linalg;

use super::media_type::MediaKind;
use super::{Media, raw};

/// A decoded image for cache and transferring.
pub struct DecodedImage {
    pub(super) width: usize,
    pub(super) height: usize,
    /// Decoded images are stored as interleaved RGBA with 16-bit integer
    /// precision, which is enough for common source formats.
    pub(super) rgba: Vec<u16>,
    pub(super) color_profile: ColorProfile,
}

impl DecodedImage {
    pub fn decode_from(media: &Arc<Media>) -> anyhow::Result<Self> {
        let path = &media.path;
        match media.kind {
            MediaKind::Compressed(..) => Self::decode_compressed(path, None),
            MediaKind::Raw { .. } => raw::decode(path, None),
        }
    }

    pub fn decode_thumb_from(
        media: &Arc<Media>,
        max_width: u32,
        max_height: u32,
    ) -> anyhow::Result<Self> {
        let path = &media.path;
        match media.kind {
            MediaKind::Compressed(..) => {
                Self::decode_compressed(path, Some((max_width, max_height)))
            }
            // TODO: Support decode raw in low resolution
            MediaKind::Raw { .. } => raw::decode(path, None),
        }
    }

    fn decode_compressed(path: &PathBuf, thumb: Option<(u32, u32)>) -> anyhow::Result<Self> {
        let mut decoder = image::ImageReader::open(&path)
            .with_context(|| format!("Failed to open image {}", path.display()))?
            .with_guessed_format()
            .with_context(|| format!("Failed to guess format for {}", path.display()))?
            .into_decoder()
            .with_context(|| format!("Failed to decode image {}", path.display()))?;
        // TODO: Convert icc into OCIO supported format
        let icc = MediaIcc::from_image(&mut decoder)
            .with_context(|| format!("Failed to read icc profile for {}", path.display()))?;
        let mut img = DynamicImage::from_decoder(decoder)?;
        if let Some((max_width, max_height)) = thumb {
            img = img.thumbnail(max_width, max_height);
        }
        let rgba = img.to_rgba16();
        let (width, height) = rgba.dimensions();
        let color_profile = match icc {
            Some(icc) => ColorProfile::Icc(icc),
            None => ColorProfile::Srgb,
        };
        Ok(DecodedImage {
            width: width as usize,
            height: height as usize,
            rgba: rgba.to_vec(),
            color_profile,
        })
    }

    /// Return (width, height)
    pub fn size(&self) -> (usize, usize) {
        (self.width, self.height)
    }

    pub(crate) fn rgba(&self) -> &[u16] {
        &self.rgba
    }
    pub(crate) fn color_profile(&self) -> &ColorProfile {
        &self.color_profile
    }
}

pub enum ColorProfile {
    Srgb,
    Icc(MediaIcc),
    Camera {
        /// LibRaw use linear sRGB to define the camera's color space.
        to_linear_srgb: linalg::Mat3F,
    },
}

pub struct MediaIcc {
    raw: Vec<u8>,
    device_class: lcms2::ProfileClassSignature,
}

impl MediaIcc {
    fn from_image(image: &mut impl ImageDecoder) -> anyhow::Result<Option<Self>> {
        let raw = image.icc_profile().context("Failed to read icc profile")?;
        raw.map(Self::from_raw).transpose()
    }

    fn from_raw(raw: Vec<u8>) -> anyhow::Result<Self> {
        let profile = lcms2::Profile::new_icc(&raw).context("Failed to parse icc bytes")?;
        Ok(Self {
            device_class: profile.device_class(),
            raw,
        })
    }

    pub(crate) fn is_display_referred(&self) -> bool {
        self.device_class == lcms2::ProfileClassSignature::DisplayClass
    }

    pub(crate) fn hash(&self) -> u128 {
        let mut hasher = xxhash_rust::xxh3::Xxh3::new();
        for slice in self.raw.chunks(64 * 1024) {
            hasher.update(slice);
        }
        hasher.digest128()
    }

    pub(crate) fn raw(&self) -> &[u8] {
        &self.raw
    }
}
