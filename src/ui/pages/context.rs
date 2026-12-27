use std::collections::{HashMap, HashSet};
use std::path::Path;

use gpui::{
    Animation, AnimationExt as _, AnyElement, Context, Entity, EventEmitter, Global,
    HighlightStyle, InteractiveElement, IntoElement, ParentElement, Render, SharedString,
    StatefulInteractiveElement, Styled, StyledText, Subscription, Window, div, prelude::*, px,
};
use regex::{Regex, RegexBuilder};

use crate::backend::context::{self, Group, Item, Report, Title};
use crate::backend::transcripts;
use crate::i18n::{t, t_args, t_n};
use crate::route::{GoBack, Navigate, Route};
use crate::runtime;
use crate::state::Stores;
use crate::ui::components::button::small_button;
use crate::ui::components::fold::{Fold, ease_out_cubic, fold_chevron, rerender_after};
use crate::ui::components::smooth_scroll::SmoothScroll;
use crate::ui::components::spinner::spinner_line;
use crate::ui::components::text_input::{TextInput, TextInputEvent};
use crate::ui::pages::session_history::age_label;
use crate::ui::theme;

const LIST_W: f32 = 320.0;
const ROW_H: f32 = 46.0;

#[derive(Clone)]
struct Place {
    session_id: String,
    selected: Option<String>,
    query: String,
    collapsed: HashSet<u8>,
}

impl Global for Place {}

pub struct ContextPage {
    stores: Stores,
    project_id: String,
    session_id: String,
    report: Report,
    loading: bool,
    generation: u64,
    search: Entity<TextInput>,
    pattern: Option<Regex>,
    hits: Vec<(usize, usize)>,
    selected: Option<String>,
    collapsed: HashSet<u8>,
    folds: HashMap<u8, Fold>,
    list_scroll: SmoothScroll,
    text_scroll: SmoothScroll,
    _subs: Vec<Subscription>,
}

impl EventEmitter<Navigate> for ContextPage {}
impl EventEmitter<GoBack> for ContextPage {}

fn title_of(title: &Title) -> String {
    match title {
        Title::Key(key) => t(key),
        Title::Name(name) => name.clone(),
        Title::InvokedSkill(name) => t_args("context.item.invoked", &[("name", name)]),
    }
}

fn short_title(title: &str) -> String {
    if !Path::new(title).is_absolute() {
        return title.to_string();
    }
    let parts: Vec<&str> = title.split(['/', '\\']).filter(|p| !p.is_empty()).collect();
    parts[parts.len().saturating_sub(2)..].join("/")
}

fn muted(text: String) -> gpui::Div {
    div()
        .text_size(px(11.0))
        .text_color(theme::text_muted())
        .child(text)
}

fn changed_warning() -> gpui::Div {
    muted(t("context.changed")).text_color(theme::warning())
}

impl ContextPage {
    pub fn new(
        stores: Stores,
        project_id: String,
        session_id: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let place = cx
            .try_global::<Place>()
            .filter(|p| p.session_id == session_id)
            .cloned()
            .unwrap_or_else(|| Place {
                session_id: session_id.clone(),
                selected: None,
                query: String::new(),
                collapsed: HashSet::from([Group::Builtin as u8]),
            });
        let search = cx.new(|cx| {
            TextInput::new(t("context.search_placeholder"), cx).with_value(place.query.clone())
        });
        let subs = vec![
            cx.subscribe_in(&search, window, |this, _, ev: &TextInputEvent, _, cx| {
                if matches!(ev, TextInputEvent::Changed) {
                    this.filter(cx);
                    this.list_scroll = SmoothScroll::new();
                    this.text_scroll = SmoothScroll::new();
                    this.remember(cx);
                    cx.notify();
                }
            }),
        ];
        let mut this = Self {
            stores,
            project_id,
            session_id,
            report: Report::default(),
            loading: false,
            generation: 0,
            search,
            pattern: None,
            hits: Vec::new(),
            selected: place.selected,
            collapsed: place.collapsed,
            folds: HashMap::new(),
            list_scroll: SmoothScroll::new(),
            text_scroll: SmoothScroll::new(),
            _subs: subs,
        };
        this.reload(cx);
        this
    }

