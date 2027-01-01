//! Skills page: a project's skills, managed by the built-in `spm`.

use std::collections::BTreeSet;
use std::ops::RangeInclusive;

use gpui::{
    AnyElement, Context, Div, Entity, EventEmitter, FocusHandle, Focusable, InteractiveElement,
    IntoElement, ParentElement, Render, SharedString, StatefulInteractiveElement, Styled,
    Subscription, Window, div, prelude::*, px,
};

use crate::backend::skill_draft::{SkillDraft, collapse_whitespace};
use crate::i18n::{t, t_args};
use crate::model::{LaunchFlags, MODEL_CHOICES, skill_entry};
use crate::route::{GoBack, Navigate, Route};
use crate::state::Stores;
use crate::state::prefs::BARE_EFFORTS;
use crate::state::sessions;
use crate::state::skills::SkillsStore;
use crate::ui::components::button::{
    ButtonVariant, button, small_button_enabled, small_primary_button,
};
use crate::ui::components::card::{framed_list, heading, row_base};
use crate::ui::components::checkbox::{checkbox, checkbox_enabled};
use crate::ui::components::dropdown::dropdown;
use crate::ui::components::field::{FIELD_H, Field, field_box, input_field};
use crate::ui::components::focus::Tabbable;
use crate::ui::components::icon_button::{glyph_button, glyph_button_enabled, icon_button};
use crate::ui::components::modal;
use crate::ui::components::model_picker::{Flag, FlagMenu, flag_button, flag_menu, model_name};
use crate::ui::components::note::{error_note, loading_note, muted_note};
use crate::ui::components::scrollbar::Scrollbar;
use crate::ui::components::segmented::segmented;
use crate::ui::components::smooth_scroll::SmoothScroll;
use crate::ui::components::text_area::{TextArea, TextAreaEvent};
use crate::ui::components::text_input::{TextInput, TextInputEvent};
use crate::ui::components::tooltip::tooltip;
use crate::ui::confirm::{self, ConfirmOptions};
use crate::ui::icons::{Icon, icon};
use crate::ui::pages::settings::capitalize;
use crate::ui::theme;

#[derive(Clone, Copy, PartialEq, Eq)]
enum SkillsTab {
    Installed,
    Discover,
    Sources,
    New,
}

const NAME_MAX_LEN: usize = 64;
const DESC_MAX_CHARS: usize = 1024;
const DESC_ROWS: RangeInclusive<usize> = 2..=6;
const INSTRUCTIONS_ROWS: RangeInclusive<usize> = 8..=20;
/// Window height taken by what surrounds a self-scrolling list, so it ends at the window's foot.
const GLOBALS_CHROME_H: f32 = 420.0;
const DISCOVER_CHROME_H: f32 = 280.0;
const LIST_MIN_H: f32 = 240.0;

#[derive(Clone, Copy, PartialEq, Eq)]
enum NewMenu {
    Model,
    Effort,
}

