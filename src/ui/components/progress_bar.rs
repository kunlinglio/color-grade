use std::collections::VecDeque;
use std::sync::Arc;

use anyhow::Context as _;
use futures::channel::mpsc::UnboundedReceiver;
use gpui_kit::*;

use crate::progress::Progress;
use crate::ui::get_theme;

pub struct ProgressBar {
    /// The stack of a seris of progress.
    /// Only the top one will be displayed.
    stack: Vec<Arc<dyn Progress>>,
    delaying: VecDeque<(Arc<dyn Progress>, Task<()>)>,

    _listen_change_task: Task<()>,
}

impl ProgressBar {
    pub fn new(mut change_rx: UnboundedReceiver<()>, cx: &mut Context<Self>) -> Self {
        let _listen_change_task = cx.spawn(async move |this, cx| {
            while let Ok(_) = change_rx.recv().await {
                log_if_err!(
                    this.update(cx, |this, cx| {
                        while this.stack.last().is_some_and(|p| p.fraction().is_none()) {
                            this.stack.pop();
                        }
                        cx.notify();
                    })
                    .context("Failed to update ProgressBar after change message arrived")
                )
            }
        });
        Self {
            stack: Vec::new(),
            delaying: VecDeque::new(),
            _listen_change_task,
        }
    }

    pub fn push(&mut self, progress: Arc<dyn Progress>, cx: &mut Context<Self>) {
        if let Some(delay) = progress.display_delay() {
            let task = cx.spawn(async move |this, cx| {
                cx.background_executor().timer(delay).await;
                log_if_err!(
                    this.update(cx, |this, cx| {
                        let progress = this.delaying.pop_front().unwrap();
                        if let Some(_) = progress.0.fraction() {
                            this.stack.push(progress.0.clone());
                            cx.notify();
                        }
                    })
                    .context("Failed to update ProgressBar when delay timeout")
                );
            });
            self.delaying.push_back((progress, task));
        } else {
            self.stack.push(progress);
            cx.notify();
        }
    }

    fn fraction(&self) -> Option<f32> {
        let progress = self.stack.last()?;
        progress.fraction()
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
            .child(
                div()
                    .h_full()
                    .bg(theme.colors.accent)
                    .w(match self.fraction() {
                        Some(f) => relative(f),
                        None => relative(0.),
                    }),
            )
    }
}
