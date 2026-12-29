use gpui::{Styled, px};

use crate::ui::theme;

/// Inner radius of a popover's rows: the surface's 8 px radius less its 4 px padding.
pub const ITEM_RADIUS: f32 = 4.0;

/// The floating surface of menus and popovers. The padding suits rows with their own hover fill; a
/// popover holding plain content sets a larger one after this.
pub fn popover<E: Styled>(el: E) -> E {
    el.p(px(4.0))
        .rounded(px(8.0))
        .border_1()
        .border_color(theme::border_subtle())
        .bg(theme::bg_menu())
        .shadow(theme::shadow_float())
        .text_color(theme::text())
}
