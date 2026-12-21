use std::collections::VecDeque;
use std::sync::Arc;
use std::time::Duration;

use anyhow::Context as _;
use gpui::prelude::FluentBuilder;
use gpui::*;
use gpui_base::StyledExt as _;
use strum::EnumIter;

use color_grade_core::diagnostics::TraceEvent;
use color_grade_core::render::{OutputColorSpace, RenderedFrame};
use color_grade_core::settings::{Backend, SettingsStore};

use crate::assets::AppIcon;
use crate::components::{
    Button, Icon, Loading, PopupButton, ResizeSensitive, SelectOption, Sparkline, Text,
};
use crate::get_theme;

use super::editor::Editor;

const LATENCY_HISTORY_LEN: usize = 30;

#[derive(Clone)]
struct MonitorDrag;

#[derive(Clone, Copy, PartialEq, Eq, EnumIter)]
enum OutputSpaceOption {
    DisplayP3,
    ACEScct,
}

impl SelectOption for OutputSpaceOption {
    fn id(self) -> &'static str {
        match self {
            Self::DisplayP3 => "monitor-output-space-display-p3",
            Self::ACEScct => "monitor-output-space-acescct",
        }
    }

    fn display(self, _app: &App) -> impl IntoElement {
        Text::new(match self {
            Self::DisplayP3 => "Display P3",
            Self::ACEScct => "ACEScct",
        })
        .content()
    }
}

impl OutputSpaceOption {
    fn from_color_space(space: OutputColorSpace) -> Self {
        match space {
            OutputColorSpace::DisplayP3 => Self::DisplayP3,
            OutputColorSpace::ACEScct => Self::ACEScct,
        }
    }

    fn to_color_space(self) -> OutputColorSpace {
        match self {
            Self::DisplayP3 => OutputColorSpace::DisplayP3,
            Self::ACEScct => OutputColorSpace::ACEScct,
        }
    }
}

pub struct Monitor {
    viewport: Option<Bounds<Pixels>>,
    state: MonitorState,
    output_space_popup: Entity<PopupButton<OutputSpaceOption>>,
    backend: Backend,
}

enum MonitorState {
    Inactive,
    Active {
        _listen_frame_task: Task<()>,
        editor: Entity<Editor>,
        frame_state: FrameState,
        latency_history: VecDeque<Duration>,
    },
}

enum FrameState {
    /// FIXME: Now we do not store the loading media, so if user open one media and
    ///        open another media before it loaded, the loading icon will be covered
    ///        until second media decoded. That's not correct.
    Loading,
    Ready {
        frame: Arc<RenderImage>,
        frame_size: (usize, usize),
        /// For monitor stats
        latency: Duration,
        output_transform: String,

        // States for moving and zooming
        /// The relative zoom to the piecutre.
        /// Real zoon = fit_scale * zoom
        zoom: f32,
        /// View center -> Frame center
        pan: Point<Pixels>,
        last_cursor: Option<Point<Pixels>>,
    },
}

impl FrameState {
    fn ready(
        frame: Arc<RenderImage>,
        frame_size: (usize, usize),
        output_transform: String,
    ) -> Self {
        Self::Ready {
            frame,
            frame_size,
            latency: Duration::ZERO,
            output_transform,
            zoom: 1.0,
            pan: Point::default(),
            last_cursor: None,
        }
    }
    fn loading() -> Self {
        Self::Loading
    }
}

impl Monitor {
    pub fn new_empty(cx: &mut Context<Self>) -> Self {
        let this = cx.weak_entity();
        let theme = get_theme(cx);
        let output_space_popup = cx.new(|cx| {
            let mut button = PopupButton::new("monitor-output-space")
                .min_width(px(106.))
                .height(px(26.))
                .bg(theme.colors.background.surface)
                .tooltip("Output color space")
                .on_select_changed(move |space: OutputSpaceOption, _window, app| {
                    log_if_err!(
                        this.update(app, |monitor, cx| {
                            let editor = match &monitor.state {
                                MonitorState::Active { editor, .. } => editor.clone(),
                                MonitorState::Inactive => return,
                            };
                            let mut option = editor.read(cx).get_render_option();
                            option.output_color_space = Some(space.to_color_space());
                            if let Err(e) =
                                editor.update(cx, |editor, _cx| editor.update_render_option(option))
                            {
                                warn!("Failed to update output color space: {e:#}");
                            }
                            cx.notify();
                        })
                        .context("Failed to update output color space in Monitor")
                    );
                });
            button.set_selected(Some(OutputSpaceOption::DisplayP3), cx);
            button
        });
        Monitor {
            viewport: None,
            state: MonitorState::Inactive,
            output_space_popup,
            backend: Backend::default(),
        }
    }

