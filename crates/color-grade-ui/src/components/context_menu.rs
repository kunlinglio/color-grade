use std::rc::Rc;

use gpui::*;

use super::WindowRoot;

struct ContextMenu {
    position: Point<Pixels>,
    builder: Rc<
        dyn Fn(Rc<dyn Fn(&mut Window, &mut App)>, &mut Window, &mut App) -> AnyElement + 'static,
    >,
}

#[derive(Default)]
pub(super) struct ContextMenuForWindow {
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
        let weak_state = cx.weak_entity();
        let close: Rc<dyn Fn(&mut Window, &mut App)> = Rc::new(move |_window, cx| {
            weak_state.update(cx, |state, cx| state.close(cx)).ok();
        });
        let content = (open.builder)(close.clone(), window, cx);
        let viewport = window.viewport_size();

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
                                let close = close.clone();
                                move |_event, window, cx| close(window, cx)
                            })
                            .on_mouse_down(MouseButton::Right, {
                                let close = close.clone();
                                move |_event, window, cx| close(window, cx)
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

pub trait ContextMenuWindowExt {
    fn open_context_menu(
        &mut self,
        cx: &mut App,
        position: Point<Pixels>,
        build: impl Fn(Rc<dyn Fn(&mut Window, &mut App)>, &mut Window, &mut App) -> AnyElement + 'static,
    );
}

impl ContextMenuWindowExt for Window {
    fn open_context_menu(
        &mut self,
        cx: &mut App,
        position: Point<Pixels>,
        build: impl Fn(Rc<dyn Fn(&mut Window, &mut App)>, &mut Window, &mut App) -> AnyElement + 'static,
    ) {
        let Some(Some(root)) = self.root::<WindowRoot>() else {
            warn!("open_context_menu called on a window without WindowRoot");
            return;
        };
        root.update(cx, |root, cx| {
            root.context_menu.update(cx, |state, cx| {
                state.open = Some(ContextMenu {
                    position,
                    builder: Rc::new(build),
                });
                cx.notify();
            });
        });
    }
}
