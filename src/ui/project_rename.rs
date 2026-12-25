use gpui::{
    App, AppContext as _, Context, Entity, Focusable, Global, InteractiveElement, IntoElement,
    MouseButton, ParentElement, Render, Styled, Subscription, Window, div, px,
};

use crate::i18n::t;
use crate::model::Project;
use crate::state::Stores;
use crate::ui::command_editor::field;
use crate::ui::components::button::{ButtonVariant, button};
use crate::ui::components::text_input::{TextInput, TextInputEvent};
use crate::ui::theme;

struct Renaming {
    project_id: String,
    path: String,
    focus_name: bool,
}

pub struct ProjectRename {
    renaming: Option<Renaming>,
    name: Entity<TextInput>,
    _sub: Subscription,
}

struct RenameGlobal(Entity<ProjectRename>);
impl Global for RenameGlobal {}

pub fn init(cx: &mut App) -> Entity<ProjectRename> {
    let host = cx.new(|cx| {
        let name = cx.new(|cx| TextInput::new("", cx).joining_lines());
        let sub = cx.subscribe(
            &name,
            |this: &mut ProjectRename, _, ev: &TextInputEvent, cx| match ev {
                TextInputEvent::Submit => this.save(cx),
                TextInputEvent::Cancel => this.close(cx),
                TextInputEvent::Changed => {}
            },
        );
        ProjectRename {
            renaming: None,
            name,
            _sub: sub,
        }
    });
    cx.set_global(RenameGlobal(host.clone()));
    host
}

pub fn open(project: &Project, cx: &mut App) {
    let Some(host) = cx.try_global::<RenameGlobal>().map(|g| g.0.clone()) else {
        return;
    };
    host.update(cx, |h, cx| {
        h.name.update(cx, |i, cx| {
            i.set_placeholder(project.name.clone());
            i.set_value(project.custom_name.clone().unwrap_or_default(), cx);
        });
        h.renaming = Some(Renaming {
            project_id: project.id.clone(),
            path: project.path.display().to_string(),
            focus_name: true,
        });
        cx.notify();
    });
}

impl ProjectRename {
    fn close(&mut self, cx: &mut Context<Self>) {
        if self.renaming.take().is_some() {
            cx.notify();
        }
    }

    fn save(&mut self, cx: &mut Context<Self>) {
        let Some(r) = self.renaming.take() else {
            return;
        };
        let name = self.name.read(cx).value().to_string();
        cx.notify();
        let projects = cx.global::<Stores>().projects.clone();
        cx.defer(move |cx| {
            projects.update(cx, |p, cx| p.set_custom_name(&r.project_id, &name, cx))
        });
    }
}

impl Render for ProjectRename {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let Some(r) = &mut self.renaming else {
            return div().into_any_element();
        };
        if std::mem::take(&mut r.focus_name) {
            window.focus(&self.name.focus_handle(cx), cx);
        }
        let path = r.path.clone();

        div()
            .id("project-rename-overlay")
            .absolute()
            .inset_0()
            .flex()
            .items_center()
            .justify_center()
            .p(px(16.0))
            .bg(theme::scrim())
            .occlude()
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _, _, cx| this.close(cx)),
            )
            .child(
                div()
                    .id("project-rename")
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .flex()
                    .flex_col()
                    .gap(px(14.0))
                    .w(px(420.0))
                    .max_w_full()
                    .p(px(20.0))
                    .bg(theme::bg_modal())
                    .shadow(theme::shadow_modal())
                    .border_1()
                    .border_color(theme::border_subtle())
                    .rounded(px(14.0))
                    .child(
                        div()
                            .text_size(px(15.0))
                            .font_weight(gpui::FontWeight::BOLD)
                            .text_color(theme::text())
                            .child(t("project_rename.title")),
                    )
                    .child(
                        field(t("project_rename.name").into(), self.name.clone()).child(
                            div()
                                .text_size(px(12.0))
                                .text_color(theme::text_muted())
                                .child(path),
                        ),
                    )
                    .child(
                        div()
                            .flex()
                            .justify_end()
                            .gap(px(8.0))
                            .mt(px(4.0))
                            .child(button(
                                "project-rename-cancel",
                                t("common.cancel"),
                                ButtonVariant::Secondary,
                                cx.listener(|this, _, _, cx| this.close(cx)),
                            ))
                            .child(button(
                                "project-rename-save",
                                t("common.save"),
                                ButtonVariant::Classic,
                                cx.listener(|this, _, _, cx| this.save(cx)),
                            )),
                    ),
            )
            .into_any_element()
    }
}
