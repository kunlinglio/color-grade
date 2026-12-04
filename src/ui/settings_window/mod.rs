mod about;
mod colors;
mod performance;
mod ui;

use about::AboutTab;
use anyhow::Context as _;
use colors::ColorsTab;
use gpui_kit::assets::IconName;
use gpui_kit::component::*;
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;
use performance::PerformanceTab;
use strum::EnumIter;
use ui::UITab;

use crate::ui::components::{TitleBar, VerticalSelect};
use crate::ui::get_theme;

use super::components::{SelectOption, Text};

#[derive(EnumIter, PartialEq, Eq, Clone, Copy)]
enum TabTag {
    UI,
    Colors,
    Performance,
    About,
}

impl SelectOption for TabTag {
    fn display(self, app: &App) -> impl IntoElement {
        let theme = get_theme(app);
        div()
            .p_1()
            .flex()
            .items_center()
            .gap_3p5()
            .justify_center()
            .map(|div| match self {
                TabTag::UI => div
                    .child(Icon::new(IconName::Brush).size(theme.typography.title))
                    .child(Text::new("UI").title().font_normal()),
                TabTag::Colors => div
                    .flex()
                    .child(Icon::new(IconName::Axis3d).size(theme.typography.title))
                    .child(Text::new("Colors").title().font_normal()),
                TabTag::Performance => div
                    .flex()
                    .child(Icon::new(IconName::Gauge).size(theme.typography.title))
                    .child(Text::new("Performance").title().font_normal()),
                TabTag::About => div
                    .flex()
                    .child(Icon::new(IconName::Info).size(theme.typography.title))
                    .child(Text::new("About").title().font_normal()),
            })
    }
    fn id(self) -> &'static str {
        match self {
            TabTag::UI => "settings-ui-tab",
            TabTag::Colors => "settings-colors-tab",
            TabTag::Performance => "settings-performance-tab",
            TabTag::About => "settings-about-tab",
        }
    }
}

pub struct SettingsWindow {
    active: TabTag,
    ui_tab: Entity<UITab>,
    colors_tab: Entity<ColorsTab>,
    performance_tab: Entity<PerformanceTab>,
    about_tab: Entity<AboutTab>,
}

impl SettingsWindow {
    fn new(cx: &mut Context<Self>) -> Self {
        Self {
            active: TabTag::UI,
            ui_tab: cx.new(|_| UITab::new()),
            colors_tab: cx.new(|_| ColorsTab::new()),
            performance_tab: cx.new(|_| PerformanceTab::new()),
            about_tab: cx.new(|_| AboutTab::new()),
        }
    }
    pub fn open(app: &mut App) -> Result<(AnyWindowHandle, Entity<Self>)> {
        let options = WindowOptions {
            window_bounds: Some(WindowBounds::centered(
                gpui_kit::Size {
                    height: 500.0.into(),
                    width: 800.0.into(),
                },
                app,
            )),
            titlebar: Some(TitlebarOptions {
                title: Some("Corlor Grade Settings".into()),
                appears_transparent: true,
                traffic_light_position: Some(point(px(14.), px(14.))),
            }),
            app_owns_titlebar_drag: true,
            kind: WindowKind::Floating,
            is_movable: true,
            is_resizable: false,
            ..Default::default()
        };
        gpui_kit::open_window(options, app, |window: &mut Window, app| {
            crate::ui::init_window_appearance(window, app);
            app.new(|cx| SettingsWindow::new(cx))
        })
    }
}

impl Render for SettingsWindow {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        const TITLE_BAR_HEIGHT: f32 = 44.0;

        let theme = get_theme(cx);
        let this = cx.weak_entity();

        div()
            .relative()
            .v_flex()
            .size_full()
            .bg(theme.colors.background.canvas)
            .child(
                // body
                div()
                    .flex()
                    .flex_1()
                    .min_h_0()
                    .p_1p5()
                    .child(
                        // left panel
                        div()
                            .p_2()
                            .pt(px(TITLE_BAR_HEIGHT))
                            .w(px(240.))
                            .flex_shrink_0()
                            .h_full()
                            .bg(theme.colors.background.surface)
                            .rounded(theme.radii.panel)
                            .child(
                                VerticalSelect::<TabTag>::new()
                                    .select(self.active)
                                    .on_select(move |tag, _window, cx| {
                                        log_if_err!(
                                            this.update(cx, |this, cx| {
                                                this.active = tag;
                                                cx.notify();
                                            })
                                            .context(
                                                "Failed to update active tab on Settings Window"
                                            )
                                        );
                                    }),
                            ),
                    )
                    .child(
                        // right form
                        div()
                            .flex_1()
                            .min_w_0()
                            .p_2()
                            .pt(px(TITLE_BAR_HEIGHT))
                            .child(match self.active {
                                TabTag::UI => self.ui_tab.clone().into_any_element(),
                                TabTag::Colors => self.colors_tab.clone().into_any_element(),
                                TabTag::Performance => {
                                    self.performance_tab.clone().into_any_element()
                                }
                                TabTag::About => self.about_tab.clone().into_any_element(),
                            }),
                    ),
            )
            .child(
                TitleBar::new()
                    .override_height(px(TITLE_BAR_HEIGHT))
                    .absolute()
                    .top_0()
                    .left_0()
                    .w_full()
                    .child(Text::new("Settings").title()),
            )
    }
}
