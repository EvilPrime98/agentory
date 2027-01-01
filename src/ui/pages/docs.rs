use std::path::{Path, PathBuf};

use gpui::{
    AnyElement, Context, EventEmitter, FocusHandle, InteractiveElement, IntoElement, ParentElement,
    Render, SharedString, StatefulInteractiveElement, Styled, Subscription, Window, div,
    prelude::*, px,
};

use crate::i18n::{t, t_args};
use crate::model::{Folder, LaunchFlags};
use crate::route::{GoBack, Navigate, Route};
use crate::state::Stores;
use crate::state::sessions;
use crate::ui::components::card::{card, row_base};
use crate::ui::components::icon_button::glyph_button;
use crate::ui::components::model_picker::{Flag, FlagMenu, flag_button, flag_menu};
use crate::ui::components::note::muted_note;
use crate::ui::components::scrollbar::Scrollbar;
use crate::ui::confirm::{self, ConfirmOptions};
use crate::ui::icons::{Icon, icon};
use crate::ui::{theme, toast};

pub(super) struct Doc {
    /// Path relative to the scanned folder, with `/` separators.
    pub(super) rel: String,
    /// The first `# heading`, when the file has one.
    pub(super) title: Option<String>,
}

/// What the last scan found.
enum Scan {
    NoFolder,
    Docs(Vec<Doc>),
}

pub struct DocsPage {
    scrollbar: Scrollbar,
    stores: Stores,
    project_id: String,
    folder: String,
    scan: Scan,
    menu_focus: FocusHandle,
    flag_menu: Option<FlagMenu>,
    _subs: Vec<Subscription>,
}

impl EventEmitter<Navigate> for DocsPage {}
impl EventEmitter<GoBack> for DocsPage {}

/// First level-1 heading outside code fences.
fn first_heading(text: &str) -> Option<String> {
    let mut fenced = false;
    for line in text.lines() {
        let line = line.trim_end();
        if line.trim_start().starts_with("```") || line.trim_start().starts_with("~~~") {
            fenced = !fenced;
        } else if !fenced && let Some(h) = line.strip_prefix("# ") {
            let h = h.trim();
            if !h.is_empty() {
                return Some(h.to_string());
            }
        }
    }
    None
}

fn collect(dir: &Path, base: &Path, out: &mut Vec<Doc>) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        // `file_type` does not follow symlinks, so a link cycle cannot loop the scan.
        let Ok(kind) = entry.file_type() else {
            continue;
        };
        let path = entry.path();
        if kind.is_dir() {
            collect(&path, base, out);
        } else if kind.is_file()
            && path
                .extension()
                .is_some_and(|e| e.eq_ignore_ascii_case("md"))
        {
            let Ok(rel) = path.strip_prefix(base) else {
                continue;
            };
            let rel = rel
                .components()
                .map(|c| c.as_os_str().to_string_lossy())
                .collect::<Vec<_>>()
                .join("/");
            let title = std::fs::read_to_string(&path)
                .ok()
                .and_then(|t| first_heading(&t));
            out.push(Doc { rel, title });
        }
    }
}

/// The `*.md` files under `dir`, sorted by path; `None` when `dir` is not a folder.
pub(super) fn scan_dir(dir: &Path) -> Option<Vec<Doc>> {
    if !dir.is_dir() {
        return None;
    }
    let mut docs = Vec::new();
    collect(dir, dir, &mut docs);
    docs.sort_by(|a, b| a.rel.cmp(&b.rel));
    Some(docs)
}

/// Asks, then moves `path` to the trash and calls `done` either way; a failure toasts `failed_key`.
pub(super) fn confirm_trash(
    cx: &mut gpui::App,
    path: PathBuf,
    rel: String,
    options: ConfirmOptions,
    failed_key: &'static str,
    done: impl FnOnce(&mut gpui::App) + 'static,
) {
    confirm::ask(cx, options, move |answer, _, cx| {
        if answer != Some(true) {
            return;
        }
        if let Err(e) = trash::delete(&path) {
            tracing::error!("could not trash {}: {e}", path.display());
            toast::error(
                cx,
                t_args(failed_key, &[("rel", &rel), ("error", &e.to_string())]),
            );
        }
        done(cx);
    });
}

