use gpui_kit::component::*;
use gpui_kit::*;

use crate::ui::components::TitleBar;
use crate::ui::get_theme;

pub struct SettingsWindow {}

impl SettingsWindow {
    fn new() -> Self {
        SettingsWindow {}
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
        gpui_kit::open_window(options, app, |_window: &mut Window, app| {
            app.new(|_cx| SettingsWindow::new())
        })
    }
}

impl Render for SettingsWindow {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = get_theme(cx);
        div()
            .relative()
            .v_flex()
            .size_full()
            .bg(theme.colors.background.canvas)
            .child(
                // body
                div()
                    .flex_1()
                    .min_h_0()
                    .p_1p5()
                    .child(
                        // left panel
                        div()
                            .w(px(240.))
                            .h_full()
                            .bg(theme.colors.background.surface)
                            .rounded(theme.radii.panel),
                    )
                    .child(
                        // right form
                        div(),
                    ),
            )
            .child(TitleBar::new().absolute().top_0().left_0().w_full())
    }
}
