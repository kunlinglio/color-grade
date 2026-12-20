use std::rc::Rc;

use gpui::prelude::FluentBuilder;
use gpui::*;
use gpui_base::StyledExt;

use crate::assets::AppIcon;
use crate::get_theme;

use super::{CheckBox, Icon, Text};

/// A collapsible inspector section, showed as a card.
#[derive(IntoElement)]
pub struct SectionCard {
    id: ElementId,
    title: SharedString,
    icon: Option<AppIcon>,
    selected: bool,
    children: Vec<AnyElement>,
    on_selected_change: Option<Rc<dyn Fn(bool, &mut Window, &mut App)>>,
    style: StyleRefinement,
}

impl SectionCard {
    pub fn new(id: impl Into<ElementId>, title: impl Into<SharedString>) -> Self {
        Self {
            id: id.into(),
            title: title.into(),
            icon: None,
            selected: true,
            children: Vec::new(),
            on_selected_change: None,
            style: StyleRefinement::default(),
        }
    }

    pub fn icon(mut self, icon: AppIcon) -> Self {
        self.icon = Some(icon);
        self
    }

    pub fn select(mut self, expanded: bool) -> Self {
        self.selected = expanded;
        self
    }

    pub fn on_selected_change(
        mut self,
        cb: impl Fn(bool, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_selected_change = Some(Rc::new(cb));
        self
    }
}

impl Styled for SectionCard {
    fn style(&mut self) -> &mut StyleRefinement {
        &mut self.style
    }
}

impl ParentElement for SectionCard {
    fn extend(&mut self, elements: impl IntoIterator<Item = AnyElement>) {
        self.children.extend(elements);
    }
}

impl RenderOnce for SectionCard {
    fn render(self, _window: &mut Window, app: &mut App) -> impl IntoElement {
        let theme = get_theme(app);
        let id = self.id;
        let title = self.title;
        let icon = self.icon;
        let selected = self.selected;
        let children = self.children;
        let on_selected_change = self.on_selected_change;

        let toggle = CheckBox::new((id.clone(), "expanded"))
            .when(selected, |checkbox| checkbox.select())
            .tooltip(if selected { "Enable" } else { "Disable" })
            .on_change(move |value, window, app| {
                if let Some(cb) = on_selected_change.as_ref() {
                    cb(value, window, app);
                }
            });

        let header = div()
            .flex()
            .items_center()
            .gap_2()
            .px_2()
            .py_1p5()
            .when_some(icon, |header, icon| {
                header.child(Icon::new(icon).text_color(theme.colors.text.secondary))
            })
            .child(Text::new(title).subtitle())
            .child(div().flex_1())
            .child(toggle);

        div()
            .w_full()
            .v_flex()
            .rounded(theme.radii.large)
            .bg(theme.colors.background.card)
            .child(header)
            .when(selected, |card| {
                card.child(
                    div()
                        .w_full()
                        .v_flex()
                        .gap_2()
                        .px_3()
                        .pt_1()
                        .pb_3()
                        .children(children),
                )
            })
            .refine_style(&self.style)
    }
}
