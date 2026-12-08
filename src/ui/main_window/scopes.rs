use std::sync::Arc;

use anyhow::Context as _;
use gpui_kit::assets::IconName;
use gpui_kit::component::*;
use gpui_kit::*;
use strum::EnumIter;

use crate::diagnostics::TraceEvent;
use crate::project::ProjectRuntimeHandler;
use crate::render::{BackendFrame, RenderedFrame, ScopeGraph};
use crate::task::FrameStream;
use crate::ui::components::{HorizontalSelect, ResizeSensitive, SelectOption, Text};
use crate::ui::get_theme;

use super::panel_header;

#[derive(Clone, Copy, PartialEq, Eq, EnumIter)]
enum ChosenScope {
    BrightnessHistogram,
    RGBHistogram,
    Vectorscope,
    Waveform,
}

impl SelectOption for ChosenScope {
    fn id(self) -> &'static str {
        match self {
            Self::BrightnessHistogram => "scope-brightness-histogram",
            Self::RGBHistogram => "scope-rgb-histogram",
            Self::Vectorscope => "scope-vectorscope",
            Self::Waveform => "scope-waveform",
        }
    }
    fn display(self, _app: &App) -> impl IntoElement {
        match self {
            Self::BrightnessHistogram => Icon::new(IconName::ChartColumn),
            Self::RGBHistogram => Icon::new(IconName::ChartColumnIncreasing),
            Self::Vectorscope => Icon::new(IconName::CircleDotDashed),
            Self::Waveform => Icon::new(IconName::ZodiacAquarius),
        }
    }
}

pub struct Scopes {
    waveform: Option<Arc<RenderImage>>,
    vectorscope: Option<Arc<RenderImage>>,
    y_histogram: Option<Arc<RenderImage>>,
    rgb_histogram: Option<Arc<RenderImage>>,

    // Used to re-request after resize
    gram_size: Option<(usize, usize)>,
    last_frame: Option<BackendFrame>,

    runtime: ProjectRuntimeHandler,

    chosen: ChosenScope,

    _frame_listen_task: Option<Task<()>>,
    _scope_update_task: Option<Task<()>>,
}

impl Scopes {
    pub fn new(cx: &mut Context<Self>, runtime: ProjectRuntimeHandler) -> Self {
        cx.spawn(async move |this, cx| {
            let Ok(runtime) = this.read_with(cx, |this, _cx| this.runtime.clone()) else {
                return;
            };
            let frame_stream = runtime.subscribe_frame_stream().await;
            let scope_stream = runtime.subscribe_scope().await;
            log_if_err!(
                this.update_in(cx, |scopes, window, cx| {
                    scopes.start(window, cx, frame_stream, scope_stream);
                })
                .context("Failed to start scope pipelines in Scopes")
            );
        })
        .detach();
        Scopes {
            waveform: None,
            vectorscope: None,
            y_histogram: None,
            rgb_histogram: None,
            gram_size: None,
            last_frame: None,
            runtime,
            chosen: ChosenScope::Waveform,
            _frame_listen_task: None,
            _scope_update_task: None,
        }
    }

    fn start(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
        mut frame_stream: FrameStream<(BackendFrame, Arc<RenderedFrame>, TraceEvent)>,
        mut scope_stream: FrameStream<(ScopeGraph, TraceEvent)>,
    ) {
        // Feed the scope pipeline with the latest backend frame.
        self._frame_listen_task = Some(cx.spawn_in(window, async move |this, cx| {
            while let Some((backend_frame, _, _)) = frame_stream.next_frame().await {
                let mut trace = TraceEvent::new("Scope Render");
                log_if_err!(
                    this.update(cx, move |this, _cx| {
                        trace.mark("Queue in Scopes task queue");
                        this.request_update_gram(backend_frame, trace);
                    })
                    .context("Failed to request a scope update for a new backend frame")
                );
            }
        }));

        // Display the latest scope graph.
        self._scope_update_task = Some(cx.spawn_in(window, async move |this, cx| {
            while let Some((graph, mut trace)) = scope_stream.next_frame().await {
                trace.mark("Queue in Scheduler publish channel and UI task queue");
                log_if_err!(
                    this.update_in(cx, move |scopes, window, cx| {
                        scopes.apply(graph, window);
                        trace.mark("Apply scope graph to Scopes");
                        trace.print();
                        cx.notify();
                    })
                    .context("Failed to apply the rendered scope graph to Scopes")
                );
            }
        }));
    }

