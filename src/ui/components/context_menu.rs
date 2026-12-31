use std::rc::Rc;

use gpui::{
    Anchor, AnyElement, App, ElementId, FocusHandle, InteractiveElement, IntoElement,
    ParentElement, Pixels, Point, SharedString, StatefulInteractiveElement, Styled, Window,
    anchored, deferred, div, prelude::FluentBuilder, px,
};

use crate::ui::components::focus::{self, Tabbable};
use crate::ui::components::popover::{ITEM_RADIUS, popover};
use crate::ui::icons::{Icon, icon};
use crate::ui::theme;

pub type MenuAction = Rc<dyn Fn(&mut Window, &mut App)>;

pub struct MenuItem {
    pub id: ElementId,
    /// `None` keeps the slot empty, so the labels stay aligned.
    pub icon: Option<Icon>,
    pub label: SharedString,
    pub disabled: bool,
    pub on_click: MenuAction,
}

pub fn context_menu(
    position: Point<Pixels>,
    title: SharedString,
    focus: &FocusHandle,
    items: Vec<MenuItem>,
    on_close: impl Fn(&mut Window, &mut App) + 'static,
) -> AnyElement {
    let on_close = Rc::new(on_close);
    let (out_close, key_close) = (on_close.clone(), on_close.clone());
    let menu = div()
        .id("context-menu")
        .track_focus(focus)
        .occlude()
        .w(px(224.0))
        .flex()
        .flex_col()
        .map(popover)
        .on_mouse_down_out(move |_, window, cx| out_close(window, cx))
        .on_key_down(move |e, window, cx| match e.keystroke.key.as_str() {
            "escape" => {
                key_close(window, cx);
                cx.stop_propagation();
            }
            // The menu tracks the focus it was opened with, so the arrows walk its items.
            "up" | "down" => {
                focus::step(e.keystroke.key == "up", window, cx);
                cx.stop_propagation();
            }
            _ => {}
        })
        .child(
            div()
                .px(px(8.0))
                .pt(px(4.0))
                .pb(px(6.0))
                .mb(px(4.0))
                .border_b_1()
                .border_color(theme::border_subtle())
                .truncate()
                .text_size(theme::TEXT_XS)
                .font_weight(gpui::FontWeight::SEMIBOLD)
                .text_color(theme::text_muted())
                .child(title),
        )
        .children(items.into_iter().map(|item| {
            let close = on_close.clone();
            let on_click = item.on_click;
            div()
                .id(item.id)
                .flex()
                .items_center()
                .gap(px(8.0))
                .h(px(32.0))
                .px(px(8.0))
                .rounded(px(ITEM_RADIUS))
                .border_1()
                .border_color(gpui::transparent_black())
                .text_size(theme::TEXT_MD)
                .when(item.disabled, |s| s.opacity(0.4))
                .when(!item.disabled, |s| {
                    s.tabbable()
                        .cursor_pointer()
                        .hover(|s| s.bg(theme::hover()))
                        .active(|s| s.bg(theme::pressed()))
                        .on_click(move |_, window, cx| {
                            on_click(window, cx);
                            close(window, cx);
                        })
                })
                .child(match item.icon {
                    Some(glyph) => icon(glyph, px(14.0))
                        .text_color(theme::text_muted())
                        .into_any_element(),
                    None => div().flex_none().size(px(14.0)).into_any_element(),
                })
                .child(div().flex_1().child(item.label))
        }));
    deferred(
        anchored()
            .position(position)
            .anchor(Anchor::TopLeft)
            .snap_to_window_with_margin(px(8.0))
            .child(menu),
    )
    .with_priority(3)
    .into_any_element()
}
