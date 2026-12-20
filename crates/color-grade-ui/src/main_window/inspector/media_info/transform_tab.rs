use std::cell::Cell;
use std::rc::Rc;
use std::sync::Arc;

use gpui::*;

use crate::components::{PopupButton, SelectOption, SliderRange, SliderWithField, Text};
use color_grade_core::media::Media;
use color_grade_core::render::{CropRect, MediaTransform, Rotation};

use super::super::{Inspector, single_line_item};

impl SelectOption for Rotation {
    fn id(self) -> &'static str {
        match self {
            Self::None => "transform-rotation-0",
            Self::Deg90 => "transform-rotation-90",
            Self::Deg180 => "transform-rotation-180",
            Self::Deg270 => "transform-rotation-270",
        }
    }

    fn display(self, _app: &App) -> impl IntoElement {
        Text::new(format!("{}°", self.degrees())).content()
    }
}

pub(super) struct TransformTab {
    current: Rc<Cell<MediaTransform>>,
    size: (u32, u32),
    rotation: Entity<PopupButton<Rotation>>,
    crop_left: Entity<SliderWithField>,
    crop_right: Entity<SliderWithField>,
    crop_top: Entity<SliderWithField>,
    crop_bottom: Entity<SliderWithField>,
}

impl TransformTab {
    pub(super) fn new(
        media: Arc<Media>,
        transform: MediaTransform,
        cx: &mut Context<Inspector>,
        window: &mut Window,
    ) -> Self {
        let (w, h) = media.size.unwrap_or((0, 0));
        let current = Rc::new(Cell::new(transform));
        let this = cx.weak_entity();

        let rotation = {
            let current = current.clone();
            let this = this.clone();
            let initial = transform.rotation;
            cx.new(move |cx| {
                let mut button = PopupButton::new("transform-rotation")
                    .min_width(px(72.))
                    .tooltip("Rotation")
                    .on_select_changed(move |rotation, window, app| {
                        log_if_err!(this.update(app, |this, cx| {
                            let mut t = current.get();
                            t.rotation = rotation;
                            current.set(t);
                            let Some(editor) = this.editor() else {
                                return;
                            };
                            if let Err(e) = editor.update(cx, |s, _cx| s.update_transform(t)) {
                                warn!("Failed to apply rotation: {:#}", e);
                                if let Some(panel) = this.panel_mut() {
                                    panel.sync(&editor, window, cx);
                                }
                            }
                        }));
                    });
                button.set_selected(Some(initial), cx);
                button
            })
        };

        let (crop_left, crop_right, crop_top, crop_bottom) =
            build_sliders_from(&transform, w, h, current.clone(), this, window, cx);
        Self {
            current,
            size: (w, h),
            rotation,
            crop_left,
            crop_right,
            crop_top,
            crop_bottom,
        }
    }

    pub(super) fn sync(
        &mut self,
        media: Arc<Media>,
        transform: MediaTransform,
        cx: &mut Context<Inspector>,
        window: &mut Window,
    ) {
        let (w, h) = media.size.unwrap_or((16384, 16384));
        self.current.set(transform);
        self.rotation
            .update(cx, |b, cx| b.set_selected(Some(transform.rotation), cx));

        if (w, h) != self.size {
            self.size = (w, h);
            let (crop_left, crop_right, crop_top, crop_bottom) = build_sliders_from(
                &transform,
                w,
                h,
                self.current.clone(),
                cx.weak_entity(),
                window,
                cx,
            );
            self.crop_left = crop_left;
            self.crop_right = crop_right;
            self.crop_top = crop_top;
            self.crop_bottom = crop_bottom;
            return;
        }

        let rect = rect_from_transform(&transform, w, h);
        self.crop_left
            .update(cx, |s, cx| s.set_value(rect.x as f32, window, cx));
        self.crop_right.update(cx, |s, cx| {
            s.set_value((rect.x + rect.width) as f32, window, cx)
        });
        self.crop_top
            .update(cx, |s, cx| s.set_value(rect.y as f32, window, cx));
        self.crop_bottom.update(cx, |s, cx| {
            s.set_value((rect.y + rect.height) as f32, window, cx)
        });
    }