    fn apply(&mut self, graph: ScopeGraph, window: &mut Window) {
        if let Some(previous) = self.waveform.replace(to_render_image(&graph.waveform)) {
            log_if_err!(
                window
                    .drop_image(previous)
                    .context("Failed to drop old scope texture in Scopes")
            );
        };
        if let Some(previous) = self
            .vectorscope
            .replace(to_render_image(&graph.vectorscope))
        {
            log_if_err!(
                window
                    .drop_image(previous)
                    .context("Failed to drop old scope texture in Scopes")
            );
        };
        if let Some(previous) = self
            .y_histogram
            .replace(to_render_image(&graph.y_histogram))
        {
            log_if_err!(
                window
                    .drop_image(previous)
                    .context("Failed to drop old scope texture in Scopes")
            );
        };
        if let Some(previous) = self
            .rgb_histogram
            .replace(to_render_image(&graph.rgb_histogram))
        {
            log_if_err!(
                window
                    .drop_image(previous)
                    .context("Failed to drop old scope texture in Scopes")
            );
        };
    }

    fn request_update_gram(&mut self, frame: BackendFrame, mut trace: TraceEvent) {
        self.last_frame = Some(frame.clone());
        let gram_size = self.gram_size;
        if let Some((w, h)) = gram_size {
            trace.set_param("gram_w", w);
            trace.set_param("gram_h", h);
            self.runtime.request_scope(frame, w, h, trace);
        } else {
            warn!("Get a new frame, but the view hasn't prianted, dropped it!")
        }
    }

    fn get_image_by_chosen(&self) -> &Option<Arc<RenderImage>> {
        match self.chosen {
            ChosenScope::BrightnessHistogram => &self.y_histogram,
            ChosenScope::RGBHistogram => &self.rgb_histogram,
            ChosenScope::Vectorscope => &self.vectorscope,
            ChosenScope::Waveform => &self.waveform,
        }
    }
}

fn to_render_image(frame: &RenderedFrame) -> Arc<RenderImage> {
    Arc::new(RenderImage::new(vec![image::Frame::new(frame.to_image())]))
}

impl Render for Scopes {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = get_theme(cx);
        let this = cx.weak_entity();
        let this_clone = this.clone();
        div()
            .v_flex()
            .size_full()
            .child(
                panel_header().child(Text::new("Scopes").title()).child(
                    HorizontalSelect::<ChosenScope>::new()
                        .select(self.chosen)
                        .on_select(move |scope, _window, app| {
                            log_if_err!(
                                this.update(app, |this, cx| {
                                    this.chosen = scope;
                                    cx.notify();
                                })
                                .context("Failed to switch the chosen scope view")
                            );
                        }),
                ),
            )
            .child(
                div().p_1().pt_0().v_flex().flex_1().min_h_0().child(
                    ResizeSensitive::new()
                        .v_flex()
                        .w_full()
                        .flex_1()
                        .min_h_0()
                        .on_resize(move |bounds, _window, app| {
                            log_if_err!(
                                this_clone
                                    .update(app, |this, _cx| {
                                        let new_gram_size = Some((
                                            usize::from(bounds.size.width.round()),
                                            usize::from(bounds.size.height.round()),
                                        ));
                                        if new_gram_size != this.gram_size {
                                            this.gram_size = new_gram_size;
                                            if let Some(frame) = &this.last_frame {
                                                let mut trace = TraceEvent::new("Scope Render");
                                                trace.set_param("trigger", "resize");
                                                this.request_update_gram(frame.clone(), trace);
                                            }
                                        }
                                    })
                                    .context("Failed to update Scopes viewport size")
                            );
                        })
                        .child(match self.get_image_by_chosen() {
                            Some(i) => img(i.clone())
                                .w_full()
                                .flex_1()
                                .min_h_0()
                                .object_fit(ObjectFit::Fill)
                                .rounded(theme.radii.medium)
                                .overflow_hidden()
                                .into_any_element(),
                            None => div().flex_1().into_any_element(),
                        }),
                ),
            )
    }
}
