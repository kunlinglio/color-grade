use gpui::prelude::FluentBuilder;
use gpui::*;

use super::Button;

#[derive(IntoElement)]
pub struct Popover {
    id: ElementId,
    trigger: Button,
    content: Box<dyn FnOnce(&App) -> AnyElement>,
    anchor: Anchor,
    offset: Pixels,
}

impl Popover {
    pub fn new(
        id: impl Into<ElementId>,
        trigger: Button,
        content: impl FnOnce(&App) -> AnyElement + 'static,
    ) -> Self {
        Self {
            id: id.into(),
            trigger,
            content: Box::new(content),
            anchor: Anchor::TopLeft,
            offset: px(0.),
        }
    }

    pub fn anchor(mut self, anchor: Anchor) -> Self {
        self.anchor = anchor;
        self
    }

    pub fn offset(mut self, offset: Pixels) -> Self {
        self.offset = offset;
        self
    }
}

impl RenderOnce for Popover {
    fn render(self, window: &mut Window, app: &mut App) -> impl IntoElement {
        let open = window.use_keyed_state((self.id.clone(), "open"), app, |_, _| false);
        let (trigger_x, trigger_y, offset) = match self.anchor {
            Anchor::TopLeft => (0.0, 1.0, point(px(0.), self.offset)),
            Anchor::TopCenter => (0.5, 1.0, point(px(0.), self.offset)),
            Anchor::TopRight => (1.0, 1.0, point(px(0.), self.offset)),
            Anchor::BottomLeft => (0.0, 0.0, point(px(0.), -self.offset)),
            Anchor::BottomCenter => (0.5, 0.0, point(px(0.), -self.offset)),
            Anchor::BottomRight => (1.0, 0.0, point(px(0.), -self.offset)),
            Anchor::LeftCenter => (1.0, 0.5, point(self.offset, px(0.))),
            Anchor::RightCenter => (0.0, 0.5, point(-self.offset, px(0.))),
        };
        let content = (*open.read(app)).then(|| (self.content)(app));
        let viewport = window.viewport_size();

        div()
            .id(self.id)
            .relative()
            .child(self.trigger.on_click({
                let open = open.clone();
                move |_, _, app| {
                    open.update(app, |open, cx| {
                        *open = !*open;
                        cx.notify();
                    });
                }
            }))
            .when_some(content, |root, content| {
                root.child(deferred(
                    anchored().position(point(px(0.), px(0.))).child(
                        div()
                            .id("dismiss")
                            .w(viewport.width)
                            .h(viewport.height)
                            .occlude()
                            .on_any_mouse_down(move |_, _, app| {
                                app.stop_propagation();
                                open.update(app, |open, cx| {
                                    *open = false;
                                    cx.notify();
                                });
                            }),
                    ),
                ))
                .child(
                    div()
                        .absolute()
                        .left(relative(trigger_x))
                        .top(relative(trigger_y))
                        .size(px(0.))
                        .child(deferred(
                            anchored()
                                .anchor(self.anchor)
                                .offset(offset)
                                .snap_to_window()
                                .child(
                                    div()
                                        .id("content")
                                        .flex_none()
                                        .role(Role::Dialog)
                                        .occlude()
                                        .child(content),
                                ),
                        )),
                )
            })
    }
}
