//! Skills page: a project's skills, managed by the built-in `spm`.

use std::collections::BTreeSet;
use std::ops::RangeInclusive;

use gpui::{
    AnyElement, Context, Div, Entity, EventEmitter, FocusHandle, InteractiveElement, IntoElement,
    ParentElement, Render, SharedString, StatefulInteractiveElement, Styled, Subscription, Window,
    div, prelude::*, px,
};

use crate::backend::skill_draft::{SkillDraft, collapse_whitespace};
use crate::i18n::{t, t_args};
use crate::model::{LaunchFlags, MODEL_CHOICES, skill_model_entry};
use crate::route::{GoBack, Navigate, Route};
use crate::state::Stores;
use crate::state::prefs::BARE_EFFORTS;
use crate::state::sessions;
use crate::ui::components::button::{ButtonVariant, button, small_button};
use crate::ui::components::checkbox::checkbox;
use crate::ui::components::dropdown::dropdown;
use crate::ui::components::model_picker::{ModelMenu, model_button, model_menu, model_name};
use crate::ui::components::scrollbar::Scrollbar;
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
enum DiscoverTab {
    Repos,
    Market,
}

pub struct SkillsPage {
    scrollbar: Scrollbar,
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
    new_error: Option<String>,
    install_global: bool,
    confirm_remove: Option<String>,
    editing_args: Option<(String, String)>,
    args_input: Entity<TextInput>,
    menu_focus: FocusHandle,
    model_menu: Option<(String, ModelMenu)>,
    installed_scroll: SmoothScroll,
    market_scroll: SmoothScroll,
    pool_scroll: SmoothScroll,
    globals_scroll: SmoothScroll,
    inherited_scroll: SmoothScroll,
    _subs: Vec<Subscription>,
}

/// Narrowest a card gets before the row wraps and the cards stack.
const CARD_MIN_W: f32 = 340.0;

const LIST_MAX_H: f32 = 560.0;

const INSTALLED_MAX_H: f32 = 560.0;

const GLOBALS_MAX_H: f32 = 420.0;

const INHERITED_MAX_H: f32 = 420.0;

fn frame() -> Div {
    div()
        .flex()
        .min_w_0()
        .rounded(px(4.0))
        .border_1()
        .border_color(theme::border_subtle())
        .bg(theme::bg_app())
}

fn field(input: &Entity<TextInput>) -> impl IntoElement {
    frame()
        .flex_1()
        .h(px(26.0))
        .px(px(8.0))
        .child(input.clone())
}

fn area_box(area: &Entity<TextArea>, shown: RangeInclusive<usize>, cx: &gpui::App) -> Div {
    let rows = area.read(cx).rows().clamp(*shown.start(), *shown.end());
    frame()
        .h(px(TextArea::height_for_rows(rows) + 2.0))
        .child(area.clone())
}

fn labelled(label: String, hint: Option<String>, control: impl IntoElement) -> Div {
    div()
        .flex()
        .flex_col()
        .min_w_0()
        .gap(px(4.0))
        .child(div().text_size(px(12.0)).child(label))
        .child(control)
        .when_some(hint, |s, hint| {
            s.child(
                div()
                    .text_size(px(11.0))
                    .text_color(theme::text_muted())
                    .child(hint),
            )
        })
}

/// Bordered section: header (title, optional count badge, optional right-side action) then body.
pub(super) fn card(
    title: &str,
    count: Option<usize>,
    action: Option<AnyElement>,
    body: Vec<AnyElement>,
) -> impl IntoElement {
    div()
        .flex()
        .flex_col()
        .flex_1()
        .min_w(px(CARD_MIN_W))
        .p(px(10.0))
        .gap(px(6.0))
        .rounded(px(6.0))
        .border_1()
        .border_color(theme::border_subtle())
        .bg(theme::bg_panel())
        .shadow(theme::shadow_raised())
        .child(
            div()
                .flex()
                .items_center()
                .justify_between()
                .gap(px(8.0))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(6.0))
                        .child(
                            div()
                                .text_size(px(12.0))
                                .font_weight(gpui::FontWeight::SEMIBOLD)
                                .child(title.to_string()),
                        )
                        .when_some(count, |s, n| {
                            s.child(
                                div()
                                    .px(px(6.0))
                                    .rounded(px(8.0))
                                    .bg(theme::hover())
                                    .text_size(px(11.0))
                                    .text_color(theme::text_muted())
                                    .child(n.to_string()),
                            )
                        }),
                )
                .when_some(action, |s, a| s.child(a)),
        )
        .children(body)
}

