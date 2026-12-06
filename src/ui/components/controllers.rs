use std::rc::Rc;

use crate::ui::components::Icon;
use gpui_kit::IntoElement;
use gpui_kit::assets::IconName;
use gpui_kit::base::{CheckboxState, StyledExt};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;

use crate::ui::{Theme, get_theme};

#[derive(IntoElement)]
pub struct Button {
    id: ElementId,
    children: Vec<AnyElement>,
    style: StyleRefinement,
    on_click: Option<Rc<dyn Fn(&ClickEvent, &mut Window, &mut App)>>,
    preset: Option<ButtonPreset>,
    allow_propagation: bool,
}

enum ButtonPreset {
    Primary,
    Normal,
    Selected,
}

impl ButtonPreset {
    fn apply(self, button: gpui::base::Button, theme: &Theme) -> gpui::base::Button {
        match self {
            // Unselected controls stay transparent so they blend into whatever
            // surface they sit on, like a toolbar button.
            ButtonPreset::Normal => button
                .text_color(theme.colors.text.secondary)
                .hover(|s| s.bg(theme.colors.interactive.hover))
                .active(|s| s.bg(theme.colors.interactive.active)),
            ButtonPreset::Primary => button
                .bg(theme.colors.background.inverse)
                .text_color(theme.colors.text.inverse)
                .hover(|s| s.bg(theme.colors.interactive.inverse_hover))
                .active(|s| s.bg(theme.colors.interactive.inverse_active)),
            ButtonPreset::Selected => button
                .bg(theme.colors.background.selected)
                .text_color(theme.colors.text.secondary)
                .hover(|s| s.bg(theme.colors.interactive.selected_hover_and_active))
                .active(|s| s.bg(theme.colors.interactive.selected_hover_and_active)),
        }
    }
}

impl Button {
    pub fn new(id: impl Into<ElementId>) -> Self {
        Self {
            id: id.into(),
            children: Vec::new(),
            style: StyleRefinement::default(),
            on_click: None,
            preset: None,
            allow_propagation: false,
        }
    }
    pub fn allow_propagation(mut self) -> Self {
        self.allow_propagation = true;
        self
    }
    pub fn on_click(
        mut self,
        handler: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_click = Some(Rc::new(handler));
        self
    }
    /// Use the emphasized action variant.
    pub fn primary(mut self) -> Self {
        self.preset = Some(ButtonPreset::Primary);
        self
    }
    /// Use the neutral action variant.
    pub fn normal(mut self) -> Self {
        self.preset = Some(ButtonPreset::Normal);
        self
    }
    /// Use the selected variant.
    pub fn selected(mut self) -> Self {
        self.preset = Some(ButtonPreset::Selected);
        self
    }
}

impl Styled for Button {
    fn style(&mut self) -> &mut StyleRefinement {
        &mut self.style
    }
}

impl RenderOnce for Button {
    fn render(self, _window: &mut Window, app: &mut App) -> impl IntoElement {
        let theme = get_theme(app);
        let on_click = self.on_click.clone();
        let allow_propagation = self.allow_propagation;
        gpui_kit::base::Button::new(self.id)
            .text_size(theme.typography.content)
            .rounded(theme.radii.medium)
            .p_2()
            .focus_visible(|s| s.border_1().border_color(theme.colors.accent))
            // Consume pointer events so they don't bubble to an interactive
            // ancestor such as the title bar.
            .when(!allow_propagation, |button| {
                button.on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            })
            .children(self.children)
            .on_click(move |event, window, cx| {
                if let Some(on_click) = on_click.as_ref() {
                    if !allow_propagation {
                        cx.stop_propagation();
                    }
                    on_click(event, window, cx);
                };
            })
            .map(|button| match self.preset {
                None => button,
                Some(preset) => preset.apply(button, &theme),
            })
            .refine_style(&self.style)
    }
}

impl ParentElement for Button {
    fn extend(&mut self, elements: impl IntoIterator<Item = AnyElement>) {
        self.children.extend(elements)
    }
}

#[derive(IntoElement)]
pub struct CheckBox {
    id: ElementId,
    selected: bool,
    style: StyleRefinement,
    on_change: Option<Rc<dyn Fn(bool, &mut Window, &mut App)>>,
}

impl CheckBox {
    pub fn new(id: impl Into<ElementId>) -> Self {
        Self {
            id: id.into(),
            selected: false,
            style: StyleRefinement::default(),
            on_change: None,
        }
    }
    pub fn select(mut self) -> Self {
        self.selected = true;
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

        gpui_kit::base::Checkbox::new(self.id)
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
                                Icon::new(IconName::Check)
                                    .text_color(theme.colors.text.inverse)
                                    .size(theme.typography.content),
                            )
                        },
                    )),
            )
            .refine_style(&self.style)
    }
}
