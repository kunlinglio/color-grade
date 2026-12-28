use std::rc::Rc;
use std::time::Duration;

use OverlayState::Stale;
use gpui::{
    Animation, AnimationExt, AnyElement, App, Context, ElementId, InteractiveElement, IntoElement,
    ParentElement, Render, StatefulInteractiveElement, Styled, Task, Window, anchored, black,
    deferred, div, point, px,
};

use crate::theme::get_theme;

pub trait Overlayable: 'static + Sized {
    fn id(&self) -> ElementId;
    fn render_window(&self, window: &mut Window, cx: &mut App) -> AnyElement;
    /// This will be called when user click outside background.
    /// You can decide whether you want to respond this click.
    /// If you prefer do noting, return false;
    /// or else return true.
    fn dismiss(&self) -> bool;
}

pub struct Overlay<T: Overlayable> {
    state: OverlayState<T>,
    did_stale: Rc<dyn Fn(&mut Window, &mut App)>,
}

enum OverlayState<T: Overlayable> {
    /// Nothing is showed
    Stale,
    Active {
        content: T,
        /// Is some when the front popup is playing its closing animation
        close_task: Option<Task<()>>,
    },
}

impl<T: Overlayable> Overlay<T> {
    pub fn new(on_stale: impl Fn(&mut Window, &mut App) + 'static) -> Self {
        Self {
            state: Stale,
            did_stale: Rc::new(on_stale),
        }
    }

    pub fn open(&mut self, content: T) {
        self.state = OverlayState::Active {
            content,
            close_task: None,
        };
    }

    pub fn close(&mut self, cx: &mut Context<Self>) {
        let OverlayState::Active {
            content: _,
            close_task,
        } = &mut self.state
        else {
            return;
        };
        if close_task.is_some() {
            return;
        }
        let new_close_task = cx.spawn(async move |this, cx| {
            cx.background_executor()
                .timer(Duration::from_millis(200))
                .await;
            this.update_in(cx, |this, window, cx| {
                this.state = OverlayState::Stale;
                let on_stale = this.did_stale.clone();
                window.defer(cx, move |window, cx| on_stale(window, cx));
                cx.notify();
            })
            .ok();
        });
        *close_task = Some(new_close_task);
        cx.notify();
    }

    pub fn is_showing(&self) -> bool {
        matches!(self.state, OverlayState::Active { .. })
    }
}

impl<T: Overlayable> Render for Overlay<T> {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let OverlayState::Active {
            content,
            close_task,
        } = &mut self.state
        else {
            return div().into_any_element();
        };
        let closing = close_task.is_some();
        let id = content.id();
        let theme = get_theme(cx);
        let panel = div()
            .child(content.render_window(window, cx))
            .rounded(theme.radii.panel)
            .overflow_hidden()
            .shadow_lg()
            .relative()
            .occlude()
            .with_animation(
                format!(
                    "overlay-window-{id}-animation-{}",
                    if closing { "out" } else { "in" }
                ),
                Animation::new(Duration::from_millis(200)).with_easing(move |delta| {
                    if closing {
                        1.0 - delta
                    } else {
                        1.0 - (1.0 - delta)
                    }
                }),
                |this, delta| this.opacity(delta).top(px(-(1.0 - delta) * 12.0)),
            );
        let viewport = window.viewport_size();
        deferred(
            anchored().position(point(px(0.), px(0.))).child(
                div()
                    .id(format!("overlay-for-{id}"))
                    .relative()
                    .flex()
                    .items_center()
                    .justify_center()
                    .w(viewport.width)
                    .h(viewport.height)
                    .occlude()
                    .on_click(cx.listener(|this, _event, _window, cx| {
                        let OverlayState::Active { content, .. } = &this.state else {
                            return;
                        };
                        let should_close = content.dismiss();
                        if !should_close {
                            return;
                        }
                        this.close(cx);
                    }))
                    .child(
                        div()
                            .absolute()
                            .inset_0()
                            .bg(black().alpha(0.65))
                            .with_animation(
                                format!(
                                    "overlay-backdrop-{id}-animation-{}",
                                    if closing { "out" } else { "in" }
                                ),
                                Animation::new(Duration::from_millis(200)).with_easing(
                                    move |delta| {
                                        if closing {
                                            1.0 - delta
                                        } else {
                                            1.0 - (1.0 - delta)
                                        }
                                    },
                                ),
                                |this, delta| this.opacity(delta),
                            ),
                    )
                    .child(panel),
            ),
        )
        .into_any_element()
    }
}
