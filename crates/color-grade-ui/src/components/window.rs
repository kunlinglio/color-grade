use gpui::*;
use gpui::{
    AnyView, App, AppContext, Context, Entity, Render, Task, Window, WindowHandle, WindowOptions,
};

use super::DialogQueue;
use super::context_menu::ContextMenuForWindow;

pub struct WindowRoot {
    view: AnyView,
    pub(super) dialog_queue: Entity<DialogQueue>,
    pub(super) context_menu: Entity<ContextMenuForWindow>,
}

impl WindowRoot {
    pub fn new(view: impl Into<AnyView>, cx: &mut Context<Self>) -> Self {
        Self {
            view: view.into(),
            dialog_queue: cx.new(|cx| DialogQueue::new(cx)),
            context_menu: cx.new(|_| ContextMenuForWindow::default()),
        }
    }

    pub(crate) fn content<V: 'static>(&self) -> Option<Entity<V>> {
        self.view.clone().downcast().ok()
    }
}

impl Render for WindowRoot {
    fn render(
        &mut self,
        _window: &mut gpui::Window,
        cx: &mut Context<Self>,
    ) -> impl gpui::prelude::IntoElement {
        div()
            .relative()
            .size_full()
            .child(self.view.clone())
            .child(self.dialog_queue.read(cx).layer())
            .child(self.context_menu.clone())
    }
}

pub fn open_window<V: 'static + Render>(
    app: &mut App,
    options: WindowOptions,
    build_root_view: impl FnOnce(&mut Window, &mut App) -> Entity<V> + 'static,
) -> Task<anyhow::Result<WindowHandle<WindowRoot>>> {
    app.open_window(options, |window, app| {
        let view = build_root_view(window, app);
        app.new(move |cx| WindowRoot::new(view, cx))
    })
}
