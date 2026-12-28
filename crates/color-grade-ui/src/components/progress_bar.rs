use std::sync::{Arc, Weak};
use std::time::Duration;

use anyhow::Context as _;
use gpui::*;

use crate::theme::get_theme;
use color_grade_core::task::{Progress, ProgressNotifier};

enum Phase {
    /// Nothing on display.
    Idle,
    /// The task on top of the stack is running.
    /// `need_reset` asks the next frame to send the spring back to zero,
    /// which is needed when taking over from a fade and the spring is still at full.
    Running { need_reset: bool },
    /// All task has ended: hold at full, then fade.
    Fading { _timer: Task<()> },
}

pub struct ProgressBar {
    /// The stack of a seris of progress.
    /// Only the top one will be displayed.
    stack: Vec<(Task<()>, Weak<dyn Progress>)>,
    phase: Phase,
}

impl ProgressBar {
    pub fn new() -> Self {
        Self {
            stack: Vec::new(),
            phase: Phase::Idle,
        }
    }

    pub fn track<P: Progress + 'static>(
        &mut self,
        mut progress: P,
        cx: &mut Context<Self>,
    ) -> Arc<P> {
        let (tx, rx) = async_channel::bounded(1);
        let notifier = ProgressNotifier::new(move || {
            let _ = tx.try_send(());
        });
        progress.on_change(notifier);
        let progress = Arc::new(progress);
        let weak_progress = Arc::downgrade(&progress);
        let weak_progress: Weak<dyn Progress> = weak_progress;

        if let Some(delay) = progress.display_delay() {
            cx.spawn(async move |this, cx| {
                cx.background_executor().timer(delay).await;
                log_if_err!(
                    this.update(cx, |this, cx| {
                        // The task may have ended during the delay.
                        if weak_progress.upgrade().is_some() {
                            this.push(weak_progress, rx, cx);
                            cx.notify();
                        }
                    })
                    .context("Failed to update ProgressBar when delay timeout")
                );
            })
            .detach();
        } else {
            self.push(weak_progress, rx, cx);
            cx.notify();
        }
        progress
    }

    /// Put a task on display.
    fn push(
        &mut self,
        progress: Weak<dyn Progress>,
        change_rx: async_channel::Receiver<()>,
        cx: &mut Context<Self>,
    ) {
        self.phase = Phase::Running {
            need_reset: !matches!(self.phase, Phase::Idle),
        };
        let listen_task = cx.spawn(async move |this, cx| {
            while let Ok(_) = change_rx.recv().await {
                log_if_err!(
                    this.update(cx, |this, cx| {
                        // A task ends its progress by dropping its `Arc`, and the next change message pops it.
                        let mut ended = false;
                        while this.stack.last().is_some_and(|p| p.1.upgrade().is_none()) {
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
        self.stack.push((listen_task, progress));
    }

    /// Hold at full, then fade, then go back to idle.
    fn start_fading(&mut self, cx: &mut Context<Self>) {
        let _timer = cx.spawn(async move |this, cx| {
            cx.background_executor()
                .timer(Duration::from_millis(450))
                .await;
            log_if_err!(
                this.update(cx, |this, cx| {
                    // A new task may have taken over meanwhile.
                    if matches!(this.phase, Phase::Fading { _timer: _ }) {
                        // The timer must be myself
                        this.phase = Phase::Idle;
                        cx.notify();
                    }
                })
                .context("Failed to idle ProgressBar after fade")
            );
        });
        self.phase = Phase::Fading { _timer };
    }

    fn fraction(&self) -> Option<f32> {
        Some(self.stack.last()?.1.upgrade()?.fraction())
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
                Phase::Running { need_reset: snap } => {
                    // One frame back at zero, then the spring follows the task.
                    self.phase = Phase::Running { need_reset: false };
                    animated_bar(self.fraction().unwrap_or(1.0), snap)
                        .child(
                            div()
                                .size_full()
                                .bg(theme.colors.accent)
                                .rounded_r_full()
                                .into_any_element(),
                        )
                        .into_any_element()
                }
                Phase::Fading { .. } => animated_bar(1.0, false)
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

fn animated_bar(target: f32, need_playback: bool) -> SpringAnimationElement<Div> {
    div().h_full().with_spring(
        "open-progress-fill",
        SpringAnimation::new(SpringConfig::new(1000., 63., 1.))
            .to(target.clamp(0.0, 1.0))
            .from(0.0)
            .playback(if need_playback {
                SpringPlayback::Cancelled
            } else {
                SpringPlayback::Running
            }),
        |this, value| this.w(relative(value.clamp(0.0, 1.0))),
    )
}
