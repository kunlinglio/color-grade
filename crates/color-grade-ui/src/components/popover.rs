use std::rc::Rc;

use gpui::prelude::FluentBuilder;
use gpui::*;
use gpui_base::StyledExt;

use super::Button;

#[derive(IntoElement)]
pub struct Popover {
    id: ElementId,
    trigger: Button,
    content: Box<dyn FnOnce(&App, Rc<dyn Fn(&mut App)>) -> AnyElement>,
    anchor: Anchor,
    offset: Pixels,
    style: StyleRefinement,
}

impl Popover {
    pub fn new(
        id: impl Into<ElementId>,
        trigger: Button,
        content: impl FnOnce(&App, Rc<dyn Fn(&mut App)>) -> AnyElement + 'static,
    ) -> Self {
        Self {
            id: id.into(),
            trigger,
            content: Box::new(content),
            anchor: Anchor::TopLeft,
            offset: px(0.),
            style: StyleRefinement::default(),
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

impl Styled for Popover {
    fn style(&mut self) -> &mut StyleRefinement {
        &mut self.style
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
        let close: Rc<dyn Fn(&mut App)> = {
            let open = open.clone();
            Rc::new(move |app| {
                open.update(app, |open, cx| {
                    if *open {
                        *open = false;
                        cx.notify();
                    }
                });
            })
        };
        let content = (*open.read(app)).then(|| (self.content)(app, close.clone()));
        let viewport = window.viewport_size();

        div()
            .id(self.id)
            .refine_style(&self.style)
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
                                close(app);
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
