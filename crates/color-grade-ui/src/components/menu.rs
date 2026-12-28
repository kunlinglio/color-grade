use std::rc::Rc;

use gpui::prelude::FluentBuilder;
use gpui::*;
use gpui_base::StyledExt;

use crate::theme::get_theme;

#[derive(IntoElement)]
pub struct Menu {
    id: ElementId,
    width: Option<Pixels>,
    children: Vec<AnyElement>,
    style: StyleRefinement,
}

impl Menu {
    pub fn new(id: impl Into<ElementId>) -> Self {
        Self {
            id: id.into(),
            width: None,
            children: Vec::new(),
            style: StyleRefinement::default(),
        }
    }

    pub fn width(mut self, width: Pixels) -> Self {
        self.width = Some(width);
        self
    }
}

impl Styled for Menu {
    fn style(&mut self) -> &mut StyleRefinement {
        &mut self.style
    }
}

impl ParentElement for Menu {
    fn extend(&mut self, elements: impl IntoIterator<Item = AnyElement>) {
        self.children.extend(elements);
    }
}

impl RenderOnce for Menu {
    fn render(self, _window: &mut Window, app: &mut App) -> impl IntoElement {
        let theme = get_theme(app);
        div()
            .id(self.id)
            .v_flex()
            .p(px(4.))
            .gap_1()
            .overflow_y_scroll()
            .rounded(theme.radii.large)
            .bg(theme.colors.background.elevated)
            .shadow_lg()
            .when_some(self.width, |menu, width| menu.w(width))
            .children(self.children)
            .refine_style(&self.style)
    }
}

#[derive(IntoElement)]
pub struct MenuItem {
    id: ElementId,
    content: AnyElement,
    selected: bool,
    center: bool,
    on_click: Option<Rc<dyn Fn(&ClickEvent, &mut Window, &mut App)>>,
    style: StyleRefinement,
}

impl MenuItem {
    pub fn new(id: impl Into<ElementId>, content: impl IntoElement) -> Self {
        Self {
            id: id.into(),
            content: content.into_any_element(),
            selected: false,
            center: false,
            on_click: None,
            style: StyleRefinement::default(),
        }
    }

    pub fn selected(mut self, selected: bool) -> Self {
        self.selected = selected;
        self
    }

    pub fn center(mut self) -> Self {
        self.center = true;
        self
    }

    pub fn on_click(
        mut self,
        handler: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_click = Some(Rc::new(handler));
        self
    }
}

impl Styled for MenuItem {
    fn style(&mut self) -> &mut StyleRefinement {
        &mut self.style
    }
}

impl RenderOnce for MenuItem {
    fn render(self, _window: &mut Window, app: &mut App) -> impl IntoElement {
        let Self {
            id,
            content,
            selected,
            center,
            on_click,
            style,
        } = self;
        let theme = get_theme(app);

        div()
            .id(id)
            .w_full()
            .flex()
            .items_center()
            .rounded(theme.radii.medium)
            .text_size(theme.typography.content)
            .text_color(theme.colors.text.secondary)
            .when(on_click.is_some(), |item| item.cursor_pointer())
            .hover(move |style| {
                if selected {
                    style
                } else {
                    style.bg(theme.colors.interactive.hover)
                }
            })
            .when(selected, |item| {
                item.bg(theme.colors.accent)
                    .text_color(theme.colors.text.primary)
            })
            .when(center, |item| item.justify_center())
            .when_some(on_click, |item, on_click| {
                item.on_click(move |event, window, cx| on_click(event, window, cx))
            })
            .child(content)
            .refine_style(&style)
            .into_any_element()
    }
}
