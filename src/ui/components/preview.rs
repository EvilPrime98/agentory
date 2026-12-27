use gpui::{
    ClipboardItem, Context, CursorStyle, FocusHandle, IntoElement, KeyDownEvent, MouseButton,
    MouseDownEvent, MouseMoveEvent, MouseUpEvent, ParentElement, Render, Styled, Window, div,
    prelude::*, px,
};

use super::markdown::markdown_selectable;
use super::selectable::{TextSelection, drag_tracker};
use super::smooth_scroll::SmoothScroll;
use crate::i18n::t;
use crate::ui::theme;

/// A scrolling Markdown document whose text can be selected and copied.
pub struct Preview {
    id: &'static str,
    text: String,
    scroll: SmoothScroll,
    selection: TextSelection,
    focus: FocusHandle,
}

impl Preview {
    pub fn new(id: &'static str, text: String, cx: &mut Context<Self>) -> Self {
        Self {
            id,
            text,
            scroll: SmoothScroll::new(),
            selection: TextSelection::default(),
            focus: cx.focus_handle(),
        }
    }

    /// Ignores equal text; otherwise clears the selection and redraws.
    pub fn set_text(&mut self, text: String, cx: &mut Context<Self>) {
        if text == self.text {
            return;
        }
        self.text = text;
        self.selection.reset();
        cx.notify();
    }

    /// Scrolls while a drag is held past the top or bottom edge.
    fn autoscroll(&mut self, window: &mut Window) {
        let Some(step) = self.selection.edge_step(self.scroll.viewport()) else {
            return;
        };
        let moved = self.scroll.scroll_by(step);
        self.selection.follow_pointer();
        if moved {
            window.request_animation_frame();
        }
    }
}

impl Render for Preview {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        // Before `new_frame`: hit testing reads the previous frame's layouts.
        self.autoscroll(window);
        self.selection.new_frame();
        let sink = self.selection.sink(0);
        let body = if self.text.trim().is_empty() {
            div()
                .text_size(px(12.0))
                .text_color(theme::text_muted())
                .child(t("skill_editor.nothing_to_preview"))
        } else {
            markdown_selectable(&self.text, &sink).cursor(CursorStyle::IBeam)
        };
        let content = div()
            .id(self.id)
            .flex()
            .flex_col()
            .p(px(16.0))
            .child(body)
            .child(sink.marker());

        div()
            .relative()
            .flex()
            .flex_col()
            .flex_1()
            .min_w_0()
            .rounded(px(6.0))
            .border_1()
            .border_color(theme::border_subtle())
            .bg(theme::bg_app())
            .track_focus(&self.focus)
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, ev: &MouseDownEvent, _, cx| {
                    this.selection.press(ev.position);
                    cx.notify();
                }),
            )
            .on_key_down(cx.listener(|this, e: &KeyDownEvent, _, cx| {
                let ks = &e.keystroke;
                let m = &ks.modifiers;
                if (m.control || m.platform)
                    && !m.alt
                    && !m.shift
                    && ks.key == "c"
                    && let Some(text) = this.selection.text()
                {
                    cx.write_to_clipboard(ClipboardItem::new_string(text));
                    cx.stop_propagation();
                }
            }))
            .child(self.scroll.pinned(content, window))
            .child(drag_tracker(
                self.selection.dragging(),
                cx.listener(|this, ev: &MouseMoveEvent, _, cx| {
                    if this.selection.drag(ev) {
                        cx.notify();
                    }
                }),
                cx.listener(|this, _: &MouseUpEvent, _, cx| {
                    if this.selection.release() {
                        cx.notify();
                    }
                }),
            ))
    }
}
