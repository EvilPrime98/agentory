use std::cell::Cell;
use std::rc::Rc;

use gpui::{
    ColorExt, Div, InteractiveElement, IntoElement, ListState, MouseButton, MouseMoveEvent,
    MouseUpEvent, ParentElement, ScrollHandle, StatefulInteractiveElement, Styled, canvas, div,
    point, px,
};

use crate::ui::theme;

const MIN_THUMB: f32 = 24.0;
const TRACK_W: f32 = 8.0;

/// Something with a vertical scroll position: offsets run from `-max` to 0.
pub trait Scroll: Clone + 'static {
    fn view(&self) -> f32;
    fn max(&self) -> f32;
    fn offset(&self) -> f32;
    fn set(&self, offset: f32);
    fn drag(&self, _started: bool) {}
}

impl Scroll for ScrollHandle {
    fn view(&self) -> f32 {
        f32::from(self.bounds().size.height)
    }

    fn max(&self) -> f32 {
        f32::from(self.max_offset().y)
    }

    fn offset(&self) -> f32 {
        f32::from(ScrollHandle::offset(self).y)
    }

    fn set(&self, offset: f32) {
        let mut p = ScrollHandle::offset(self);
        p.y = px(offset);
        self.set_offset(p);
    }
}

impl Scroll for ListState {
    fn view(&self) -> f32 {
        f32::from(self.viewport_bounds().size.height)
    }

    fn max(&self) -> f32 {
        f32::from(self.max_offset_for_scrollbar().y)
    }

    fn offset(&self) -> f32 {
        f32::from(self.scroll_px_offset_for_scrollbar().y)
    }

    fn set(&self, offset: f32) {
        self.set_offset_from_scrollbar(point(px(0.0), px(offset)));
    }

    fn drag(&self, started: bool) {
        if started {
            self.scrollbar_drag_started();
        } else {
            self.scrollbar_drag_ended();
        }
    }
}

#[derive(Clone, Default)]
pub struct Scrollbar<S: Scroll = ScrollHandle> {
    handle: S,
    drag: Rc<Cell<Option<f32>>>,
    track_top: Rc<Cell<f32>>,
    target: Option<Rc<Cell<f32>>>,
}

impl Scrollbar {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn linked(handle: ScrollHandle, target: Rc<Cell<f32>>) -> Self {
        Self {
            handle,
            target: Some(target),
            ..Self::default()
        }
    }

    pub fn handle(&self) -> &ScrollHandle {
        &self.handle
    }

    pub fn overlay<E>(&self, scroll: E) -> Div
    where
        E: StatefulInteractiveElement + Styled + IntoElement,
    {
        div()
            .relative()
            .flex_1()
            .min_w_0()
            .min_h_0()
            .child(
                scroll
                    .track_scroll(&self.handle)
                    .absolute()
                    .top_0()
                    .left_0()
                    .right_0()
                    .bottom_0(),
            )
            .children(self.bar())
    }
}

impl Scrollbar<ListState> {
    pub fn for_list(state: ListState) -> Self {
        Self {
            handle: state,
            drag: Rc::default(),
            track_top: Rc::default(),
            target: None,
        }
    }
}

impl<S: Scroll> Scrollbar<S> {
    pub fn bar(&self) -> Option<gpui::Stateful<Div>> {
        let view = self.handle.view();
        let max = self.handle.max();
        if max <= 0.0 || view <= 0.0 {
            return None;
        }
        let (top, height) = thumb(view, max, self.handle.offset());
        let dragging = self.drag.get().is_some();

        let down = self.clone();
        let (move_bar, up_bar) = (self.clone(), self.clone());
        let origin = self.track_top.clone();

        Some(
            div()
                .id("scrollbar")
                .absolute()
                .top_0()
                .bottom_0()
                .right_0()
                .w(px(TRACK_W))
                .occlude()
                .on_mouse_down(MouseButton::Left, move |ev, window, cx| {
                    let y = f32::from(ev.position.y) - down.track_top.get();
                    let (top, height) = thumb(view, max, down.handle.offset());
                    let grab = if y >= top && y <= top + height {
                        y - top
                    } else {
                        height / 2.0
                    };
                    down.drag.set(Some(grab));
                    down.handle.drag(true);
                    down.scroll_to(y, grab, view, max);
                    window.refresh();
                    cx.stop_propagation();
                })
                .child(
                    canvas(
                        move |bounds, _, _| origin.set(f32::from(bounds.origin.y)),
                        move |_, _, window, _| {
                            let bar = move_bar.clone();
                            window.on_mouse_event(move |ev: &MouseMoveEvent, phase, window, _| {
                                if !phase.bubble() {
                                    return;
                                }
                                let Some(grab) = bar.drag.get() else { return };
                                let view = bar.handle.view();
                                let max = bar.handle.max();
                                let y = f32::from(ev.position.y) - bar.track_top.get();
                                bar.scroll_to(y, grab, view, max);
                                window.refresh();
                            });
                            let bar = up_bar.clone();
                            window.on_mouse_event(move |_: &MouseUpEvent, phase, window, _| {
                                if phase.bubble() && bar.drag.take().is_some() {
                                    bar.handle.drag(false);
                                    window.refresh();
                                }
                            });
                        },
                    )
                    .absolute()
                    .size_full(),
                )
                .child(
                    div()
                        .id("scrollbar-thumb")
                        .absolute()
                        .top(px(top))
                        .left(px(2.0))
                        .w(px(4.0))
                        .h(px(height))
                        .rounded(px(2.0))
                        .bg(if dragging {
                            theme::accent()
                        } else {
                            theme::text_muted().opacity(0.35)
                        })
                        .hover(|s| s.bg(theme::text_muted().opacity(0.6))),
                ),
        )
    }

    fn scroll_to(&self, y: f32, grab: f32, view: f32, max: f32) {
        if max <= 0.0 {
            return;
        }
        let (_, height) = thumb(view, max, 0.0);
        let frac = ((y - grab) / (view - height).max(1.0)).clamp(0.0, 1.0);
        let offset = -frac * max;
        self.handle.set(offset);
        if let Some(target) = &self.target {
            target.set(offset);
        }
    }
}

fn thumb(view: f32, max: f32, offset: f32) -> (f32, f32) {
    let height = (view * view / (view + max)).clamp(MIN_THUMB.min(view), view);
    let progress = (-offset / max).clamp(0.0, 1.0);
    (progress * (view - height).max(0.0), height)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn thumb_spans_track_proportionally() {
        let (top, h) = thumb(400.0, 400.0, 0.0);
        assert_eq!((top, h), (0.0, 200.0));
        let (top, h) = thumb(400.0, 400.0, -400.0);
        assert_eq!((top, h), (200.0, 200.0));
    }

    #[test]
    fn thumb_has_minimum_height() {
        let (_, h) = thumb(400.0, 100_000.0, 0.0);
        assert_eq!(h, MIN_THUMB);
    }
}
