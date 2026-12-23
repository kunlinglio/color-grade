//! Since GPUI does not support draw circle gradient.
//! We draw it once and reuseit during the whole process life span.

use std::collections::HashMap;
use std::sync::{Arc, Mutex, OnceLock};

use gpui::{RenderImage, Rgba};

mod color_wheel;

// Texture cache
static COLOR_WHEEL: OnceLock<Arc<RenderImage>> = OnceLock::new();
static COLOR_WHEEL_RING: OnceLock<Arc<RenderImage>> = OnceLock::new();
static TINTED_COLOR_WHEEL_RINGS: OnceLock<Mutex<HashMap<[u8; 4], Arc<RenderImage>>>> =
    OnceLock::new();

#[derive(Clone, Copy)]
pub enum TextureAsset {
    ColorWheel,
    ColorWheelRing,
    TintedColorWheelRing(Rgba),
}

impl TextureAsset {
    pub fn texture(&self) -> Arc<RenderImage> {
        match self {
            TextureAsset::ColorWheel => COLOR_WHEEL
                .get_or_init(|| Arc::new(color_wheel::draw()))
                .clone(),
            TextureAsset::ColorWheelRing => COLOR_WHEEL_RING
                .get_or_init(|| Arc::new(color_wheel::draw_ring(None)))
                .clone(),
            TextureAsset::TintedColorWheelRing(tint) => {
                let key =
                    [tint.r, tint.g, tint.b, tint.a].map(|channel| (channel * 255.0).round() as u8);
                TINTED_COLOR_WHEEL_RINGS
                    .get_or_init(|| Mutex::new(HashMap::new()))
                    .lock()
                    .unwrap()
                    .entry(key)
                    .or_insert_with(|| Arc::new(color_wheel::draw_ring(Some(key))))
                    .clone()
            }
        }
    }
}
