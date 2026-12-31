use gpui::{
    AnyElement, App, Div, Entity, Focusable, IntoElement, ParentElement, Render, RenderOnce,
    StyleRefinement, Styled, Window, div, px,
};

use crate::ui::components::text_input::TextInput;
use crate::ui::theme;

/// Height of a one-line field, the same as a dropdown.
pub const FIELD_H: f32 = 32.0;

#[derive(IntoElement)]
pub struct Field<V: 'static + Focusable + Render> {
    base: Div,
    entity: Entity<V>,
    child: AnyElement,
}

pub fn field_box<V: Focusable + Render>(entity: &Entity<V>) -> Field<V> {
    Field {
        base: div()
            .flex()
            .min_w_0()
            .rounded(px(4.0))
            .border_1()
            .bg(theme::bg_app()),
        entity: entity.clone(),
        child: entity.clone().into_any_element(),
    }
}

pub fn input_field(input: &Entity<TextInput>) -> Field<TextInput> {
    field_box(input).h(px(FIELD_H)).px(px(8.0))
}

impl<V: Focusable + Render> Field<V> {
    pub fn leading(mut self, element: impl IntoElement) -> Self {
        self.base = self.base.child(element);
        self
    }
}

impl<V: Focusable + Render> Styled for Field<V> {
    fn style(&mut self) -> &mut StyleRefinement {
        self.base.style()
    }
}

impl<V: Focusable + Render> RenderOnce for Field<V> {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let focused = self.entity.focus_handle(cx).is_focused(window);
        self.base
            .border_color(if focused {
                theme::accent()
            } else {
                theme::border_control()
            })
            .child(self.child)
    }
}
