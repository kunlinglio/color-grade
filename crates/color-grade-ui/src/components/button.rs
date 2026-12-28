use std::rc::Rc;

use gpui::IntoElement;
use gpui::prelude::FluentBuilder;
use gpui::*;
use gpui_base::StyledExt;

use crate::components::Tooltip;
use crate::theme::{Theme, get_theme};

#[derive(IntoElement)]
pub struct Button {
    id: ElementId,
    children: Vec<AnyElement>,
    style: StyleRefinement,
    on_click: Option<Rc<dyn Fn(&ClickEvent, &mut Window, &mut App)>>,
    preset: Option<ButtonPreset>,
    allow_propagation: bool,
    tooltip: Option<Tooltip>,
}

enum ButtonPreset {
    Primary,
    Normal,
    Selected,
    Accent,
}

impl ButtonPreset {
    fn apply(self, button: gpui_base::Button, theme: &Theme) -> gpui_base::Button {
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
            ButtonPreset::Accent => {
                let accent: Hsla = theme.colors.accent.into();
                button
                    .bg(theme.colors.accent)
                    .text_color(theme.colors.text.inverse)
                    .hover(move |s| s.bg(accent.opacity(0.85)))
                    .active(move |s| s.bg(accent.opacity(0.75)))
            }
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
            tooltip: None,
        }
    }
    pub fn tooltip(mut self, text: impl Into<SharedString>) -> Self {
        self.tooltip = Some(Tooltip::new(text));
        self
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
    /// Use the accent-colored action variant.
    pub fn accent(mut self) -> Self {
        self.preset = Some(ButtonPreset::Accent);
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
        let tooltip = self.tooltip;
        gpui_base::Button::new(self.id)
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
            .map(|button| match tooltip {
                Some(tooltip) => {
                    button.tooltip(move |window, cx| tooltip.clone().build(window, cx))
                }
                None => button,
            })
    }
}

impl ParentElement for Button {
    fn extend(&mut self, elements: impl IntoIterator<Item = AnyElement>) {
        self.children.extend(elements)
    }
}
