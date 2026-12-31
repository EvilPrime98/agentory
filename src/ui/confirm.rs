//! Confirm dialog. The result is delivered through a callback:
//! `Some(true)` confirmed, `Some(false)` cancelled, `None` dismissed (Esc / backdrop).

use gpui::{
    App, AppContext as _, Context, Entity, FocusHandle, Focusable, Global, InteractiveElement,
    IntoElement, ParentElement, Render, SharedString, StatefulInteractiveElement, Styled, Window,
    div, px,
};

use crate::i18n::t;
use crate::ui::components::button::{ButtonVariant, button};
use crate::ui::components::focus::Tabbable;
use crate::ui::components::modal;
use crate::ui::theme;

pub struct ConfirmOptions {
    pub title: SharedString,
    pub message: SharedString,
    pub confirm_label: SharedString,
    pub cancel_label: SharedString,
    /// Shows a checkbox (see `checkbox`); its state is passed to the callback.
    pub dont_ask_again: bool,
    pub checkbox_label: SharedString,
    pub checkbox_checked: bool,
}

impl ConfirmOptions {
    pub fn new(title: impl Into<SharedString>, message: impl Into<SharedString>) -> Self {
        Self {
            title: title.into(),
            message: message.into(),
            confirm_label: t("common.confirm").into(),
            cancel_label: t("common.cancel").into(),
            dont_ask_again: false,
            checkbox_label: t("confirm.dont_ask_again").into(),
            checkbox_checked: false,
        }
    }

    /// Show a checkbox with a custom label and initial state.
    pub fn checkbox(mut self, label: impl Into<SharedString>, checked: bool) -> Self {
        self.dont_ask_again = true;
        self.checkbox_label = label.into();
        self.checkbox_checked = checked;
        self
    }

    pub fn labels(
        mut self,
        confirm: impl Into<SharedString>,
        cancel: impl Into<SharedString>,
    ) -> Self {
        self.confirm_label = confirm.into();
        self.cancel_label = cancel.into();
        self
    }
}

type Callback = Box<dyn FnOnce(Option<bool>, bool, &mut App)>;

struct Pending {
    options: ConfirmOptions,
    dont_ask: bool,
    on_answer: Callback,
}

pub struct ConfirmHost {
    pending: Option<Pending>,
    focus: FocusHandle,
}

struct ConfirmGlobal(Entity<ConfirmHost>);
impl Global for ConfirmGlobal {}

pub fn init(cx: &mut App) -> Entity<ConfirmHost> {
    modal::bind_keys(cx);
    let host = cx.new(|cx| ConfirmHost {
        pending: None,
        focus: cx.focus_handle(),
    });
    cx.set_global(ConfirmGlobal(host.clone()));
    host
}

/// Ask the user. `on_answer(answer, dont_ask_again, cx)` runs once. A second `ask` while one is
/// open dismisses the first (answer `None`).
pub fn ask(
    cx: &mut App,
    options: ConfirmOptions,
    on_answer: impl FnOnce(Option<bool>, bool, &mut App) + 'static,
) {
    let Some(host) = cx.try_global::<ConfirmGlobal>().map(|g| g.0.clone()) else {
        return;
    };
    let previous = host.update(cx, |host, cx| {
        let previous = host.pending.take();
        host.pending = Some(Pending {
            dont_ask: options.checkbox_checked,
            options,
            on_answer: Box::new(on_answer),
        });
        cx.notify();
        previous
    });
    if let Some(p) = previous {
        (p.on_answer)(None, false, cx);
    }
}

impl ConfirmHost {
    fn resolve(&mut self, answer: Option<bool>, cx: &mut Context<Self>) {
        if let Some(p) = self.pending.take() {
            let dont_ask = p.dont_ask;
            cx.notify();
            // Run after this update so the callback may call `ask` again.
            cx.defer(move |cx| (p.on_answer)(answer, dont_ask, cx));
        }
    }
}

impl Focusable for ConfirmHost {
    fn focus_handle(&self, _cx: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl Render for ConfirmHost {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let Some(p) = &self.pending else {
            return div().into_any_element();
        };
        // Not `is_focused`: Tab moves to the buttons inside.
        if !self.focus.contains_focused(window, cx) {
            window.focus(&self.focus, cx);
        }
        let dont_ask = p.dont_ask;
        let checkbox = p.options.dont_ask_again.then(|| {
            let mut tick = div()
                .size(px(16.0))
                .rounded(px(4.0))
                .border_1()
                .border_color(theme::accent());
            if dont_ask {
                tick = tick.bg(theme::accent());
            }
            div()
                .id("confirm-dont-ask")
                .border_1()
                .border_color(gpui::transparent_black())
                .rounded(px(4.0))
                .tabbable()
                .flex()
                .items_center()
                .gap(px(8.0))
                .cursor_pointer()
                .text_size(theme::TEXT_MD)
                .text_color(theme::text_muted())
                .on_click(cx.listener(|this, _, _, cx| {
                    if let Some(p) = &mut this.pending {
                        p.dont_ask = !p.dont_ask;
                        cx.notify();
                    }
                }))
                .child(tick)
                .child(p.options.checkbox_label.clone())
        });

        let card = modal::card(360.0, p.options.title.clone())
            .child(
                div()
                    .id("confirm-message")
                    .min_w_0()
                    .max_h(px(320.0))
                    .overflow_y_scroll()
                    .text_size(theme::TEXT_MD)
                    .line_height(px(19.5))
                    .text_color(theme::text_secondary())
                    .child(p.options.message.clone()),
            )
            .children(checkbox)
            .child(
                modal::actions_row()
                    .child(button(
                        "confirm-cancel",
                        p.options.cancel_label.clone(),
                        ButtonVariant::Secondary,
                        cx.listener(|this, _, _, cx| this.resolve(Some(false), cx)),
                    ))
                    .child(button(
                        "confirm-ok",
                        p.options.confirm_label.clone(),
                        ButtonVariant::Classic,
                        cx.listener(|this, _, _, cx| this.resolve(Some(true), cx)),
                    )),
            );
        let host = cx.entity();
        modal::modal(&self.focus, card, move |_, cx| {
            host.update(cx, |this, cx| this.resolve(None, cx))
        })
        .into_any_element()
    }
}
