use std::borrow::Cow;

use gpui::{AssetSource, Result, SharedString};

#[derive(Clone, Copy, Debug, Default)]
pub struct AppAssets;

macro_rules! define_icons {
    (
        lucide { $($lucide_variant:ident => $lucide_slug:literal),* $(,)? }
        codicon { $($codicon_variant:ident => $codicon_slug:literal),* $(,)? }
        phosphor_fill { $($phosphor_variant:ident => $phosphor_slug:literal),* $(,)? }
        custom { $($custom_variant:ident => $custom_slug:literal),* $(,)? }
    ) => {
        #[derive(Clone, Copy, Debug, Eq, PartialEq)]
        pub enum AppIcon {
            $($lucide_variant,)*
            $($codicon_variant,)*
            $($phosphor_variant,)*
            $($custom_variant,)*
        }

        impl AppIcon {
            const ALL: &[Self] = &[
                $(Self::$lucide_variant,)*
                $(Self::$codicon_variant,)*
                $(Self::$phosphor_variant,)*
                $(Self::$custom_variant,)*
            ];

            pub const fn asset_path(self) -> &'static str {
                match self {
                    $(Self::$lucide_variant => concat!("icons/", $lucide_slug, ".svg"),)*
                    $(Self::$codicon_variant => concat!("icons/", $codicon_slug, ".svg"),)*
                    $(Self::$phosphor_variant => concat!("icons/phosphor/", $phosphor_slug, "l.svg"),)*
                    $(Self::$custom_variant => concat!("icons/", $custom_slug, ".svg"),)*
                }
            }

            pub const fn data(self) -> &'static [u8] {
                match self {
                    $(Self::$lucide_variant => include_bytes!(concat!("node_modules/lucide-static/icons/", $lucide_slug, ".svg")),)*
                    $(Self::$codicon_variant => include_bytes!(concat!("node_modules/@vscode/codicons/src/icons/", $codicon_slug, ".svg")),)*
                    $(Self::$phosphor_variant => include_bytes!(concat!("node_modules/@phosphor-icons/core/assets/fill/", $phosphor_slug, ".svg")),)*
                    $(Self::$custom_variant => include_bytes!(concat!($custom_slug, ".svg")),)*
                }
            }
        }
    };
}

define_icons! {
    lucide {
        Aperture => "aperture",
        ArrowDownUp => "arrow-down-up",
        Axis3d => "axis-3d",
        Brush => "brush",
        ChartColumn => "chart-column",
        ChartColumnIncreasing => "chart-column-increasing",
        Check => "check",
        ChevronsUpDown => "chevrons-up-down",
        CircleDot => "circle-dot",
        CircleDotDashed => "circle-dot-dashed",
        FolderOpen => "folder-open",
        Gauge => "gauge",
        ImageExclamationPoint => "image-exclamation-point",
        ImageOff => "image-off",
        ImagePlus => "image-plus",
        Info => "info",
        Layers => "layers",
        Layers2 => "layers-2",
        LoaderCircle => "loader-circle",
        Maximize => "maximize",
        Moon => "moon",
        Opacity => "opacity",
        Palette => "palette",
        Plus => "plus",
        RefreshCcw => "refresh-ccw",
        Settings => "settings",
        SlidersHorizontal => "sliders-horizontal",
        Sparkles => "sparkles",
        Spline => "spline",
        Sun => "sun",
        ZodiacAquarius => "zodiac-aquarius",
    }
    codicon {
        WindowClose => "chrome-close",
        WindowMaximize => "chrome-maximize",
        WindowMinimize => "chrome-minimize",
        WindowRestore => "chrome-restore",
    }
    phosphor_fill {
        WarningFill => "warning-fill",
        PlugsFill => "plugs-fill",
        CardsFill => "cards-fill"
    }
    custom {
        ColorfulPalette => "colorful-palette",
        PaletteFillGradient => "palette-fill-gradient",
    }
}

impl AssetSource for AppAssets {
    fn load(&self, path: &str) -> Result<Option<Cow<'static, [u8]>>> {
        Ok(AppIcon::ALL
            .iter()
            .copied()
            .find(|icon| icon.asset_path() == path)
            .map(|icon| Cow::Borrowed(icon.data())))
    }

    fn list(&self, path: &str) -> Result<Vec<SharedString>> {
        Ok(AppIcon::ALL
            .iter()
            .map(|icon| icon.asset_path())
            .filter(|icon_path| icon_path.starts_with(path))
            .map(Into::into)
            .collect())
    }
}