fn valid_skill_name(name: &str) -> bool {
    name.len() <= NAME_MAX_LEN
        && !name.starts_with('-')
        && !name.ends_with('-')
        && name
            .chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-')
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum NewErrorSlot {
    Name,
    Description,
    Form,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum DiscoverTab {
    Repos,
    Market,
}

pub struct SkillsPage {
    scrollbar: Scrollbar,
    globals_scroll: SmoothScroll,
    pool_scroll: SmoothScroll,
    market_scroll: SmoothScroll,
    stores: Stores,
    tab: SkillsTab,
    discover: DiscoverTab,
    repo_input: Entity<TextInput>,
    init_repo_input: Entity<TextInput>,
    search_input: Entity<TextInput>,
    installed_filter_input: Entity<TextInput>,
    new_name_input: Entity<TextInput>,
    new_desc_input: Entity<TextArea>,
    new_hint_input: Entity<TextInput>,
    new_tools_input: Entity<TextInput>,
    new_instructions_input: Entity<TextArea>,
    new_model: usize,
    new_effort: usize,
    new_menu: Option<NewMenu>,
    new_manual_only: bool,
    new_error: Option<(NewErrorSlot, String)>,
    install_global: bool,
    editing_args: Option<(String, String)>,
    args_input: Entity<TextInput>,
    args_focus: FocusHandle,
    menu_focus: FocusHandle,
    flag_menu: Option<(String, FlagMenu)>,
    _subs: Vec<Subscription>,
}

fn area_box(
    area: &Entity<TextArea>,
    shown: RangeInclusive<usize>,
    cx: &gpui::App,
) -> Field<TextArea> {
    let rows = area.read(cx).rows().clamp(*shown.start(), *shown.end());
    field_box(area).h(px(TextArea::height_for_rows(rows) + 2.0))
}

fn labelled(
    label: String,
    hint: Option<String>,
    error: Option<String>,
    control: impl IntoElement,
) -> Div {
    div()
        .flex()
        .flex_col()
        .min_w_0()
        .gap(px(4.0))
        .child(div().text_size(theme::TEXT_SM).child(label))
        .child(control)
        .when_some(error, |s, e| s.child(error_note(e.into())))
        .when_some(hint, |s, hint| {
            s.child(
                div()
                    .text_size(theme::TEXT_XS)
                    .text_color(theme::text_muted())
                    .child(hint),
            )
        })
}

fn segment(
    id: impl Into<gpui::ElementId>,
    label: impl Into<gpui::SharedString>,
    active: bool,
    on_click: impl Fn(&gpui::ClickEvent, &mut Window, &mut gpui::App) + 'static,
) -> impl IntoElement {
    div()
        .id(id)
        .flex()
        .items_center()
        .h(px(26.0))
        .px(px(12.0))
        .rounded(px(4.0))
        .border_1()
        .border_color(gpui::transparent_black())
        .text_size(theme::TEXT_SM)
        .cursor_pointer()
        .tabbable()
        .when(active, |s| {
            s.bg(theme::hover())
                .text_color(theme::text())
                .font_weight(gpui::FontWeight::SEMIBOLD)
        })
        .when(!active, |s| {
            s.text_color(theme::text_muted())
                .hover(|s| s.text_color(theme::text()))
        })
        .on_click(on_click)
        .child(label.into())
}

fn counted(label: String, count: usize) -> SharedString {
    format!("{label} ({count})").into()
}

fn token_badge(tokens: u32) -> Div {
    div()
        .flex_none()
        .px(px(6.0))
        .rounded(px(4.0))
        .bg(theme::hover())
        .text_size(theme::TEXT_XS)
        .text_color(theme::text_muted())
        .child(t_args("skills.tokens_short", &[("n", &tokens.to_string())]))
}

/// Room for a control a row lacks, so the ones beside it stay in one column.
fn slot(width: f32) -> Div {
    div().flex_none().w(px(width))
}

fn flag_selector(
    flag: Flag,
    project: String,
    skill: &str,
    current: Option<&str>,
    unset: &SharedString,
    hint: &SharedString,
    cx: &Context<SkillsPage>,
) -> AnyElement {
    let id = match flag {
        Flag::Model => "model",
        Flag::Effort => "effort",
    };
    let key = skill.to_string();
    flag_button(
        SharedString::from(format!("{id}-skill-{skill}")),
        flag,
        current,
        unset,
        hint,
        cx.listener(move |this, e: &gpui::ClickEvent, window, cx| {
            let menu = FlagMenu {
                flag,
                key: key.clone(),
                position: e.position(),
            };
            this.flag_menu = Some((project.clone(), menu));
            window.focus(&this.menu_focus, cx);
            cx.notify();
        }),
    )
}

fn result_text(name: String, lines: Vec<String>) -> impl IntoElement {
    div()
        .flex()
        .flex_col()
        .flex_1()
        .min_w_0()
        .child(
            div()
                .truncate()
                .text_size(theme::TEXT_MD)
                .text_color(theme::text())
                .child(name),
        )
        .children(lines.into_iter().filter(|l| !l.is_empty()).map(|l| {
            div()
                .truncate()
                .text_size(theme::TEXT_XS)
                .text_color(theme::text_muted())
                .child(l)
        }))
}

impl EventEmitter<Navigate> for SkillsPage {}
impl EventEmitter<GoBack> for SkillsPage {}

impl SkillsPage {
    fn on_global(&self, cx: &gpui::App) -> bool {
        self.stores
            .projects
            .read(cx)
            .selected_project()
            .is_some_and(|p| p.is_global())
    }

    pub fn new(stores: Stores, cx: &mut Context<Self>) -> Self {
        let repo_input = cx.new(|cx| TextInput::new("owner/repo", cx));
        let init_repo_input = cx.new(|cx| TextInput::new(t("skills.init_placeholder"), cx));
        let search_input = cx.new(|cx| TextInput::new(t("skills.search_placeholder"), cx));
        let installed_filter_input =
            cx.new(|cx| TextInput::new(t("skills.installed_filter_placeholder"), cx));
        let args_input = cx.new(|cx| TextInput::new("", cx));
        let new_name_input = cx.new(|cx| TextInput::new(t("skills.new.name_placeholder"), cx));
        let new_desc_input = cx.new(|cx| TextArea::new(cx).tab_moves_focus());
        let new_hint_input = cx.new(|cx| TextInput::new(t("skills.new.hint_placeholder"), cx));
        let new_tools_input = cx.new(|cx| TextInput::new(t("skills.new.tools_placeholder"), cx));
        let new_instructions_input = cx.new(|cx| TextArea::new(cx).tab_moves_focus());
        let mut subs = vec![
            cx.subscribe(&args_input, |this, _, ev: &TextInputEvent, cx| {
                if matches!(ev, TextInputEvent::Submit) {
                    this.save_args(cx);
                }
            }),
            cx.observe(&stores.skills, |_, _, cx| cx.notify()),
            cx.observe(&stores.projects, |_, _, cx| cx.notify()),
            cx.subscribe(&search_input, |this, _, ev: &TextInputEvent, cx| match ev {
                TextInputEvent::Changed => cx.notify(),
                TextInputEvent::Submit => this.submit_search(cx),
                _ => {}
            }),
            cx.subscribe(&installed_filter_input, |_, _, ev: &TextInputEvent, cx| {
                if matches!(ev, TextInputEvent::Changed) {
                    cx.notify();
                }
            }),
            cx.subscribe(&init_repo_input, |this, _, ev: &TextInputEvent, cx| {
                if matches!(ev, TextInputEvent::Submit) {
                    this.submit_init(cx);
                }
            }),
            cx.subscribe(&repo_input, |this, _, ev: &TextInputEvent, cx| {
                if matches!(ev, TextInputEvent::Submit) {
                    this.submit_repo(cx);
                }
            }),
        ];
        subs.push(
            cx.subscribe(&new_name_input, |this, _, ev: &TextInputEvent, cx| {
                if matches!(ev, TextInputEvent::Changed) {
                    this.clear_error(NewErrorSlot::Name, cx);
                }
            }),
        );
        subs.push(
            cx.subscribe(&new_desc_input, |this, _, ev: &TextAreaEvent, cx| {
                if matches!(ev, TextAreaEvent::Changed) {
                    this.clear_error(NewErrorSlot::Description, cx);
                }
            }),
        );
        for input in [&new_name_input, &new_hint_input, &new_tools_input] {
            subs.push(cx.subscribe(input, |this, _, ev: &TextInputEvent, cx| {
                if matches!(ev, TextInputEvent::Submit) {
                    this.submit_new(cx);
                }
            }));
        }
        for area in [&new_desc_input, &new_instructions_input] {
            // The box grows with the text, so the page repaints with the area.
            subs.push(cx.observe(area, |_, _, cx| cx.notify()));
            subs.push(cx.subscribe(area, |this, _, ev: &TextAreaEvent, cx| {
                if matches!(ev, TextAreaEvent::Save | TextAreaEvent::Submit) {
                    this.submit_new(cx);
                }
            }));
        }
        Self {
            scrollbar: Scrollbar::new(),
            globals_scroll: SmoothScroll::new(),
            pool_scroll: SmoothScroll::new(),
            market_scroll: SmoothScroll::new(),
            stores,
            tab: SkillsTab::Installed,
            discover: DiscoverTab::Repos,
            repo_input,
            init_repo_input,
            search_input,
            installed_filter_input,
            new_name_input,
            new_desc_input,
            new_hint_input,
            new_tools_input,
            new_instructions_input,
            new_model: 0,
            new_effort: 0,
            new_menu: None,
            new_manual_only: false,
            new_error: None,
            install_global: false,
            editing_args: None,
            args_input,
            args_focus: cx.focus_handle(),
            menu_focus: cx.focus_handle(),
            flag_menu: None,
            _subs: subs,
        }
    }

    fn clear_error(&mut self, field: NewErrorSlot, cx: &mut Context<Self>) {
        if self.new_error.as_ref().is_some_and(|(f, _)| *f == field) {
            self.new_error = None;
            cx.notify();
        }
    }

    fn open_args(
        &mut self,
        project: String,
        skill: String,
        hint: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let current = self
            .stores
            .projects
            .read(cx)
            .get(&project)
            .and_then(|p| p.skill_args.get(&skill).cloned())
            .unwrap_or_default();
        self.args_input.update(cx, |i, cx| {
            i.set_placeholder(hint);
            i.set_value(current, cx);
        });
        self.editing_args = Some((project, skill));
        window.focus(&self.args_input.focus_handle(cx), cx);
        cx.notify();
    }

    fn save_args(&mut self, cx: &mut Context<Self>) {
        let Some((project, skill)) = self.editing_args.take() else {
            return;
        };
        let value = self.args_input.read(cx).value().to_string();
        self.stores
            .projects
            .update(cx, |p, cx| p.set_skill_args(&project, &skill, &value, cx));
        cx.notify();
    }

    fn close_args(&mut self, cx: &mut Context<Self>) {
        self.editing_args = None;
        cx.notify();
    }

    fn args_modal(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let (_, skill) = self.editing_args.as_ref()?;
        let card = modal::card(420.0, t_args("skills.args.title", &[("name", skill)]))
            .child(input_field(&self.args_input))
            .child(
                modal::actions_row()
                    .child(button(
                        "skill-args-cancel",
                        t("common.cancel"),
                        ButtonVariant::Secondary,
                        cx.listener(|this, _, _, cx| this.close_args(cx)),
                    ))
                    .child(button(
                        "skill-args-save",
                        t("common.save"),
                        ButtonVariant::Classic,
                        cx.listener(|this, _, _, cx| this.save_args(cx)),
                    )),
            );
        let page = cx.entity();
        Some(
            modal::modal(&self.args_focus, card, move |_, cx| {
                page.update(cx, |this, cx| this.close_args(cx))
            })
            .into_any_element(),
        )
    }

    fn flag_menu_popup(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let (project, menu) = self.flag_menu.as_ref()?;
        let flag = menu.flag;
        let declared = self
            .stores
            .skills
            .read(cx)
            .declared_flags
            .get(&menu.key)
            .and_then(|f| match flag {
                Flag::Model => f.model.clone(),
                Flag::Effort => f.effort.clone(),
            });
        let current = self.stores.projects.read(cx).get(project).and_then(|p| {
            let declared = declared.as_deref();
            match flag {
                Flag::Model => p.skill_model(&menu.key, declared),
                Flag::Effort => p.skill_effort(&menu.key, declared),
            }
        });
        let (project, skill) = (project.clone(), menu.key.clone());
        let follows = declared.clone();
        let projects = self.stores.projects.clone();
        let page = cx.entity();
        Some(flag_menu(
            menu,
            current.as_deref(),
            declared.as_deref(),
            t("skills.model.default").into(),
            &self.menu_focus,
            move |value, cx| {
                let entry = skill_entry(value, follows.as_deref());
                projects.update(cx, |p, cx| match flag {
                    Flag::Model => p.set_skill_model(&project, &skill, entry, cx),
                    Flag::Effort => p.set_skill_effort(&project, &skill, entry, cx),
                });
            },
            move |_, cx| {
                page.update(cx, |this, cx| {
                    this.flag_menu = None;
                    cx.notify();
                })
            },
        ))
    }

    fn ask_toggle_globals(&mut self, enable: bool, cx: &mut Context<Self>) {
        let skills = self.stores.skills.read(cx);
        let names: Vec<String> = skills
            .snapshot
            .globals
            .iter()
            .filter(|g| g.enabled != enable)
            .map(|g| g.name.clone())
            .collect();
        let project = skills.project.clone();
        let (title, body, ok) = if enable {
            (
                "skills.enable_globals.title",
                "skills.enable_globals.body",
                "skills.enable_globals",
            )
        } else {
            (
                "skills.disable_globals.title",
                "skills.disable_globals.body",
                "skills.disable_globals",
            )
        };
        let options =
            ConfirmOptions::new(t(title), t_args(body, &[("n", &names.len().to_string())]))
                .labels(t(ok), t("common.cancel"));
        let store = self.stores.skills.clone();
        confirm::ask(cx, options, move |answer, _, cx| {
            if answer == Some(true) {
                store.update(cx, |s, cx| {
                    // The selected project may have changed while the dialog was open.
                    if s.project == project {
                        s.set_skills_enabled(names, enable, cx);
                    }
                });
            }
        });
    }

    /// Ask before `remove` runs on the project that was selected when asked.
    fn ask_remove(
        &mut self,
        title: String,
        body: String,
        remove: impl FnOnce(&mut SkillsStore, &mut Context<SkillsStore>) + 'static,
        cx: &mut Context<Self>,
    ) {
        let project = self.stores.skills.read(cx).project.clone();
        let store = self.stores.skills.clone();
        let options =
            ConfirmOptions::new(title, body).labels(t("common.remove"), t("common.cancel"));
        confirm::ask(cx, options, move |answer, _, cx| {
            if answer == Some(true) {
                store.update(cx, |s, cx| {
                    if s.project == project {
                        remove(s, cx);
                    }
                });
            }
        });
    }

    fn ask_uninstall(&mut self, name: String, body_key: &str, cx: &mut Context<Self>) {
        let title = t_args("skills.remove.title", &[("name", &name)]);
        self.ask_remove(title, t(body_key), move |s, cx| s.uninstall(name, cx), cx);
    }

    fn ask_remove_repo(&mut self, repo: String, cx: &mut Context<Self>) {
        let title = t_args("skills.remove_repo.title", &[("repo", &repo)]);
        let body = t("skills.remove_repo.body");
        self.ask_remove(title, body, move |s, cx| s.remove_repo(repo, cx), cx);
    }

    fn busy(&self, cx: &gpui::App) -> bool {
        self.stores.skills.read(cx).busy.is_some()
    }

    fn submit_search(&mut self, cx: &mut Context<Self>) {
        let term = self.search_input.read(cx).value().trim().to_string();
        if term.is_empty() {
            return;
        }
        self.discover = DiscoverTab::Market;
        self.stores
            .skills
            .update(cx, |s, cx| s.search_market(term, cx));
    }

    fn submit_init(&mut self, cx: &mut Context<Self>) {
        // The store would drop it, and the text with it.
        if self.busy(cx) {
            return;
        }
        let repo = self.init_repo_input.read(cx).value().trim().to_string();
        self.init_repo_input.update(cx, |i, cx| i.set_value("", cx));
        let repo = (!repo.is_empty()).then_some(repo);
        self.stores.skills.update(cx, |s, cx| s.init(repo, cx));
    }

    fn submit_repo(&mut self, cx: &mut Context<Self>) {
        let repo = self.repo_input.read(cx).value().trim().to_string();
        if repo.is_empty() || self.busy(cx) {
            return;
        }
        self.repo_input.update(cx, |i, cx| i.set_value("", cx));
        self.stores.skills.update(cx, |s, cx| s.add_repo(repo, cx));
    }

    fn new_draft(&self, cx: &gpui::App) -> SkillDraft {
        SkillDraft {
            name: self.new_name_input.read(cx).value().trim().to_string(),
            description: self.new_desc_input.read(cx).value(),
            argument_hint: self.new_hint_input.read(cx).value().to_string(),
            allowed_tools: self.new_tools_input.read(cx).value().to_string(),
            model: (self.new_model > 0).then(|| MODEL_CHOICES[self.new_model]),
            effort: (self.new_effort > 0).then(|| BARE_EFFORTS[self.new_effort]),
            manual_only: self.new_manual_only,
            instructions: self.new_instructions_input.read(cx).value(),
        }
    }

    pub fn has_draft(&self, cx: &gpui::App) -> bool {
        let draft = self.new_draft(cx);
        [
            &draft.name,
            &draft.description,
            &draft.argument_hint,
            &draft.allowed_tools,
            &draft.instructions,
        ]
        .iter()
        .any(|text| !text.trim().is_empty())
    }

    fn clear_new(&mut self, cx: &mut Context<Self>) {
        for input in [
            &self.new_name_input,
            &self.new_hint_input,
            &self.new_tools_input,
        ] {
            input.update(cx, |i, cx| i.set_value("", cx));
        }
        for area in [&self.new_desc_input, &self.new_instructions_input] {
            area.update(cx, |a, cx| a.set_value("", cx));
        }
        self.new_model = 0;
        self.new_effort = 0;
        self.new_menu = None;
        self.new_manual_only = false;
        self.new_error = None;
    }

    fn submit_new(&mut self, cx: &mut Context<Self>) {
        let draft = self.new_draft(cx);
        let name = draft.name.clone();
        let project = self.stores.skills.read(cx).project.clone();
        let project_id = self.stores.projects.read(cx).selected.clone();
        let (Some(project), Some(project_id)) = (project, project_id) else {
            return;
        };
        let desc_chars = collapse_whitespace(&draft.description).chars().count();
        let error = if name.is_empty() {
            Some((NewErrorSlot::Name, t("skills.new.err_empty")))
        } else if !valid_skill_name(&name) {
            Some((NewErrorSlot::Name, t("skills.new.err_invalid")))
        } else if desc_chars == 0 {
            Some((NewErrorSlot::Description, t("skills.new.err_desc")))
        } else if desc_chars > DESC_MAX_CHARS {
            Some((
                NewErrorSlot::Description,
                t_args(
                    "skills.new.err_desc_long",
                    &[
                        ("n", &desc_chars.to_string()),
                        ("max", &DESC_MAX_CHARS.to_string()),
                    ],
                ),
            ))
        } else {
            None
        };
        if let Some(e) = error {
            self.new_error = Some(e);
            cx.notify();
            return;
        }
        let dir = project.join(".claude").join("skills").join(&name);
        if dir.exists() {
            self.new_error = Some((NewErrorSlot::Name, t("skills.new.err_exists")));
            cx.notify();
            return;
        }
        let written = std::fs::create_dir_all(&dir)
            .and_then(|()| std::fs::write(dir.join("SKILL.md"), draft.to_markdown()));
        if let Err(e) = written {
            let message = t_args("skills.new.err_write", &[("error", &e.to_string())]);
            self.new_error = Some((NewErrorSlot::Form, message));
            cx.notify();
            return;
        }
        // Before `Navigate`, or leaving would ask to discard what was just saved.
        self.clear_new(cx);
        self.stores.skills.update(cx, |s, cx| s.refresh(cx));
        cx.emit(Navigate(Route::SkillEditor(project_id, name)));
    }

    fn new_dropdown(
        &self,
        id: &'static str,
        menu: NewMenu,
        labels: Vec<SharedString>,
        selected: usize,
        cx: &mut Context<Self>,
    ) -> Div {
        let (toggle, select) = (cx.entity(), cx.entity());
        dropdown(
            id,
            labels,
            selected,
            self.new_menu == Some(menu),
            move |open, _, cx| {
                toggle.update(cx, |this, cx| {
                    // Opening one list closes the other, whose own close may arrive later.
                    if open {
                        this.new_menu = Some(menu);
                    } else if this.new_menu == Some(menu) {
                        this.new_menu = None;
                    }
                    cx.notify();
                });
            },
            move |i, _, cx| {
                select.update(cx, |this, cx| {
                    match menu {
                        NewMenu::Model => this.new_model = i,
                        NewMenu::Effort => this.new_effort = i,
                    }
                    this.new_menu = None;
                    cx.notify();
                });
            },
        )
    }

    fn new_tab(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let error_at = |field: NewErrorSlot| {
            self.new_error
                .as_ref()
                .filter(|(f, _)| *f == field)
                .map(|(_, message)| message.clone())
        };
        let (name_error, desc_error, form_error) = (
            error_at(NewErrorSlot::Name),
            error_at(NewErrorSlot::Description),
            error_at(NewErrorSlot::Form),
        );
        let choices = |values: &[&str], label: fn(&str) -> SharedString| {
            std::iter::once(t("skills.new.default").into())
                .chain(values[1..].iter().map(|v| label(v)))
                .collect()
        };
        let models = choices(&MODEL_CHOICES, model_name);
        let efforts = choices(&BARE_EFFORTS, |level| capitalize(level).into());
        let model = self.new_dropdown("new-model", NewMenu::Model, models, self.new_model, cx);
        let effort = self.new_dropdown("new-effort", NewMenu::Effort, efforts, self.new_effort, cx);
        let page = cx.entity();
        let pair = || div().flex().items_start().gap(px(12.0));
        div()
            .flex()
            .flex_col()
            .gap(px(12.0))
            .max_w(px(640.0))
            .child(labelled(
                t("skills.new.name"),
                None,
                name_error,
                input_field(&self.new_name_input),
            ))
            .child(labelled(
                t("skills.new.desc"),
                Some(t("skills.new.desc_hint")),
                desc_error,
                area_box(&self.new_desc_input, DESC_ROWS, cx),
            ))
            .child(
                pair()
                    .child(
                        labelled(
                            t("skills.new.hint"),
                            None,
                            None,
                            input_field(&self.new_hint_input),
                        )
                        .flex_1(),
                    )
                    .child(
                        labelled(
                            t("skills.new.tools"),
                            Some(t("skills.new.tools_hint")),
                            None,
                            input_field(&self.new_tools_input),
                        )
                        .flex_1(),
                    ),
            )
            .child(
                pair()
                    .child(labelled(t("skills.new.model"), None, None, model).flex_1())
                    .child(labelled(t("skills.new.effort"), None, None, effort).flex_1()),
            )
            .child(div().flex().child(checkbox(
                "new-manual-only",
                t("skills.new.manual_only"),
                self.new_manual_only,
                move |checked, _, cx| {
                    page.update(cx, |this, cx| {
                        this.new_manual_only = checked;
                        cx.notify();
                    });
                },
            )))
            .child(labelled(
                t("skills.new.instructions"),
                Some(t("skills.new.instructions_hint")),
                None,
                area_box(&self.new_instructions_input, INSTRUCTIONS_ROWS, cx),
            ))
            .when_some(form_error, |s, e| s.child(error_note(e.into())))
            .child(
                div().flex().child(
                    small_primary_button(
                        "create-skill",
                        t("skills.new.create"),
                        cx.listener(|this, _, _, cx| this.submit_new(cx)),
                    )
                    .h(px(FIELD_H)),
                ),
            )
            .into_any_element()
    }

    fn tab_button(
        &self,
        id: &'static str,
        label: String,
        tab: SkillsTab,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        segment(
            id,
            label,
            self.tab == tab,
            cx.listener(move |this, _, _, cx| {
                this.tab = tab;
                cx.notify();
            }),
        )
    }

    /// Declared in spm.json plus anything on disk.
    fn installed_names(&self, cx: &gpui::App) -> BTreeSet<String> {
        let snapshot = &self.stores.skills.read(cx).snapshot;
        let mut names: BTreeSet<String> = snapshot.installed.iter().cloned().collect();
        if let Some(m) = &snapshot.manifest {
            names.extend(m.skills.keys().cloned());
        }
        names
    }

    fn installed_tab(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let mut names = self.installed_names(cx);
        let skills = self.stores.skills.read(cx);
        let idle = skills.busy.is_none();
        let manifest = skills.snapshot.manifest.clone();
        let doctor = skills.doctor.clone();
        let on_disk_set: BTreeSet<String> = skills.snapshot.installed.iter().cloned().collect();
        let outdated_set = skills.outdated.clone();
        let filter = self
            .installed_filter_input
            .read(cx)
            .value()
            .trim()
            .to_lowercase();
        if !filter.is_empty() {
            names.retain(|n| {
                n.to_lowercase().contains(&filter)
                    || manifest
                        .as_ref()
                        .and_then(|m| m.source_of(n))
                        .is_some_and(|src| src.to_lowercase().contains(&filter))
            });
        }
        let project_id = self.stores.projects.read(cx).selected.clone();
        let project = self.stores.projects.read(cx).selected_project().cloned();
        let default_label: SharedString = t("skills.model.default").into();
        let model_hint: SharedString = t("skills.model.hint").into();
        let effort_label: SharedString = t("skills.new.effort").into();
        let effort_hint: SharedString = t("skills.effort.hint").into();
        let hints = skills.snapshot.hints.clone();
        let declared = skills.declared_flags.clone();
        let shadowed = if self.on_global(cx) {
            BTreeSet::new()
        } else {
            skills.snapshot.shadowed.clone()
        };
        let is_market = |name: &str| {
            manifest
                .as_ref()
                .and_then(|m| m.skills.get(name))
                .is_some_and(serde_json::Value::is_object)
        };
        let any_latest = names
            .iter()
            .any(|n| is_market(n) && outdated_set.contains(n));

        let rows: Vec<AnyElement> = names
            .into_iter()
            .enumerate()
            .map(|(i, name)| {
                let on_disk = on_disk_set.contains(&name);
                let source = manifest.as_ref().and_then(|m| m.source_of(&name));
                let cost = doctor.as_ref().and_then(|d| {
                    d.skills
                        .iter()
                        .find(|s| s.name == name)
                        .map(|s| s.description_tokens)
                });
                let in_manifest = manifest
                    .as_ref()
                    .is_some_and(|m| m.skills.contains_key(&name));
                let latest = is_market(&name) && outdated_set.contains(&name);
                let route = project_id
                    .clone()
                    .filter(|_| on_disk)
                    .map(|id| Route::SkillEditor(id, name.clone()));
                let args = project
                    .as_ref()
                    .and_then(|p| p.skill_args.get(&name).cloned());
                let flags = declared.get(&name);
                let declared_model = flags.and_then(|f| f.model.as_deref());
                let declared_effort = flags.and_then(|f| f.effort.as_deref());
                let model = project
                    .as_ref()
                    .and_then(|p| p.skill_model(&name, declared_model));
                let effort = project
                    .as_ref()
                    .and_then(|p| p.skill_effort(&name, declared_effort));
                let model_hint = match declared_model {
                    Some(m) => t_args("skills.model.declared", &[("model", &model_name(m))]).into(),
                    None => model_hint.clone(),
                };
                let effort_hint = match declared_effort {
                    Some(e) => t_args(
                        "skills.effort.declared",
                        &[("effort", &Flag::Effort.label(e))],
                    )
                    .into(),
                    None => effort_hint.clone(),
                };
                let pick = project_id.clone().filter(|_| on_disk);
                let play = project_id.clone().filter(|_| on_disk).map(|id| {
                    let input = match &args {
                        Some(a) => format!("/{name} {a}\r"),
                        None => format!("/{name}\r"),
                    };
                    (id, input)
                });
                let edit_args = project_id
                    .clone()
                    .filter(|_| on_disk)
                    .zip(hints.get(&name).cloned());
                let sync_name = name.clone();
                let latest_name = name.clone();
                let remove_name = name.clone();

                let title = div()
                    .id(SharedString::from(format!("open-skill-{name}")))
                    .flex()
                    .flex_col()
                    .rounded(px(4.0))
                    .border_1()
                    .border_color(gpui::transparent_black())
                    .m(px(-1.0))
                    .when_some(route, |s, route| {
                        s.tabbable()
                            .cursor_pointer()
                            .hover(|s| s.bg(theme::hover()))
                            .on_click(cx.listener(move |_, _, _, cx| {
                                cx.emit(Navigate(route.clone()));
                            }))
                    })
                    .child(
                        div()
                            .truncate()
                            .text_size(theme::TEXT_MD)
                            .text_color(if on_disk {
                                theme::text()
                            } else {
                                theme::warning()
                            })
                            .child(if on_disk {
                                name.clone()
                            } else {
                                t_args("skills.not_installed", &[("name", &name)])
                            }),
                    )
                    .when_some(source, |s, src| {
                        s.child(
                            div()
                                .truncate()
                                .text_size(theme::TEXT_XS)
                                .text_color(theme::text_muted())
                                .child(src),
                        )
                    })
                    .when_some(args, |s, a| {
                        s.child(
                            div()
                                .truncate()
                                .text_size(theme::TEXT_XS)
                                .text_color(theme::text_muted())
                                .child(t_args("skills.args.label", &[("args", &a)])),
                        )
                    });

                row_base(i)
                    .when(!on_disk, |s| {
                        s.child(
                            div()
                                .flex_none()
                                .size(px(6.0))
                                .rounded_full()
                                .bg(theme::warning()),
                        )
                    })
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .flex_1()
                            .min_w_0()
                            .child(title)
                            .when(on_disk && shadowed.contains(&name), |s| {
                                let (rm_name, use_name) = (name.clone(), name.clone());
                                s.child(
                                    div()
                                        .flex()
                                        // Narrow windows put the buttons under the note.
                                        .flex_wrap()
                                        .items_center()
                                        .gap(px(6.0))
                                        .child(
                                            div()
                                                .text_size(theme::TEXT_XS)
                                                .text_color(theme::text_muted())
                                                .child(t("skills.also_global")),
                                        )
                                        .child(small_button_enabled(
                                            SharedString::from(format!("shadow-rm-{name}")),
                                            t("skills.remove_project_copy"),
                                            idle,
                                            cx.listener(move |this, _, _, cx| {
                                                this.ask_uninstall(
                                                    rm_name.clone(),
                                                    "skills.remove_project_copy.body",
                                                    cx,
                                                );
                                            }),
                                        ))
                                        .child(small_button_enabled(
                                            SharedString::from(format!("shadow-use-{name}")),
                                            t("skills.use_global"),
                                            idle,
                                            cx.listener(move |this, _, _, cx| {
                                                let n = use_name.clone();
                                                this.stores
                                                    .skills
                                                    .update(cx, |s, cx| s.use_global(n, cx));
                                            }),
                                        )),
                                )
                            }),
                    )
                    .when_some(cost, |s, tokens| s.child(token_badge(tokens)))
                    .child(if in_manifest {
                        glyph_button_enabled(
                            SharedString::from(format!("sync-skill-{name}")),
                            Icon::Sync,
                            idle,
                            cx.listener(move |this, _, _, cx| {
                                let n = sync_name.clone();
                                this.stores.skills.update(cx, |s, cx| s.update_one(n, cx));
                            }),
                        )
                        .tooltip(tooltip(t("skills.update_one")))
                        .into_any_element()
                    } else {
                        slot(24.0).into_any_element()
                    })
                    .when(any_latest, |s| {
                        s.child(if latest {
                            glyph_button_enabled(
                                SharedString::from(format!("latest-skill-{name}")),
                                Icon::Download,
                                idle,
                                cx.listener(move |this, _, _, cx| {
                                    let n = latest_name.clone();
                                    this.stores
                                        .skills
                                        .update(cx, |s, cx| s.update_latest(n, cx));
                                }),
                            )
                            .tooltip(tooltip(t("skills.update_latest")))
                            .into_any_element()
                        } else {
                            slot(24.0).into_any_element()
                        })
                    })
                    .child(match pick.clone() {
                        Some(pid) => flag_selector(
                            Flag::Model,
                            pid,
                            &name,
                            model.as_deref(),
                            &default_label,
                            &model_hint,
                            cx,
                        ),
                        None => slot(128.0).into_any_element(),
                    })
                    .child(match pick {
                        Some(pid) => flag_selector(
                            Flag::Effort,
                            pid,
                            &name,
                            effort.as_deref(),
                            &effort_label,
                            &effort_hint,
                            cx,
                        ),
                        None => slot(88.0).into_any_element(),
                    })
                    .child(match edit_args {
                        Some((pid, hint)) => {
                            let skill = name.clone();
                            glyph_button(
                                SharedString::from(format!("args-skill-{name}")),
                                Icon::Pencil,
                                cx.listener(move |this, _, window, cx| {
                                    this.open_args(
                                        pid.clone(),
                                        skill.clone(),
                                        hint.clone(),
                                        window,
                                        cx,
                                    );
                                }),
                            )
                            .tooltip(tooltip(t("skills.args.edit")))
                            .into_any_element()
                        }
                        None => slot(24.0).into_any_element(),
                    })
                    .child(match play {
                        Some((pid, input)) => glyph_button(
                            SharedString::from(format!("play-skill-{name}")),
                            Icon::Play,
                            cx.listener(move |_, _, _, cx| {
                                let flags = LaunchFlags {
                                    model: model.clone(),
                                    effort: effort.clone(),
                                };
                                sessions::begin_new_on(&pid, Some(input.clone()), flags, cx);
                                cx.emit(Navigate(Route::Sessions));
                            }),
                        )
                        .tooltip(tooltip(t("skills.run")))
                        .into_any_element(),
                        None => slot(24.0).into_any_element(),
                    })
                    .child(
                        glyph_button_enabled(
                            SharedString::from(format!("rm-skill-{name}")),
                            Icon::Trash,
                            idle,
                            cx.listener(move |this, _, _, cx| {
                                this.ask_uninstall(remove_name.clone(), "skills.remove.body", cx);
                            }),
                        )
                        .tooltip(tooltip(t("common.remove"))),
                    )
                    .into_any_element()
            })
            .collect();

        div()
            .flex()
            .flex_col()
            .gap(px(8.0))
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .gap(px(8.0))
                    .child(
                        input_field(&self.installed_filter_input)
                            .flex_1()
                            .min_w(px(260.0)),
                    )
                    // One group, so the buttons move under the filter together.
                    .child(
                        div()
                            .flex()
                            .gap(px(8.0))
                            .child(
                                small_button_enabled(
                                    "run-doctor",
                                    t("skills.measure"),
                                    idle,
                                    cx.listener(|this, _, _, cx| {
                                        this.stores.skills.update(cx, |s, cx| s.run_doctor(cx));
                                    }),
                                )
                                .h(px(FIELD_H)),
                            )
                            .child(
                                small_button_enabled(
                                    "update-skills",
                                    t("skills.update_all"),
                                    idle,
                                    cx.listener(|this, _, _, cx| {
                                        this.stores.skills.update(cx, |s, cx| s.update_all(cx));
                                    }),
                                )
                                .h(px(FIELD_H)),
                            ),
                    ),
            )
            .child(if rows.is_empty() {
                let key = if filter.is_empty() {
                    "skills.none_installed"
                } else {
                    "skills.no_match"
                };
                muted_note(t(key).into()).into_any_element()
            } else {
                framed_list(rows).into_any_element()
            })
            .into_any_element()
    }

    fn discover_tab(&mut self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let installed = self.installed_names(cx);
        let on_global = self.on_global(cx);
        let install_global = self.install_global && !on_global;
        let skills = self.stores.skills.read(cx);
        let idle = skills.busy.is_none();
        let term = self.search_input.read(cx).value().trim().to_lowercase();
        let pool: Vec<_> = skills
            .available
            .iter()
            .filter(|a| !installed.contains(&a.name))
            .filter(|a| {
                term.is_empty()
                    || a.name.to_lowercase().contains(&term)
                    || a.description.to_lowercase().contains(&term)
            })
            .cloned()
            .collect();
        let taken: BTreeSet<String> = if install_global {
            let globals = skills.snapshot.globals.iter();
            globals.map(|g| g.name.clone()).collect()
        } else {
            installed
        };
        let available_error = skills.available_error.clone();
        let available_loading = skills.available_loading;
        let hits = skills.hits.clone();
        let search_error = skills.search_error.clone();
        let searching = skills.searching;
        let searched = skills.searched;

        let pool_rows: Vec<AnyElement> = pool
            .into_iter()
            .enumerate()
            .map(|(i, a)| {
                let install_name = a.name.clone();
                row_base(i)
                    .child(result_text(
                        a.name.clone(),
                        vec![a.repo.clone(), a.description.clone()],
                    ))
                    .child(
                        glyph_button_enabled(
                            SharedString::from(format!("add-skill-{}", a.name)),
                            Icon::Plus,
                            idle,
                            cx.listener(move |this, _, _, cx| {
                                let n = install_name.clone();
                                this.stores
                                    .skills
                                    .update(cx, |s, cx| s.install(vec![n], install_global, cx));
                            }),
                        )
                        .tooltip(tooltip(t("skills.review.install"))),
                    )
                    .into_any_element()
            })
            .collect();

        let hit_rows: Vec<AnyElement> = hits
            .into_iter()
            .enumerate()
            .map(|(i, h)| {
                let id = h.id();
                let hit = h.clone();
                let meta = if h.stars > 0 {
                    format!("{}  ★ {}", id, h.stars)
                } else {
                    id.clone()
                };
                let action = if taken.contains(&h.name) {
                    div()
                        .flex()
                        .flex_none()
                        .items_center()
                        .gap(px(4.0))
                        .text_size(theme::TEXT_XS)
                        .text_color(theme::text_muted())
                        .child(icon(Icon::Check, px(12.0)).text_color(theme::success()))
                        .child(t("skills.installed"))
                        .into_any_element()
                } else {
                    glyph_button_enabled(
                        SharedString::from(format!("add-hit-{id}")),
                        Icon::Plus,
                        idle,
                        cx.listener(move |this, _, _, cx| {
                            let hit = hit.clone();
                            this.stores
                                .skills
                                .update(cx, |s, cx| s.review_install_hit(hit, install_global, cx));
                        }),
                    )
                    .tooltip(tooltip(t("skills.review.install")))
                    .into_any_element()
                };
                row_base(i)
                    .child(result_text(
                        h.name.clone(),
                        vec![meta, h.description.clone()],
                    ))
                    .child(action)
                    .into_any_element()
            })
            .collect();

        let discover = self.discover;
        let page = cx.entity();
        let target = (!on_global).then(|| {
            let page = page.clone();
            segmented(
                "install-target",
                vec![
                    t("skills.target.project").into(),
                    t("skills.target.global").into(),
                ],
                usize::from(install_global),
                move |i, _, cx| {
                    page.update(cx, |this, cx| {
                        this.install_global = i == 1;
                        cx.notify();
                    })
                },
            )
            .h(px(FIELD_H))
        });
        let repos_label = counted(t("skills.group.repos"), pool_rows.len());
        let market_label = if hit_rows.is_empty() || searching {
            t("skills.group.market").into()
        } else {
            counted(t("skills.group.market"), hit_rows.len())
        };
        let source = segmented(
            "discover-source",
            vec![repos_label, market_label],
            usize::from(discover == DiscoverTab::Market),
            move |i, _, cx| {
                page.update(cx, |this, cx| {
                    this.discover = if i == 0 {
                        DiscoverTab::Repos
                    } else {
                        DiscoverTab::Market
                    };
                    cx.notify();
                })
            },
        );

        let results = match discover {
            DiscoverTab::Repos => {
                if let Some(e) = available_error {
                    error_note(e).into_any_element()
                } else if !pool_rows.is_empty() {
                    scroll_list(
                        &self.pool_scroll,
                        "skills-pool",
                        pool_rows,
                        DISCOVER_CHROME_H,
                        window,
                    )
                    .into_any_element()
                } else if available_loading {
                    loading_note("skills-pool-loading", t("skills.loading")).into_any_element()
                } else if term.is_empty() {
                    muted_note(t("skills.nothing_to_install").into()).into_any_element()
                } else {
                    muted_note(t("skills.no_match").into()).into_any_element()
                }
            }
            DiscoverTab::Market => {
                if searching {
                    loading_note("skills-market-searching", t("skills.market.searching"))
                        .into_any_element()
                } else if let Some(e) = search_error {
                    error_note(e).into_any_element()
                } else if !hit_rows.is_empty() {
                    scroll_list(
                        &self.market_scroll,
                        "skills-market",
                        hit_rows,
                        DISCOVER_CHROME_H,
                        window,
                    )
                    .into_any_element()
                } else if searched {
                    muted_note(t("skills.market.no_hits").into()).into_any_element()
                } else {
                    muted_note(t("skills.search_hint").into()).into_any_element()
                }
            }
        };

        div()
            .flex()
            .flex_col()
            .gap(px(8.0))
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .gap(px(8.0))
                    .child(input_field(&self.search_input).flex_1().min_w(px(180.0)))
                    .child(
                        small_button_enabled(
                            "search-market",
                            t("skills.search"),
                            !term.is_empty() && !searching,
                            cx.listener(|this, _, _, cx| this.submit_search(cx)),
                        )
                        .h(px(FIELD_H)),
                    )
                    .children(target),
            )
            .child(div().flex().child(source))
            .child(results)
            .into_any_element()
    }

    fn sources_tab(&mut self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let skills = self.stores.skills.read(cx);
        let manifest = skills.snapshot.manifest.clone();
        let idle = skills.busy.is_none();
        let doctor = skills.doctor.clone();
        let globals = skills.snapshot.globals.clone();
        let repos: Vec<AnyElement> = manifest
            .as_ref()
            .map(|m| m.repos.clone())
            .unwrap_or_default()
            .into_iter()
            .enumerate()
            .map(|(i, repo)| {
                let remove_repo = repo.clone();
                row_base(i)
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .text_size(theme::TEXT_SM)
                            .text_color(theme::text_muted())
                            .child(repo.clone()),
                    )
                    .child(
                        glyph_button_enabled(
                            SharedString::from(format!("rm-repo-{repo}")),
                            Icon::Close,
                            idle,
                            cx.listener(move |this, _, _, cx| {
                                this.ask_remove_repo(remove_repo.clone(), cx);
                            }),
                        )
                        .tooltip(tooltip(t("common.remove"))),
                    )
                    .into_any_element()
            })
            .collect();
        let repo_count = repos.len();
        let skills_store = self.stores.skills.clone();
        let on_global = self.on_global(cx);
        let show_globals = !on_global && manifest.as_ref().is_some_and(|m| !m.isolate);
        let global_count = globals.len();
        let enable_all = globals.iter().all(|g| !g.enabled);
        let global_rows: Vec<AnyElement> = globals
            .into_iter()
            .enumerate()
            .map(|(i, g)| {
                let cost = doctor.as_ref().and_then(|d| {
                    d.skills
                        .iter()
                        .find(|s| s.name == g.name)
                        .map(|s| s.description_tokens)
                });
                let store = skills_store.clone();
                let toggle_name = g.name.clone();
                row_base(i)
                    .child(checkbox_enabled(
                        SharedString::from(format!("global-skill-{}", g.name)),
                        g.name.clone(),
                        g.enabled,
                        idle,
                        move |on, _, cx| {
                            let n = toggle_name.clone();
                            store.update(cx, |s, cx| s.set_skill_enabled(n, on, cx));
                        },
                    ))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .text_size(theme::TEXT_XS)
                            .text_color(theme::text_muted())
                            .child(g.description),
                    )
                    .when_some(cost, |s, tokens| s.child(token_badge(tokens)))
                    .into_any_element()
            })
            .collect();

        let globals_list = scroll_list(
            &self.globals_scroll,
            "skills-globals",
            global_rows,
            GLOBALS_CHROME_H,
            window,
        );

        let inherited_group = self.inherited_group(cx);
        let group = || div().flex().flex_col().gap(px(8.0));

        div()
            .flex()
            .flex_col()
            .gap(px(16.0))
            .child(
                group()
                    .child(heading(&t("skills.group.sources"), Some(repo_count)))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(8.0))
                            .child(input_field(&self.repo_input).flex_1())
                            .child(
                                small_button_enabled(
                                    "add-repo",
                                    t("skills.add_repo"),
                                    idle,
                                    cx.listener(|this, _, _, cx| this.submit_repo(cx)),
                                )
                                .h(px(FIELD_H)),
                            ),
                    )
                    .when(!repos.is_empty(), |s| s.child(framed_list(repos))),
            )
            .when_some(manifest.as_ref().map(|m| m.isolate), |s, isolate| {
                s.child(div().flex().child(checkbox_enabled(
                    "skills-isolate",
                    t("skills.isolate"),
                    isolate,
                    idle,
                    move |on, _, cx| {
                        skills_store.update(cx, |s, cx| s.set_isolate(on, cx));
                    },
                )))
            })
            .when(show_globals, |s| {
                s.child(
                    group()
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .justify_between()
                                .child(heading(&t("skills.group.globals"), Some(global_count)))
                                .when(global_count > 0, |s| {
                                    s.child(small_button_enabled(
                                        "toggle-globals",
                                        t(if enable_all {
                                            "skills.enable_globals"
                                        } else {
                                            "skills.disable_globals"
                                        }),
                                        idle,
                                        cx.listener(move |this, _, _, cx| {
                                            this.ask_toggle_globals(enable_all, cx)
                                        }),
                                    ))
                                }),
                        )
                        .child(if global_count == 0 {
                            muted_note(t("skills.globals_empty").into()).into_any_element()
                        } else {
                            globals_list.into_any_element()
                        }),
                )
            })
            .children(inherited_group)
            .into_any_element()
    }

    fn inherited_group(&mut self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let skills = self.stores.skills.read(cx);
        let manifest = skills.snapshot.manifest.as_ref()?;
        let (isolate, stop) = (manifest.isolate, manifest.stop_inheritance);
        let inherited = skills.snapshot.inherited.clone();
        if inherited.is_empty() && !stop {
            return None;
        }
        let idle = skills.busy.is_none();
        let store = self.stores.skills.clone();
        let count = inherited.len();
        let rows: Vec<AnyElement> = inherited
            .into_iter()
            .enumerate()
            .map(|(i, s)| {
                let enabled = idle && !stop && !s.global_clash;
                let store = store.clone();
                let toggle_name = s.name.clone();
                let note = s.global_clash.then(|| {
                    t(if isolate {
                        "skills.inherited.global_same_name"
                    } else {
                        "skills.inherited.global_runs"
                    })
                });
                row_base(i)
                    .child(checkbox_enabled(
                        SharedString::from(format!("inherited-skill-{}", s.name)),
                        s.name.clone(),
                        s.enabled,
                        enabled,
                        move |on, _, cx| {
                            let n = toggle_name.clone();
                            store.update(cx, |s, cx| s.set_skill_enabled(n, on, cx));
                        },
                    ))
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .flex_1()
                            .min_w_0()
                            .text_size(theme::TEXT_XS)
                            .text_color(theme::text_muted())
                            .children(
                                [s.description, s.source.display().to_string()]
                                    .into_iter()
                                    .chain(note)
                                    .filter(|l| !l.is_empty())
                                    .map(|l| div().truncate().child(l)),
                            ),
                    )
                    .into_any_element()
            })
            .collect();

        Some(
            div()
                .flex()
                .flex_col()
                .gap(px(8.0))
                .child(heading(&t("skills.group.inherited"), Some(count)))
                .child(div().flex().child(checkbox_enabled(
                    "skills-stop-inheritance",
                    t("skills.stop_inheritance"),
                    stop,
                    idle,
                    move |on, _, cx| {
                        store.update(cx, |s, cx| s.set_stop_inheritance(on, cx));
                    },
                )))
                .when(!rows.is_empty(), |s| s.child(framed_list(rows)))
                .into_any_element(),
        )
    }
}

