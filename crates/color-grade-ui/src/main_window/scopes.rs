use std::sync::Arc;

use anyhow::Context as _;
use gpui::*;
use gpui_base::StyledExt as _;
use strum::EnumIter;

use crate::assets::AppIcon;
use crate::components::{HorizontalSelect, Icon, ResizeSensitive, SelectOption, Text};
use crate::get_theme;
use color_grade_core::diagnostics::TraceEvent;
use color_grade_core::render::{RenderedFrame, ScopeGraph};

use super::editor::Editor;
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
            Self::BrightnessHistogram => Icon::new(AppIcon::ChartColumn),
            Self::RGBHistogram => Icon::new(AppIcon::ChartColumnIncreasing),
            Self::Vectorscope => Icon::new(AppIcon::CircleDotDashed),
            Self::Waveform => Icon::new(AppIcon::ZodiacAquarius),
        }
    }

    fn tooltip(self) -> Option<&'static str> {
        Some(match self {
            Self::BrightnessHistogram => "Brightness histogram",
            Self::RGBHistogram => "RGB histogram",
            Self::Vectorscope => "Vectorscope",
            Self::Waveform => "Waveform",
        })
    }
}

pub struct Scopes {
    chosen: ChosenScope,
    waveform: Option<Arc<RenderImage>>,
    vectorscope: Option<Arc<RenderImage>>,
    y_histogram: Option<Arc<RenderImage>>,
    rgb_histogram: Option<Arc<RenderImage>>,

    state: ScopeState,
    gram_size: Option<(usize, usize)>,
}

enum ScopeState {
    Inactive,
    Active {
        _listen_task: Option<Task<()>>,
        editor: Entity<Editor>,
    },
}

impl Scopes {
    pub fn new_empty() -> Self {
        Scopes {
            waveform: None,
            vectorscope: None,
            y_histogram: None,
            rgb_histogram: None,
            chosen: ChosenScope::Waveform,
            state: ScopeState::Inactive,
            gram_size: None,
        }
    }

    pub(super) fn close(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.state = ScopeState::Inactive;
        for image in [
            self.waveform.take(),
            self.vectorscope.take(),
            self.y_histogram.take(),
            self.rgb_histogram.take(),
        ]
        .into_iter()
        .flatten()
        {
            log_if_err!(
                window
                    .drop_image(image)
                    .context("Failed to drop scope texture in Scopes")
            );
        }
        cx.notify();
    }

    pub fn open(
        &mut self,
        scope_receiver: async_channel::Receiver<(ScopeGraph, TraceEvent)>,
        editor: Entity<Editor>,
        cx: &mut Context<Self>,
        window: &Window,
    ) {
        let _listen_task = Some(cx.spawn_in(window, async move |this, cx| {
            while let Ok((graph, mut trace)) = scope_receiver.recv().await {
                trace.mark("Queue in scope channel and UI task queue");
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
        self.state = ScopeState::Active {
            _listen_task,
            editor,
        };
        if let Some((new_w, new_h)) = self.gram_size {
            self.request_update_gram(new_w, new_h, cx);
        };
        cx.notify();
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

    fn request_update_gram(&mut self, new_w: usize, new_h: usize, cx: &mut Context<Self>) {
        let ScopeState::Active { editor, .. } = &self.state else {
            return;
        };
        let mut trace = TraceEvent::new("Scope Render");
        trace.set_param("trigger", "resize");
        editor.read_with(cx, |editor, _cx| editor.resize_scope(new_w, new_h, trace));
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
                                    .update(app, |this, cx| {
                                        let new_w = usize::from(bounds.size.width.round());
                                        let new_h = usize::from(bounds.size.height.round());
                                        let new_size = Some((new_w, new_h));
                                        if this.gram_size != new_size {
                                            this.gram_size = new_size;
                                            this.request_update_gram(new_w, new_h, cx);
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
