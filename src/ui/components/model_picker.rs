use std::rc::Rc;

use gpui::{
    AnyElement, App, ClickEvent, ElementId, FocusHandle, InteractiveElement, IntoElement,
    ParentElement, Pixels, Point, SharedString, StatefulInteractiveElement, Styled, Window, div,
    px,
};

use crate::model::MODEL_CHOICES;
use crate::ui::components::context_menu::{MenuItem, context_menu};
use crate::ui::components::focus::Tabbable;
use crate::ui::components::tooltip::tooltip;
use crate::ui::icons::{Icon, icon};
use crate::ui::theme;

pub struct ModelMenu {
    pub key: String,
    pub position: Point<Pixels>,
}

pub fn model_name(model: &str) -> SharedString {
    if !MODEL_CHOICES.contains(&model) {
        return model.to_string().into();
    }
    let (first, rest) = model.split_at(1);
    format!("{}{rest}", first.to_ascii_uppercase()).into()
}

pub fn model_button(
    id: impl Into<ElementId>,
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
        // Fixed, so the selectors line up whatever the model's name.
        .w(px(128.0))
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
                .child(current.map_or_else(|| default_label.clone(), model_name)),
        )
        .child(icon(Icon::ChevronDown, px(12.0)).text_color(theme::text_muted()))
        .into_any_element()
}

pub fn model_menu(
    menu: &ModelMenu,
    current: Option<&str>,
    declared: Option<&str>,
    default_label: SharedString,
    focus: &FocusHandle,
    on_pick: impl Fn(Option<&str>, &mut App) + 'static,
    on_close: impl Fn(&mut Window, &mut App) + 'static,
) -> AnyElement {
    let on_pick = Rc::new(on_pick);
    let other = declared.filter(|m| !MODEL_CHOICES.contains(m));
    let items = MODEL_CHOICES
        .into_iter()
        .chain(other)
        .enumerate()
        .map(|(i, name)| {
            let model = (i > 0).then(|| name.to_string());
            let pick = on_pick.clone();
            MenuItem {
                id: ("model-choice", i).into(),
                icon: (model.as_deref() == current).then_some(Icon::Check),
                label: model
                    .as_deref()
                    .map_or_else(|| default_label.clone(), model_name),
                disabled: false,
                on_click: Rc::new(move |_, cx| pick(model.as_deref(), cx)),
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