    pub(super) fn close(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let previous = std::mem::replace(&mut self.state, MonitorState::Inactive);
        if let MonitorState::Active {
            frame_state: FrameState::Ready { frame, .. },
            ..
        } = previous
        {
            log_if_err!(
                window
                    .drop_image(frame)
                    .context("Failed to drop frame texture in Monitor")
            );
        }
        cx.notify();
    }

    pub fn open(
        &mut self,
        frame_rx: async_channel::Receiver<(Arc<RenderedFrame>, TraceEvent)>,
        editor: Entity<Editor>,
        backend: Backend,
        cx: &mut Context<Self>,
        window: &mut Window,
    ) {
        self.backend = backend;
        let _listen_frame_task = cx.spawn(async move |this, cx| {
            // Subscribe to the render stream.
            while let Ok((frame, mut trace)) = frame_rx.recv().await {
                trace.mark("Queue in monitor channel and UI task queue");
                let output_transform = trace
                    .get_string_param("monitor_output_transform")
                    .unwrap_or("unknown")
                    .to_owned();
                log_if_err!(
                    this.update_in(cx, |monitor, window, cx| {
                        monitor.apply_buffer(window, frame, output_transform);
                        trace.mark("Apply frame to monitor state");
                        monitor.set_render_latency(trace.total());
                        trace.print();
                        cx.notify();
                    })
                    .context("Failed to apply rendered frame to Monitor")
                );
            }
        });
        let output_space =
            OutputSpaceOption::from_color_space(editor.read(cx).effective_output_color_space());
        self.output_space_popup.update(cx, |button, cx| {
            button.set_selected(Some(output_space), cx);
        });
        let previous = std::mem::replace(
            &mut self.state,
            MonitorState::Active {
                _listen_frame_task,
                editor,
                frame_state: FrameState::loading(),
                latency_history: VecDeque::with_capacity(LATENCY_HISTORY_LEN),
            },
        );
        if let MonitorState::Active {
            frame_state: FrameState::Ready { frame, .. },
            ..
        } = previous
        {
            log_if_err!(
                window
                    .drop_image(frame)
                    .context("Failed to drop old frame texture in Monitor")
            );
        };
        cx.notify();
    }

    fn apply_buffer(
        &mut self,
        window: &mut Window,
        new_frame: Arc<RenderedFrame>,
        output_transform: String,
    ) {
        let size = new_frame.size();
        let new_frame = Arc::new(RenderImage::new(vec![image::Frame::new(
            new_frame.to_image(),
        )]));
        let MonitorState::Active { frame_state, .. } = &mut self.state else {
            return;
        };
        if let FrameState::Ready {
            frame,
            frame_size,
            output_transform: frame_output_transform,
            ..
        } = frame_state
        {
            let previous = std::mem::replace(frame, new_frame);
            // `RenderImage::new` assigns a fresh id every frame, and `paint_image`
            // uploads it to the window's sprite atlas, which never evicts tiles.
            // Drop the previous image's tile or every rendered frame leaks GPU memory.
            log_if_err!(
                window
                    .drop_image(previous)
                    .context("Failed to drop old frame texture in Monitor")
            );
            *frame_size = size;
            *frame_output_transform = output_transform;
        } else {
            *frame_state = FrameState::ready(new_frame, size, output_transform);
        }
    }

    fn set_render_latency(&mut self, latency: Duration) {
        let MonitorState::Active {
            frame_state: FrameState::Ready { latency: slot, .. },
            latency_history,
            ..
        } = &mut self.state
        else {
            return;
        };
        *slot = latency;
        if latency_history.len() == LATENCY_HISTORY_LEN {
            latency_history.pop_front();
        }
        latency_history.push_back(latency);
    }

