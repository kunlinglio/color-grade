//! Since GPUI does not support draw circle gradient.
//! We draw it once and reuseit during the whole process life span.

use std::sync::{Arc, OnceLock};

use gpui::RenderImage;

mod color_wheel;

// Texture cache
static COLOR_WHEEL: OnceLock<Arc<RenderImage>> = OnceLock::new();
static COLOR_WHEEL_RING: OnceLock<Arc<RenderImage>> = OnceLock::new();

#[derive(Clone, Copy)]
pub enum TextureAsset {
    ColorWheel,
    ColorWheelRing,
}

impl TextureAsset {
    pub fn texture(&self) -> Arc<RenderImage> {
        match self {
            TextureAsset::ColorWheel => COLOR_WHEEL.get_or_init(|| Arc::new(color_wheel::draw())),
            TextureAsset::ColorWheelRing => COLOR_WHEEL_RING.get_or_init(|| {
                Arc::new(color_wheel::draw_ring(&TextureAsset::ColorWheel.texture()))
            }),
        }
        .clone()
    }
}
