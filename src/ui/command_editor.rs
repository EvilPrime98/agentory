use std::time::Instant;

use gpui::{
    App, AppContext as _, Context, Div, Entity, Focusable, Global, InteractiveElement, IntoElement,
    MouseButton, ParentElement, Render, SharedString, Styled, Subscription, Window, div, px,
};

use crate::i18n::t;
use crate::model::{CustomCommand, MODEL_CHOICES};
use crate::platform::shells::{self, Shell};
use crate::state::Stores;
use crate::state::prefs::BARE_EFFORTS;
use crate::ui::components::button::{ButtonVariant, button};
use crate::ui::components::dropdown::dropdown;
use crate::ui::components::model_picker::model_name;
use crate::ui::components::text_input::{TextInput, TextInputEvent};
use crate::ui::pages::settings::capitalize;
use crate::ui::theme;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Menu {
    Shell,
    Model,
    Effort,
}

struct Editing {
    project_id: String,
    command_id: String,
    shell: Option<String>,
    model: Option<String>,
    effort: Option<String>,
    shells: Vec<Shell>,
    focus_name: bool,
    menu: Option<Menu>,
    menu_closed: Option<(Menu, Instant)>,
}

const REOPEN_GUARD_MS: u128 = 200;

pub struct CommandEditor {
    editing: Option<Editing>,
    name: Entity<TextInput>,
    command: Entity<TextInput>,
    focus_command: bool,
    _subs: Vec<Subscription>,
}

struct EditorGlobal(Entity<CommandEditor>);
impl Global for EditorGlobal {}

pub fn init(cx: &mut App) -> Entity<CommandEditor> {
    let host = cx.new(|cx| {
        let name = cx.new(|cx| TextInput::new(t("commands.name_placeholder"), cx));
        let command = cx.new(|cx| TextInput::new(t("commands.command_placeholder"), cx));
        let subs = vec![
            cx.subscribe(
                &name,
                |this: &mut CommandEditor, _, ev: &TextInputEvent, cx| {
                    match ev {
                        TextInputEvent::Submit => this.focus_command = true,
                        TextInputEvent::Cancel => this.close(cx),
                        TextInputEvent::Changed => {}
                    }
                    cx.notify();
                },
            ),
            cx.subscribe(&command, |this, _, ev: &TextInputEvent, cx| match ev {
                TextInputEvent::Submit => this.save(cx),
                TextInputEvent::Cancel => this.close(cx),
                TextInputEvent::Changed => cx.notify(),
            }),
        ];
        CommandEditor {
            editing: None,
            name,
            command,
            focus_command: false,
            _subs: subs,
        }
    });
    cx.set_global(EditorGlobal(host.clone()));
    host
}

pub fn open(project_id: &str, existing: Option<&CustomCommand>, cx: &mut App) {
    let Some(host) = cx.try_global::<EditorGlobal>().map(|g| g.0.clone()) else {
        return;
    };
    let (name, command) = existing.map_or((String::new(), String::new()), |c| {
        (c.name.clone(), c.command.clone())
    });
    host.update(cx, |h, cx| {
        h.name.update(cx, |i, cx| i.set_value(name, cx));
        h.command.update(cx, |i, cx| i.set_value(command, cx));
        h.editing = Some(Editing {
            project_id: project_id.to_string(),
            command_id: existing.map(|c| c.id.clone()).unwrap_or_default(),
            shell: existing.and_then(|c| c.shell.clone()),
            model: existing.and_then(|c| c.model.clone()),
            effort: existing.and_then(|c| c.effort.clone()),
            shells: shells::detect(),
            focus_name: true,
            menu: None,
            menu_closed: None,
        });
        cx.notify();
    });
}

impl CommandEditor {
    fn close(&mut self, cx: &mut Context<Self>) {
        if self.editing.take().is_some() {
            cx.notify();
        }
    }

    fn draft(&self, cx: &App) -> Option<CustomCommand> {
        let e = self.editing.as_ref()?;
        let command = self.command.read(cx).value().trim().to_string();
        let name = self.name.read(cx).value().trim().to_string();
        let mut draft = CustomCommand {
            id: e.command_id.clone(),
            name: if name.is_empty() {
                command.clone()
            } else {
                name
            },
            command,
            shell: e.shell.clone(),
            model: e.model.clone(),
            effort: e.effort.clone(),
        };
        draft.drop_unused_flags();
        Some(draft)
    }

    fn toggle_menu(&mut self, menu: Menu, open: bool, cx: &mut Context<Self>) {
        let Some(e) = &mut self.editing else { return };
        if open {
            // The click that closed a list also lands on its field.
            if e.menu_closed
                .is_some_and(|(m, at)| m == menu && at.elapsed().as_millis() <= REOPEN_GUARD_MS)
            {
                return;
            }
            e.menu = Some(menu);
        } else if e.menu == Some(menu) {
            e.menu = None;
            e.menu_closed = Some((menu, Instant::now()));
        }
        cx.notify();
    }

    fn pick(&mut self, menu: Menu, row: usize, cx: &mut Context<Self>) {
        let Some(e) = &mut self.editing else { return };
        match menu {
            Menu::Shell => e.shell = row.checked_sub(1).map(|n| e.shells[n].id.to_string()),
            Menu::Model => e.model = (row > 0).then(|| MODEL_CHOICES[row].to_string()),
            Menu::Effort => e.effort = (row > 0).then(|| BARE_EFFORTS[row].to_string()),
        }
        e.menu = None;
        e.menu_closed = Some((menu, Instant::now()));
        cx.notify();
    }

