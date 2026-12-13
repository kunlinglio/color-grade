use std::rc::Rc;

use gpui_kit::base::StyledExt;
use gpui_kit::base::input::{InputEvent, InputState};
use gpui_kit::base::slider::{Slider as BaseSlider, SliderIndicator, SliderThumb, SliderTrack};
use gpui_kit::base::slider::{SliderEvent, SliderState, SliderValue};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;

use crate::ui::components::{Text, TextInput};
use crate::ui::get_theme;

#[derive(IntoElement)]
pub struct Slider {
    state: Entity<SliderState>,
    style: StyleRefinement,
}

impl Slider {
    pub fn new(state: &Entity<SliderState>) -> Self {
        Self {
            state: state.clone(),
            style: StyleRefinement::default(),
        }
    }
}

impl Styled for Slider {
    fn style(&mut self) -> &mut StyleRefinement {
        &mut self.style
    }
}

impl RenderOnce for Slider {
    fn render(self, _window: &mut Window, app: &mut App) -> impl IntoElement {
        let theme = get_theme(app);
        let end = self.state.read(app).percentage().end;

        BaseSlider::new(&self.state)
            .flex()
            .items_center()
            .w_full()
            .child(
                SliderTrack::new(&self.state)
                    .flex()
                    .items_center()
                    .h_4()
                    .w_full()
                    .child(
                        SliderIndicator::new(&self.state)
                            .relative()
                            .w_full()
                            .h(px(4.))
                            .bg(theme.colors.background.elevated)
                            .rounded(theme.radii.small)
                            .child(
                                div()
                                    .absolute()
                                    .h_full()
                                    .left(relative(0.))
                                    .right(relative(1. - end))
                                    .rounded(theme.radii.small)
                                    .bg(theme.colors.accent),
                            )
                            .child(
                                SliderThumb::new(&self.state)
                                    .absolute()
                                    .top(-px(4.))
                                    .left(relative(end))
                                    .ml(-px(2.5))
                                    .w(px(5.))
                                    .h(px(12.))
                                    .rounded(px(2.))
                                    .bg(theme.colors.text.primary),
                            ),
                    ),
            )
            .refine_style(&self.style)
    }
}

pub struct SliderRange {
    pub min: f32,
    pub max: f32,
    pub step: f32,
}

pub struct SliderWithField {
    label: SharedString,
    unit: Option<SharedString>,
    value: f32,
    min: f32,
    max: f32,
    contains_neg: bool,
    precision: usize,
    slider: Entity<SliderState>,
    input: Entity<InputState>,
    _slider_sub: Subscription,
    _input_sub: Subscription,
}

impl SliderWithField {
    pub fn new(
        label: impl Into<SharedString>,
        value: f32,
        range: SliderRange,
        on_change: impl Fn(f32, &mut Window, &mut App) + 'static,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let SliderRange { min, max, step } = range;
        let precision = precision_for_step(step);
        let on_change: Rc<dyn Fn(f32, &mut Window, &mut App)> = Rc::new(on_change);

        let contains_neg = min < 0.0;
        let slider = cx.new(|_| {
            SliderState::new()
                .min(min)
                .max(max)
                .step(step)
                .default_value(value)
        });
        let input = cx.new(|cx| {
            InputState::new(window, cx).default_value(format_value(value, precision, contains_neg))
        });

        let _slider_sub = cx.subscribe_in(&slider, window, {
            let input = input.clone();
            let on_change = on_change.clone();
            move |this, _emitter, event, window, cx| {
                let SliderEvent::Change(SliderValue::Single(value)) = event else {
                    return;
                };
                this.value = *value;
                let text = format_value(*value, this.precision, this.contains_neg);
                input.update(cx, |input, cx| input.set_value(text, window, cx));
                on_change(*value, window, cx);
            }
        });

        let _input_sub = cx.subscribe_in(&input, window, {
            let slider = slider.clone();
            let on_change = on_change.clone();
            move |this, _emitter, event, window, cx| match event {
                InputEvent::Change => {
                    let text = this.input.read(cx).value();
                    let Ok(value) = text.trim().parse::<f32>() else {
                        // Ignore intermediate text such as "", "-" or "1.".
                        return;
                    };
                    if !value.is_finite() {
                        return;
                    }
                    let value = value.clamp(this.min, this.max);
                    this.value = value;
                    slider.update(cx, |slider, cx| slider.set_value(value, window, cx));
                    on_change(value, window, cx);
                }
                InputEvent::PressEnter { .. } => {
                    window.blur(cx);
                }
                InputEvent::Blur => {
                    let text = format_value(this.value, this.precision, this.contains_neg);
                    let input = this.input.clone();
                    input.update(cx, |input, cx| input.set_value(text, window, cx));
                }
                _ => {}
            }
        });

        Self {
            label: label.into(),
            unit: None,
            value,
            min,
            max,
            precision,
            contains_neg,
            slider,
            input,
            _slider_sub,
            _input_sub,
        }
    }

    /// Display an optional unit next to the field name.
    pub fn unit(mut self, unit: impl Into<SharedString>) -> Self {
        self.unit = Some(unit.into());
        self
    }

    pub fn set_value(&mut self, value: f32, window: &mut Window, cx: &mut Context<Self>) {
        let value = value.clamp(self.min, self.max);
        if (self.value - value).abs() <= f32::EPSILON {
            return;
        }
        self.value = value;
        let text = format_value(value, self.precision, self.contains_neg);
        self.slider
            .update(cx, |slider, cx| slider.set_value(value, window, cx));
        self.input
            .update(cx, |input, cx| input.set_value(text, window, cx));
        cx.notify();
    }
}

impl Render for SliderWithField {
    fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .v_flex()
            .w_full()
            .gap_2()
            .child(
                div()
                    .flex()
                    .w_full()
                    .items_center()
                    .justify_between()
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_2()
                            .child(Text::new(self.label.clone()).content())
                            .when_some(self.unit.clone(), |this, unit| {
                                this.child(Text::new(unit).hint())
                            }),
                    )
                    .child(
                        TextInput::new(&self.input)
                            .width(px(72.))
                            .align(TextAlign::Right),
                    ),
            )
            .child(Slider::new(&self.slider))
    }
}

impl FluentBuilder for SliderWithField {}

fn precision_for_step(step: f32) -> usize {
    if step >= 1. {
        0
    } else if step >= 0.1 {
        1
    } else if step >= 0.01 {
        2
    } else if step >= 0.001 {
        3
    } else {
        4
    }
}

fn format_value(value: f32, precision: usize, contains_neg: bool) -> String {
    let sign = if contains_neg && value >= 0.0 {
        "+"
    } else {
        ""
    };
    format!("{sign}{value:.*}", precision)
}