pub(super) fn md_row(
    index: usize,
    kind: &str,
    doc: &Doc,
    selectors: Vec<AnyElement>,
    view: impl Fn(&gpui::ClickEvent, &mut Window, &mut gpui::App) + 'static,
    work: impl Fn(&gpui::ClickEvent, &mut Window, &mut gpui::App) + 'static,
    delete: impl Fn(&gpui::ClickEvent, &mut Window, &mut gpui::App) + 'static,
) -> AnyElement {
    row_base(index)
        .child(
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
                        .child(doc.rel.clone()),
                )
                .when_some(doc.title.clone(), |s, t| {
                    s.child(
                        div()
                            .truncate()
                            .text_size(theme::TEXT_XS)
                            .text_color(theme::text_muted())
                            .child(t),
                    )
                }),
        )
        .children(selectors)
        .child(glyph_button(
            SharedString::from(format!("view-{kind}-{}", doc.rel)),
            Icon::Eye,
            view,
        ))
        .child(glyph_button(
            SharedString::from(format!("work-{kind}-{}", doc.rel)),
            Icon::Play,
            work,
        ))
        .child(glyph_button(
            SharedString::from(format!("rm-{kind}-{}", doc.rel)),
            Icon::Trash,
            delete,
        ))
        .into_any_element()
}

impl DocsPage {
    pub fn new(stores: Stores, project_id: String, cx: &mut Context<Self>) -> Self {
        let subs = vec![
            cx.observe(&stores.prefs, |this, _, cx| this.follow_folder(cx)),
            cx.observe(&stores.projects, |this, _, cx| {
                this.follow_folder(cx);
                // A chosen model or effort changes no folder.
                cx.notify();
            }),
        ];
        let mut this = Self {
            scrollbar: Scrollbar::new(),
            stores,
            project_id,
            folder: String::new(),
            scan: Scan::NoFolder,
            menu_focus: cx.focus_handle(),
            flag_menu: None,
            _subs: subs,
        };
        this.rescan(cx);
        this
    }

    fn project_root(&self, cx: &Context<Self>) -> Option<PathBuf> {
        self.stores
            .projects
            .read(cx)
            .get(&self.project_id)
            .map(|p| p.path.clone())
    }

    fn configured_folder(&self, cx: &Context<Self>) -> String {
        self.stores.folder(&self.project_id, Folder::Docs, cx)
    }

    fn follow_folder(&mut self, cx: &mut Context<Self>) {
        if self.configured_folder(cx) != self.folder {
            self.rescan(cx);
        }
    }

    fn rescan(&mut self, cx: &mut Context<Self>) {
        self.folder = self.configured_folder(cx);
        self.scan = self
            .project_root(cx)
            .and_then(|root| scan_dir(&root.join(&self.folder)))
            .map_or(Scan::NoFolder, Scan::Docs);
        cx.notify();
    }

