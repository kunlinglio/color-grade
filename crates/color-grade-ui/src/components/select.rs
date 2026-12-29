use std::rc::Rc;

use gpui::prelude::FluentBuilder;
use gpui::*;
use gpui_base::{ElementExt, StyledExt};
use strum::IntoEnumIterator;

use crate::assets::AppIcon;
use crate::components::{Button, Dot, Icon, Menu, MenuItem, Popover};
use crate::theme::get_theme;

/// A value that can be an option.
pub trait SelectOption: Copy + PartialEq + IntoEnumIterator + 'static {
    /// The stable id of this option.
    fn id(self) -> &'static str;
    fn display(self, app: &App) -> impl IntoElement;
    /// Text of the unified tooltip shown while hovering this option, if any.
    fn tooltip(self) -> Option<&'static str> {
        None
    }
}

/// A horizontal row of buttons where exactly one option is selected.
#[derive(IntoElement)]
pub struct HorizontalSelect<T: SelectOption> {
    selected: Option<T>,
    on_select: Option<Rc<dyn Fn(T, &mut Window, &mut App)>>,
    dot_if: Option<Rc<dyn Fn(T) -> bool>>,
    visible_if: Option<Rc<dyn Fn(T) -> bool>>,
    style: StyleRefinement,
}

impl<T: SelectOption> HorizontalSelect<T> {
    pub fn new() -> Self {
        Self {
            selected: None,
            on_select: None,
            dot_if: None,
            visible_if: None,
            style: StyleRefinement::default(),
        }
    }

    /// Mark the currently selected value.
    pub fn select(mut self, value: T) -> Self {
        self.selected = Some(value);
        self
    }

    /// Called with the newly selected value when an option is clicked.
    pub fn on_select(mut self, cb: impl Fn(T, &mut Window, &mut App) + 'static) -> Self {
        self.on_select = Some(Rc::new(cb));
        self
    }

    /// Mark every option for which `dot_if` returns true with a dot.
    pub fn dot_if(mut self, dot_if: impl Fn(T) -> bool + 'static) -> Self {
        self.dot_if = Some(Rc::new(dot_if));
        self
    }

    /// Hide options for which `visible_if` returns false.
    pub fn visible_if(mut self, visible_if: impl Fn(T) -> bool + 'static) -> Self {
        self.visible_if = Some(Rc::new(visible_if));
        self
    }
}

impl<T: SelectOption> Styled for HorizontalSelect<T> {
    fn style(&mut self) -> &mut StyleRefinement {
        &mut self.style
    }
}

impl<T: SelectOption> RenderOnce for HorizontalSelect<T> {
    fn render(self, _window: &mut Window, app: &mut App) -> impl IntoElement {
        let selected = self.selected;
        let on_select = self.on_select;
        let dot_if = self.dot_if;
        let visible_if = self.visible_if;

        div()
            .flex()
            .items_center()
            .gap_1()
            .children(
                T::iter()
                    .filter(move |value| {
                        visible_if
                            .as_ref()
                            .map_or(true, |visible_if| visible_if(*value))
                    })
                    .map(|value| {
                        let on_select = on_select.clone();
                        Button::new(value.id())
                            .normal()
                            .p_1()
                            .relative()
                            .child(value.display(app))
                            .map(|button| {
                                if selected == Some(value) {
                                    button.selected()
                                } else {
                                    button.normal()
                                }
                            })
                            .map(|button| match value.tooltip() {
                                Some(text) => button.tooltip(text),
                                None => button,
                            })
                            .when(
                                dot_if.as_ref().is_some_and(|dot_if| dot_if(value)),
                                |button| button.child(Dot::new()),
                            )
                            .on_click(move |_event, window, app| {
                                if let Some(cb) = on_select.as_ref() {
                                    cb(value, window, app)
                                }
                            })
                    }),
            )
            .refine_style(&self.style)
    }
}

#[derive(IntoElement)]
pub struct VerticalSelect<T: SelectOption> {
    selected: Option<T>,
    on_select: Option<Rc<dyn Fn(T, &mut Window, &mut App)>>,
    style: StyleRefinement,
}

impl<T: SelectOption> VerticalSelect<T> {
    pub fn new() -> Self {
        Self {
            selected: None,
            on_select: None,
            style: StyleRefinement::default(),
        }
    }

    /// Mark the currently selected value.
    pub fn select(mut self, value: T) -> Self {
        self.selected = Some(value);
        self
    }

    /// Called with the newly selected value when an option is clicked.
    pub fn on_select(mut self, cb: impl Fn(T, &mut Window, &mut App) + 'static) -> Self {
        self.on_select = Some(Rc::new(cb));
        self
    }
}

impl<T: SelectOption> Styled for VerticalSelect<T> {
    fn style(&mut self) -> &mut StyleRefinement {
        &mut self.style
    }
}

