use std::rc::Rc;

use gpui_kit::base::{
    ElementExt as _, Scrollbar, ScrollbarAxis, ScrollbarHandle, ScrollbarMode, ScrollbarStyles,
    StyledExt as _,
};
use gpui_kit::*;

use crate::ui::{Theme, get_theme};

struct ViewCenterAnchor {
    item_count: usize,
    /// Callback passed by caller to calculate item height with given width
    item_height: Rc<dyn Fn(Pixels, &mut Window, &mut App) -> Pixels>,
}

/// Persistent state if [`ScrollArea::keep_view_center`].
#[derive(Default)]
struct AnchorState {
    last_width: Option<Pixels>,
}

#[derive(IntoElement)]
pub struct ScrollArea<H: ScrollbarHandle + Clone + 'static> {
    handle: H,
    axis: ScrollbarAxis,
    mode: ScrollbarMode,
    id: Option<ElementId>,
    anchor: Option<ViewCenterAnchor>,
    children: Vec<AnyElement>,
    style: StyleRefinement,
}

// Not every builder method is used by the current call sites yet.
impl<H: ScrollbarHandle + Clone + 'static> ScrollArea<H> {
    pub fn new(handle: H) -> Self {
        Self {
            handle,
            axis: ScrollbarAxis::Vertical,
            mode: ScrollbarMode::Always,
            id: None,
            anchor: None,
            style: StyleRefinement::default(),
            children: Vec::new(),
        }
    }

    /// Override the default vertical axis.
    pub fn _axis(mut self, axis: impl Into<ScrollbarAxis>) -> Self {
        self.axis = axis.into();
        self
    }

    /// Override the default [`ScrollbarMode::Always`].
    pub fn _mode(mut self, mode: ScrollbarMode) -> Self {
        self.mode = mode;
        self
    }

    pub fn id(mut self, id: impl Into<ElementId>) -> Self {
        self.id = Some(id.into());
        self
    }

    pub fn keep_view_center(
        mut self,
        item_count: usize,
        item_height: impl Fn(Pixels, &mut Window, &mut App) -> Pixels + 'static,
    ) -> Self {
        if item_count == 0 {
            return self;
        }
        self.anchor = Some(ViewCenterAnchor {
            item_count,
            item_height: Rc::new(item_height),
        });
        self
    }
}

impl<H: ScrollbarHandle + Clone + 'static> Styled for ScrollArea<H> {
    fn style(&mut self) -> &mut StyleRefinement {
        &mut self.style
    }
}

impl<H: ScrollbarHandle + Clone + 'static> ParentElement for ScrollArea<H> {
    fn extend(&mut self, elements: impl IntoIterator<Item = AnyElement>) {
        self.children.extend(elements);
    }
}

impl<H: ScrollbarHandle + Clone + 'static> RenderOnce for ScrollArea<H> {
    fn render(self, window: &mut Window, app: &mut App) -> impl IntoElement {
        let scrollbar_styles = theme_scrollbar_styles(&get_theme(app));
        let mut scrollbar = Scrollbar::new(&self.handle)
            .axis(self.axis)
            .mode(self.mode)
            .styles(move |_| scrollbar_styles);
        if let Some(id) = self.id.clone() {
            scrollbar = scrollbar.id(id);
        }

        let mut wrapper = div()
            // The scrollbar is absolutely positioned over this element.
            .relative()
            .children(self.children)
            .child(scrollbar);

        if let Some(anchor) = self.anchor {
            let state = window.use_keyed_state(
                (
                    self.id.clone().unwrap_or_else(|| "scroll-area".into()),
                    "view-center-anchor",
                ),
                app,
                |_, _| AnchorState::default(),
            );
            let handle = self.handle.clone();
            wrapper = wrapper.on_prepaint(move |bounds, window, cx| {
                let width = bounds.size.width;
                if state.read(cx).last_width == Some(width) {
                    return;
                }
                state.update(cx, |state, _| state.last_width = Some(width));

                let item_height = (anchor.item_height)(width, window, cx);
                let content_height = px(f32::from(item_height) * anchor.item_count as f32);
                let viewport_height = bounds.size.height;
                let view = window.current_view();
                let handle = handle.clone();
                window.defer(cx, move |_window, app| {
                    anchor_view_center(&handle, content_height, viewport_height);
                    app.notify(view);
                });
            });
        }

        wrapper.refine_style(&self.style)
    }
}

fn theme_scrollbar_styles(theme: &Theme) -> ScrollbarStyles {
    let radius = theme.radii.small;
    ScrollbarStyles::default()
        .track(|track| {
            track
                .bg(transparent_black())
                .border_color(transparent_black())
                .width(px(16.))
        })
        .track_hover(|track| track.bg(transparent_black()))
        .track_active(|track| track.bg(transparent_black()))
        .thumb(|thumb| {
            thumb
                .bg(theme.colors.text.hint.opacity(0.45))
                .width(px(6.))
                .inset(px(4.))
                .radius(radius)
                .min_length(px(48.))
        })
        .thumb_hover(|thumb| {
            thumb
                .bg(theme.colors.text.secondary.opacity(0.65))
                .width(px(6.))
                .inset(px(4.))
                .radius(radius)
                .min_length(px(48.))
        })
        .thumb_active(|thumb| {
            thumb
                .bg(theme.colors.accent.opacity(0.85))
                .width(px(6.))
                .inset(px(4.))
                .radius(radius)
                .min_length(px(48.))
        })
}

pub fn anchor_view_center(
    handle: &impl ScrollbarHandle,
    new_content_height: Pixels,
    new_viewport_height: Pixels,
) {
    let old_content = f32::from(handle.content_size().height);
    let old_viewport = f32::from(handle.viewport_bounds().size.height);
    if old_content <= 0.0 || old_viewport <= 0.0 {
        return;
    }

    let offset = handle.offset();
    let new_content = f32::from(new_content_height);
    let new_viewport = f32::from(new_viewport_height);

    // Content position at the viewport center, as a fraction of the content
    let fraction = ((-f32::from(offset.y) + old_viewport / 2.0) / old_content).clamp(0.0, 1.0);
    let max_scroll_top = (new_content - new_viewport).max(0.0);
    let new_scroll_top = (fraction * new_content - new_viewport / 2.0).clamp(0.0, max_scroll_top);

    handle.set_offset(point(offset.x, px(-new_scroll_top)));
}
