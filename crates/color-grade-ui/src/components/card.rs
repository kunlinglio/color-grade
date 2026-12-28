use std::cell::Cell;
use std::rc::Rc;
use std::sync::Arc;

use gpui::prelude::FluentBuilder;
use gpui::*;
use gpui_base::{InteractiveElementExt, StyledExt};

use crate::assets::AppIcon;
use crate::components::Dot;
use crate::theme::get_theme;

use super::{CheckBox, Icon, Text, Tooltip};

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

/// A fixed-size media card
#[derive(IntoElement)]
pub struct MediaCard {
    id: ElementId,
    size: Size<Pixels>,
    thumb_ratio: f32,
    thumbnail: Option<Arc<RenderImage>>,
    thumbnail_placeholder: Option<AnyElement>,
    title: Option<SharedString>,
    subtitle: Option<SharedString>,
    overlays: Vec<AnyElement>,
    selected: bool,
    dotted: bool,
    tooltip: Option<Tooltip>,
    on_sweep: Option<Rc<dyn Fn(&mut Window, &mut App)>>,
    on_click: Option<Rc<dyn Fn(&ClickEvent, &mut Window, &mut App)>>,
    on_double_click: Option<Rc<dyn Fn(&ClickEvent, &mut Window, &mut App)>>,
    on_aux_click: Option<Rc<dyn Fn(&ClickEvent, &mut Window, &mut App)>>,
    style: StyleRefinement,
}

#[derive(Clone, Copy, Default)]
enum SweepVisit {
    #[default]
    Outside,
    Pressed(Point<Pixels>),
    Swept,
}

fn sweep_hitbox(
    visit: Entity<Cell<SweepVisit>>,
    on_sweep: Rc<dyn Fn(&mut Window, &mut App)>,
) -> impl IntoElement {
    canvas(
        |bounds, window, _| window.insert_hitbox(bounds, HitboxBehavior::Normal),
        move |_, hitbox, window, _| {
            window.on_mouse_event({
                let visit = visit.clone();
                let hitbox = hitbox.clone();
                move |event: &MouseDownEvent, phase, window, app| {
                    if phase != DispatchPhase::Capture {
                        return;
                    }
                    if event.button == MouseButton::Left {
                        visit.read(app).set(if hitbox.is_hovered(window) {
                            SweepVisit::Pressed(event.position)
                        } else {
                            SweepVisit::Outside
                        });
                    }
                }
            });
            window.on_mouse_event(move |event: &MouseMoveEvent, phase, window, app| {
                if phase != DispatchPhase::Capture {
                    return;
                }
                let visit = visit.read(app);
                if !event.dragging() {
                    visit.set(SweepVisit::Outside);
                    return;
                }

                let hovered = hitbox.is_hovered(window);
                let should_sweep = match visit.get() {
                    SweepVisit::Outside => hovered,
                    SweepVisit::Pressed(origin) => (event.position - origin).magnitude() > 4.0,
                    SweepVisit::Swept => false,
                };

                if should_sweep {
                    visit.set(if hovered {
                        SweepVisit::Swept
                    } else {
                        SweepVisit::Outside
                    });
                    on_sweep(window, app);
                } else if !hovered && matches!(visit.get(), SweepVisit::Swept) {
                    visit.set(SweepVisit::Outside);
                }
            });
        },
    )
    .absolute()
    .inset_0()
}

impl MediaCard {
    pub fn new(id: impl Into<ElementId>, size: Size<Pixels>, thumb_ratio: f32) -> Self {
        Self {
            id: id.into(),
            size,
            thumb_ratio,
            thumbnail: None,
            thumbnail_placeholder: None,
            title: None,
            subtitle: None,
            overlays: Vec::new(),
            selected: false,
            dotted: false,
            tooltip: None,
            on_sweep: None,
            on_click: None,
            on_double_click: None,
            on_aux_click: None,
            style: StyleRefinement::default(),
        }
    }

    pub fn thumbnail(mut self, thumbnail: Option<Arc<RenderImage>>) -> Self {
        self.thumbnail = thumbnail;
        self
    }

    pub fn thumbnail_placeholder(mut self, placeholder: impl IntoElement) -> Self {
        self.thumbnail_placeholder = Some(placeholder.into_any_element());
        self
    }

    pub fn title(mut self, title: impl Into<SharedString>) -> Self {
        self.title = Some(title.into());
        self
    }

    pub fn subtitle(mut self, subtitle: impl Into<SharedString>) -> Self {
        self.subtitle = Some(subtitle.into());
        self
    }

    pub fn overlay(mut self, child: impl IntoElement) -> Self {
        self.overlays.push(child.into_any_element());
        self
    }

    pub fn selected(mut self, selected: bool) -> Self {
        self.selected = selected;
        self
    }

    pub fn dotted(mut self) -> Self {
        self.dotted = true;
        self
    }

    pub fn tooltip(mut self, text: impl Into<SharedString>) -> Self {
        self.tooltip = Some(Tooltip::new(text));
        self
    }