    pub(super) fn render(&self) -> impl IntoIterator<Item = AnyElement> {
        [
            single_line_item("Rotation", self.rotation.clone()).into_any_element(),
            self.crop_left.clone().into_any_element(),
            self.crop_right.clone().into_any_element(),
            self.crop_top.clone().into_any_element(),
            self.crop_bottom.clone().into_any_element(),
        ]
    }
}

fn build_sliders_from(
    transform: &MediaTransform,
    w: u32,
    h: u32,
    current: Rc<Cell<MediaTransform>>,
    this: WeakEntity<Inspector>,
    window: &mut Window,
    cx: &mut Context<Inspector>,
) -> (
    Entity<SliderWithField>,
    Entity<SliderWithField>,
    Entity<SliderWithField>,
    Entity<SliderWithField>,
) {
    let rect = rect_from_transform(transform, w, h);
    let left = new_crop_slider(
        "Crop Left",
        rect.x as f32,
        0.0,
        w as f32,
        |r, v| {
            let right = r.x + r.width;
            let l = (v.round() as u32).min(right.saturating_sub(1));
            r.x = l;
            r.width = right - l;
        },
        current.clone(),
        w,
        h,
        this.clone(),
        window,
        cx,
    );
    let right = new_crop_slider(
        "Crop Right",
        (rect.x + rect.width) as f32,
        1.0,
        w as f32,
        |r, v| {
            let right = (v.round() as u32).max(r.x.saturating_add(1));
            r.width = right - r.x;
        },
        current.clone(),
        w,
        h,
        this.clone(),
        window,
        cx,
    );
    let top = new_crop_slider(
        "Crop Top",
        rect.y as f32,
        0.0,
        h as f32,
        |r, v| {
            let bottom = r.y + r.height;
            let t = (v.round() as u32).min(bottom.saturating_sub(1));
            r.y = t;
            r.height = bottom - t;
        },
        current.clone(),
        w,
        h,
        this.clone(),
        window,
        cx,
    );
    let bottom = new_crop_slider(
        "Crop Bottom",
        (rect.y + rect.height) as f32,
        1.0,
        h as f32,
        |r, v| {
            let bottom = (v.round() as u32).max(r.y.saturating_add(1));
            r.height = bottom - r.y;
        },
        current.clone(),
        w,
        h,
        this.clone(),
        window,
        cx,
    );
    (left, right, top, bottom)
}

fn new_crop_slider(
    label: &'static str,
    value: f32,
    min: f32,
    max: f32,
    update: impl Fn(&mut CropRect, f32) + 'static,
    current: Rc<Cell<MediaTransform>>,
    w: u32,
    h: u32,
    this: WeakEntity<Inspector>,
    window: &mut Window,
    cx: &mut Context<Inspector>,
) -> Entity<SliderWithField> {
    cx.new(move |cx| {
        SliderWithField::new(
            label,
            value,
            SliderRange {
                min,
                max,
                step: 1.0,
            },
            move |value, window, app| {
                log_if_err!(this.update(app, |this, cx| {
                    let transform = current.get();
                    let mut rect = rect_from_transform(&transform, w, h);
                    update(&mut rect, value);
                    let transform = MediaTransform {
                        rotation: transform.rotation,
                        crop: crop_from_rect(rect, w, h),
                    };
                    current.set(transform);
                    let Some(editor) = this.editor() else {
                        return;
                    };
                    if let Err(e) = editor.update(cx, |s, _cx| s.update_transform(transform)) {
                        warn!("Failed to apply {label} transform: {e:#}");
                        if let Some(panel) = this.panel_mut() {
                            panel.sync(&editor, window, cx);
                        }
                    }
                }));
            },
            window,
            cx,
        )
    })
}

fn rect_from_transform(transform: &MediaTransform, w: u32, h: u32) -> CropRect {
    transform.crop.unwrap_or(CropRect {
        x: 0,
        y: 0,
        width: w,
        height: h,
    })
}

fn crop_from_rect(rect: CropRect, w: u32, h: u32) -> Option<CropRect> {
    if rect.x == 0 && rect.y == 0 && rect.width >= w && rect.height >= h {
        None
    } else {
        Some(rect)
    }
}