    fn saved(&self, flag: Flag, path: &str, cx: &Context<Self>) -> Option<&'static str> {
        let project = self.stores.projects.read(cx).get(&self.project_id)?;
        match flag {
            Flag::Model => project.doc_model(path),
            Flag::Effort => project.doc_effort(path),
        }
    }

    fn selector(
        &self,
        flag: Flag,
        rel: &str,
        unset: &SharedString,
        hint: &SharedString,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let path = format!("{}/{rel}", self.folder);
        let id = match flag {
            Flag::Model => "model",
            Flag::Effort => "effort",
        };
        flag_button(
            SharedString::from(format!("{id}-doc-{rel}")),
            flag,
            self.saved(flag, &path, cx),
            unset,
            hint,
            cx.listener(move |this, e: &gpui::ClickEvent, window, cx| {
                this.flag_menu = Some(FlagMenu {
                    flag,
                    key: path.clone(),
                    position: e.position(),
                });
                window.focus(&this.menu_focus, cx);
                cx.notify();
            }),
        )
    }

    fn flag_menu_popup(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let menu = self.flag_menu.as_ref()?;
        let flag = menu.flag;
        let current = self.saved(flag, &menu.key, cx);
        let (project, path) = (self.project_id.clone(), menu.key.clone());
        let projects = self.stores.projects.clone();
        let page = cx.entity();
        Some(flag_menu(
            menu,
            current,
            None,
            t("skills.model.default").into(),
            &self.menu_focus,
            move |value, cx| {
                projects.update(cx, |p, cx| match flag {
                    Flag::Model => p.set_doc_model(&project, &path, value, cx),
                    Flag::Effort => p.set_doc_effort(&project, &path, value, cx),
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

    fn start_working(&self, rel: &str, cx: &mut Context<Self>) {
        let path = format!("{}/{rel}", self.folder);
        let flags = LaunchFlags {
            model: self.saved(Flag::Model, &path, cx).map(str::to_string),
            effort: self.saved(Flag::Effort, &path, cx).map(str::to_string),
        };
        let prefs = &self.stores.prefs.read(cx).prefs;
        let mut input = prefs.doc_prompt_for(&path);
        if prefs.send_doc_prompt {
            // Enter, so the prefilled mention is submitted.
            input.push('\r');
        }
        sessions::begin_new_on(&self.project_id, Some(input), flags, cx);
        cx.emit(Navigate(Route::Sessions));
    }

    fn confirm_delete(&self, rel: String, cx: &mut Context<Self>) {
        let Some(root) = self.project_root(cx) else {
            return;
        };
        let path = root.join(&self.folder).join(&rel);
        let options = ConfirmOptions::new(
            t("docs.delete.title"),
            t_args("docs.delete.body", &[("dir", &self.folder), ("rel", &rel)]),
        )
        .labels(t("common.delete"), t("common.cancel"));
        let page = cx.entity();
        confirm_trash(cx, path, rel, options, "docs.delete.failed", move |cx| {
            page.update(cx, |this, cx| this.rescan(cx));
        });
    }
}

impl Render for DocsPage {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let default_label: SharedString = t("skills.model.default").into();
        let model_hint: SharedString = t("docs.model.hint").into();
        let effort_label: SharedString = t("skills.new.effort").into();
        let effort_hint: SharedString = t("docs.effort.hint").into();
        let (count, body): (Option<usize>, Vec<AnyElement>) = match &self.scan {
            Scan::NoFolder => (
                None,
                vec![
                    muted_note(t_args("docs.no_folder", &[("dir", &self.folder)]).into())
                        .into_any_element(),
                ],
            ),
            Scan::Docs(docs) if docs.is_empty() => (
                Some(0),
                vec![
                    muted_note(t_args("docs.no_files", &[("dir", &self.folder)]).into())
                        .into_any_element(),
                ],
            ),
            Scan::Docs(docs) => (
                Some(docs.len()),
                docs.iter()
                    .enumerate()
                    .map(|(i, doc)| {
                        let (work_rel, del_rel, view_rel) =
                            (doc.rel.clone(), doc.rel.clone(), doc.rel.clone());
                        let selectors = vec![
                            self.selector(Flag::Model, &doc.rel, &default_label, &model_hint, cx),
                            self.selector(Flag::Effort, &doc.rel, &effort_label, &effort_hint, cx),
                        ];
                        md_row(
                            i,
                            "doc",
                            doc,
                            selectors,
                            cx.listener(move |this, _, _, cx| {
                                cx.emit(Navigate(Route::DocPreview(
                                    this.project_id.clone(),
                                    format!("{}/{view_rel}", this.folder),
                                )))
                            }),
                            cx.listener(move |this, _, _, cx| this.start_working(&work_rel, cx)),
                            cx.listener(move |this, _, _, cx| {
                                this.confirm_delete(del_rel.clone(), cx)
                            }),
                        )
                    })
                    .collect(),
            ),
        };

        let menu = self.flag_menu_popup(cx);
        let page = self.scrollbar.overlay(
            div()
                .id("docs-scroll")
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
                                        .text_size(theme::TEXT_XL)
                                        .font_weight(gpui::FontWeight::SEMIBOLD)
                                        .child(t("docs.title")),
                                )
                                .child(
                                    div()
                                        .id("docs-refresh")
                                        .flex()
                                        .items_center()
                                        .justify_center()
                                        .size(px(26.0))
                                        .rounded(px(6.0))
                                        .cursor_pointer()
                                        .hover(|s| s.bg(theme::hover()))
                                        .on_click(cx.listener(|this, _, _, cx| this.rescan(cx)))
                                        .child(
                                            icon(Icon::Refresh, px(15.0)).text_color(theme::text()),
                                        ),
                                ),
                        )
                        .child(
                            div()
                                .flex()
                                .child(card(&t("docs.card.files"), count, None, body)),
                        ),
                ),
        );
        div()
            .relative()
            .flex()
            .flex_1()
            .min_w_0()
            .min_h_0()
            .child(page)
            .children(menu)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn heading_skips_code_fences() {
        let t = "intro\n```\n# not this\n```\n# Real title \n";
        assert_eq!(first_heading(t).as_deref(), Some("Real title"));
        assert_eq!(first_heading("no heading"), None);
        assert_eq!(first_heading("## sub only"), None);
    }
}
