mod about;
mod performance;
mod ui;

use about::AboutTab;
use anyhow::Context as _;
use gpui::prelude::FluentBuilder;
use gpui::*;
use gpui_base::StyledExt as _;
use performance::PerformanceTab;
use strum::EnumIter;
use ui::UITab;

use crate::assets::AppIcon;
use crate::components::{Icon, TitleBar, VerticalSelect, is_activated_window, open_window};
use crate::theme::get_theme;

use super::components::{SelectOption, Text};

#[derive(EnumIter, PartialEq, Eq, Clone, Copy)]
enum TabTag {
    UI,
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
                    .child(Icon::new(AppIcon::Brush).size(theme.typography.subtitle))
                    .child(Text::new("UI").subtitle()),
                TabTag::Performance => div
                    .flex()
                    .child(Icon::new(AppIcon::Gauge).size(theme.typography.subtitle))
                    .child(Text::new("Performance").subtitle()),
                TabTag::About => div
                    .flex()
                    .child(Icon::new(AppIcon::Info).size(theme.typography.subtitle))
                    .child(Text::new("About").subtitle()),
            })
    }
    fn id(self) -> &'static str {
        match self {
            TabTag::UI => "settings-ui-tab",
            TabTag::Performance => "settings-performance-tab",
            TabTag::About => "settings-about-tab",
        }
    }
}

pub struct SettingsWindow {
    active: TabTag,
    ui_tab: Entity<UITab>,
    performance_tab: Entity<PerformanceTab>,
    about_tab: Entity<AboutTab>,
}

impl SettingsWindow {
    fn new(cx: &mut Context<Self>) -> Self {
        Self {
            active: TabTag::UI,
            ui_tab: cx.new(|_| UITab::new()),
            performance_tab: cx.new(|_| PerformanceTab::new()),
            about_tab: cx.new(|_| AboutTab::new()),
        }
    }

    pub fn open(app: &mut App) {
        if is_activated_window::<SettingsWindow>(app, |_, _| true) {
            return;
        }
        let options = WindowOptions {
            window_bounds: Some(WindowBounds::centered(
                None,
                gpui::Size {
                    height: 500.0.into(),
                    width: 800.0.into(),
                },
                app,
            )),
            titlebar: Some(TitlebarOptions {
                title: Some("Color Grade Settings".into()),
                appears_transparent: true,
                traffic_light_position: Some(point(px(14.), px(14.))),
            }),
            app_owns_titlebar_drag: true,
            kind: WindowKind::Floating,
            is_movable: true,
            is_resizable: true,
            ..Default::default()
        };
        let open_task = open_window(app, options, |_window: &mut Window, app| {
            app.new(|cx| SettingsWindow::new(cx))
        });
        app.spawn(async move |_cx| {
            if let Err(e) = open_task.await {
                error!("Failed to open settings window: {e:#}");
            }
        })
        .detach();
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
                            .pt(px(TITLE_BAR_HEIGHT - 10.0))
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
                            .pt(px(TITLE_BAR_HEIGHT - 10.0))
                            .child(match self.active {
                                TabTag::UI => self.ui_tab.clone().into_any_element(),
                                TabTag::Performance => {
                                    self.performance_tab.clone().into_any_element()
                                }
                                TabTag::About => self.about_tab.clone().into_any_element(),
                            }),
                    ),
            )
            .child(
                TitleBar::new()
                    .h_high()
                    .absolute()
                    .top_0()
                    .left_0()
                    .w_full()
                    .child(Text::new("Settings").title().ml_4()),
            )
    }
}
