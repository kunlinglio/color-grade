use gpui::*;
use gpui_base::StyledExt;

use crate::theme::get_theme;

#[derive(Clone)]
pub struct Tooltip {
    text: SharedString,
    style: StyleRefinement,
}

impl Tooltip {
    pub fn new(text: impl Into<SharedString>) -> Self {
        Self {
            text: text.into(),
            style: StyleRefinement::default(),
        }
    }

    /// Build the view expected by GPUI's `.tooltip(...)` API.
    pub fn build(self, _window: &mut Window, cx: &mut App) -> AnyView {
        cx.new(|_| self).into()
    }
}

impl Styled for Tooltip {
    fn style(&mut self) -> &mut StyleRefinement {
        &mut self.style
    }
}

impl Render for Tooltip {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = get_theme(cx);
        div().pl(px(14.)).pt(px(14.)).child(
            div()
                .py_1()
                .px_2()
                .rounded(theme.radii.medium)
                .bg(theme.colors.background.elevated)
                .shadow_lg()
                .text_size(theme.typography.hint)
                .text_color(theme.colors.text.primary)
                .child(self.text.clone())
                .refine_style(&self.style),
        )
    }
}

pub trait TooltipExt: StatefulInteractiveElement + Sized {
    /// Show the unified tooltip while hovering this element.
    fn tooltip_text(self, text: impl Into<SharedString>) -> Self {
        let tooltip = Tooltip::new(text);
        self.tooltip(move |window, cx| tooltip.clone().build(window, cx))
    }
}

impl<E: StatefulInteractiveElement> TooltipExt for E {}
