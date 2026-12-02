use std::path::PathBuf;

use anyhow::Context;
use image::{DynamicImage, ImageDecoder};

/// A decoded image for cache and transferring.
pub struct DecodedImage {
    width: usize,
    height: usize,
    /// Decoded images are stored as interleaved RGBA with 16-bit integer
    /// precision, which is enough for common source formats.
    rgba: Vec<u16>,
    icc: Option<MediaIcc>,
}
impl DecodedImage {
    pub fn decode_from(path: &PathBuf) -> anyhow::Result<Self> {
        let mut decoder = image::ImageReader::open(&path)
            .with_context(|| format!("Failed to open image {}", path.display()))?
            .with_guessed_format()
            .with_context(|| format!("Failed to guess format for {}", path.display()))?
            .into_decoder()
            .with_context(|| format!("Failed to decode image {}", path.display()))?;
        // TODO: Convert icc into OCIO supported format
        let icc = MediaIcc::from_image(&mut decoder)
            .with_context(|| format!("Failed to read icc profile for {}", path.display()))?;
        let img = DynamicImage::from_decoder(decoder)?;
        let rgba = img.to_rgba16();
        let (width, height) = rgba.dimensions();
        Ok(DecodedImage {
            width: width as usize,
            height: height as usize,
            rgba: rgba.to_vec(),
            icc,
        })
    }
    pub fn decode_thumb_from(
        path: &PathBuf,
        max_width: u32,
        max_height: u32,
    ) -> anyhow::Result<Self> {
        let mut decoder = image::ImageReader::open(&path)
            .with_context(|| format!("Failed to open image {}", path.display()))?
            .with_guessed_format()
            .with_context(|| format!("Failed to guess format for {}", path.display()))?
            .into_decoder()
            .with_context(|| format!("Failed to decode image {}", path.display()))?;
        // TODO: Convert icc into OCIO supported format
        let icc = MediaIcc::from_image(&mut decoder)
            .with_context(|| format!("Failed to read icc profile for {}", path.display()))?;
        let img = DynamicImage::from_decoder(decoder)?;
        let img = img.thumbnail(max_width, max_height);
        let rgba = img.to_rgba16();
        let (width, height) = rgba.dimensions();
        Ok(DecodedImage {
            width: width as usize,
            height: height as usize,
            rgba: rgba.to_vec(),
            icc,
        })
    }
    /// Return (width, height)
    pub fn size(&self) -> (usize, usize) {
        (self.width, self.height)
    }
    /// Interleaved RGBA pixels, 16-bit per channel.
    pub(crate) fn rgba(&self) -> &[u16] {
        &self.rgba
    }
    pub(crate) fn icc(&self) -> Option<&MediaIcc> {
        self.icc.as_ref()
    }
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