    fn drag_move(&mut self, event: &DragMoveEvent<MonitorDrag>, cx: &mut Context<Self>) {
        let MonitorState::Active {
            frame_state: FrameState::Ready {
                pan, last_cursor, ..
            },
            ..
        } = &mut self.state
        else {
            return;
        };
        let cur_cursor = event.event.position;
        let Some(last_cursor) = last_cursor else {
            *last_cursor = Some(cur_cursor);
            return;
        };
        *pan += cur_cursor - *last_cursor;
        *last_cursor = cur_cursor;
        cx.notify();
    }

    fn drag_finish(&mut self) {
        let MonitorState::Active {
            frame_state: FrameState::Ready { last_cursor, .. },
            ..
        } = &mut self.state
        else {
            return;
        };
        *last_cursor = None;
    }

    fn zoom_at(&mut self, cursor: Point<Pixels>, factor: f32) {
        let MonitorState::Active {
            frame_state: FrameState::Ready { zoom, pan, .. },
            ..
        } = &mut self.state
        else {
            return;
        };
        if *zoom <= 0. {
            return;
        }
        let Some(viewport) = &self.viewport else {
            warn!("Zoom Monitor before prepaint, ignore it");
            return;
        };
        // scroll point in view coordinate
        let scroll_point = point(
            cursor.x - viewport.origin.x - viewport.size.width / 2.,
            cursor.y - viewport.origin.y - viewport.size.height / 2.,
        );

        let new_zoom = (*zoom * factor).clamp(0.2, 1000.0);
        let ratio = new_zoom / *zoom;

        *pan = point(
            scroll_point.x - (scroll_point.x - pan.x) * ratio,
            scroll_point.y - (scroll_point.y - pan.y) * ratio,
        );
        *zoom = new_zoom;
    }

    fn fit_scale(&self) -> Option<f32> {
        let MonitorState::Active {
            frame_state: FrameState::Ready { frame_size, .. },
            ..
        } = &self.state
        else {
            return None;
        };
        let (w, h) = *frame_size;
        let viewport = &self.viewport?;
        Some(
            (f32::from(viewport.size.width) / w as f32)
                .min(f32::from(viewport.size.height) / h as f32),
        )
    }

    fn fit(&mut self, cx: &mut Context<Self>) {
        let MonitorState::Active {
            frame_state: FrameState::Ready { zoom, pan, .. },
            ..
        } = &mut self.state
        else {
            return;
        };
        *zoom = 1.0;
        *pan = Point::default();
        cx.notify();
    }
}

