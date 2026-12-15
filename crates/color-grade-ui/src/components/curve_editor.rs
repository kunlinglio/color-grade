use std::rc::Rc;

use anyhow::Context as _;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use color_grade_core::math::spline;
use crate::{Theme, get_theme};

use super::ResizeSensitive;

#[derive(Clone, Copy)]
struct CurveDrag {
    source: EntityId,
    point: Option<usize>,
}

/// A single-channel curve graph
pub struct CurveEditor {
    points: Vec<spline::CurvePoint>,
    curve_color: Rgba,
    /// Index of the point being dragged, tracked across reordering
    dragging: Option<usize>,
    bounds: Option<Bounds<Pixels>>,
    on_change: Option<Rc<dyn Fn(Vec<spline::CurvePoint>, &mut Window, &mut App)>>,
}

impl CurveEditor {
    pub fn new(
        points: Vec<spline::CurvePoint>,
        curve_color: Rgba,
        _cx: &mut Context<Self>,
    ) -> Self {
        Self {
            points,
            curve_color,
            dragging: None,
            bounds: None,
            on_change: None,
        }
    }

    pub fn on_change(
        mut self,
        cb: impl Fn(Vec<spline::CurvePoint>, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_change = Some(Rc::new(cb));
        self
    }

    pub fn set_points(&mut self, points: Vec<spline::CurvePoint>, cx: &mut Context<Self>) {
        self.points = points;
        cx.notify();
    }

    /// Convert a window-space pointer position into normalized curve space
    fn to_local(&self, position: Point<Pixels>) -> Option<[f32; 2]> {
        let b = self.bounds?;
        if f32::from(b.size.width) <= 0.0 || f32::from(b.size.height) <= 0.0 {
            return None;
        }
        let x = (f32::from(position.x - b.origin.x) / f32::from(b.size.width)).clamp(0.0, 1.0);
        let y =
            (1.0 - f32::from(position.y - b.origin.y) / f32::from(b.size.height)).clamp(0.0, 1.0);
        Some([x, y])
    }

    fn move_point(&mut self, idx: usize, local: [f32; 2]) -> usize {
        let nx = if idx == 0 {
            0.0
        } else if idx == self.points.len() - 1 {
            1.0
        } else {
            local[0].clamp(0.0, 1.0)
        };
        let ny = local[1].clamp(0.0, 1.0);
        self.points[idx] = [nx, ny];

        // Swap with neighbors to keep x monotonically increasing
        let mut idx = idx;
        while idx > 0 && self.points[idx][0] < self.points[idx - 1][0] {
            self.points.swap(idx, idx - 1);
            idx -= 1;
        }
        while idx + 1 < self.points.len() && self.points[idx][0] > self.points[idx + 1][0] {
            self.points.swap(idx, idx + 1);
            idx += 1;
        }
        idx
    }

    fn emit_change(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(cb) = &self.on_change {
            cb(self.points.clone(), window, cx);
        }
    }
}

impl Render for CurveEditor {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let this = cx.weak_entity();
        let entity_id = cx.entity_id();
        let points = self.points.clone();
        let theme = get_theme(cx);
        let curve_color = self.curve_color;
        let point_color = theme.colors.text.primary;
        let dragging = self.dragging;

