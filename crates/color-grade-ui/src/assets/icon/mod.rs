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

        impl AppAssets {
            const ASSETS: &[(&str, &[u8])] = &[
                $((concat!("icons/", $lucide_slug, ".svg"), include_bytes!(concat!("node_modules/lucide-static/icons/", $lucide_slug, ".svg"))),)*
                $((concat!("icons/", $codicon_slug, ".svg"), include_bytes!(concat!("node_modules/@vscode/codicons/src/icons/", $codicon_slug, ".svg"))),)*
                $((concat!("icons/phosphor/", $phosphor_slug, "l.svg"), include_bytes!(concat!("node_modules/@phosphor-icons/core/assets/fill/", $phosphor_slug, ".svg"))),)*
                $((concat!("icons/", $custom_slug, ".svg"), include_bytes!(concat!($custom_slug, ".svg"))),)*
            ];
        }

        impl AppIcon {
            pub const fn asset_path(self) -> &'static str {
                AppAssets::ASSETS[self as usize].0
            }
        }
    };
}

define_icons! {
    lucide {
        Aperture => "aperture",
        ArrowDownUp => "arrow-down-up",
        Brush => "brush",
        ChartColumn => "chart-column",
        ChartColumnIncreasing => "chart-column-increasing",
        Check => "check",
        ChevronsUpDown => "chevrons-up-down",
        CircleDot => "circle-dot",
        CircleDotDashed => "circle-dot-dashed",
        CircleDashed => "circle-dashed",
        CircleX => "circle-x",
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
        Opacity => "opacity",
        Plus => "plus",
        RefreshCcw => "refresh-ccw",
        Settings => "settings",
        SlidersHorizontal => "sliders-horizontal",
        Sparkles => "sparkles",
        Spline => "spline",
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
    custom {}
}

impl AssetSource for AppAssets {
    fn load(&self, path: &str) -> Result<Option<Cow<'static, [u8]>>> {
        Ok(AppAssets::ASSETS
            .iter()
            .find(|(asset_path, _)| *asset_path == path)
            .map(|(_, data)| Cow::Borrowed(*data)))
    }

    fn list(&self, path: &str) -> Result<Vec<SharedString>> {
        Ok(AppAssets::ASSETS
            .iter()
            .map(|(asset_path, _)| *asset_path)
            .filter(|asset_path| asset_path.starts_with(path))
            .map(Into::into)
            .collect())
    }
}
