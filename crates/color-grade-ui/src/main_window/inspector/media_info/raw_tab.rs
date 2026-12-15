use std::cell::Cell;
use std::rc::Rc;

use gpui::*;

use crate::components::{PopupButton, SelectOption, Text};
use color_grade_core::media::{
    DemosaicMode, FbddMode, HighlightClip, RawDecodeOptions, WaveletDenoiseLevel,
};

use super::super::{Inspector, single_line_item};

impl SelectOption for HighlightClip {
    fn id(self) -> &'static str {
        match self {
            Self::Clip => "raw-highlight-clip",
            Self::Unclip => "raw-highlight-unclip",
            Self::Blend => "raw-highlight-blend",
            Self::RebuildLow => "raw-highlight-rebuild-low",
            Self::RebuildMid => "raw-highlight-rebuild-mid",
            Self::RebuildHigh => "raw-highlight-rebuild-high",
        }
    }

    fn display(self, _app: &App) -> impl IntoElement {
        Text::new(match self {
            Self::Clip => "Off",
            Self::Unclip => "Headroom",
            Self::Blend => "Color Blend",
            Self::RebuildLow => "Rebuild Low",
            Self::RebuildMid => "Rebuild Mid",
            Self::RebuildHigh => "Rebuild High",
        })
        .content()
    }
}

impl SelectOption for DemosaicMode {
    fn id(self) -> &'static str {
        match self {
            Self::Linear => "raw-demosaic-linear",
            Self::VNG => "raw-demosaic-vng",
            Self::PPG => "raw-demosaic-ppg",
            Self::AHD => "raw-demosaic-ahd",
            Self::DCB => "raw-demosaic-dcb",
            Self::DHT => "raw-demosaic-dht",
            Self::AAHD => "raw-demosaic-aahd",
            Self::Auto => "raw-demosaic-auto",
        }
    }

    fn display(self, _app: &App) -> impl IntoElement {
        Text::new(match self {
            Self::Linear => "Linear",
            Self::VNG => "VNG",
            Self::PPG => "PPG",
            Self::AHD => "AHD",
            Self::DCB => "DCB",
            Self::DHT => "DHT",
            Self::AAHD => "AAHD",
            Self::Auto => "Auto",
        })
        .content()
    }
}

impl SelectOption for FbddMode {
    fn id(self) -> &'static str {
        match self {
            Self::Off => "raw-fbdd-off",
            Self::Low => "raw-fbdd-low",
            Self::High => "raw-fbdd-high",
        }
    }

    fn display(self, _app: &App) -> impl IntoElement {
        Text::new(match self {
            Self::Off => "Off",
            Self::Low => "Low",
            Self::High => "High",
        })
        .content()
    }
}

impl SelectOption for WaveletDenoiseLevel {
    fn id(self) -> &'static str {
        match self {
            Self::Off => "raw-wavelet-off",
            Self::Low => "raw-wavelet-low",
            Self::Mid => "raw-wavelet-mid",
            Self::High => "raw-wavelet-high",
        }
    }

    fn display(self, _app: &App) -> impl IntoElement {
        Text::new(match self {
            Self::Off => "Off",
            Self::Low => "Low",
            Self::Mid => "Mid",
            Self::High => "High",
        })
        .content()
    }
}

pub(super) struct RawTab {
    current: Rc<Cell<RawDecodeOptions>>,
    demosaic: Entity<PopupButton<DemosaicMode>>,
    highlight: Entity<PopupButton<HighlightClip>>,
    fbdd: Entity<PopupButton<FbddMode>>,
    wavelet: Entity<PopupButton<WaveletDenoiseLevel>>,
}

impl RawTab {
    pub(super) fn new(options: RawDecodeOptions, cx: &mut Context<Inspector>) -> Self {
        let current = Rc::new(Cell::new(options));
        let this = cx.weak_entity();

        let demosaic = new_popup(
            "raw-demosaic",
            options.demosaic,
            |options, value| options.demosaic = value,
            current.clone(),
            this.clone(),
            cx,
        );
        let highlight = new_popup(
            "raw-highlight",
            options.highlight,
            |options, value| options.highlight = value,
            current.clone(),
            this.clone(),
            cx,
        );
        let fbdd = new_popup(
            "raw-fbdd-denoise",
            options.fbdd_denoise,
            |options, value| options.fbdd_denoise = value,
            current.clone(),
            this.clone(),
            cx,
        );
        let wavelet = new_popup(
            "raw-wavelet-denoise",
            options.wavelet_denoise_threshold,
            |options, value| options.wavelet_denoise_threshold = value,
            current.clone(),
            this.clone(),
            cx,
        );

        Self {
            current,
            demosaic,
            highlight,
            fbdd,
            wavelet,
        }
    }

    pub(super) fn sync(&mut self, options: RawDecodeOptions, cx: &mut Context<Inspector>) {
        self.current.set(options);
        self.demosaic.update(cx, |button, cx| {
            button.set_selected(Some(options.demosaic), cx)
        });
        self.highlight.update(cx, |button, cx| {
            button.set_selected(Some(options.highlight), cx)
        });
        self.fbdd.update(cx, |button, cx| {
            button.set_selected(Some(options.fbdd_denoise), cx)
        });
        self.wavelet.update(cx, |slider, cx| {
            slider.set_selected(Some(options.wavelet_denoise_threshold), cx)
        });
    }

    pub(super) fn render(&self) -> impl IntoIterator<Item = AnyElement> {
        [
            single_line_item("Demosaic Algorithm", self.demosaic.clone()).into_any_element(),
            single_line_item("Highlight Recovery", self.highlight.clone()).into_any_element(),
            // TODO: Maybe we could integrate these two factor into a slider
            single_line_item("FBDD Denoise", self.fbdd.clone()).into_any_element(),
            single_line_item("Wavelet Denoise", self.wavelet.clone()).into_any_element(),
        ]
    }
}

fn new_popup<T: SelectOption>(
    id: &'static str,
    initial: T,
    update: impl Fn(&mut RawDecodeOptions, T) + 'static,
    current: Rc<Cell<RawDecodeOptions>>,
    this: WeakEntity<Inspector>,
    cx: &mut Context<Inspector>,
) -> Entity<PopupButton<T>> {
    cx.new(move |cx| {
        let mut button =
            PopupButton::new(id)
                .min_width(px(96.))
                .on_select_changed(move |value, window, app| {
                    log_if_err!(this.update(app, |this, cx| {
                        let mut options = current.get();
                        update(&mut options, value);
                        current.set(options);
                        let Some(editor) = this.editor() else {
                            return;
                        };
                        if let Err(e) =
                            editor.update(cx, |s, _cx| s.update_decode_options(Some(options)))
                        {
                            warn!("Failed to apply RAW decode options: {e:#}");
                            if let Some(panel) = this.panel_mut() {
                                panel.sync(&editor, window, cx);
                            }
                        }
                    }));
                });
        button.set_selected(Some(initial), cx);
        button
    })
}
