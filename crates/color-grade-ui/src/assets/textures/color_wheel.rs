use color_grade_core::color::hsv;
use color_grade_core::diagnostics::TraceEvent;
use gpui::RenderImage;

pub(super) fn draw() -> RenderImage {
    const SIZE: u32 = 512;
    const HALF: f32 = SIZE as f32 / 2.0;

    let mut trace = TraceEvent::new("Color Wheel texture first draw");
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
                sample_pixel_at([x, y], radius, alpha)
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
fn sample_pixel_at(offset: [f32; 2], radius: f32, alpha: f32) -> image::Rgba<u8> {
    let (hue, saturation) = hsv::offset_to_hue_sat(offset);
    let [red, green, blue] = hsv::hsv_to_rgb(hue, saturation, wheel_value(radius));
    image::Rgba([
        (blue * 255.0).round() as u8,
        (green * 255.0).round() as u8,
        (red * 255.0).round() as u8,
        (alpha * 255.0).round() as u8,
    ])
}

#[inline(always)]
fn wheel_value(radius: f32) -> f32 {
    const MIN: f32 = 0.70;
    const GAMMA: f32 = 2.0;
    MIN + (1.0 - MIN) * radius.clamp(0.0, 1.0).powf(GAMMA)
}

pub(super) fn draw_ring(tint: Option<[u8; 4]>) -> RenderImage {
    const SIZE: u32 = 32;
    const HALF: f32 = SIZE as f32 / 2.0;
    const RING_INNER_RADIUS: f32 = 0.65;

    let mut trace = TraceEvent::new("Color Wheel ring picture first draw");
    let mut bgra = image::RgbaImage::new(SIZE, SIZE);

    for (column, row, pixel) in bgra.enumerate_pixels_mut() {
        let offset_x = (column as f32 + 0.5 - HALF) / HALF;
        let offset_y = (row as f32 + 0.5 - HALF) / HALF;
        let radius = (offset_x * offset_x + offset_y * offset_y).sqrt();

        let outer_coverage = ((1.0 - radius) * HALF + 0.5).clamp(0.0, 1.0);
        let inner_coverage = ((radius - RING_INNER_RADIUS) * HALF + 0.5).clamp(0.0, 1.0);
        let alpha = outer_coverage * inner_coverage;

        *pixel = if let Some([red, green, blue, opacity]) = tint {
            image::Rgba([blue, green, red, (alpha * f32::from(opacity)).round() as u8])
        } else {
            sample_pixel_at([offset_x, offset_y], radius, alpha)
        };
    }

    let image = RenderImage::new(vec![image::Frame::new(bgra)]);
    trace.mark("Print Finished");
    trace.print();
    image
}