impl<T: SelectOption> RenderOnce for VerticalSelect<T> {
    fn render(self, _window: &mut Window, app: &mut App) -> impl IntoElement {
        let theme = get_theme(app);
        let selected = self.selected;
        let on_select = self.on_select;

        div()
            .v_flex()
            .w_full()
            .gap_1()
            .children(T::iter().map(|value| {
                let on_select = on_select.clone();
                Button::new(value.id())
                    .w_full()
                    .justify_start()
                    .px_2()
                    .py_1()
                    .rounded(theme.radii.large)
                    .child(value.display(app))
                    .map(|button| {
                        if selected == Some(value) {
                            button.selected()
                        } else {
                            button.normal()
                        }
                    })
                    .map(|button| match value.tooltip() {
                        Some(text) => button.tooltip(text),
                        None => button,
                    })
                    .on_click(move |_event, window, app| {
                        if let Some(cb) = on_select.as_ref() {
                            cb(value, window, app)
                        }
                    })
            }))
            .refine_style(&self.style)
    }
}

/// A macOS-style pop-up button
pub struct PopupButton<T: SelectOption> {
    selected: Option<T>,
    on_select_changed: Option<Rc<dyn Fn(T, &mut Window, &mut App)>>,
    style: StyleRefinement,
    id: ElementId,
    width: Option<Pixels>,
    height: Option<Pixels>,
    min_width: Option<Pixels>,
    trigger_height: Option<Pixels>,
    trigger_bg: Option<Hsla>,
    icon: Option<AppIcon>,
    tooltip: Option<SharedString>,
}

impl<T: SelectOption> PopupButton<T> {
    pub fn new(id: impl Into<ElementId>) -> Self {
        Self {
            selected: None,
            on_select_changed: None,
            style: StyleRefinement::default(),
            id: id.into(),
            width: None,
            height: None,
            min_width: None,
            trigger_height: None,
            trigger_bg: None,
            icon: None,
            tooltip: None,
        }
    }

    pub fn tooltip(mut self, text: impl Into<SharedString>) -> Self {
        self.tooltip = Some(text.into());
        self
    }

    pub fn min_width(mut self, width: Pixels) -> Self {
        self.min_width = Some(width);
        self
    }

    pub fn height(mut self, height: Pixels) -> Self {
        self.trigger_height = Some(height);
        self
    }

    pub fn bg(mut self, bg: impl Into<Hsla>) -> Self {
        self.trigger_bg = Some(bg.into());
        self
    }

    pub fn override_icon(mut self, icon: AppIcon) -> Self {
        self.icon = Some(icon);
        self
    }

    pub fn set_selected(&mut self, value: Option<T>, cx: &mut Context<Self>) {
        if self.selected == value {
            return;
        }
        self.selected = value;
        cx.notify();
    }

    /// Called with the newly selected value when an option is clicked.
    pub fn on_select_changed(mut self, cb: impl Fn(T, &mut Window, &mut App) + 'static) -> Self {
        self.on_select_changed = Some(Rc::new(cb));
        self
    }

    fn select(&mut self, value: T, window: &mut Window, cx: &mut Context<Self>) {
        if self.selected == Some(value) {
            return;
        }
        self.selected = Some(value);
        cx.notify();
        if let Some(cb) = self.on_select_changed.as_ref() {
            cb(value, window, cx);
        }
    }
}

impl<T: SelectOption> Styled for PopupButton<T> {
    fn style(&mut self) -> &mut StyleRefinement {
        &mut self.style
    }
}

impl<T: SelectOption> Render for PopupButton<T> {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        const MENU_PADDING: Pixels = px(4.);

        let theme = get_theme(cx);
        let selected = self.selected;
        let this = cx.entity();
        let this_for_resize = this.clone();
        let menu_offset = -(self.height.unwrap_or(px(0.)) + MENU_PADDING);
        let trigger = Button::new(self.id.clone())
            .bg(self
                .trigger_bg
                .unwrap_or_else(|| theme.colors.background.elevated.into()))
            .p_1()
            .flex()
            .justify_start()
            .items_center()
            .normal()
            .when_some(self.min_width, |button, width| button.min_w(width))
            .when_some(self.trigger_height, |button, height| button.h(height))
            .on_prepaint(move |bounds, _window, app| {
                this_for_resize.update(app, |this, _cx| {
                    this.width = Some(bounds.size.width);
                    this.height = Some(bounds.size.height);
                })
            })
            .child(
                Icon::new(self.icon.unwrap_or(AppIcon::ChevronsUpDown))
                    .flex_none()
                    .text_color(theme.colors.text.hint)
                    .size(theme.typography.content + px(2.)),
            )
            .child(
                div()
                    .flex_1()
                    .flex()
                    .justify_center()
                    .items_center()
                    .when_some(selected, |label, value| label.child(value.display(cx))),
            )
            .when_some(self.tooltip.clone(), Button::tooltip);

        Popover::new(
            ("popup-button", cx.entity_id()),
            trigger,
            move |cx, close| {
                let width = this.read(cx).width.unwrap_or(px(200.));
                Menu::new("popup-button-menu")
                    .width(width)
                    .children(T::iter().map(|value| {
                        let this = this.clone();
                        let close = close.clone();
                        MenuItem::new(value.id(), value.display(cx))
                            .center()
                            .selected(selected == Some(value))
                            .on_click(move |_event, window, cx| {
                                close(cx);
                                this.update(cx, |this, cx| this.select(value, window, cx));
                            })
                    }))
                    .into_any_element()
            },
        )
        .anchor(Anchor::TopLeft)
        .offset(menu_offset)
        .refine_style(&self.style)
    }
}
