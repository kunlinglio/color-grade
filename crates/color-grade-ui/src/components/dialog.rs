use std::collections::HashMap;
use std::rc::Rc;
use std::time::Duration;

use gpui::prelude::FluentBuilder;
use gpui::*;
use gpui_base::StyledExt;
use uuid::Uuid;

use crate::get_theme;

use super::{Button, ScrollArea, Text};

const ALERT_SIZE: Size<Pixels> = Size {
    width: px(400.),
    height: px(250.),
};

pub struct Alert {
    id: Uuid,
    title: SharedString,
    description: Option<SharedString>,
    ok_text: SharedString,
    cancel_text: Option<SharedString>,
    on_ok: Option<Rc<dyn Fn(&mut Window, &mut App) -> bool>>,
    scroll_handle: ScrollHandle,
}

impl Alert {
    pub fn new() -> Self {
        Self {
            id: Uuid::new_v4(),
            title: SharedString::default(),
            description: None,
            ok_text: "OK".into(),
            cancel_text: None,
            on_ok: None,
            scroll_handle: ScrollHandle::default(),
        }
    }
    pub fn title(mut self, title: impl Into<SharedString>) -> Self {
        self.title = title.into();
        self
    }

    pub fn description(mut self, description: impl Into<SharedString>) -> Self {
        self.description = Some(description.into());
        self
    }

    pub fn show_cancel(mut self, text: impl Into<SharedString>) -> Self {
        self.cancel_text = Some(text.into());
        self
    }

    pub fn ok_text(mut self, text: impl Into<SharedString>) -> Self {
        self.ok_text = text.into();
        self
    }

    pub fn on_ok(mut self, handler: impl Fn(&mut Window, &mut App) -> bool + 'static) -> Self {
        self.on_ok = Some(Rc::new(handler));
        self
    }
}

fn render_alert(alert: &Alert, cx: &mut App, on_close: Rc<dyn Fn(&mut Window, &mut App)>) -> Div {
    let theme = get_theme(cx);
    let on_ok = alert.on_ok.clone();
    let confirm = move |window: &mut Window, cx: &mut App| {
        on_ok.as_ref().map_or(true, |on_ok| on_ok(window, cx))
    };
    div()
        .v_flex()
        .gap_2()
        .p_4()
        .pt_3p5()
        .bg(theme.colors.background.surface)
        .child(Text::new(alert.title.clone()).title())
        .when_some(alert.description.clone(), |this, description| {
            this.child(
                ScrollArea::new(alert.scroll_handle.clone())
                    .id("alert-scrollbar")
                    .flex_1()
                    .min_h_0()
                    .child(
                        div()
                            .id("alert-description")
                            .size_full()
                            .track_scroll(&alert.scroll_handle)
                            .overflow_y_scroll()
                            .child(Text::new(description).content()),
                    ),
            )
        })
        .child(
            div()
                .flex()
                .justify_end()
                .gap_4()
                .when_some(alert.description.clone(), |this, description| {
                    this.child(
                        Button::new("alert-copy")
                            .normal()
                            .min_w(px(60.))
                            .child("Copy")
                            .on_click(move |_, _, cx| {
                                cx.write_to_clipboard(ClipboardItem::new_string(
                                    description.to_string(),
                                ))
                            }),
                    )
                    .child(div().flex_1())
                })
                .when_some(alert.cancel_text.clone(), |this, text| {
                    let close = on_close.clone();
                    this.child(
                        Button::new("alert-cancel")
                            .normal()
                            .min_w(px(60.))
                            .bg(theme.colors.background.elevated)
                            .child(text.clone())
                            .on_click(move |_, window, cx| close(window, cx)),
                    )
                })
                .child(
                    Button::new("alert-ok")
                        .min_w(px(60.))
                        .primary()
                        .child(alert.ok_text.clone())
                        .on_click({
                            let confirm = confirm.clone();
                            let close = on_close.clone();
                            move |_, window, cx| {
                                if confirm(window, cx) {
                                    close(window, cx);
                                }
                            }
                        }),
                ),
        )
}