fn scroll_list(
    scroll: &SmoothScroll,
    id: &'static str,
    rows: Vec<AnyElement>,
    chrome_h: f32,
    window: &mut Window,
) -> Div {
    let max_h = (window.viewport_size().height - px(chrome_h)).max(px(LIST_MIN_H));
    let list = scroll.attach(
        div().id(id).flex().flex_col().max_h(max_h).children(rows),
        window,
    );
    let thumb = scroll.thumb();
    framed_list(vec![list.into_any_element()])
        .relative()
        .children(thumb.map(|t| t.top(px(12.0)).bottom(px(12.0)).right(px(2.0))))
}

impl Render for SkillsPage {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        for (input, key) in [
            (&self.init_repo_input, "skills.init_placeholder"),
            (&self.search_input, "skills.search_placeholder"),
            (
                &self.installed_filter_input,
                "skills.installed_filter_placeholder",
            ),
        ] {
            input.update(cx, |i, _| i.set_placeholder(t(key)));
        }
        for (input, key) in [
            (&self.new_name_input, "skills.new.name_placeholder"),
            (&self.new_hint_input, "skills.new.hint_placeholder"),
            (&self.new_tools_input, "skills.new.tools_placeholder"),
        ] {
            input.update(cx, |i, _| i.set_placeholder(t(key)));
        }
        let installed_count = self.installed_names(cx).len();
        let skills = self.stores.skills.read(cx);
        let has_project = skills.project.is_some();
        let busy = skills.busy.clone();
        let has_manifest = skills.snapshot.manifest.is_some();
        let total = skills.doctor.as_ref().map(|d| d.description_tokens());
        let idle = busy.is_none();
        let no_manifest = has_project && !has_manifest;
        let ready = has_project && has_manifest;