impl Render for Monitor {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = get_theme(cx);
        let show_stats = *SettingsStore::get_settings().show_monitor_stats.value();
        let backend = serde_json::to_value(self.backend)
            .ok()
            .and_then(|value| value.as_str().map(str::to_owned))
            .unwrap_or_default();
        let this = cx.weak_entity();
        div()
            .id("monitor-viewport")
            .relative()
            .size_full()
            .pb_1()
            .overflow_hidden()
            // we do not need any drag ghost, so construct a empty entity
            .on_drag(MonitorDrag, |_id, _point, _window, cx| cx.new(|_| Empty))
            .on_drag_move(cx.listener(
                |this, event: &DragMoveEvent<MonitorDrag>, _window, cx| {
                    this.drag_move(event, cx);
                },
            ))
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|this, _event, _window, _cx| {
                    this.drag_finish();
                }),
            )
            .on_mouse_up_out(
                MouseButton::Left,
                cx.listener(|this, _event, _window, _cx| this.drag_finish()),
            )
            .on_scroll(cx.listener(|this, event: &ScrollEvent, _window, cx| {
                match event.delta {
                    ScrollDelta::Lines(delta) | ScrollDelta::Pages(delta) => {
                        // wheel scrolling: zoom
                        this.zoom_at(event.position, (delta.y * 0.15).exp());
                    }
                    ScrollDelta::Pixels(delta) => {
                        // touch pad scroll
                        if event.modifiers.secondary(cx) {
                            // CMD/Ctrl + scroll: zooms
                            let dy = f32::from(delta.y);
                            this.zoom_at(event.position, (dy * 0.003).exp());
                        } else {
                            // move
                            if let MonitorState::Active {
                                frame_state: FrameState::Ready { pan, .. },
                                ..
                            } = &mut this.state
                            {
                                *pan += delta;
                            }
                        }
                    }
                }
                cx.notify();
            }))
            .on_pinch(cx.listener(|this, event: &PinchEvent, _window, cx| {
                this.zoom_at(event.position, 1.0 + event.delta);
                cx.notify();
            }))
            .child(match &self.state {
                    MonitorState::Inactive => div()
                        .size_full()
                        .v_flex()
                        .flex_1()
                        .w_full()
                        .items_center()
                        .justify_center()
                        .gap_2()
                        .child(
                            Icon::new(AppIcon::ImagePlus)
                                .text_color(theme.colors.text.secondary)
                                .size(px(50.)),
                        )
                        .child(Text::new("Open a media to start editing.").content())
                        .into_any_element(),
                    MonitorState::Active {
                        frame_state: FrameState::Loading { .. },
                        ..
                    } => div()
                        .size_full()
                        .flex()
                        .items_center()
                        .justify_center()
                        .child(Loading::new().size(px(50.)))
                        .into_any_element(),
                    MonitorState::Active {
                        editor,
                        latency_history,
                        frame_state:
                            FrameState::Ready {
                                frame,
                                frame_size,
                                latency,
                                output_transform,
                                zoom,
                                pan,
                                ..
                            },
                        ..
                    } => {
                        let latency_history: Vec<f32> = latency_history
                            .iter()
                            .map(|duration| duration.as_secs_f32() * 1000.0)
                            .collect();
                        let render_option = editor.read(cx).get_render_option();
                        let media_name = editor.read(cx).get_selected_media().file_name();

                        let top_bar = div()
                            .flex()
                            .items_center()
                            .w_full()
                            .px(px(6.))
                            .py(px(6.))
                            .child(
                                // Left spacer balances the right controls so the
                                // media name stays centered.
                                div().flex_1(),
                            )
                            .child(
                                // Floating panel: media name
                                div().min_w_0().flex().justify_center().px_2().child(
                                    div()
                                        .h(px(26.))
                                        .max_w(px(420.))
                                        .p_2()
                                        .flex()
                                        .items_center()
                                        .rounded(theme.radii.medium)
                                        .bg(theme.colors.background.surface)
                                        .shadow_lg()
                                        .child(
                                            Text::new(media_name)
                                                .content()
                                                .min_w_0()
                                                .whitespace_nowrap()
                                                .overflow_hidden()
                                                .text_ellipsis_middle(),
                                        ),
                                ),
                            )
                            .child(
                                // Floating panel: bypass grading and output color space
                                div().flex_1().flex().justify_end().child(
                                    div()
                                        .flex()
                                        .h(px(26.))
                                        .items_center()
                                        .gap_2()
                                        .child(
                                            div()
                                                .shadow_lg()
                                                .rounded(theme.radii.medium)
                                                .overflow_hidden()
                                                .child(self.output_space_popup.clone()),
                                        )
                                        .child(
                                            div().shadow_lg().child(
                                                Button::new("monitor-bypass")
                                                    .normal()
                                                    .p_1()
                                                    .bg(theme.colors.background.surface)
                                                    .tooltip(if render_option.bypass {
                                                        "Enable grading"
                                                    } else {
                                                        "Bypass grading"
                                                    })
                                                    .on_click({
                                                        let editor = editor.clone();
                                                        let this = this.clone();
                                                        move |_evt, _window, app| {
                                                            let mut option = editor
                                                                .read(app)
                                                                .get_render_option();
                                                            option.bypass = !option.bypass;
                                                            log_if_err!(
                                                                editor
                                                                    .update(app, |editor, _cx| editor
                                                                        .update_render_option(
                                                                            option
                                                                        ))
                                                                    .context(
                                                                        "Failed to update render option"
                                                                    )
                                                            );
                                                            log_if_err!(
                                                                this.update(app, |_this, cx| cx
                                                                    .notify())
                                                                    .context(
                                                                        "Failed to notify Monitor after updating render option"
                                                                    )
                                                            );
                                                        }
                                                    })
                                                    .child(if render_option.bypass {
                                                        Icon::new(AppIcon::Palette)
                                                            .size(px(18.))
                                                            .text_color(
                                                                theme.colors.text.secondary,
                                                            )
                                                            .into_any_element()
                                                    } else {
                                                        // GPUI's icon only support single color,
                                                        // so we use img here
                                                        img(AppIcon::ColorfulPalette.asset_path())
                                                            .size(px(18.))
                                                            .into_any_element()
                                                    }),
                                            ),
                                        ),
                                ),
                            );

                        let viewport_area = ResizeSensitive::new()
                            .relative()
                            .flex_1()
                            .min_h_0()
                            .w_full()
                            .on_resize({
                                let this = this.clone();
                                move |bounds, _window, app| {
                                    log_if_err!(
                                        this.update(app, |this, cx| {
                                            if this.viewport != Some(bounds) {
                                                this.viewport = Some(bounds);
                                                cx.notify();
                                            }
                                        })
                                        .context("Failed to update Monitor viewport size")
                                    );
                                }
                            })
                            .child({
                                let fit_scale = self.fit_scale().unwrap_or(1.0);
                                // frame width, height in view
                                let (w, h) = (
                                    px(frame_size.0 as f32 * *zoom * fit_scale),
                                    px(frame_size.1 as f32 * *zoom * fit_scale),
                                );
                                if let Some(viewport) = self.viewport {
                                    img(frame.clone())
                                        .absolute()
                                        .left(viewport.size.width / 2. - w / 2. + pan.x)
                                        .top(viewport.size.height / 2. - h / 2. + pan.y)
                                        .w(w)
                                        .h(h)
                                        .into_any_element()
                                } else {
                                    div().into_any_element()
                                }
                            });

                        div()
                            .relative()
                            .size_full()
                            .child(
                                // Main viewport
                                div()
                                    .size_full()
                                    .v_flex()
                                    .child(deferred(top_bar))
                                    .child(viewport_area),
                            )
                            .when(show_stats, |this| {
                                this.child(
                                    // Floating panel: monitor stats
                                    div()
                                        .absolute()
                                        .left(px(6.))
                                        .top(px(6.))
                                        .p_1p5()
                                        .rounded(theme.radii.large)
                                        .bg(rgba(0x00000093))
                                        .v_flex()
                                        .gap_0p5()
                                        .child(
                                            Text::new("Monitor Stats").subtitle()
                                        )
                                        .child(
                                            Sparkline::new(latency_history)
                                                .capacity(LATENCY_HISTORY_LEN)
                                                .w(px(180.))
                                                .h(px(40.))
                                        )
                                        .child(
                                            Text::new(SharedString::from(format!(
                                                "Latency: {:.1} ms",
                                                latency.as_secs_f64() * 1000.0
                                            )))
                                            .content(),
                                        )
                                        .child(
                                            Text::new(SharedString::from(format!(
                                                "Resolution: {} × {}",
                                                frame_size.0, frame_size.1
                                            )))
                                            .content(),
                                        )
                                        .child(
                                            Text::new(SharedString::from(format!(
                                                "Backend: {backend}"
                                            )))
                                            .content(),
                                        )
                                        .child(
                                            Text::new(SharedString::from(format!(
                                                "Output: {output_transform}"
                                            )))
                                            .content(),
                                        )
                                )
                            })
                            .child(
                                // Floating panel: Fit button
                                div()
                                    .absolute()
                                    .bottom(px(6.))
                                    .h(px(26.))
                                    .right(px(6.))
                                    .shadow_lg()
                                    .child(
                                        Button::new("monitor-fit-screen")
                                            .normal()
                                            .p_1()
                                            .bg(theme.colors.background.surface)
                                            .tooltip("Fit to screen")
                                            .on_click({
                                                let this = this.clone();
                                                move |_evt, _window, app| {
                                                    log_if_err!(
                                                        this.update(app, |this, cx| {
                                                            this.fit(cx);
                                                        })
                                                        .context("Failed to fit view in Monitor")
                                                    );
                                                }
                                            })
                                            .child(Icon::new(AppIcon::Maximize).size(px(18.))),
                                    ),
                            )
                            .into_any_element()
                    }
                })
    }
}