    fn select(
        &self,
        menu: Menu,
        id: &'static str,
        label: String,
        labels: Vec<SharedString>,
        selected: usize,
        cx: &mut Context<Self>,
    ) -> Div {
        let open = self.editing.as_ref().is_some_and(|e| e.menu == Some(menu));
        let (toggle, pick) = (cx.entity(), cx.entity());
        div()
            .flex()
            .flex_col()
            .min_w_0()
            .gap(px(6.0))
            .child(
                div()
                    .text_size(px(12.0))
                    .text_color(theme::text_muted())
                    .child(label),
            )
            .child(dropdown(
                id,
                labels,
                selected,
                open,
                move |open, _, cx| toggle.update(cx, |h, cx| h.toggle_menu(menu, open, cx)),
                move |row, _, cx| pick.update(cx, |h, cx| h.pick(menu, row, cx)),
            ))
    }

    fn save(&mut self, cx: &mut Context<Self>) {
        let Some(saved) = self.draft(cx).filter(|c| !c.command.is_empty()) else {
            return;
        };
        let Some(e) = self.editing.take() else { return };
        cx.notify();
        let projects = cx.global::<Stores>().projects.clone();
        cx.defer(move |cx| projects.update(cx, |p, cx| p.save_command(&e.project_id, saved, cx)));
    }
}

pub(super) fn field(label: SharedString, input: Entity<TextInput>) -> gpui::Div {
    div()
        .flex()
        .flex_col()
        .gap(px(6.0))
        .child(
            div()
                .text_size(px(12.0))
                .text_color(theme::text_muted())
                .child(label),
        )
        .child(
            div()
                .flex()
                .h(px(32.0))
                .px(px(8.0))
                .rounded(px(4.0))
                .border_1()
                .border_color(theme::border_subtle())
                .bg(theme::bg_app())
                .child(input),
        )
}

impl Render for CommandEditor {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let focus_command = std::mem::take(&mut self.focus_command);
        let runs_in_agent = self.draft(cx).is_some_and(|c| c.agent_line().is_some());
        let Some(e) = &mut self.editing else {
            return div().into_any_element();
        };
        if std::mem::take(&mut e.focus_name) {
            window.focus(&self.name.focus_handle(cx), cx);
        } else if focus_command {
            window.focus(&self.command.focus_handle(cx), cx);
        }
        let default: SharedString = t("skills.new.default").into();
        let mut shells: Vec<SharedString> = vec![t("commands.shell_default").into()];
        shells.extend(e.shells.iter().map(|s| SharedString::from(s.label)));
        let shell = e
            .shell
            .as_deref()
            .and_then(|id| e.shells.iter().position(|s| s.id == id))
            .map_or(0, |i| i + 1);
        let row_of = |saved: &Option<String>, choices: &[&str]| {
            saved
                .as_deref()
                .and_then(|v| choices.iter().position(|c| *c == v))
                .unwrap_or(0)
        };
        let model = row_of(&e.model, &MODEL_CHOICES);
        let effort = row_of(&e.effort, &BARE_EFFORTS);
        let title = if e.command_id.is_empty() {
            t("commands.add")
        } else {
            t("commands.edit")
        };
        let shell = self.select(
            Menu::Shell,
            "command-editor-shell",
            t("commands.shell"),
            shells,
            shell,
            cx,
        );
        let flags = runs_in_agent.then(|| {
            let models = std::iter::once(default.clone())
                .chain(MODEL_CHOICES[1..].iter().map(|m| model_name(m)))
                .collect();
            let efforts = std::iter::once(default)
                .chain(BARE_EFFORTS[1..].iter().map(|v| capitalize(v).into()))
                .collect();
            let model = self.select(
                Menu::Model,
                "command-editor-model",
                t("skills.new.model"),
                models,
                model,
                cx,
            );
            let effort = self.select(
                Menu::Effort,
                "command-editor-effort",
                t("skills.new.effort"),
                efforts,
                effort,
                cx,
            );
            div()
                .flex()
                .gap(px(12.0))
                .child(model.flex_1())
                .child(effort.flex_1())
        });

        div()
            .id("command-editor-overlay")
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
                    .id("command-editor")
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
                            .child(title),
                    )
                    .child(field(t("commands.name").into(), self.name.clone()))
                    .child(
                        field(t("commands.command").into(), self.command.clone()).children(
                            runs_in_agent.then(|| {
                                div()
                                    .text_size(px(12.0))
                                    .text_color(theme::text_muted())
                                    .child(t("commands.runs_in_agent"))
                            }),
                        ),
                    )
                    .child(shell)
                    .children(flags)
                    .child(
                        div()
                            .flex()
                            .justify_end()
                            .gap(px(8.0))
                            .mt(px(4.0))
                            .child(button(
                                "command-editor-cancel",
                                t("common.cancel"),
                                ButtonVariant::Secondary,
                                cx.listener(|this, _, _, cx| this.close(cx)),
                            ))
                            .child(button(
                                "command-editor-save",
                                t("common.save"),
                                ButtonVariant::Classic,
                                cx.listener(|this, _, _, cx| this.save(cx)),
                            )),
                    ),
            )
            .into_any_element()
    }
}