    fn reload(&mut self, cx: &mut Context<Self>) {
        self.generation += 1;
        let generation = self.generation;
        self.loading = true;
        cx.notify();
        let id = self.session_id.clone();
        cx.spawn(async move |this, cx| {
            let mut report = runtime::run(async move { context::load(&id) }).await;
            for item in &mut report.items {
                item.text = item.text.replace("\r\n", "\n");
            }
            this.update(cx, |this, cx| {
                if this.generation == generation {
                    this.report = report;
                    this.loading = false;
                    this.filter(cx);
                    cx.notify();
                }
            })
            .ok();
        })
        .detach();
    }

    fn filter(&mut self, cx: &mut Context<Self>) {
        let query = self.search.read(cx).value().trim().to_string();
        self.pattern = (!query.is_empty())
            .then(|| {
                RegexBuilder::new(&regex::escape(&query))
                    .case_insensitive(true)
                    .build()
                    .ok()
            })
            .flatten();
        self.hits = self
            .report
            .items
            .iter()
            .enumerate()
            .filter_map(|(index, item)| {
                let Some(pattern) = &self.pattern else {
                    return Some((index, 0));
                };
                let count = pattern.find_iter(&item.text).count();
                (count > 0 || pattern.is_match(&title_of(&item.title))).then_some((index, count))
            })
            .collect();
    }

    fn remember(&self, cx: &mut Context<Self>) {
        let place = Place {
            session_id: self.session_id.clone(),
            selected: self.selected.clone(),
            query: self.search.read(cx).value().to_string(),
            collapsed: self.collapsed.clone(),
        };
        cx.set_global(place);
    }

    fn current(&self) -> Option<&Item> {
        let listed = |index: &usize| &self.report.items[*index];
        self.hits
            .iter()
            .map(|(index, _)| listed(index))
            .find(|item| Some(&item.id) == self.selected.as_ref())
            .or_else(|| self.hits.first().map(|(index, _)| listed(index)))
    }

    fn open_source(&mut self, path: &Path, cx: &mut Context<Self>) {
        let skills = self
            .stores
            .projects
            .read(cx)
            .path_of(&self.project_id)
            .map(|p| p.join(".claude").join("skills"));
        let skill = path
            .parent()
            .filter(|dir| {
                path.file_name().is_some_and(|f| f == "SKILL.md")
                    && dir
                        .parent()
                        .zip(skills.as_deref())
                        .is_some_and(|(a, b)| transcripts::same_dir(a, b))
            })
            .and_then(Path::file_name)
            .map(|n| n.to_string_lossy().into_owned());
        let project = self.project_id.clone();
        self.remember(cx);
        cx.emit(Navigate(match skill {
            Some(name) => Route::SkillEditor(project, name),
            None => Route::DocPreview(project, path.to_string_lossy().into_owned()),
        }));
    }

    fn toggle_group(&mut self, group: Group, cx: &mut Context<Self>) {
        if self.pattern.is_some() {
            return;
        }
        let key = group as u8;
        let was_open = !self.collapsed.contains(&key);
        let fold = Fold::toggle(self.folds.get(&key).copied(), was_open);
        self.folds.insert(key, fold);
        if fold.open() {
            self.collapsed.remove(&key);
        } else {
            self.collapsed.insert(key);
        }
        self.remember(cx);
        rerender_after(fold, cx);
    }

