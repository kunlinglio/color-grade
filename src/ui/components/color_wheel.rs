use std::rc::Rc;
use std::sync::{Arc, OnceLock};

use anyhow::Context as _;
use gpui_kit::component::*;
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;

use crate::color::hsv;
use crate::trace::TraceEvent;
use crate::ui::get_theme;

use super::ResizeSensitive;

const BACKGROUND_SIZE: usize = 512;

/// Since GPUI does not support draw circle gradient.
/// We draw it once and reuseit during the whole process life span.
static BACKGROUND: OnceLock<Arc<RenderImage>> = OnceLock::new();

pub struct ColorWheel {
    id: SharedString,
    /// (x, y) where x, y < 1.0
    value: [f32; 2],
    dragging: bool,
    bounds: Option<Bounds<Pixels>>,
    background: Arc<RenderImage>,
    on_change: Option<Rc<dyn Fn([f32; 2], &mut Window, &mut App)>>,
}

impl ColorWheel {
    pub fn new(id: impl Into<SharedString>, initial: [f32; 2], _cx: &mut Context<Self>) -> Self {
        let background = BACKGROUND.get_or_init(|| draw_background()).clone();
        Self {
            id: id.into(),
            value: initial,
            dragging: false,
            bounds: None,
            background,
            on_change: None,
        }
    }

    pub fn set_value(&mut self, value: [f32; 2], cx: &mut Context<Self>) {
        let value = clamp(value);
        if self.value != value {
            self.value = value;
            cx.notify();
        }
    }

    fn update_from_position(
        &mut self,
        position: Point<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(bounds) = self.bounds else { return };
        let radius_on_screen = f32::from(bounds.size.width.min(bounds.size.height)) / 2.0;
        if radius_on_screen <= 0.0 {
            return;
        }
        let center = bounds.center();
        let value = clamp([
            f32::from(position.x - center.x) / radius_on_screen,
            f32::from(position.y - center.y) / radius_on_screen,
        ]);
        if value != self.value {
            self.value = value;
            if let Some(on_change) = &self.on_change {
                on_change(value, window, cx);
            }
            cx.notify();
        }
    }

    pub fn on_change(mut self, cb: impl Fn([f32; 2], &mut Window, &mut App) + 'static) -> Self {
        self.on_change = Some(Rc::new(cb));
        self
    }
}

#[derive(Clone)]
struct WheelDrag;

impl Render for ColorWheel {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = get_theme(cx);
        let this = cx.weak_entity();
        div()
            .id(format!("color-wheel-{}", self.id))
            .child(
                ResizeSensitive::new()
                    .on_resize(move |bounds, _window, cx| {
                        log_if_err!(
                            this.update(cx, |this, cx| {
                                if this.bounds != Some(bounds) {
                                    this.bounds = Some(bounds);
                                    cx.notify();
                                }
                            })
                            .context("Failed to update bounds size for ColorWheel")
                        );
                    })
                    .child(img(self.background.clone()).size_full())
                    .when_some(self.bounds.map(|b| b.size), |this, size| {
                        // Point
                        let radius = f32::from(size.width.min(size.height)) / 2.0;
                        let x = f32::from(size.width) / 2.0 + self.value[0] * radius;
                        let y = f32::from(size.height) / 2.0 + self.value[1] * radius;
                        this.child(
                            div()
                                .absolute()
                                .left(px(x - 6.0))
                                .top(px(y - 6.0))
                                .size(px(12.0))
                                .rounded_full()
                                .border_2()
                                .border_color(rgb(0x000000)),
                        )
                    }),
            )
            .on_drag(WheelDrag, |_id, _point, _window, cx| cx.new(|_| Empty))
            .on_drag_move(
                cx.listener(|this, event: &DragMoveEvent<WheelDrag>, window, cx| {
                    this.update_from_position(event.event.position, window, cx);
                }),
            )
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|this, _event, _window, cx| {
                    this.dragging = false;
                    cx.notify();
                }),
            )
            .on_mouse_up_out(
                MouseButton::Left,
                cx.listener(|this, _e: &MouseUpEvent, _window, cx| {
                    this.dragging = false;
                    cx.notify();
                }),
            )
    }
}

fn draw_background() -> Arc<RenderImage> {
    let mut trace = TraceEvent::new("Color Wheel bg picture draw");
    const HALF: f32 = BACKGROUND_SIZE as f32 / 2.0;
    let mut bgra = image::RgbaImage::new(BACKGROUND_SIZE as u32, BACKGROUND_SIZE as u32);

    for j in 0..BACKGROUND_SIZE {
        for i in 0..BACKGROUND_SIZE {
            let x = (i as f32 + 0.5 - HALF) / HALF;
            let y = (j as f32 + 0.5 - HALF) / HALF;
            let radius = (x * x + y * y).sqrt();

            let pixel = if radius > 1.0 {
                image::Rgba([0, 0, 0, 0])
            } else {
                let (h, s) = hsv::offset_to_hue_sat([x, y]);
                let [r, g, b] = hsv::hsv_to_rgb(h, s, 1.0);
                // Anti-alias
                let alpha = ((1.0 - radius) * HALF).clamp(0.0, 1.0);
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

    let res = Arc::new(RenderImage::new(vec![image::Frame::new(bgra)]));
    trace.mark("Print Finished");
    trace.print();
    res
}

fn clamp(v: [f32; 2]) -> [f32; 2] {
    let len = (v[0] * v[0] + v[1] * v[1]).sqrt();
    if len > 1.0 {
        [v[0] / len, v[1] / len]
    } else {
        v
    }
}