        div()
            .id("curve-editor")
            .relative()
            .size_full()
            .bg(theme.colors.background.elevated)
            .rounded(theme.radii.large)
            .cursor_pointer()
            // Draw background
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
                            .context("Failed to update CurveEditor bounds")
                        );
                    })
                    .child(
                        div()
                            .relative()
                            .size_full()
                            .child(draw_grid(theme).absolute().inset_0())
                            .child(
                                draw_splide(curve_color, points.clone())
                                    .absolute()
                                    .inset_0(),
                            ),
                    ),
            )
            // Draw handlers
            .when_some(self.bounds, |on, bounds| {
                let w = f32::from(bounds.size.width);
                let h = f32::from(bounds.size.height);
                const HANDLE_SIZE: f32 = 8.0;
                on.children(
                    points
                        .iter()
                        .enumerate()
                        .map(|(idx, p)| {
                            div()
                                .id(format!("curve-point-{idx}"))
                                .absolute()
                                .left(px(p[0] * w - HANDLE_SIZE / 2.0))
                                .top(px((1.0 - p[1]) * h - HANDLE_SIZE / 2.0))
                                .size(px(HANDLE_SIZE))
                                .occlude()
                                .cursor_pointer()
                                .on_drag(
                                    CurveDrag {
                                        source: entity_id,
                                        point: Some(idx),
                                    },
                                    |_value, _point, _window, cx| cx.new(|_| Empty),
                                )
                                .on_mouse_down(
                                    MouseButton::Right,
                                    cx.listener(move |this, _event, window, cx| {
                                        if this.points.len() <= 2 {
                                            return;
                                        }
                                        this.points.remove(idx);
                                        this.emit_change(window, cx);
                                        cx.notify();
                                    }),
                                )
                                .rounded_full()
                                .bg(if dragging == Some(idx) {
                                    theme.colors.accent
                                } else {
                                    point_color
                                })
                        })
                        .collect::<Vec<_>>(),
                )
            })
            // Click empty area to create a new point
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, event: &MouseDownEvent, window, cx| {
                    // Only fires on empty space: point handles `occlude()` the background behind them.
                    let Some(local) = this.to_local(event.position) else {
                        return;
                    };
                    this.points.push([local[0], local[1]]);
                    this.points.sort_by(|a, b| a[0].total_cmp(&b[0]));
                    // Select new added point automatically
                    let new_idx = this
                        .points
                        .iter()
                        .position(|p| p[0] == local[0] && p[1] == local[1]);
                    this.dragging = new_idx;
                    this.emit_change(window, cx);
                    cx.notify();
                }),
            )
            // Drag on empty space: gives the "click empty then drag the new
            // point" gesture an active drag to attach to.
            .on_drag(
                CurveDrag {
                    source: entity_id,
                    point: None,
                },
                |_value, _point, _window, cx| cx.new(|_| Empty),
            )
            .on_drag_move(
                cx.listener(|this, event: &DragMoveEvent<CurveDrag>, window, cx| {
                    let drag = *event.drag(cx);
                    if drag.source != cx.entity_id() {
                        return;
                    }
                    let idx = this.dragging.or(drag.point).unwrap();
                    let Some(local) = this.to_local(event.event.position) else {
                        return;
                    };
                    let new_idx = this.move_point(idx, local);
                    this.dragging = Some(new_idx);
                    this.emit_change(window, cx);
                    cx.notify();
                }),
            )
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|this, _e: &MouseUpEvent, _w, cx| {
                    this.dragging = None;
                    cx.notify();
                }),
            )
            .on_mouse_up_out(
                MouseButton::Left,
                cx.listener(|this, _e: &MouseUpEvent, _w, cx| {
                    this.dragging = None;
                    cx.notify();
                }),
            )
    }
}

fn draw_grid(theme: Theme) -> Canvas<()> {
    let grid_color = theme.colors.border.subtle;
    let diag_color = theme.colors.text.hint;
    canvas(
        |_, _, _| (),
        move |bounds, _, window, _cx| {
            let to_px = |x: f32, y: f32| {
                point(
                    bounds.origin.x + px(x * f32::from(bounds.size.width)),
                    bounds.origin.y + px((1.0 - y) * f32::from(bounds.size.height)),
                )
            };

            // Grid
            let mut grid = PathBuilder::stroke(px(1.0));
            for fraction in [0.25, 0.5, 0.75] {
                grid.move_to(to_px(fraction, 0.0));
                grid.line_to(to_px(fraction, 1.0));
                grid.move_to(to_px(0.0, fraction));
                grid.line_to(to_px(1.0, fraction));
            }
            if let Ok(p) = grid.build() {
                window.paint_path(p, grid_color);
            }

            // Diagonal reference (identity)
            let mut diag = PathBuilder::stroke(px(1.0));
            diag.move_to(to_px(0.0, 0.0));
            diag.line_to(to_px(1.0, 1.0));
            if let Ok(p) = diag.build() {
                window.paint_path(p, diag_color);
            }
        },
    )
}

fn draw_splide(curve_color: Rgba, points: Vec<spline::CurvePoint>) -> Canvas<()> {
    canvas(
        |_, _, _| (),
        move |bounds, _, window, _cx| {
            let to_px = |x: f32, y: f32| {
                point(
                    bounds.origin.x + px(x * f32::from(bounds.size.width)),
                    bounds.origin.y + px((1.0 - y) * f32::from(bounds.size.height)),
                )
            };

            const DRAW_POINT: usize = 256;

            // PCHIP curve
            assert!(points.len() >= 2);
            let tangents = spline::fc_tangents(&points);
            let mut path = PathBuilder::stroke(px(2.0));
            for i in 0..=DRAW_POINT {
                let x = i as f32 / DRAW_POINT as f32;
                let pt = to_px(x, spline::hermite(&points, &tangents, x));
                if i == 0 {
                    path.move_to(pt);
                } else {
                    path.line_to(pt);
                }
            }
            if let Ok(p) = path.build() {
                window.paint_path(p, curve_color);
            }
        },
    )
}
