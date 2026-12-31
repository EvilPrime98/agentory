use gpui::{
    AnyWindowHandle, App, AppContext as _, Context, Entity, FocusHandle, Focusable, Global,
    InteractiveElement, IntoElement, MouseButton, ParentElement, Render, Styled, Subscription,
    Window, div, px,
};

use crate::i18n::t;
use crate::state::Stores;
use crate::ui::command_editor::field;
use crate::ui::components::text_input::{TextInput, TextInputEvent};
use crate::ui::theme;

pub struct IdeaCapture {
    project_id: Option<String>,
    input: Entity<TextInput>,
    return_to: Option<(AnyWindowHandle, FocusHandle)>,
    focus_input: bool,
    _sub: Subscription,
}

struct CaptureGlobal(Entity<IdeaCapture>);
impl Global for CaptureGlobal {}

pub fn init(cx: &mut App) -> Entity<IdeaCapture> {
    let host = cx.new(|cx| {
        let input = cx.new(|cx| TextInput::new(t("focus.capture.placeholder"), cx).joining_lines());
        let sub = cx.subscribe(
            &input,
            |this: &mut IdeaCapture, _, ev: &TextInputEvent, cx| match ev {
                TextInputEvent::Submit => this.save(cx),
                TextInputEvent::Cancel => this.close(cx),
                TextInputEvent::Changed => {}
            },
        );
        IdeaCapture {
            project_id: None,
            input,
            return_to: None,
            focus_input: false,
            _sub: sub,
        }
    });
    cx.set_global(CaptureGlobal(host.clone()));
    host
}

pub fn open(project_id: &str, window: &mut Window, cx: &mut App) {
    let Some(host) = cx.try_global::<CaptureGlobal>().map(|g| g.0.clone()) else {
        return;
    };
    let return_to = window.focused(cx).map(|f| (window.window_handle(), f));
    host.update(cx, |h, cx| {
        if h.project_id.is_some() {
            return;
        }
        h.input.update(cx, |i, cx| {
            i.set_placeholder(t("focus.capture.placeholder"));
            i.set_value("", cx)
        });
        h.project_id = Some(project_id.to_string());
        h.return_to = return_to;
        h.focus_input = true;
        cx.notify();
    });
}

impl IdeaCapture {
    fn close(&mut self, cx: &mut Context<Self>) {
        if self.project_id.take().is_none() {
            return;
        }
        cx.notify();
        if let Some((window, previous)) = self.return_to.take() {
            cx.defer(move |cx| {
                window
                    .update(cx, |_, window, cx| window.focus(&previous, cx))
                    .ok();
            });
        }
    }

    fn save(&mut self, cx: &mut Context<Self>) {
        let Some(project_id) = self.project_id.clone() else {
            return;
        };
        let text = self.input.read(cx).value().to_string();
        let focus = cx.global::<Stores>().focus.clone();
        focus.update(cx, |f, cx| f.park(&text, &project_id, cx));
        self.close(cx);
    }
}

impl Render for IdeaCapture {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if self.project_id.is_none() {
            return div().into_any_element();
        }
        if std::mem::take(&mut self.focus_input) {
            window.focus(&self.input.focus_handle(cx), cx);
        }
        div()
            .id("idea-capture-overlay")
            .absolute()
            .inset_0()
            .flex()
            .justify_center()
            .items_start()
            .p(px(16.0))
            .pt(px(120.0))
            .bg(theme::scrim())
            .occlude()
            // The field is the only control: Tab must not walk what is behind.
            .on_key_down(|event, _, cx| {
                if event.keystroke.key == "tab" {
                    cx.stop_propagation();
                }
            })
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _, _, cx| this.close(cx)),
            )
            .child(
                div()
                    .id("idea-capture")
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .w(px(520.0))
                    .max_w_full()
                    .p(px(16.0))
                    .bg(theme::bg_modal())
                    .shadow(theme::shadow_modal())
                    .border_1()
                    .border_color(theme::border_subtle())
                    .rounded(px(12.0))
                    .child(field(t("focus.capture.title").into(), self.input.clone())),
            )
            .into_any_element()
    }
}
