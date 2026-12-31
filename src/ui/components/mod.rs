pub mod button;
pub mod card;
pub mod checkbox;
pub mod context_menu;
pub mod dropdown;
pub mod field;
pub mod focus;
pub mod fold;
pub mod highlight;
pub mod icon_button;
pub mod markdown;
pub mod modal;
pub mod model_picker;
pub mod note;
pub mod popover;
pub mod preview;
pub mod scrollbar;
pub mod segmented;
pub mod selectable;
pub mod smooth_scroll;
pub mod spinner;
pub mod text_area;
pub mod text_input;
pub mod tooltip;

pub fn is_altgr(ks: &gpui::Keystroke) -> bool {
    ks.modifiers.control
        && ks.modifiers.alt
        && ks
            .key_char
            .as_deref()
            .is_some_and(|c| c != ks.key && !c.is_empty() && !c.chars().any(char::is_control))
}