pub(super) fn icon_button(
    id: impl Into<gpui::ElementId>,
    glyph: Icon,
    on_click: impl Fn(&gpui::ClickEvent, &mut Window, &mut gpui::App) + 'static,
) -> gpui::Stateful<gpui::Div> {
    crate::ui::components::icon_button::icon_button(
        id,
        icon(glyph, px(14.0)).text_color(theme::text_muted()),
    )
    .on_click(on_click)
}

/// Hairline between list rows: every row but the first gets a top border.
pub(super) fn row_base(index: usize) -> gpui::Div {
    div()
        .flex()
        .items_center()
        .gap(px(8.0))
        .py(px(5.0))
        .when(index > 0, |s| {
            s.border_t_1().border_color(theme::border_subtle())
        })
}

pub(super) fn muted_note(text: gpui::SharedString) -> impl IntoElement {
    div()
        .mt(px(6.0))
        .text_size(px(12.0))
        .text_color(theme::text_muted())
        .child(text)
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
        .text_size(px(12.5))
        .cursor_pointer()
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

fn group_heading(title: String, count: usize) -> impl IntoElement {
    div()
        .flex()
        .items_center()
        .gap(px(6.0))
        .mt(px(6.0))
        .child(
            div()
                .text_size(px(12.0))
                .font_weight(gpui::FontWeight::SEMIBOLD)
                .child(title),
        )
        .child(
            div()
                .px(px(6.0))
                .rounded(px(8.0))
                .bg(theme::hover())
                .text_size(px(11.0))
                .text_color(theme::text_muted())
                .child(count.to_string()),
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
                .text_size(px(13.0))
                .text_color(theme::text())
                .child(name),
        )
        .children(lines.into_iter().filter(|l| !l.is_empty()).map(|l| {
            div()
                .truncate()
                .text_size(px(11.0))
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
        let new_desc_input = cx.new(TextArea::new);
        let new_hint_input = cx.new(|cx| TextInput::new(t("skills.new.hint_placeholder"), cx));
        let new_tools_input = cx.new(|cx| TextInput::new(t("skills.new.tools_placeholder"), cx));
        let new_instructions_input = cx.new(TextArea::new);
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
            confirm_remove: None,
            editing_args: None,
            args_input,
            menu_focus: cx.focus_handle(),
            model_menu: None,
            installed_scroll: SmoothScroll::new(),
            market_scroll: SmoothScroll::new(),
            pool_scroll: SmoothScroll::new(),
            globals_scroll: SmoothScroll::new(),
            inherited_scroll: SmoothScroll::new(),
            _subs: subs,
        }
    }

    fn open_args(&mut self, project: String, skill: String, hint: String, cx: &mut Context<Self>) {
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

    fn args_modal(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let (_, skill) = self.editing_args.as_ref()?;
        Some(
            div()
                .id("skill-args-overlay")
                .absolute()
                .inset_0()
                .flex()
                .items_center()
                .justify_center()
                .p(px(16.0))
                .bg(theme::scrim())
                .occlude()
                .on_mouse_down(
                    gpui::MouseButton::Left,
                    cx.listener(|this, _, _, cx| {
                        this.editing_args = None;
                        cx.notify();
                    }),
                )
                .child(
                    div()
                        .id("skill-args-modal")
                        .on_mouse_down(gpui::MouseButton::Left, |_, _, cx| cx.stop_propagation())
                        .flex()
                        .flex_col()
                        .gap(px(16.0))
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
                                .child(t_args("skills.args.title", &[("name", skill)])),
                        )
                        .child(div().flex().child(field(&self.args_input)))
                        .child(
                            div()
                                .flex()
                                .justify_end()
                                .gap(px(8.0))
                                .child(button(
                                    "skill-args-cancel",
                                    t("common.cancel"),
                                    ButtonVariant::Secondary,
                                    cx.listener(|this, _, _, cx| {
                                        this.editing_args = None;
                                        cx.notify();
                                    }),
                                ))
                                .child(button(
                                    "skill-args-save",
                                    t("common.save"),
                                    ButtonVariant::Classic,
                                    cx.listener(|this, _, _, cx| this.save_args(cx)),
                                )),
                        ),
                )
                .into_any_element(),
        )
    }

    fn model_menu_popup(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let (project, menu) = self.model_menu.as_ref()?;
        let declared = self
            .stores
            .skills
            .read(cx)
            .declared_models
            .get(&menu.key)
            .cloned();
        let current = self
            .stores
            .projects
            .read(cx)
            .get(project)
            .and_then(|p| p.skill_model(&menu.key, declared.as_deref()));
        let (project, skill) = (project.clone(), menu.key.clone());
        let follows = declared.clone();
        let projects = self.stores.projects.clone();
        let page = cx.entity();
        Some(model_menu(
            menu,
            current.as_deref(),
            declared.as_deref(),
            t("skills.model.default").into(),
            &self.menu_focus,
            move |model, cx| {
                let entry = skill_model_entry(model, follows.as_deref());
                projects.update(cx, |p, cx| p.set_skill_model(&project, &skill, entry, cx));
            },
            move |_, cx| {
                page.update(cx, |this, cx| {
                    this.model_menu = None;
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
        let repo = self.init_repo_input.read(cx).value().trim().to_string();
        self.init_repo_input.update(cx, |i, cx| i.set_value("", cx));
        let repo = (!repo.is_empty()).then_some(repo);
        self.stores.skills.update(cx, |s, cx| s.init(repo, cx));
    }

    fn submit_repo(&mut self, cx: &mut Context<Self>) {
        let repo = self.repo_input.read(cx).value().trim().to_string();
        if repo.is_empty() {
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
            Some(t("skills.new.err_empty"))
        } else if !valid_skill_name(&name) {
            Some(t("skills.new.err_invalid"))
        } else if desc_chars == 0 {
            Some(t("skills.new.err_desc"))
        } else if desc_chars > DESC_MAX_CHARS {
            Some(t_args(
                "skills.new.err_desc_long",
                &[
                    ("n", &desc_chars.to_string()),
                    ("max", &DESC_MAX_CHARS.to_string()),
                ],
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
            self.new_error = Some(t("skills.new.err_exists"));
            cx.notify();
            return;
        }
        let written = std::fs::create_dir_all(&dir)
            .and_then(|()| std::fs::write(dir.join("SKILL.md"), draft.to_markdown()));
        if let Err(e) = written {
            self.new_error = Some(t_args("skills.new.err_write", &[("error", &e.to_string())]));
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
        let error = self.new_error.clone();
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
            .child(
                div()
                    .mt(px(6.0))
                    .text_size(px(12.0))
                    .font_weight(gpui::FontWeight::SEMIBOLD)
                    .child(t("skills.new.title")),
            )
            .child(labelled(
                t("skills.new.name"),
                None,
                div().flex().child(field(&self.new_name_input)),
            ))
            .child(labelled(
                t("skills.new.desc"),
                Some(t("skills.new.desc_hint")),
                area_box(&self.new_desc_input, DESC_ROWS, cx),
            ))
            .child(
                pair()
                    .child(
                        labelled(
                            t("skills.new.hint"),
                            None,
                            div().flex().child(field(&self.new_hint_input)),
                        )
                        .flex_1(),
                    )
                    .child(
                        labelled(
                            t("skills.new.tools"),
                            Some(t("skills.new.tools_hint")),
                            div().flex().child(field(&self.new_tools_input)),
                        )
                        .flex_1(),
                    ),
            )
            .child(
                pair()
                    .child(labelled(t("skills.new.model"), None, model).flex_1())
                    .child(labelled(t("skills.new.effort"), None, effort).flex_1()),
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
                area_box(&self.new_instructions_input, INSTRUCTIONS_ROWS, cx),
            ))
            .when_some(error, |s, e| {
                s.child(
                    div()
                        .text_size(px(12.0))
                        .text_color(theme::warning())
                        .child(e),
                )
            })
            .child(div().flex().child(small_button(
                "create-skill",
                t("skills.new.create"),
                cx.listener(|this, _, _, cx| this.submit_new(cx)),
            )))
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
                this.confirm_remove = None;
                cx.notify();
            }),
        )
    }

    fn installed_tab(&mut self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let skills = self.stores.skills.read(cx);
        let manifest = skills.snapshot.manifest.clone();
        let doctor = skills.doctor.clone();
        let on_disk_set: BTreeSet<String> = skills.snapshot.installed.iter().cloned().collect();
        let outdated_set = skills.outdated.clone();
        // Declared in spm.json plus anything on disk.
        let mut names = on_disk_set.clone();
        if let Some(m) = &manifest {
            names.extend(m.skills.keys().cloned());
        }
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
        let hints = skills.snapshot.hints.clone();
        let declared_models = skills.declared_models.clone();
        let confirming = self.confirm_remove.clone();
        let shadowed = if self.on_global(cx) {
            BTreeSet::new()
        } else {
            skills.snapshot.shadowed.clone()
        };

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
                let entry = manifest.as_ref().and_then(|m| m.skills.get(&name));
                let is_market = entry.is_some_and(serde_json::Value::is_object);
                let in_manifest = entry.is_some();
                let route = project_id
                    .clone()
                    .filter(|_| on_disk)
                    .map(|id| Route::SkillEditor(id, name.clone()));
                let args = project
                    .as_ref()
                    .and_then(|p| p.skill_args.get(&name).cloned());
                let declared = declared_models.get(&name).map(String::as_str);
                let model = project
                    .as_ref()
                    .and_then(|p| p.skill_model(&name, declared));
                let hint = match declared {
                    Some(m) => t_args("skills.model.declared", &[("model", &model_name(m))]).into(),
                    None => model_hint.clone(),
                };
                let pick_model = project_id.clone().filter(|_| on_disk);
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
                let is_outdated = outdated_set.contains(&name);
                let sync_name = name.clone();
                let latest_name = name.clone();
                let is_confirming = confirming.as_deref() == Some(name.as_str());

                let actions: AnyElement = if is_confirming {
                    let remove_name = name.clone();
                    div()
                        .flex()
                        .flex_none()
                        .items_center()
                        .gap(px(6.0))
                        .child(small_button(
                            gpui::SharedString::from(format!("rm-confirm-{name}")),
                            t("common.remove"),
                            cx.listener(move |this, _, _, cx| {
                                this.confirm_remove = None;
                                let n = remove_name.clone();
                                this.stores.skills.update(cx, |s, cx| s.uninstall(n, cx));
                            }),
                        ))
                        .child(small_button(
                            gpui::SharedString::from(format!("rm-cancel-{name}")),
                            t("common.cancel"),
                            cx.listener(|this, _, _, cx| {
                                this.confirm_remove = None;
                                cx.notify();
                            }),
                        ))
                        .into_any_element()
                } else {
                    let ask_name = name.clone();
                    icon_button(
                        gpui::SharedString::from(format!("rm-skill-{name}")),
                        Icon::Trash,
                        cx.listener(move |this, _, _, cx| {
                            this.confirm_remove = Some(ask_name.clone());
                            cx.notify();
                        }),
                    )
                    .tooltip(tooltip(t("common.remove")))
                    .into_any_element()
                };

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
                            .child(
                                div()
                                    .id(gpui::SharedString::from(format!("open-skill-{name}")))
                                    .flex()
                                    .flex_col()
                                    .rounded(px(4.0))
                                    .when_some(route, |s, route| {
                                        s.cursor_pointer().hover(|s| s.bg(theme::hover())).on_click(
                                            cx.listener(move |_, _, _, cx| {
                                                cx.emit(Navigate(route.clone()));
                                            }),
                                        )
                                    })
                                    .child(
                                        div()
                                            .truncate()
                                            .text_size(px(13.0))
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
                                                .text_size(px(11.0))
                                                .text_color(theme::text_muted())
                                                .child(src),
                                        )
                                    })
                                    .when_some(args.clone(), |s, a| {
                                        s.child(
                                            div()
                                                .truncate()
                                                .text_size(px(11.0))
                                                .text_color(theme::text_muted())
                                                .child(t_args(
                                                    "skills.args.label",
                                                    &[("args", &a)],
                                                )),
                                        )
                                    }),
                            )
                            .when(on_disk && shadowed.contains(&name), |s| {
                                let (rm_name, use_name) = (name.clone(), name.clone());
                                s.child(
                                    div()
                                        .flex()
                                        .items_center()
                                        .gap(px(6.0))
                                        .child(
                                            div()
                                                .truncate()
                                                .text_size(px(11.0))
                                                .text_color(theme::text_muted())
                                                .child(t("skills.also_global")),
                                        )
                                        .child(small_button(
                                            gpui::SharedString::from(format!("shadow-rm-{name}")),
                                            t("skills.remove_project_copy"),
                                            cx.listener(move |this, _, _, cx| {
                                                this.confirm_remove = Some(rm_name.clone());
                                                cx.notify();
                                            }),
                                        ))
                                        .child(small_button(
                                            gpui::SharedString::from(format!("shadow-use-{name}")),
                                            t("skills.use_global"),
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
                    .when_some(cost, |s, tokens| {
                        s.child(
                            div()
                                .flex_none()
                                .px(px(6.0))
                                .rounded(px(4.0))
                                .bg(theme::hover())
                                .text_size(px(11.0))
                                .text_color(theme::text_muted())
                                .child(t_args(
                                    "skills.tokens_short",
                                    &[("n", &tokens.to_string())],
                                )),
                        )
                    })
                    .when(in_manifest, |s| {
                        s.child(
                            icon_button(
                                gpui::SharedString::from(format!("sync-skill-{name}")),
                                Icon::Refresh,
                                cx.listener(move |this, _, _, cx| {
                                    let n = sync_name.clone();
                                    this.stores.skills.update(cx, |s, cx| s.update_one(n, cx));
                                }),
                            )
                            .tooltip(tooltip(t("skills.update_all"))),
                        )
                    })
                    .when(is_market && is_outdated, |s| {
                        s.child(
                            icon_button(
                                gpui::SharedString::from(format!("latest-skill-{name}")),
                                Icon::Download,
                                cx.listener(move |this, _, _, cx| {
                                    let n = latest_name.clone();
                                    this.stores
                                        .skills
                                        .update(cx, |s, cx| s.update_latest(n, cx));
                                }),
                            )
                            .tooltip(tooltip(t("skills.update_latest"))),
                        )
                    })
                    .when_some(pick_model, |s, pid| {
                        let skill = name.clone();
                        s.child(model_button(
                            SharedString::from(format!("model-skill-{name}")),
                            model.as_deref(),
                            &default_label,
                            &hint,
                            cx.listener(move |this, e: &gpui::ClickEvent, window, cx| {
                                let menu = ModelMenu {
                                    key: skill.clone(),
                                    position: e.position(),
                                };
                                this.model_menu = Some((pid.clone(), menu));
                                window.focus(&this.menu_focus, cx);
                                cx.notify();
                            }),
                        ))
                    })
                    // An empty slot keeps the model selectors in one column.
                    .when(on_disk && edit_args.is_none(), |s| {
                        s.child(div().flex_none().size(px(24.0)))
                    })
                    .when_some(edit_args, |s, (pid, hint)| {
                        let skill = name.clone();
                        s.child(
                            icon_button(
                                gpui::SharedString::from(format!("args-skill-{name}")),
                                Icon::Pencil,
                                cx.listener(move |this, _, _, cx| {
                                    this.open_args(pid.clone(), skill.clone(), hint.clone(), cx);
                                }),
                            )
                            .tooltip(tooltip(t("skills.args.edit"))),
                        )
                    })
                    .when_some(play, |s, (pid, input)| {
                        s.child(
                            icon_button(
                                gpui::SharedString::from(format!("play-skill-{name}")),
                                Icon::Play,
                                cx.listener(move |_, _, _, cx| {
                                    let flags = LaunchFlags {
                                        model: model.clone(),
                                        ..Default::default()
                                    };
                                    sessions::begin_new_on(&pid, Some(input.clone()), flags, cx);
                                    cx.emit(Navigate(Route::Sessions));
                                }),
                            )
                            .tooltip(tooltip(t("skills.run"))),
                        )
                    })
                    .child(actions)
                    .into_any_element()
            })
            .collect();

        let count = rows.len();
        div()
            .flex()
            .flex_col()
            .gap(px(8.0))
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .child(group_heading(t("skills.tab.installed"), count))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(6.0))
                            .child(small_button(
                                "run-doctor",
                                t("skills.measure"),
                                cx.listener(|this, _, _, cx| {
                                    this.stores.skills.update(cx, |s, cx| s.run_doctor(cx));
                                }),
                            ))
                            .child(small_button(
                                "update-skills",
                                t("skills.update_all"),
                                cx.listener(|this, _, _, cx| {
                                    this.stores.skills.update(cx, |s, cx| s.update_all(cx));
                                }),
                            )),
                    ),
            )
            .child(field(&self.installed_filter_input))
            .when(count == 0, |s| {
                let key = if filter.is_empty() {
                    "skills.none_installed"
                } else {
                    "skills.no_match"
                };
                s.child(muted_note(t(key).into()))
            })
            .child(
                self.installed_scroll.framed(
                    div()
                        .id("skills-installed")
                        .flex()
                        .flex_col()
                        .max_h(px(INSTALLED_MAX_H))
                        .children(rows),
                    window,
                ),
            )
            .into_any_element()
    }

    fn discover_tab(&mut self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let skills = self.stores.skills.read(cx);
        let mut installed: BTreeSet<String> = skills.snapshot.installed.iter().cloned().collect();
        if let Some(m) = &skills.snapshot.manifest {
            installed.extend(m.skills.keys().cloned());
        }
        let filter = self.search_input.read(cx).value().trim().to_lowercase();
        let pool: Vec<_> = skills
            .available
            .iter()
            .filter(|a| !installed.contains(&a.name))
            .filter(|a| {
                filter.is_empty()
                    || a.name.to_lowercase().contains(&filter)
                    || a.description.to_lowercase().contains(&filter)
            })
            .cloned()
            .collect();
        let available_error = skills.available_error.clone();
        let hits = skills.hits.clone();
        let search_error = skills.search_error.clone();
        let searching = skills.searching;
        let on_global = self.on_global(cx);
        let install_global = self.install_global && !on_global;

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
                        icon_button(
                            gpui::SharedString::from(format!("add-skill-{}", a.name)),
                            Icon::Plus,
                            cx.listener(move |this, _, _, cx| {
                                let n = install_name.clone();
                                let global = install_global;
                                this.stores
                                    .skills
                                    .update(cx, |s, cx| s.install(vec![n], global, cx));
                            }),
                        )
                        .tooltip(tooltip(t("skills.review.install"))),
                    )
                    .into_any_element()
            })
            .collect();
        let pool_count = pool_rows.len();

        let hit_count = hits.len();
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
                row_base(i)
                    .child(result_text(
                        h.name.clone(),
                        vec![meta, h.description.clone()],
                    ))
                    .child(
                        icon_button(
                            gpui::SharedString::from(format!("add-hit-{id}")),
                            Icon::Plus,
                            cx.listener(move |this, _, _, cx| {
                                let hit = hit.clone();
                                let global = install_global;
                                this.stores
                                    .skills
                                    .update(cx, |s, cx| s.review_install_hit(hit, global, cx));
                            }),
                        )
                        .tooltip(tooltip(t("skills.review.install"))),
                    )
                    .into_any_element()
            })
            .collect();
        let show_market = hit_count > 0 || searching || search_error.is_some();
        let discover = self.discover;
        let has_filter = !filter.is_empty();

        div()
            .flex()
            .flex_col()
            .gap(px(8.0))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(10.0))
                    .child(field(&self.search_input))
                    .when(!on_global, |s| {
                        s.child(
                            div()
                                .flex()
                                .flex_none()
                                .items_center()
                                .p(px(2.0))
                                .rounded(px(6.0))
                                .border_1()
                                .border_color(theme::border_subtle())
                                .child(segment(
                                    "target-project",
                                    t("skills.target.project"),
                                    !install_global,
                                    cx.listener(|this, _, _, cx| {
                                        this.install_global = false;
                                        cx.notify();
                                    }),
                                ))
                                .child(segment(
                                    "target-global",
                                    t("skills.target.global"),
                                    install_global,
                                    cx.listener(|this, _, _, cx| {
                                        this.install_global = true;
                                        cx.notify();
                                    }),
                                )),
                        )
                    }),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(4.0))
                    .child(segment(
                        "discover-repos",
                        t("skills.group.repos"),
                        discover == DiscoverTab::Repos,
                        cx.listener(|this, _, _, cx| {
                            this.discover = DiscoverTab::Repos;
                            cx.notify();
                        }),
                    ))
                    .child(segment(
                        "discover-market",
                        t("skills.group.market"),
                        discover == DiscoverTab::Market,
                        cx.listener(|this, _, _, cx| {
                            this.discover = DiscoverTab::Market;
                            cx.notify();
                        }),
                    )),
            )
            .when(discover == DiscoverTab::Repos, |s| {
                s.child(group_heading(t("skills.group.repos"), pool_count))
                    .when_some(available_error, |s, e| s.child(muted_note(e)))
                    .when(pool_count == 0 && !has_filter, |s| {
                        s.child(muted_note(t("skills.nothing_to_install").into()))
                    })
                    .when(pool_count == 0 && has_filter, |s| {
                        s.child(muted_note(t("skills.no_match").into()))
                    })
                    .child(
                        self.pool_scroll.framed(
                            div()
                                .id("skills-pool")
                                .flex()
                                .flex_col()
                                .max_h(px(LIST_MAX_H))
                                .children(pool_rows),
                            window,
                        ),
                    )
            })
            .when(discover == DiscoverTab::Market, |s| {
                s.when(!show_market, |s| {
                    s.child(muted_note(t("skills.search_hint").into()))
                })
                .when(show_market, |s| {
                    s.child(group_heading(t("skills.group.market"), hit_count))
                        .when(searching, |s| {
                            s.child(muted_note(t("skills.market.searching").into()))
                        })
                        .when_some(search_error, |s, e| s.child(muted_note(e)))
                        .when(!searching && hit_count > 0, |s| {
                            s.child(
                                self.market_scroll.framed(
                                    div()
                                        .id("skills-market")
                                        .flex()
                                        .flex_col()
                                        .max_h(px(LIST_MAX_H))
                                        .children(hit_rows),
                                    window,
                                ),
                            )
                        })
                })
            })
            .into_any_element()
    }

    fn sources_tab(&mut self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let skills = self.stores.skills.read(cx);
        let manifest = skills.snapshot.manifest.clone();
        let is_busy = skills.busy.is_some();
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
                            .text_size(px(12.0))
                            .text_color(theme::text_muted())
                            .child(repo.clone()),
                    )
                    .child(
                        icon_button(
                            gpui::SharedString::from(format!("rm-repo-{repo}")),
                            Icon::Close,
                            cx.listener(move |this, _, _, cx| {
                                let r = remove_repo.clone();
                                this.stores.skills.update(cx, |s, cx| s.remove_repo(r, cx));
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
                    .when(is_busy, |d| d.opacity(0.5))
                    .child(checkbox(
                        gpui::SharedString::from(format!("global-skill-{}", g.name)),
                        g.name.clone(),
                        g.enabled,
                        move |on, _, cx| {
                            if !is_busy {
                                let n = toggle_name.clone();
                                store.update(cx, |s, cx| s.set_skill_enabled(n, on, cx));
                            }
                        },
                    ))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .text_size(px(11.0))
                            .text_color(theme::text_muted())
                            .child(g.description),
                    )
                    .when_some(cost, |s, tokens| {
                        s.child(
                            div()
                                .flex_none()
                                .px(px(6.0))
                                .rounded(px(4.0))
                                .bg(theme::hover())
                                .text_size(px(11.0))
                                .text_color(theme::text_muted())
                                .child(t_args(
                                    "skills.tokens_short",
                                    &[("n", &tokens.to_string())],
                                )),
                        )
                    })
                    .into_any_element()
            })
            .collect();

        let globals_list = self.globals_scroll.framed(
            div()
                .id("skills-globals")
                .flex()
                .flex_col()
                .max_h(px(GLOBALS_MAX_H))
                .children(global_rows),
            window,
        );

        let inherited_group = self.inherited_group(window, cx);

        div()
            .flex()
            .flex_col()
            .gap(px(8.0))
            .child(group_heading(t("skills.group.sources"), repo_count))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(6.0))
                    .child(field(&self.repo_input))
                    .child(small_button(
                        "add-repo",
                        t("skills.add_repo"),
                        cx.listener(|this, _, _, cx| this.submit_repo(cx)),
                    )),
            )
            .children(repos)
            .when_some(manifest.as_ref().map(|m| m.isolate), |s, isolate| {
                s.child(
                    div()
                        .mt(px(10.0))
                        .when(is_busy, |d| d.opacity(0.5))
                        .child(checkbox(
                            "skills-isolate",
                            t("skills.isolate"),
                            isolate,
                            move |on, _, cx| {
                                if !is_busy {
                                    skills_store.update(cx, |s, cx| s.set_isolate(on, cx));
                                }
                            },
                        )),
                )
            })
            .when(show_globals, |s| {
                s.child(
                    div()
                        .flex()
                        .items_center()
                        .justify_between()
                        .child(group_heading(t("skills.group.globals"), global_count))
                        .when(global_count > 0 && !is_busy, |s| {
                            s.child(small_button(
                                "toggle-globals",
                                t(if enable_all {
                                    "skills.enable_globals"
                                } else {
                                    "skills.disable_globals"
                                }),
                                cx.listener(move |this, _, _, cx| {
                                    this.ask_toggle_globals(enable_all, cx)
                                }),
                            ))
                        }),
                )
                .when(global_count == 0, |s| {
                    s.child(muted_note(t("skills.globals_empty").into()))
                })
                .child(globals_list)
            })
            .children(inherited_group)
            .into_any_element()
    }

    fn inherited_group(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let skills = self.stores.skills.read(cx);
        let manifest = skills.snapshot.manifest.as_ref()?;
        let (isolate, stop) = (manifest.isolate, manifest.stop_inheritance);
        let inherited = skills.snapshot.inherited.clone();
        if inherited.is_empty() && !stop {
            return None;
        }
        let is_busy = skills.busy.is_some();
        let store = self.stores.skills.clone();
        let count = inherited.len();
        let rows: Vec<AnyElement> = inherited
            .into_iter()
            .enumerate()
            .map(|(i, s)| {
                let locked = is_busy || stop || s.global_clash;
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
                    .when(locked, |d| d.opacity(0.5))
                    .child(checkbox(
                        gpui::SharedString::from(format!("inherited-skill-{}", s.name)),
                        s.name.clone(),
                        s.enabled,
                        move |on, _, cx| {
                            if !locked {
                                let n = toggle_name.clone();
                                store.update(cx, |s, cx| s.set_skill_enabled(n, on, cx));
                            }
                        },
                    ))
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .flex_1()
                            .min_w_0()
                            .text_size(px(11.0))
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
        let list = self.inherited_scroll.framed(
            div()
                .id("skills-inherited")
                .flex()
                .flex_col()
                .max_h(px(INHERITED_MAX_H))
                .children(rows),
            window,
        );

        Some(
            div()
                .flex()
                .flex_col()
                .gap(px(8.0))
                .child(group_heading(t("skills.group.inherited"), count))
                .child(div().when(is_busy, |d| d.opacity(0.5)).child(checkbox(
                    "skills-stop-inheritance",
                    t("skills.stop_inheritance"),
                    stop,
                    move |on, _, cx| {
                        if !is_busy {
                            store.update(cx, |s, cx| s.set_stop_inheritance(on, cx));
                        }
                    },
                )))
                .child(list)
                .into_any_element(),
        )
    }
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
        let skills = self.stores.skills.read(cx);
        let has_project = skills.project.is_some();
        let busy = skills.busy.clone();
        let has_manifest = skills.snapshot.manifest.is_some();
        let total = skills.doctor.as_ref().map(|d| d.description_tokens());
        let no_manifest = has_project && !has_manifest;
        let ready = has_project && has_manifest;

        let tabs = ready.then(|| {
            div()
                .flex()
                .items_center()
                .gap(px(2.0))
                .child(self.tab_button(
                    "tab-installed",
                    t("skills.tab.installed"),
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
            SkillsTab::Installed => self.installed_tab(window, cx),
            SkillsTab::Discover => self.discover_tab(window, cx),
            SkillsTab::Sources => self.sources_tab(window, cx),
            SkillsTab::New => self.new_tab(cx),
        });

        let modal = self.args_modal(cx);
        let menu = self.model_menu_popup(cx);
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
                                                .text_size(px(20.0))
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
                                                    .text_size(px(11.5))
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
                                                    .text_size(px(12.0))
                                                    .text_color(theme::accent())
                                                    .child(format!("{label}…")),
                                            )
                                        })
                                        .child(
                                            div()
                                                .id("skills-refresh")
                                                .flex()
                                                .items_center()
                                                .justify_center()
                                                .size(px(26.0))
                                                .rounded(px(6.0))
                                                .cursor_pointer()
                                                .hover(|s| s.bg(theme::hover()))
                                                .on_click(cx.listener(|this, _, _, cx| {
                                                    this.stores
                                                        .skills
                                                        .update(cx, |s, cx| s.refresh(cx));
                                                }))
                                                .tooltip(tooltip(t("skills.refresh")))
                                                .child(
                                                    icon(Icon::Refresh, px(15.0))
                                                        .text_color(theme::text()),
                                                ),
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
                                            .text_size(px(14.0))
                                            .font_weight(gpui::FontWeight::SEMIBOLD)
                                            .child(t("skills.setup_title")),
                                    )
                                    .child(
                                        div()
                                            .text_size(px(12.5))
                                            .text_color(theme::text_muted())
                                            .child(t("skills.no_manifest")),
                                    )
                                    .child(
                                        div()
                                            .flex()
                                            .items_center()
                                            .gap(px(6.0))
                                            .child(field(&self.init_repo_input))
                                            .child(small_button(
                                                "init-skills",
                                                t("skills.initialize"),
                                                cx.listener(|this, _, _, cx| this.submit_init(cx)),
                                            )),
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