    pub fn on_sweep(mut self, handler: impl Fn(&mut Window, &mut App) + 'static) -> Self {
        self.on_sweep = Some(Rc::new(handler));
        self
    }

    pub fn on_click(
        mut self,
        handler: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_click = Some(Rc::new(handler));
        self
    }

    pub fn on_double_click(
        mut self,
        handler: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_double_click = Some(Rc::new(handler));
        self
    }

    pub fn on_aux_click(
        mut self,
        handler: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_aux_click = Some(Rc::new(handler));
        self
    }
}

impl Styled for MediaCard {
    fn style(&mut self) -> &mut StyleRefinement {
        &mut self.style
    }
}

impl RenderOnce for MediaCard {
    fn render(self, window: &mut Window, app: &mut App) -> impl IntoElement {
        const PADDING: f32 = 6.0;

        let theme = get_theme(app);
        let Self {
            id,
            size,
            thumb_ratio,
            thumbnail,
            thumbnail_placeholder,
            title,
            subtitle,
            overlays,
            selected,
            dotted,
            tooltip,
            on_sweep,
            on_click,
            on_double_click,
            on_aux_click,
            style,
        } = self;

        let card_w = f32::from(size.width);
        let thumb_area_w = (card_w - PADDING * 2.0).max(0.0);
        let thumb_area_h = thumb_area_w / thumb_ratio;

        let overlays_layer = div().absolute().inset_0().children(overlays);
        let thumb = div()
            .relative()
            .w(px(thumb_area_w))
            .h(px(thumb_area_h))
            .flex_none()
            .overflow_hidden()
            .child(match thumbnail {
                Some(image) => {
                    let image_size = image.size(0);
                    let image_w = image_size.width.0.max(1) as f32;
                    let image_h = image_size.height.0.max(1) as f32;
                    let scale = (thumb_area_w / image_w)
                        .min(thumb_area_h / image_h)
                        .max(0.0);
                    let draw_w = image_w * scale;
                    let draw_h = image_h * scale;
                    let draw_x = (thumb_area_w - draw_w) / 2.0;
                    let draw_y = (thumb_area_h - draw_h) / 2.0;
                    div()
                        .absolute()
                        .left(px(draw_x))
                        .top(px(draw_y))
                        .w(px(draw_w))
                        .h(px(draw_h))
                        .relative()
                        .child(
                            img(image)
                                .size_full()
                                .object_fit(ObjectFit::Fill)
                                .rounded(theme.radii.large),
                        )
                        .child(overlays_layer)
                        .into_any_element()
                }
                None => div()
                    .absolute()
                    .inset_0()
                    .flex()
                    .items_center()
                    .bg(theme.colors.background.card)
                    .rounded(theme.radii.large)
                    .justify_center()
                    .child(thumbnail_placeholder.unwrap_or_else(|| {
                        Icon::new(AppIcon::ImageOff)
                            .text_color(theme.colors.text.secondary)
                            .into_any_element()
                    }))
                    .child(overlays_layer)
                    .into_any_element(),
            });

        let footer = div()
            .w_full()
            .flex_none()
            .v_flex()
            .gap(px(2.0))
            .when_some(title, |footer, title| {
                footer.child(
                    div()
                        .w_full()
                        .flex_none()
                        .truncate()
                        .text_center()
                        .child(Text::new(title).content().line_height(relative(1.0))),
                )
            })
            .when_some(subtitle, |footer, subtitle| {
                footer.child(
                    div()
                        .w_full()
                        .flex_none()
                        .truncate()
                        .text_center()
                        .child(Text::new(subtitle).hint()),
                )
            });

        div()
            .id(id.clone())
            .relative()
            .w(size.width)
            .h(size.height)
            .flex_none()
            .v_flex()
            .p(px(PADDING))
            .gap(px(6.0))
            .rounded(theme.radii.large)
            .when(selected, |card| card.bg(theme.colors.background.selected))
            .hover(move |style| {
                style.bg(if selected {
                    theme.colors.interactive.selected_hover_and_active
                } else {
                    theme.colors.interactive.hover
                })
            })
            .when(dotted, |card| card.child(Dot::new().offset(-3.0)))
            .refine_style(&style)
            .when_some(on_sweep, {
                let id = id.clone();
                move |card, on_sweep| {
                    let visit = window.use_keyed_state((id, "sweep-visit"), app, |_, _| {
                        Cell::new(SweepVisit::Outside)
                    });
                    card.child(sweep_hitbox(visit, on_sweep))
                }
            })
            .child(thumb)
            .child(footer)
            .when_some(on_click, |card, on_click| {
                card.on_click(move |event, window, cx| on_click(event, window, cx))
            })
            .when_some(on_double_click, |card, on_double_click| {
                card.on_double_click(move |event, window, cx| on_double_click(event, window, cx))
            })
            .when_some(on_aux_click, |card, on_aux_click| {
                card.on_aux_click(move |event, window, cx| on_aux_click(event, window, cx))
            })
            .when_some(tooltip, |card, tooltip| {
                card.tooltip(move |window, cx| tooltip.clone().build(window, cx))
            })
            .into_any_element()
    }
}
