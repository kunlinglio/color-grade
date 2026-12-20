mod basic_tab;
mod curves_tab;
mod vfx_tab;
mod wheels_tab;

use gpui::*;
use strum::EnumIter;

use crate::assets::AppIcon;
use crate::components::{HorizontalSelect, Icon, SelectOption};
use color_grade_core::project::NormalNodeAttr;

use basic_tab::BasicTab;
use curves_tab::CurvesTab;
use vfx_tab::VfxTab;
use wheels_tab::WheelsTab;

use super::{Inspector, Panel};

#[derive(Clone, Copy, PartialEq, Eq, EnumIter)]
enum TabTag {
    Basic,
    Wheels,
    Curves,
    Vfx,
}

impl TabTag {
    fn is_edited(self, attr: &NormalNodeAttr) -> bool {
        match self {
            Self::Basic => !attr.is_basic_effect(),
            Self::Wheels => !attr.is_wheel_effect(),
            Self::Curves => !attr.is_curves_effect(),
            Self::Vfx => !attr.is_vfx_effect(),
        }
    }
}

impl SelectOption for TabTag {
    fn id(self) -> &'static str {
        match self {
            Self::Basic => "normal-inspector-basic",
            Self::Wheels => "normal-inspector-wheels",
            Self::Curves => "normal-inspector-curves",
            Self::Vfx => "normal-inspector-vfx",
        }
    }

    fn display(self, _app: &App) -> impl IntoElement {
        match self {
            Self::Basic => Icon::new(AppIcon::SlidersHorizontal),
            Self::Wheels => Icon::new(AppIcon::CircleDot),
            Self::Curves => Icon::new(AppIcon::Spline),
            Self::Vfx => Icon::new(AppIcon::Sparkles),
        }
    }

    fn tooltip(self) -> Option<&'static str> {
        Some(match self {
            Self::Basic => "Basic",
            Self::Wheels => "Color wheels",
            Self::Curves => "Curves",
            Self::Vfx => "VFX",
        })
    }
}

pub(super) struct NormalPanel {
    active: TabTag,
    basic: BasicTab,
    wheels: WheelsTab,
    curves: CurvesTab,
    vfx: VfxTab,
}

impl NormalPanel {
    pub(super) fn new(
        attr: &NormalNodeAttr,
        cx: &mut Context<Inspector>,
        window: &mut Window,
    ) -> Self {
        Self {
            active: TabTag::Basic,
            basic: BasicTab::new(attr.clone(), cx, window),
            wheels: WheelsTab::new(attr.clone(), window, cx),
            curves: CurvesTab::new(attr.clone(), window, cx),
            vfx: VfxTab::new(attr, cx, window),
        }
    }

    pub(super) fn sync(
        &mut self,
        attr: NormalNodeAttr,
        cx: &mut Context<Inspector>,
        window: &mut Window,
    ) {
        self.basic.sync(attr.clone(), cx, window);
        self.wheels.sync(attr.clone(), cx, window);
        self.curves.sync(attr.clone(), cx, window);
        self.vfx.sync(attr, cx, window);
    }

    pub(super) fn render(
        &self,
        father: WeakEntity<Inspector>,
        attr: Option<NormalNodeAttr>,
    ) -> (Option<AnyElement>, Vec<AnyElement>) {
        let current = self.active;
        let tab_bar = div()
            .p_1()
            .pt_1p5()
            .w_full()
            .flex()
            .justify_center()
            .child(
                HorizontalSelect::<TabTag>::new()
                    .select(current)
                    .dot_if(move |tag| attr.as_ref().is_some_and(|attr| tag.is_edited(attr)))
                    .on_select({
                        let father = father.clone();
                        move |tag, _window, app| {
                            log_if_err!(father.update(app, |this, cx| {
                                let Some(Panel::Normal(panel)) = this.panel_mut() else {
                                    return;
                                };
                                panel.active = tag;
                                cx.notify();
                            }));
                        }
                    }),
            )
            .into_any_element();
        let content: Vec<AnyElement> = match current {
            TabTag::Basic => self.basic.render().into_iter().collect(),
            TabTag::Wheels => self.wheels.render().into_iter().collect(),
            TabTag::Curves => self.curves.render(father).into_iter().collect(),
            TabTag::Vfx => self.vfx.render(father).into_iter().collect(),
        };
        (Some(tab_bar), content)
    }
}
