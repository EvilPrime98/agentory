use gpui::{
    App, AppContext as _, Context, Entity, FocusHandle, Focusable, Global, IntoElement,
    ParentElement, Render, Styled, Subscription, Window, div,
};

use crate::i18n::t;
use crate::model::Project;
use crate::state::Stores;
use crate::ui::command_editor::field;
use crate::ui::components::button::{ButtonVariant, button};
use crate::ui::components::modal;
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
    focus: FocusHandle,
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
            focus: cx.focus_handle(),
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

        let card = modal::card(420.0, t("project_rename.title"))
            .child(
                field(t("project_rename.name").into(), self.name.clone()).child(
                    div()
                        .text_size(theme::TEXT_SM)
                        .text_color(theme::text_muted())
                        .child(path),
                ),
            )
            .child(
                modal::actions_row()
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
            );
        let host = cx.entity();
        modal::modal(&self.focus, card, move |_, cx| {
            host.update(cx, |this, cx| this.close(cx))
        })
        .into_any_element()
    }
}