        let tabs = ready.then(|| {
            div()
                .flex()
                .items_center()
                .gap(px(2.0))
                .child(self.tab_button(
                    "tab-installed",
                    counted(t("skills.tab.installed"), installed_count).to_string(),
                    SkillsTab::Installed,
                    cx,
                ))
                .child(self.tab_button(
                    "tab-discover",
                    t("skills.tab.discover"),
                    SkillsTab::Discover,
                    cx,
                ))
                .child(self.tab_button(
                    "tab-sources",
                    t("skills.tab.sources"),
                    SkillsTab::Sources,
                    cx,
                ))
                .child(self.tab_button("tab-new", t("skills.tab.new"), SkillsTab::New, cx))
        });
        let content = ready.then(|| match self.tab {
            SkillsTab::Installed => self.installed_tab(cx),
            SkillsTab::Discover => self.discover_tab(window, cx),
            SkillsTab::Sources => self.sources_tab(window, cx),
            SkillsTab::New => self.new_tab(cx),
        });

        let modal = self.args_modal(cx);
        let menu = self.flag_menu_popup(cx);
        let page = self.scrollbar.overlay(
            div()
                .id("skills-scroll")
                .flex()
                .flex_col()
                .flex_1()
                .min_w_0()
                .min_h_0()
                .overflow_y_scroll()
                .items_center()
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .w_full()
                        .max_w(px(1100.0))
                        .p(px(24.0))
                        .gap(px(12.0))
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .justify_between()
                                .child(
                                    div()
                                        .flex()
                                        .items_center()
                                        .gap(px(10.0))
                                        .child(
                                            div()
                                                .text_size(theme::TEXT_XL)
                                                .font_weight(gpui::FontWeight::SEMIBOLD)
                                                .child(t("skills.title")),
                                        )
                                        .when_some(total, |s, tokens| {
                                            s.child(
                                                div()
                                                    .px(px(8.0))
                                                    .py(px(2.0))
                                                    .rounded(px(10.0))
                                                    .bg(theme::hover())
                                                    .text_size(theme::TEXT_XS)
                                                    .text_color(theme::text_muted())
                                                    .child(format!(
                                                        "{tokens} {}",
                                                        t("skills.tokens_in_descriptions")
                                                    )),
                                            )
                                        }),
                                )
                                .child(
                                    div()
                                        .flex()
                                        .items_center()
                                        .gap(px(12.0))
                                        .when_some(busy, |s, label| {
                                            s.child(
                                                div()
                                                    .text_size(theme::TEXT_SM)
                                                    .text_color(theme::accent())
                                                    .child(format!("{label}…")),
                                            )
                                        })
                                        .child(
                                            icon_button(
                                                "skills-refresh",
                                                icon(Icon::Refresh, px(14.0))
                                                    .text_color(theme::text()),
                                            )
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.stores
                                                    .skills
                                                    .update(cx, |s, cx| s.refresh(cx));
                                            }))
                                            .tooltip(tooltip(t("skills.refresh"))),
                                        ),
                                ),
                        )
                        .when(!has_project, |s| {
                            s.child(muted_note(t("skills.no_project").into()))
                        })
                        .when(no_manifest, |s| {
                            s.child(
                                div()
                                    .flex()
                                    .flex_col()
                                    .gap(px(8.0))
                                    .max_w(px(520.0))
                                    .child(
                                        div()
                                            .text_size(theme::TEXT_LG)
                                            .font_weight(gpui::FontWeight::SEMIBOLD)
                                            .child(t("skills.setup_title")),
                                    )
                                    .child(
                                        div()
                                            .text_size(theme::TEXT_SM)
                                            .text_color(theme::text_muted())
                                            .child(t("skills.no_manifest")),
                                    )
                                    .child(
                                        div()
                                            .flex()
                                            .items_center()
                                            .gap(px(6.0))
                                            .child(input_field(&self.init_repo_input).flex_1())
                                            .child(
                                                small_button_enabled(
                                                    "init-skills",
                                                    t("skills.initialize"),
                                                    idle,
                                                    cx.listener(|this, _, _, cx| {
                                                        this.submit_init(cx)
                                                    }),
                                                )
                                                .h(px(FIELD_H)),
                                            ),
                                    ),
                            )
                        })
                        .children(tabs)
                        .children(content),
                ),
        );
        div()
            .relative()
            .flex()
            .flex_1()
            .min_w_0()
            .min_h_0()
            .child(page)
            .children(modal)
            .children(menu)
    }
}
