use std::collections::VecDeque;
use std::rc::Rc;

use anyhow::Context as _;
use gpui::*;

use super::{Overlay, Overlayable, WindowRoot};

const DIALOG_SIZE: Size<Pixels> = Size {
    width: px(400.),
    height: px(250.),
};

pub trait Dialog: 'static {
    fn id(&self) -> ElementId;
    fn render(&self, app: &mut App, close: Rc<dyn Fn(&mut Window, &mut App)>) -> Div;
}

pub(super) struct DialogWindow {
    content: Box<dyn Dialog>,
    on_close: Rc<dyn Fn(&mut Window, &mut App)>,
}

impl Overlayable for DialogWindow {
    fn id(&self) -> ElementId {
        self.content.id()
    }

    fn dismiss(&self) -> bool {
        false
    }

    fn render_window(&self, _window: &mut Window, cx: &mut App) -> AnyElement {
        self.render_content(cx)
            .w(DIALOG_SIZE.width)
            .h(DIALOG_SIZE.height)
            .into_any_element()
    }
}

impl DialogWindow {
    fn render_content(&self, cx: &mut App) -> Div {
        self.content.render(cx, self.on_close.clone())
    }
}

impl Render for DialogWindow {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.render_content(cx).size_full().into_any_element()
    }
}

/// Alerts waiting to be shown in a window. They are shown one at a time, oldest first.
pub(super) struct DialogQueue {
    dialogs: VecDeque<DialogWindow>,
    layer: Entity<Overlay<DialogWindow>>,
}

impl DialogQueue {
    pub(super) fn new(cx: &mut Context<Self>) -> Self {
        let weak_this = cx.weak_entity();
        Self {
            dialogs: VecDeque::new(),
            layer: cx.new(|_cx| {
                Overlay::new(move |_window, cx| {
                    log_if_err!(
                        weak_this
                            .update(cx, |this, cx| {
                                this.show_next_if_needed(cx);
                            })
                            .context("failed to show next in dialog queue")
                    );
                })
            }),
        }
    }

    pub(super) fn layer(&self) -> Entity<Overlay<DialogWindow>> {
        self.layer.clone()
    }

    fn push<D: Dialog + 'static>(&mut self, dialog: D, cx: &mut Context<Self>) {
        let weak_layer = self.layer.downgrade();
        let dialog_window = DialogWindow {
            content: Box::new(dialog),
            on_close: Rc::new(move |_window, cx| {
                log_if_err!(
                    weak_layer
                        .update(cx, |this, cx| {
                            this.close(cx);
                        })
                        .context("failed to close overlay layer")
                );
            }),
        };
        self.dialogs.push_back(dialog_window);
        self.show_next_if_needed(cx);
    }

    fn show_next_if_needed(&mut self, cx: &mut Context<Self>) {
        if self.layer.read(cx).is_showing() {
            return;
        }
        let Some(dialog_window) = self.dialogs.pop_front() else {
            return;
        };
        self.layer.update(cx, move |this, cx| {
            this.open(dialog_window);
            cx.notify();
        });
        cx.notify();
    }
}

pub trait DialogWindowExt {
    fn show_dialog<D: Dialog + 'static>(&mut self, cx: &mut App, build: impl FnOnce() -> D);
}

impl DialogWindowExt for Window {
    /// Show the alert inside current window
    fn show_dialog<D: Dialog + 'static>(&mut self, cx: &mut App, build: impl FnOnce() -> D) {
        let window_root = self.root::<WindowRoot>().flatten();
        if let Some(window_root) = window_root {
            // Current window has installed dialog queue
            // Push it into dialog queue
            window_root.update(cx, |this, cx| {
                this.dialog_queue.update(cx, |queue, cx| {
                    let dialog = build();
                    queue.push(dialog, cx);
                });
            })
        } else {
            // Not installed
            // Open a standalone window
            cx.show_dialog_window(build);
        }
    }
}

pub trait DialogAppExt {
    /// Show the dialog inside a standalone window
    fn show_dialog_window<D: Dialog + 'static>(&mut self, build: impl FnOnce() -> D);
}

impl DialogAppExt for App {
    fn show_dialog_window<D: Dialog + 'static>(&mut self, build: impl FnOnce() -> D) {
        let options = WindowOptions {
            window_bounds: Some(WindowBounds::centered(None, DIALOG_SIZE, self)),
            titlebar: None,
            focus: true,
            kind: WindowKind::PopUp,
            ..Default::default()
        };
        let dialog = build();
        let open_task = self.open_window(options, |_window: &mut Window, app| {
            app.new(|_| DialogWindow {
                content: Box::new(dialog),
                on_close: Rc::new(|window, _cx| {
                    window.remove_window();
                }),
            })
        });
        self.spawn(async move |_cx| {
            if let Err(e) = open_task.await {
                error!("Failed to open alert window: {e:#}");
            }
        })
        .detach();
    }
}
