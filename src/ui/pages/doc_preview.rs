use gpui::{
    Context, Entity, EventEmitter, IntoElement, ParentElement, Render, SharedString, Styled,
    Window, div, prelude::*, px,
};

use crate::i18n::{t, t_args};
use crate::route::GoBack;
use crate::state::Stores;
use crate::ui::components::button::small_button;
use crate::ui::components::preview::Preview;
use crate::ui::theme;

pub struct DocPreviewPage {
    rel: String,
    preview: Entity<Preview>,
    load_error: Option<SharedString>,
}

impl EventEmitter<GoBack> for DocPreviewPage {}

impl DocPreviewPage {
    pub fn new(stores: Stores, project_id: String, rel: String, cx: &mut Context<Self>) -> Self {
        let path = stores
            .projects
            .read(cx)
            .get(&project_id)
            .map(|p| p.path.join(&rel));
        let (text, load_error) = match path.map(std::fs::read_to_string) {
            Some(Ok(text)) => (text, None),
            Some(Err(e)) => (String::new(), Some(e.to_string().into())),
            None => (String::new(), Some(t("doc_preview.no_project").into())),
        };
        Self {
            rel,
            preview: cx.new(|cx| Preview::new("doc-preview-pane", text, cx)),
            load_error,
        }
    }
}

impl Render for DocPreviewPage {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .flex()
            .flex_col()
            .flex_1()
            .min_w_0()
            .min_h_0()
            .p(px(24.0))
            .gap(px(12.0))
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap(px(8.0))
                    .child(
                        div()
                            .truncate()
                            .text_size(theme::TEXT_XL)
                            .font_weight(gpui::FontWeight::SEMIBOLD)
                            .child(self.rel.clone()),
                    )
                    .child(small_button(
                        "doc-preview-back",
                        t("common.back"),
                        cx.listener(|_, _, _, cx| cx.emit(GoBack)),
                    )),
            )
            .when_some(self.load_error.clone(), |s, e| {
                s.child(
                    div()
                        .text_size(theme::TEXT_SM)
                        .text_color(theme::error())
                        .child(t_args(
                            "doc_preview.read_failed",
                            &[("path", &self.rel), ("error", &e)],
                        )),
                )
            })
            .child(div().flex().flex_1().min_h_0().child(self.preview.clone()))
    }
}
