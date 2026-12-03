use std::time::Duration;

use gpui::{
    Animation, AnimationExt as _, Div, IntoElement, ParentElement, SharedString, Styled,
    Transformation, div, percentage, px,
};

use crate::ui::icons::{Icon, icon};
use crate::ui::theme;

const SIZE: f32 = 14.0;
const TURN: Duration = Duration::from_millis(900);

pub fn spinner(id: &'static str) -> impl IntoElement {
    icon(Icon::Spinner, px(SIZE))
        .text_color(theme::text_muted())
        .with_animation(id, Animation::new(TURN).repeat(), |svg, t| {
            svg.with_transformation(Transformation::rotate(percentage(t)))
        })
}

pub fn spinner_line(id: &'static str, text: impl Into<SharedString>) -> Div {
    div()
        .flex()
        .items_center()
        .gap(px(6.0))
        .child(spinner(id))
        .child(text.into())
}
