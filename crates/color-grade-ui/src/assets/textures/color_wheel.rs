use color_grade_core::color::hsv;
use color_grade_core::diagnostics::TraceEvent;
use gpui::RenderImage;

const SIZE: u32 = 512;
const HALF: f32 = SIZE as f32 / 2.0;

pub(super) fn draw() -> RenderImage {
    let mut trace = TraceEvent::new("Color Wheel bg picture first draw");
    let mut bgra = image::RgbaImage::new(SIZE as u32, SIZE as u32);

    for j in 0..SIZE {
        for i in 0..SIZE {
            let x = (i as f32 + 0.5 - HALF) / HALF;
            let y = (j as f32 + 0.5 - HALF) / HALF;
            let radius = (x * x + y * y).sqrt();
            // Anti-alias
            let alpha = ((1.0 - radius) * HALF + 0.5).clamp(0.0, 1.0);

            let pixel = if alpha == 0.0 {
                image::Rgba([0, 0, 0, 0])
            } else {
                let (h, s) = hsv::offset_to_hue_sat([x, y]);
                let v = wheel_value(radius);
                let [r, g, b] = hsv::hsv_to_rgb(h, s, v);
                image::Rgba([
                    (b * 255.0).round() as u8,
                    (g * 255.0).round() as u8,
                    (r * 255.0).round() as u8,
                    (alpha * 255.0).round() as u8,
                ])
            };
            bgra.put_pixel(i as u32, j as u32, pixel);
        }
    }

    let res = RenderImage::new(vec![image::Frame::new(bgra)]);
    trace.mark("Print Finished");
    trace.print();
    res
}

#[inline(always)]
fn wheel_value(radius: f32) -> f32 {
    const MIN: f32 = 0.70;
    const GAMMA: f32 = 2.0;
    MIN + (1.0 - MIN) * radius.clamp(0.0, 1.0).powf(GAMMA)
}

pub(super) fn draw_ring(wheel: &RenderImage) -> RenderImage {
    const RING_INNER_RADIUS: f32 = 0.70;

    let mut trace = TraceEvent::new("Color Wheel ring picture first draw");
    let pixels = wheel.as_bytes(0).expect("color wheel has one frame");
    let mut bgra = image::RgbaImage::from_raw(SIZE, SIZE, pixels.to_vec())
        .expect("color wheel frame has the expected dimensions");

    for (j, i, pixel) in bgra.enumerate_pixels_mut() {
        let x = (i as f32 + 0.5 - HALF) / HALF;
        let y = (j as f32 + 0.5 - HALF) / HALF;
        let radius = (x * x + y * y).sqrt();
        let coverage = ((radius - RING_INNER_RADIUS) * HALF + 0.5).clamp(0.0, 1.0);
        pixel[3] = (f32::from(pixel[3]) * coverage).round() as u8;
    }

    let image = RenderImage::new(vec![image::Frame::new(bgra)]);
    trace.mark("Print Finished");
    trace.print();
    image
}