/// Alerts waiting to be shown in a window. They are shown one at a time, oldest first.
#[derive(Default)]
struct DialogQueue {
    alerts: Vec<Alert>,
    /// The front alert is playing its exit animation.
    closing: bool,
}

impl DialogQueue {
    fn dismiss(&mut self, cx: &mut Context<Self>) {
        if self.closing || self.alerts.is_empty() {
            return;
        }
        self.closing = true;
        cx.notify();
        cx.spawn(async move |this, cx| {
            cx.background_executor()
                .timer(Duration::from_millis(200))
                .await;
            this.update(cx, |this, cx| {
                this.alerts.remove(0);
                this.closing = false;
                cx.notify();
            })
            .ok();
        })
        .detach();
    }
}

impl Render for DialogQueue {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let Some(alert) = self.alerts.first() else {
            return div().into_any_element();
        };
        let theme = get_theme(cx);
        let closing = self.closing;
        let animation_id = alert.id;
        let queue = cx.entity();
        let panel = render_alert(
            alert,
            cx,
            Rc::new(move |_, cx| {
                queue.update(cx, |queue, cx| queue.dismiss(cx));
            }),
        )
        .w(ALERT_SIZE.width)
        .h(ALERT_SIZE.height)
        .rounded(theme.radii.panel)
        .shadow_lg()
        .relative()
        .with_animation(
            format!(
                "alert-panel-{animation_id}-{}",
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
                    .relative()
                    .flex()
                    .items_center()
                    .justify_center()
                    .w(viewport.width)
                    .h(viewport.height)
                    .occlude()
                    .child(
                        div()
                            .absolute()
                            .inset_0()
                            .bg(black().alpha(0.65))
                            .with_animation(
                                format!(
                                    "alert-backdrop-{animation_id}-{}",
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

#[derive(Default)]
struct DialogQueues(HashMap<AnyWindowHandle, Entity<DialogQueue>>);

impl Global for DialogQueues {}

fn get_queue_for_window(window: AnyWindowHandle, cx: &mut App) -> Entity<DialogQueue> {
    if !cx.has_global::<DialogQueues>() {
        cx.set_global(DialogQueues::default());
    }
    if let Some(queue) = cx.global::<DialogQueues>().0.get(&window) {
        return queue.clone();
    }
    let queue = cx.new(|_| DialogQueue::default());
    cx.global_mut::<DialogQueues>()
        .0
        .insert(window, queue.clone());
    queue
}

/// Draws the alerts queued for the current window above all of its content.
#[derive(IntoElement)]
pub struct DialogLayer;

impl DialogLayer {
    pub fn new() -> Self {
        Self
    }
}

impl RenderOnce for DialogLayer {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        div().child(get_queue_for_window(window.window_handle(), cx))
    }
}

pub trait DialogWindowExt {
    fn show_alert(&mut self, cx: &mut App, build: impl FnOnce() -> Alert);
}

impl DialogWindowExt for Window {
    fn show_alert(&mut self, cx: &mut App, build: impl FnOnce() -> Alert) {
        let queue = get_queue_for_window(self.window_handle(), cx);
        queue.update(cx, |queue, cx| {
            queue.alerts.push(build());
            cx.notify();
        });
    }
}

pub trait DialogAppExt {
    fn show_alert_window(&mut self, build: impl FnOnce() -> Alert);
}

impl DialogAppExt for App {
    fn show_alert_window(&mut self, build: impl FnOnce() -> Alert) {
        let options = WindowOptions {
            window_bounds: Some(WindowBounds::centered(None, ALERT_SIZE, self)),
            titlebar: None,
            focus: true,
            kind: WindowKind::PopUp,
            ..Default::default()
        };
        let alert = build();
        let open_task = self.open_window(options, |_window: &mut Window, app| {
            app.new(|_| AlertWindow(alert))
        });
        self.spawn(async move |_cx| {
            if let Err(e) = open_task.await {
                error!("Failed to open alert window: {e:#}");
            }
        })
        .detach();
    }
}

struct AlertWindow(Alert);

impl Render for AlertWindow {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        render_alert(&self.0, cx, Rc::new(|window, _| window.remove_window())).size_full()
    }
}
