use std::rc::Rc;

use crate::components::{Icon, Tooltip};
use gpui::IntoElement;
use gpui::prelude::FluentBuilder;
use gpui::*;
use gpui_base::{CheckboxState, StyledExt};

use crate::assets::AppIcon;
use crate::theme::get_theme;

#[derive(IntoElement)]
pub struct CheckBox {
    id: ElementId,
    selected: bool,
    style: StyleRefinement,
    on_change: Option<Rc<dyn Fn(bool, &mut Window, &mut App)>>,
    tooltip: Option<Tooltip>,
}

impl CheckBox {
    pub fn new(id: impl Into<ElementId>) -> Self {
        Self {
            id: id.into(),
            selected: false,
            style: StyleRefinement::default(),
            on_change: None,
            tooltip: None,
        }
    }
    pub fn select(mut self) -> Self {
        self.selected = true;
        self
    }
    pub fn tooltip(mut self, text: impl Into<SharedString>) -> Self {
        self.tooltip = Some(Tooltip::new(text));
        self
    }
    pub fn on_change(mut self, callback: impl Fn(bool, &mut Window, &mut App) + 'static) -> Self {
        self.on_change = Some(Rc::new(callback));
        self
    }
}

impl Styled for CheckBox {
    fn style(&mut self) -> &mut StyleRefinement {
        &mut self.style
    }
}

impl RenderOnce for CheckBox {
    fn render(self, _window: &mut Window, app: &mut App) -> impl IntoElement {
        let theme = get_theme(app);
        let checked = self.selected;
        let on_change = self.on_change.clone();
        let tooltip = self.tooltip;

        gpui_base::Checkbox::new(self.id)
            .checked(checked)
            .on_change(move |state, _event, window, app| {
                if let Some(cb) = on_change.as_ref() {
                    cb(state == CheckboxState::Checked, window, app);
                }
            })
            .rounded(theme.radii.small)
            .focus_visible(|style| {
                style
                    .border_1()
                    .border_color(theme.colors.accent)
                    .rounded(theme.radii.small)
            })
            .child(
                div()
                    .size_auto()
                    .flex()
                    .items_center()
                    .justify_center()
                    .border_1()
                    .rounded(theme.radii.small)
                    .bg(if checked {
                        theme.colors.accent
                    } else {
                        theme.colors.background.elevated
                    })
                    .border_color(if checked {
                        theme.colors.accent.into()
                    } else {
                        transparent_black()
                    })
                    .hover(move |style| {
                        style.bg(if checked {
                            theme.colors.accent
                        } else {
                            theme.colors.interactive.hover
                        })
                    })
                    .child(div().size(theme.typography.content).flex_none().when(
                        checked,
                        |element| {
                            element.child(
                                Icon::new(AppIcon::Check)
                                    .text_color(theme.colors.text.inverse)
                                    .size(theme.typography.content),
                            )
                        },
                    )),
            )
            .refine_style(&self.style)
            .map(|checkbox| match tooltip {
                Some(tooltip) => {
                    checkbox.tooltip(move |window, cx| tooltip.clone().build(window, cx))
                }
                None => checkbox,
            })
    }
}