    fn list_rows(&self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let current = self.current().map(|i| i.id.clone());
        let searching = self.pattern.is_some();
        let mut rows = Vec::new();
        for group in Group::ALL {
            let members: Vec<(&Item, usize)> = self
                .hits
                .iter()
                .map(|&(index, count)| (&self.report.items[index], count))
                .filter(|(item, _)| item.group == group)
                .collect();
            if members.is_empty() {
                continue;
            }
            let key = group as u8;
            let open = searching || !self.collapsed.contains(&key);
            let fold = self.folds.get(&key).copied().filter(|_| !searching);
            let animating = fold.filter(Fold::running);
            let tokens: u32 = members.iter().map(|(item, _)| item.tokens).sum();
            rows.push(
                div()
                    .id(SharedString::from(format!("context-group-{}", group as u8)))
                    .flex()
                    .items_center()
                    .gap(px(6.0))
                    .px(px(8.0))
                    .mt(px(6.0))
                    .py(px(4.0))
                    .rounded(px(4.0))
                    .cursor_pointer()
                    .hover(|s| s.bg(theme::hover()))
                    .on_click(cx.listener(move |this, _, _, cx| this.toggle_group(group, cx)))
                    .child(fold_chevron(
                        12.0,
                        format!("context-chevron-{key}"),
                        fold,
                        open,
                    ))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .text_size(px(12.0))
                            .font_weight(gpui::FontWeight::SEMIBOLD)
                            .child(t(group.label_key())),
                    )
                    .child(muted(t_args(
                        "skills.tokens_short",
                        &[("n", &tokens.to_string())],
                    )))
                    .into_any_element(),
            );
            if !open && animating.is_none() {
                continue;
            }
            let height = ROW_H * members.len() as f32;
            let body = div()
                .flex()
                .flex_col()
                .flex_none()
                .overflow_hidden()
                .children(members.into_iter().map(|(item, count)| {
                    self.row(item, count, current.as_ref() == Some(&item.id), cx)
                }));
            rows.push(match animating {
                Some(f) => body
                    .with_animation(
                        (SharedString::from(format!("context-fold-{key}")), f.id),
                        Animation::new(f.duration).with_easing(ease_out_cubic),
                        move |el, t| el.h(px(height * (f.from + (f.to - f.from) * t))),
                    )
                    .into_any_element(),
                None => body.into_any_element(),
            });
        }
        rows
    }

    fn row(&self, item: &Item, count: usize, active: bool, cx: &mut Context<Self>) -> AnyElement {
        let id = item.id.clone();
        let mut details = vec![t_args(
            "skills.tokens_short",
            &[("n", &item.tokens.to_string())],
        )];
        if item.group == Group::Later
            && let Some(ms) = item.time_ms
        {
            details.push(age_label(ms));
        }
        if item.outdated {
            details.push(t("context.outdated"));
        }
        if count > 0 {
            details.push(t_n("context.matches", count));
        }
        div()
            .id(SharedString::from(format!("context-item-{id}")))
            .flex()
            .flex_col()
            .flex_none()
            .justify_center()
            .h(px(ROW_H))
            .pl(px(26.0))
            .pr(px(10.0))
            .rounded(px(4.0))
            .cursor_pointer()
            .when(active, |s| s.bg(theme::hover()))
            .hover(|s| s.bg(theme::hover()))
            .on_click(cx.listener(move |this, _, _, cx| {
                this.selected = Some(id.clone());
                this.text_scroll = SmoothScroll::new();
                this.remember(cx);
                cx.notify();
            }))
            .child(
                div()
                    .truncate()
                    .text_size(px(12.0))
                    .text_color(if active {
                        theme::accent()
                    } else {
                        theme::text()
                    })
                    .child(short_title(&title_of(&item.title))),
            )
            .child(
                div()
                    .flex()
                    .gap(px(8.0))
                    .child(muted(details.join(" · ")))
                    .when(item.changed, |s| s.child(changed_warning())),
            )
            .into_any_element()
    }

    fn detail(&self, item: &Item, window: &mut Window, cx: &mut Context<Self>) -> gpui::Div {
        let mut details = vec![t_args("context.total", &[("n", &item.tokens.to_string())])];
        if let Some(ms) = item.time_ms {
            details.push(age_label(ms));
        }
        if item.outdated {
            details.push(t("context.outdated"));
        }
        let mut color = gpui::rgb_to_hsla(theme::accent());
        color.alpha = 0.4;
        let paint = HighlightStyle {
            background_color: Some(color),
            ..HighlightStyle::default()
        };
        let highlights: Vec<_> = self
            .pattern
            .iter()
            .flat_map(|p| p.find_iter(&item.text))
            .map(|m| (m.range(), paint))
            .collect();
        let text = StyledText::new(item.text.clone()).with_highlights(highlights);
        let path = item.path.clone();

        div()
            .flex()
            .flex_col()
            .flex_1()
            .min_w_0()
            .min_h_0()
            .gap(px(8.0))
            .child(
                div()
                    .flex()
                    .items_start()
                    .gap(px(10.0))
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .flex_1()
                            .min_w_0()
                            .child(
                                div()
                                    .text_size(px(13.0))
                                    .font_weight(gpui::FontWeight::SEMIBOLD)
                                    .child(title_of(&item.title)),
                            )
                            .when_some(
                                path.as_ref()
                                    .map(|p| p.display().to_string())
                                    .filter(|p| *p != title_of(&item.title)),
                                |s, p| s.child(muted(p)),
                            )
                            .child(muted(details.join(" · ")))
                            .when(item.changed, |s| s.child(changed_warning())),
                    )
                    .when_some(path.filter(|p| p.is_file()), |s, path| {
                        s.child(small_button(
                            "context-open-source",
                            t("context.open_source"),
                            cx.listener(move |this, _, _, cx| this.open_source(&path, cx)),
                        ))
                    }),
            )
            .child(
                div()
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_h_0()
                    .rounded(px(6.0))
                    .border_1()
                    .border_color(theme::border_subtle())
                    .bg(theme::bg_panel())
                    .shadow(theme::shadow_raised())
                    .child(
                        self.text_scroll.pinned(
                            div()
                                .id("context-text")
                                .flex()
                                .flex_col()
                                .p(px(12.0))
                                .text_size(px(12.0))
                                .child(text),
                            window,
                        ),
                    ),
            )
    }
}

