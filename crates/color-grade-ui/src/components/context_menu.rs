use std::collections::HashMap;
use std::rc::Rc;

use gpui::*;

struct ContextMenu {
    position: Point<Pixels>,
    builder: Rc<dyn Fn(ContextMenuHandle, &mut Window, &mut App) -> AnyElement + 'static>,
}

#[derive(Default)]
struct ContextMenuForWindow {
    open: Option<ContextMenu>,
}

impl ContextMenuForWindow {
    fn close(&mut self, cx: &mut Context<Self>) {
        if self.open.take().is_some() {
            cx.notify();
        }
    }
}

impl Render for ContextMenuForWindow {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let Some(open) = self.open.as_ref() else {
            return div().into_any_element();
        };
        let position = open.position;
        let handle = ContextMenuHandle { state: cx.entity() };
        let content = (open.builder)(handle, window, cx);
        let viewport = window.viewport_size();
        let state = cx.entity();

        deferred(
            anchored().position(point(px(0.), px(0.))).child(
                div()
                    .relative()
                    .w(viewport.width)
                    .h(viewport.height)
                    .child(
                        div()
                            .id("context-menu-dismiss")
                            .absolute()
                            .inset_0()
                            .occlude()
                            .on_mouse_down(MouseButton::Left, {
                                let state = state.clone();
                                move |_event, _window, cx| {
                                    state.update(cx, |state, cx| state.close(cx))
                                }
                            })
                            .on_mouse_down(MouseButton::Right, {
                                let state = state.clone();
                                move |_event, _window, cx| {
                                    state.update(cx, |state, cx| state.close(cx))
                                }
                            }),
                    )
                    .child(
                        div()
                            .absolute()
                            .left(position.x)
                            .top(position.y)
                            .child(content),
                    ),
            ),
        )
        .into_any_element()
    }
}

#[derive(Clone)]
pub struct ContextMenuHandle {
    state: Entity<ContextMenuForWindow>,
}

impl ContextMenuHandle {
    pub fn close(&self, cx: &mut App) {
        self.state.update(cx, |state, cx| state.close(cx));
    }
}

#[derive(Default)]
struct ContextMenuStates(HashMap<AnyWindowHandle, Entity<ContextMenuForWindow>>);

impl Global for ContextMenuStates {}

fn get_state_for_window(window: AnyWindowHandle, cx: &mut App) -> Entity<ContextMenuForWindow> {
    if !cx.has_global::<ContextMenuStates>() {
        cx.set_global(ContextMenuStates::default());
    }
    if let Some(state) = cx.global::<ContextMenuStates>().0.get(&window) {
        return state.clone();
    }
    let state = cx.new(|_| ContextMenuForWindow::default());
    cx.global_mut::<ContextMenuStates>()
        .0
        .insert(window, state.clone());
    state
}

#[derive(IntoElement)]
pub struct ContextMenuLayer;

impl ContextMenuLayer {
    pub fn new() -> Self {
        Self
    }
}

impl RenderOnce for ContextMenuLayer {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        div().child(get_state_for_window(window.window_handle(), cx))
    }
}

pub trait ContextMenuWindowExt {
    fn open_context_menu(
        &mut self,
        cx: &mut App,
        position: Point<Pixels>,
        build: impl Fn(ContextMenuHandle, &mut Window, &mut App) -> AnyElement + 'static,
    );
}

impl ContextMenuWindowExt for Window {
    fn open_context_menu(
        &mut self,
        cx: &mut App,
        position: Point<Pixels>,
        build: impl Fn(ContextMenuHandle, &mut Window, &mut App) -> AnyElement + 'static,
    ) {
        let state = get_state_for_window(self.window_handle(), cx);
        state.update(cx, |state, cx| {
            state.open = Some(ContextMenu {
                position,
                builder: Rc::new(build),
            });
            cx.notify();
        });
    }
}
