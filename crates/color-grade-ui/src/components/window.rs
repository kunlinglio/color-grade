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

pub fn find_window<View: 'static>(
    app: &App,
    mut predicate: impl FnMut(&View, &App) -> bool,
) -> Option<WindowHandle<WindowRoot>> {
    app.windows().into_iter().find_map(|handle| {
        let root_handle = handle.downcast::<WindowRoot>()?;
        let matches = root_handle
            .read_with(app, |root, app| {
                root.content::<View>()
                    .is_some_and(|view| predicate(view.read(app), app))
            })
            .unwrap_or(false);
        matches.then_some(root_handle)
    })
}

pub fn is_activated_window<View: 'static>(
    app: &mut App,
    predicate: impl FnMut(&View, &App) -> bool,
) -> bool {
    let Some(handle) = find_window(app, predicate) else {
        return false;
    };
    let _ = handle.update(app, |_root, window, _app| window.activate_window());
    true
}
