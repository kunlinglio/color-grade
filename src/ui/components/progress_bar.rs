use std::sync::Weak;
use std::time::Duration;

use anyhow::Context as _;
use futures::channel::mpsc::UnboundedReceiver;
use gpui_kit::*;

use crate::progress::Progress;
use crate::ui::get_theme;

#[derive(PartialEq)]
enum Phase {
    /// Nothing on display.
    Idle,
    /// The task on top of the stack is running.
    Running,
    /// All task has ended: hold at full, then fade.
    Fading,
}

pub struct ProgressBar {
    /// The stack of a seris of progress.
    /// Only the top one will be displayed.
    stack: Vec<Weak<dyn Progress>>,
    phase: Phase,

    _listen_change_task: Task<()>,
}

impl ProgressBar {
    pub fn new(mut change_rx: UnboundedReceiver<()>, cx: &mut Context<Self>) -> Self {
        let _listen_change_task = cx.spawn(async move |this, cx| {
            while let Ok(_) = change_rx.recv().await {
                log_if_err!(
                    this.update(cx, |this, cx| {
                        // A task ends its progress by dropping its `Arc`, and the next change message pops it.
                        let mut ended = false;
                        while this.stack.last().is_some_and(|p| p.upgrade().is_none()) {
                            this.stack.pop();
                            ended = true;
                        }
                        // A task still running underneath keeps the strip as it is.
                        if ended && this.stack.is_empty() {
                            this.start_fading(cx);
                        }
                        cx.notify();
                    })
                    .context("Failed to update ProgressBar after change message arrived")
                )
            }
        });
        Self {
            stack: Vec::new(),
            phase: Phase::Idle,
            _listen_change_task,
        }
    }

    pub fn push(&mut self, progress: Weak<dyn Progress>, cx: &mut Context<Self>) {
        if let Some(delay) = progress.upgrade().and_then(|p| p.display_delay()) {
            cx.spawn(async move |this, cx| {
                cx.background_executor().timer(delay).await;
                log_if_err!(
                    this.update(cx, |this, cx| {
                        // The task may have ended during the delay.
                        if progress.upgrade().is_some() {
                            this.phase = Phase::Running;
                            this.stack.push(progress);
                            cx.notify();
                        }
                    })
                    .context("Failed to update ProgressBar when delay timeout")
                );
            })
            .detach();
        } else {
            self.phase = Phase::Running;
            self.stack.push(progress);
            cx.notify();
        }
    }

    /// Hold at full, then fade, then go back to idle.
    fn start_fading(&mut self, cx: &mut Context<Self>) {
        self.phase = Phase::Fading;
        cx.spawn(async move |this, cx| {
            cx.background_executor()
                .timer(Duration::from_millis(1000))
                .await;
            log_if_err!(
                this.update(cx, |this, cx| {
                    // A new task may have taken over meanwhile.
                    if this.phase == Phase::Fading {
                        this.phase = Phase::Idle;
                        cx.notify();
                    }
                })
                .context("Failed to idle ProgressBar after fade")
            );
        })
        .detach();
    }

    fn fraction(&self) -> Option<f32> {
        Some(self.stack.last()?.upgrade()?.fraction())
    }
}

impl Render for ProgressBar {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = get_theme(cx);
        div()
            .absolute()
            .left_0()
            .bottom_0()
            .w_full()
            .h(px(2.))
            .child(match self.phase {
                Phase::Idle => div().into_any_element(),
                // A task that died since the last message is a finished one.
                Phase::Running => animated_bar(self.fraction().unwrap_or(1.0))
                    .child(
                        div()
                            .size_full()
                            .bg(theme.colors.accent)
                            .rounded_r_full()
                            .into_any_element(),
                    )
                    .into_any_element(),
                Phase::Fading => animated_bar(1.0)
                    .child(
                        div()
                            .size_full()
                            .bg(theme.colors.accent)
                            .rounded_r_full()
                            .with_animations(
                                "progress-finished",
                                vec![
                                    Animation::new(Duration::from_millis(200)),
                                    Animation::new(Duration::from_millis(250))
                                        .with_easing(ease_out_quint()),
                                ],
                                |this, stage, delta| {
                                    this.opacity(if stage == 0 { 1. } else { 1. - delta })
                                },
                            )
                            .into_any_element(),
                    )
                    .into_any_element(),
            })
    }
}

fn animated_bar(target: f32) -> SpringAnimationElement<Div> {
    div().h_full().with_spring(
        "open-progress-fill",
        SpringAnimation::new(SpringConfig::new(1000., 63., 1.))
            .to(target.clamp(0.0, 1.0))
            .from(0.0),
        |this, value| this.w(relative(value.clamp(0.0, 1.0))),
    )
}
