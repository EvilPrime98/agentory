use std::rc::Rc;

use gpui::{
    AnyElement, App, ClickEvent, ElementId, FocusHandle, InteractiveElement, IntoElement,
    ParentElement, Pixels, Point, SharedString, StatefulInteractiveElement, Styled, Window, div,
    px,
};

use crate::model::MODEL_CHOICES;
use crate::state::prefs::BARE_EFFORTS;
use crate::ui::components::context_menu::{MenuItem, context_menu};
use crate::ui::components::focus::Tabbable;
use crate::ui::components::tooltip::tooltip;
use crate::ui::icons::{Icon, icon};
use crate::ui::pages::settings::capitalize;
use crate::ui::theme;

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Flag {
    Model,
    Effort,
}

impl Flag {
    fn choices(self) -> &'static [&'static str] {
        match self {
            Self::Model => &MODEL_CHOICES,
            Self::Effort => &BARE_EFFORTS,
        }
    }

    pub fn label(self, value: &str) -> SharedString {
        if self.choices()[1..].contains(&value) {
            capitalize(value).into()
        } else {
            value.to_string().into()
        }
    }
}

pub struct FlagMenu {
    pub flag: Flag,
    pub key: String,
    pub position: Point<Pixels>,
}

pub fn model_name(model: &str) -> SharedString {
    Flag::Model.label(model)
}

pub fn flag_button(
    id: impl Into<ElementId>,
    flag: Flag,
    current: Option<&str>,
    default_label: &SharedString,
    hint: &SharedString,
    on_click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> AnyElement {
    div()
        .id(id)
        .flex()
        .flex_none()
        .items_center()
        .justify_between()
        .gap(px(4.0))
        // Fixed, so the selectors line up whatever the value's name.
        .w(px(match flag {
            Flag::Model => 128.0,
            Flag::Effort => 88.0,
        }))
        .h(px(24.0))
        .px(px(6.0))
        .rounded(px(4.0))
        .border_1()
        .border_color(gpui::transparent_black())
        .tabbable()
        .cursor_pointer()
        .hover(|s| s.bg(theme::hover()))
        .text_size(theme::TEXT_XS)
        .text_color(if current.is_some() {
            theme::text()
        } else {
            theme::text_muted()
        })
        .on_click(on_click)
        .tooltip(tooltip(hint.clone()))
        .child(
            div()
                .min_w_0()
                .truncate()
                .child(current.map_or_else(|| default_label.clone(), |v| flag.label(v))),
        )
        .child(icon(Icon::ChevronDown, px(12.0)).text_color(theme::text_muted()))
        .into_any_element()
}

pub fn flag_menu(
    menu: &FlagMenu,
    current: Option<&str>,
    declared: Option<&str>,
    default_label: SharedString,
    focus: &FocusHandle,
    on_pick: impl Fn(Option<&str>, &mut App) + 'static,
    on_close: impl Fn(&mut Window, &mut App) + 'static,
) -> AnyElement {
    let on_pick = Rc::new(on_pick);
    let flag = menu.flag;
    let choices = flag.choices();
    let other = declared.filter(|v| !choices.contains(v));
    let items = choices
        .iter()
        .copied()
        .chain(other)
        .enumerate()
        .map(|(i, name)| {
            let value = (i > 0).then(|| name.to_string());
            let pick = on_pick.clone();
            MenuItem {
                id: ("flag-choice", i).into(),
                icon: (value.as_deref() == current).then_some(Icon::Check),
                label: value
                    .as_deref()
                    .map_or_else(|| default_label.clone(), |v| flag.label(v)),
                disabled: false,
                on_click: Rc::new(move |_, cx| pick(value.as_deref(), cx)),
            }
        })
        .collect();
    context_menu(
        menu.position,
        menu.key.clone().into(),
        focus,
        items,
        on_close,
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_known_choice_is_capitalized() {
        assert_eq!(Flag::Effort.label("high"), "High");
        assert_eq!(Flag::Model.label("opus"), "Opus");
        assert_eq!(Flag::Model.label("claude-opus-5-5"), "claude-opus-5-5");
        assert_eq!(Flag::Effort.label(""), "");
    }
}
