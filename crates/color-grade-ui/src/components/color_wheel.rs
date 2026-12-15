use std::rc::Rc;
use std::sync::{Arc, OnceLock};

use anyhow::Context as _;
use gpui_kit::base::InteractiveElementExt as _;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use color_grade_core::color::hsv;
use color_grade_core::diagnostics::TraceEvent;

use super::ResizeSensitive;

const BACKGROUND_SIZE: usize = 512;
const DRAG_SENSITIVITY: f32 = 0.25;

/// Since GPUI does not support draw circle gradient.
/// We draw it once and reuseit during the whole process life span.
static BACKGROUND: OnceLock<Arc<RenderImage>> = OnceLock::new();

struct WheelDrag {
    source: SharedString,
}

pub struct ColorWheel {
    id: SharedString,
    /// (x, y) where x, y < 1.0
    value: [f32; 2],
    dragging: bool,
    bounds: Option<Bounds<Pixels>>,
    background: Arc<RenderImage>,
    on_change: Option<Rc<dyn Fn([f32; 2], &mut Window, &mut App)>>,

    // Stats for drag
    /// Cursor position of the previous drag move, used to accumulate deltas.
    last_cursor: Option<Point<Pixels>>,
}

impl ColorWheel {
    pub fn new(id: impl Into<SharedString>, initial: [f32; 2], _cx: &mut Context<Self>) -> Self {
        let background = BACKGROUND.get_or_init(draw_background).clone();
        let value = clamp(initial);
        Self {
            id: id.into(),
            value,
            dragging: false,
            last_cursor: None,
            bounds: None,
            background,
            on_change: None,
        }
    }

    pub fn set_value(&mut self, value: [f32; 2], cx: &mut Context<Self>) {
        let clamp = clamp(value);
        if self.value != clamp {
            self.value = clamp;
            cx.notify();
        }
    }

    fn update_from_drag(
        &mut self,
        position: Point<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(bounds) = self.bounds else {
            return;
        };
        let radius = f32::from(bounds.size.width.min(bounds.size.height)) / 2.0;
        if radius <= 0.0 {
            return;
        }

        // First move of a gesture only records the origin of the delta.
        let Some(last_cursor) = self.last_cursor else {
            self.last_cursor = Some(position);
            self.dragging = true;
            cx.notify();
            return;
        };
        self.last_cursor = Some(position);

        let delta = position - last_cursor;
        let value = clamp([
            self.value[0] + f32::from(delta.x) / radius * DRAG_SENSITIVITY,
            self.value[1] + f32::from(delta.y) / radius * DRAG_SENSITIVITY,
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

impl Render for ColorWheel {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let this = cx.weak_entity();
        let drag = WheelDrag {
            source: self.id.clone(),
        };
        let value = self.value;

        div()
            .id(format!("color-wheel-{}", self.id))
            .cursor_pointer()
            .size_full()
            .child(
                ResizeSensitive::new()
                    .size_full()
                    .on_resize(move |bounds, _window, cx| {
                        log_if_err!(
                            this.update(cx, |this, cx| {
                                if this.bounds != Some(bounds) {
                                    this.bounds = Some(bounds);
                                    cx.notify();
                                }
                            })
                            .context("Failed to update bounds of ColorWheel")
                        );
                    })
                    .child(
                        div()
                            .relative()
                            .size_full()
                            .child(img(self.background.clone()).size_full())
                            // The handler
                            .when_some(self.bounds.map(|bounds| bounds.size), |this, size| {
                                const HANDLE_SIZE: f32 = 8.0;

                                let radius = f32::from(size.width.min(size.height)) / 2.0;
                                let x = f32::from(size.width) / 2.0 + value[0] * radius;
                                let y = f32::from(size.height) / 2.0 + value[1] * radius;
                                this.child(
                                    div()
                                        .absolute()
                                        .left(px(x - HANDLE_SIZE / 2.0))
                                        .top(px(y - HANDLE_SIZE / 2.0))
                                        .size(px(HANDLE_SIZE))
                                        .bg(white())
                                        .rounded_full()
                                        .shadow_sm(),
                                )
                            })
                            // Reference lines
                            .child(
                                div()
                                    .absolute()
                                    .inset_0()
                                    .child(
                                        div()
                                            .absolute()
                                            .left(relative(0.5))
                                            .top_0()
                                            .w(px(1.))
                                            .h_full()
                                            .bg(rgba(0xffffff55)),
                                    )
                                    .child(
                                        div()
                                            .absolute()
                                            .top(relative(0.5))
                                            .left_0()
                                            .h(px(1.))
                                            .w_full()
                                            .bg(rgba(0xffffff55)),
                                    ),
                            ),
                    ),
            )
            .on_drag(drag, |_id, _point, _window, cx| cx.new(|_| Empty))
            .on_drag_move(
                cx.listener(|this, event: &DragMoveEvent<WheelDrag>, window, cx| {
                    if event.drag(cx).source != this.id {
                        return;
                    }
                    this.update_from_drag(event.event.position, window, cx);
                }),
            )
            // Double-click resets the wheel to neutral.
            .on_double_click(cx.listener(|this, _event: &ClickEvent, window, cx| {
                if this.value == [0.0, 0.0] {
                    return;
                }
                this.value = [0.0, 0.0];
                this.last_cursor = None;
                this.dragging = false;
                if let Some(on_change) = &this.on_change {
                    on_change([0.0, 0.0], window, cx);
                }
                cx.notify();
            }))
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|this, _event: &MouseUpEvent, _window, cx| {
                    this.last_cursor = None;
                    this.dragging = false;
                    cx.notify();
                }),
            )
            .on_mouse_up_out(
                MouseButton::Left,
                cx.listener(|this, _event: &MouseUpEvent, _window, cx| {
                    this.last_cursor = None;
                    this.dragging = false;
                    cx.notify();
                }),
            )
    }
}

fn draw_background() -> Arc<RenderImage> {
    let mut trace = TraceEvent::new("Color Wheel bg picture first draw");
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
                let v = wheel_value(radius);
                let [r, g, b] = hsv::hsv_to_rgb(h, s, v);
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

#[inline(always)]
fn clamp(v: [f32; 2]) -> [f32; 2] {
    let len = (v[0] * v[0] + v[1] * v[1]).sqrt();
    if len > 1.0 {
        [v[0] / len, v[1] / len]
    } else {
        v
    }
}

#[inline(always)]
fn wheel_value(radius: f32) -> f32 {
    const MIN: f32 = 0.70;
    const GAMMA: f32 = 2.0;
    MIN + (1.0 - MIN) * radius.clamp(0.0, 1.0).powf(GAMMA)
}