impl Render for ContextPage {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.search.update(cx, |s, _| {
            s.set_placeholder(t("context.search_placeholder"))
        });
        let total: u32 = self.report.items.iter().map(|i| i.tokens).sum();
        let matches: usize = self.hits.iter().map(|(_, count)| count).sum();
        let loading = self.loading && self.report.items.is_empty();
        let notice = if loading {
            Some(t("context.loading"))
        } else if !self.report.has_transcript {
            Some(t("context.no_transcript"))
        } else if !self.report.has_system_prompt {
            Some(t("context.no_system_prompt"))
        } else if self.report.items.is_empty() {
            Some(t("context.empty"))
        } else {
            None
        };
        let rows = self.list_rows(cx);
        let current = self.current().cloned();
        let body = (!self.report.items.is_empty()).then(|| {
            let list = div()
                .flex()
                .flex_col()
                .flex_none()
                .w(px(LIST_W))
                .min_h_0()
                .child(
                    self.list_scroll.pinned(
                        div()
                            .id("context-list")
                            .flex()
                            .flex_col()
                            .pr(px(10.0))
                            .children(rows)
                            .when(self.hits.is_empty(), |s| {
                                s.child(muted(t("context.no_matches")))
                            }),
                        window,
                    ),
                );
            div()
                .flex()
                .flex_1()
                .min_h_0()
                .gap(px(12.0))
                .child(list)
                .children(current.map(|item| self.detail(&item, window, cx)))
        });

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
                            .flex()
                            .items_baseline()
                            .gap(px(10.0))
                            .child(
                                div()
                                    .text_size(px(20.0))
                                    .font_weight(gpui::FontWeight::SEMIBOLD)
                                    .child(t("context.title")),
                            )
                            .when(total > 0, |s| {
                                s.child(muted(t_args(
                                    "context.total",
                                    &[("n", &total.to_string())],
                                )))
                            }),
                    )
                    .child(
                        div()
                            .flex()
                            .gap(px(6.0))
                            .child(small_button(
                                "context-back",
                                t("common.back"),
                                cx.listener(|_, _, _, cx| cx.emit(GoBack)),
                            ))
                            .child(small_button(
                                "context-refresh",
                                t("context.refresh"),
                                cx.listener(|this, _, _, cx| this.reload(cx)),
                            )),
                    ),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(10.0))
                    .child(
                        div()
                            .flex()
                            .flex_1()
                            .min_w_0()
                            .h(px(26.0))
                            .px(px(8.0))
                            .rounded(px(4.0))
                            .border_1()
                            .border_color(theme::border_subtle())
                            .bg(theme::bg_app())
                            .child(self.search.clone()),
                    )
                    .when(self.pattern.is_some(), |s| {
                        s.child(muted(t_n("context.matches", matches)))
                    }),
            )
            .when_some(notice, |s, notice| {
                s.child(if loading {
                    spinner_line("context-spinner", notice)
                        .text_size(px(11.0))
                        .text_color(theme::text_muted())
                } else {
                    muted(notice)
                })
            })
            .children(body)
    }
}
