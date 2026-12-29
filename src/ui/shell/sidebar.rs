//! Sidebar: projects with their sessions nested underneath, each with a status dot.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use gpui::{
    Animation, AnimationExt, AnyElement, Context, EventEmitter, InteractiveElement, IntoElement,
    ParentElement, Render, Rgba, SharedString, StatefulInteractiveElement, Styled, Window,
    deferred, div, prelude::*, px,
};

use crate::backend::git;
use crate::backend::spm::store;
use crate::i18n::{t, t_args, t_n};
use crate::model::{Project, SessionStatus};
use crate::platform::shells::{self, Shell};
use crate::route::{Navigate, Route};
use crate::runtime;
use crate::state::Stores;
use crate::state::sessions::{self, SessionKind, ShellDir};
use crate::ui::command_editor;
use crate::ui::components::checkbox::checkbox;
use crate::ui::components::context_menu::{MenuItem, context_menu};
use crate::ui::components::dropdown::icon_dropdown;
use crate::ui::components::fold::{Fold, ease_out_cubic, fold_chevron, rerender_after};
use crate::ui::components::scrollbar::Scrollbar;
use crate::ui::components::text_input::{TextInput, TextInputEvent};
use crate::ui::components::tooltip::tooltip;
use crate::ui::confirm::{self, ConfirmOptions};
use crate::ui::icons::{Icon, icon};
use crate::ui::project_rename;
use crate::ui::shell::inbox::Inbox;
use crate::ui::theme;

const REPO_URL: &str = "https://github.com/EvilPrime98/agentory";
/// A click on the menu button right after the menu closed itself (mouse-down-out) is the same
/// click: it must not reopen it.
const REOPEN_GUARD_MS: u128 = 200;
/// Height of every session and terminal row.
const ROW_H: f32 = 28.0;
/// Height of the AGENTS / TERMINALS label above their rows.
const SECTION_HEADER_H: f32 = 24.0;

fn active_row<E: Styled>(row: E) -> E {
    row.bg(theme::accent_wash())
        .border_1()
        .border_color(theme::accent_soft())
}

fn row_highlight<E: Styled + InteractiveElement>(active: bool) -> impl FnOnce(E) -> E {
    move |row| {
        if active {
            active_row(row)
        } else {
            row.hover(|s| s.bg(theme::hover()))
        }
    }
}

fn avatar(project_id: &str, name: &str) -> gpui::Div {
    let color = theme::avatar(project_id);
    let mut tint = color;
    tint.alpha = 0.2;
    div()
        .flex_none()
        .size(px(20.0))
        .flex()
        .items_center()
        .justify_center()
        .rounded(px(6.0))
        .bg(tint)
        .text_size(px(11.0))
        .font_weight(gpui::FontWeight::BOLD)
        .text_color(color)
        .child(
            name.chars()
                .next()
                .map(|c| c.to_uppercase().to_string())
                .unwrap_or_default(),
        )
}

/// The small caps label above a group of rows in a project's list.
fn section_header(label: String) -> gpui::Div {
    div()
        .h(px(SECTION_HEADER_H))
        .flex()
        .items_end()
        .ml(px(26.0))
        .px(px(6.0))
        .pb(px(2.0))
        .text_size(px(10.5))
        .font_weight(gpui::FontWeight::SEMIBOLD)
        .text_color(theme::text_muted())
        .child(label)
}

struct DraggedProject {
    id: String,
    name: String,
}

struct DragGhost(String);

impl Render for DragGhost {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
            .flex()
            .items_center()
            .gap(px(8.0))
            .h(px(32.0))
            .px(px(10.0))
            .rounded(px(6.0))
            .border_1()
            .border_color(theme::border_subtle())
            .bg(theme::bg_modal())
            .shadow(theme::shadow_float())
            .opacity(0.9)
            .child(icon(Icon::Folder, px(16.0)).text_color(theme::text_muted()))
            .child(
                div()
                    .text_size(px(13.0))
                    .text_color(theme::text())
                    .child(self.0.clone()),
            )
    }
}

const PAGES_MENU_W: f32 = 200.0;

const PAGES: [(&str, &str); 11] = [
    ("skills", "sidebar.skills"),
    ("claude-settings", "sidebar.claude_settings"),
    ("docs", "sidebar.docs"),
    ("git", "sidebar.git"),
    ("github", "sidebar.github"),
    ("accounts", "sidebar.accounts"),
    ("history", "sidebar.history"),
    ("workflows", "sidebar.workflows"),
    ("graphify", "sidebar.graphify"),
    ("office", "sidebar.office"),
    ("commands", "sidebar.commands_extra"),
];

fn page_applies(page: &str, is_global: bool) -> bool {
    match page {
        "skills" => true,
        "claude-settings" => is_global,
        _ => !is_global,
    }
}

/// Lets the orchestrator's commands reach the fold state, which lives in this view.
pub struct SidebarHandle(pub gpui::Entity<Sidebar>);

impl gpui::Global for SidebarHandle {}

fn name_matches(project: &Project, query: &str) -> bool {
    query.is_empty()
        || if project.is_global() {
            t("sidebar.global").to_lowercase().contains(query)
        } else {
            [project.display_name(), &project.name]
                .iter()
                .any(|n| n.to_lowercase().contains(query))
        }
}

pub struct Sidebar {
    stores: Stores,
    scroll_after_fold: Option<String>,
    drop_hint: Option<(String, bool)>,
    folds: HashMap<String, Fold>,
    picker_open: bool,
    shell_menu: Option<ShellMenu>,
    project_menu: Option<ProjectMenu>,
    isolated: std::cell::RefCell<HashMap<String, bool>>,
    menu_focus: gpui::FocusHandle,
    commands_folds: HashMap<String, Fold>,
    /// Animation only: whether the extras are folded is saved on the project.
    extras_folds: HashMap<String, Fold>,
    shell_menu_closed_at: Option<Instant>,
    default_shell_menu: Option<ShellMenu>,
    default_shell_menu_closed: Option<(String, Instant)>,
    pages_menu: bool,
    pages_menu_closed_at: Option<Instant>,
    compact: bool,
    /// The current route: only the Sessions page highlights a session, only Skills its row.
    route: Route,
    search: gpui::Entity<TextInput>,
    scrollbar: Scrollbar,
    inbox: gpui::Entity<Inbox>,
}

struct ProjectMenu {
    project_id: String,
    position: gpui::Point<gpui::Pixels>,
    isolated: bool,
}

fn settings_file(project: &Path) -> PathBuf {
    project.join(".claude").join("settings.json")
}

struct ShellMenu {
    project_id: String,
    shells: Vec<Shell>,
}

impl EventEmitter<Navigate> for Sidebar {}

pub fn status_color(status: SessionStatus) -> Rgba {
    match status {
        SessionStatus::Starting => theme::text_muted(),
        SessionStatus::Working => theme::accent(),
        SessionStatus::NeedsInput => theme::warning(),
        SessionStatus::Idle => theme::success(),
        SessionStatus::Exited => theme::status_exited(),
    }
}

pub fn status_dot(status: SessionStatus) -> impl IntoElement {
    div()
        .flex_none()
        .size(px(8.0))
        .rounded_full()
        .bg(status_color(status))
}

impl Sidebar {
    pub fn new(stores: Stores, cx: &mut Context<Self>) -> Self {
        cx.observe(&stores.projects, |_, _, cx| cx.notify())
            .detach();
        cx.observe(&stores.sessions, |_, _, cx| cx.notify())
            .detach();
        cx.observe(&stores.selfbuild, |_, _, cx| cx.notify())
            .detach();
        cx.observe(&stores.git, |_, _, cx| cx.notify()).detach();
        cx.observe(&stores.prefs, |_, _, cx| cx.notify()).detach();
        Self::poll_git_count(&stores, cx);
        let search = cx.new(|cx| TextInput::new(t("sidebar.search_placeholder"), cx));
        cx.subscribe(&search, |this, _, ev: &TextInputEvent, cx| {
            match ev {
                TextInputEvent::Cancel => {
                    this.search.update(cx, |input, cx| input.set_value("", cx))
                }
                TextInputEvent::Changed | TextInputEvent::Submit => {}
            }
            cx.notify();
        })
        .detach();
        let inbox = cx.new(|cx| Inbox::new(stores.clone(), cx));
        cx.subscribe(&inbox, |_, _, ev: &Navigate, cx| {
            cx.emit(Navigate(ev.0.clone()))
        })
        .detach();
        Self {
            inbox,
            search,
            scrollbar: Scrollbar::new(),
            stores,
            scroll_after_fold: None,
            drop_hint: None,
            folds: HashMap::new(),
            picker_open: false,
            shell_menu: None,
            project_menu: None,
            isolated: Default::default(),
            menu_focus: cx.focus_handle(),
            commands_folds: HashMap::new(),
            extras_folds: HashMap::new(),
            shell_menu_closed_at: None,
            default_shell_menu: None,
            default_shell_menu_closed: None,
            pages_menu: false,
            pages_menu_closed_at: None,
            compact: false,
            route: Route::home(),
        }
    }

    /// Keep the badge of the selected project fresh while the Git page is closed.
    fn poll_git_count(stores: &Stores, cx: &mut Context<Self>) {
        let stores = stores.clone();
        cx.spawn(async move |this, cx| {
            loop {
                let target = this.update(cx, |_, cx| {
                    let p = stores.projects.read(cx);
                    p.selected_project().map(|p| (p.id.clone(), p.path.clone()))
                });
                let Ok(target) = target else { break };
                if let Some((id, path)) = target {
                    let count = crate::runtime::run(async move {
                        let (root, scope) = git::repo_root(&path).await.ok().flatten()?;
                        git::status(&root, &scope).await.ok().map(|s| s.total())
                    })
                    .await;
                    let git_store = stores.git.clone();
                    let updated = this.update(cx, |_, cx| {
                        git_store.update(cx, |g, cx| g.set_count(&id, count.unwrap_or(0), cx))
                    });
                    if updated.is_err() {
                        break;
                    }
                }
                cx.background_executor().timer(Duration::from_secs(5)).await;
            }
        })
        .detach();
    }

    pub fn set_route(&mut self, route: Route, cx: &mut Context<Self>) {
        if self.route != route {
            self.route = route;
            cx.notify();
        }
    }

    fn toggle_fold(&mut self, project_id: &str, cx: &mut Context<Self>) {
        let fold = Fold::toggle(self.folds.get(project_id).copied(), false);
        self.folds.insert(project_id.to_string(), fold);
        rerender_after(fold, cx);
    }

    pub fn is_expanded(&self, project_id: &str) -> bool {
        self.folds.get(project_id).is_some_and(|f| f.open())
    }

    pub fn set_expanded(
        &mut self,
        project: &Project,
        expand: bool,
        cx: &mut Context<Self>,
    ) -> Vec<&'static str> {
        if self.is_expanded(&project.id) != expand {
            self.toggle_fold(&project.id, cx);
        }
        let mut revealed = Vec::new();
        if !expand {
            return revealed;
        }
        if self.stores.prefs.read(cx).prefs.sidebar_collapsed {
            self.stores
                .prefs
                .update(cx, |p, cx| p.update(cx, |p| p.sidebar_collapsed = false));
            revealed.push("showed the sidebar");
        }
        if self.compact {
            self.compact = false;
            revealed.push("left compact mode");
        }
        let projects = self.stores.projects.read(cx);
        if !project.is_global() && projects.focused().is_some_and(|f| f != project.id) {
            self.stores
                .projects
                .update(cx, |p, cx| p.set_focus(None, cx));
            revealed.push("dropped the focus on another project");
        }
        let query = self.search.read(cx).value().trim().to_lowercase();
        let child_match = self
            .stores
            .sessions
            .read(cx)
            .for_project(&project.id)
            .any(|s| s.name.to_lowercase().contains(&query));
        if !name_matches(project, &query) && !child_match {
            self.search.update(cx, |input, cx| input.set_value("", cx));
            revealed.push("cleared the sidebar search");
        }
        self.scroll_after_fold = Some(project.id.clone());
        cx.notify();
        revealed
    }

    fn toggle_commands(&mut self, project_id: &str, cx: &mut Context<Self>) {
        let fold = Fold::toggle(self.commands_folds.get(project_id).copied(), false);
        self.commands_folds.insert(project_id.to_string(), fold);
        if !fold.open() {
            self.close_default_shell_menu(project_id, cx);
        }
        rerender_after(fold, cx);
    }

    fn commands_open(&self, project_id: &str) -> bool {
        self.commands_folds
            .get(project_id)
            .is_some_and(|f| f.open())
    }

    fn toggle_extras(&mut self, project_id: &str, cx: &mut Context<Self>) {
        let Some(project) = self.stores.projects.read(cx).get(project_id) else {
            return;
        };
        let collapsed = project.extras_collapsed;
        // `projects.json` also changes from outside, which leaves the last fold out of date.
        let prev = self
            .extras_folds
            .get(project_id)
            .copied()
            .filter(|f| f.open() != collapsed);
        let fold = Fold::toggle(prev, !collapsed);
        self.extras_folds.insert(project_id.to_string(), fold);
        self.stores.projects.update(cx, |p, cx| {
            p.set_extras_collapsed(project_id, !fold.open(), cx)
        });
        if !fold.open() {
            self.close_default_shell_menu(project_id, cx);
        }
        rerender_after(fold, cx);
    }

    fn toggle_shell_menu(&mut self, project_id: &str, cx: &mut Context<Self>) {
        if self.shell_menu.is_some() {
            return self.close_shell_menu(cx);
        }
        if self
            .shell_menu_closed_at
            .is_none_or(|t| t.elapsed().as_millis() > REOPEN_GUARD_MS)
        {
            self.shell_menu = Some(ShellMenu {
                project_id: project_id.to_string(),
                shells: shells::detect(),
            });
            cx.notify();
        }
    }

    fn set_default_shell_menu(&mut self, project_id: &str, open: bool, cx: &mut Context<Self>) {
        if !open {
            return self.close_default_shell_menu(project_id, cx);
        }
        let same_click = self
            .default_shell_menu_closed
            .as_ref()
            .is_some_and(|(id, t)| id == project_id && t.elapsed().as_millis() <= REOPEN_GUARD_MS);
        if !same_click {
            self.default_shell_menu = Some(ShellMenu {
                project_id: project_id.to_string(),
                shells: shells::detect(),
            });
            cx.notify();
        }
    }

    fn close_default_shell_menu(&mut self, project_id: &str, cx: &mut Context<Self>) {
        if self
            .default_shell_menu
            .take_if(|m| m.project_id == project_id)
            .is_some()
        {
            self.default_shell_menu_closed = Some((project_id.to_string(), Instant::now()));
            cx.notify();
        }
    }

    fn default_shell_picker(&self, project: &Project, cx: &mut Context<Self>) -> gpui::Div {
        let menu = self
            .default_shell_menu
            .as_ref()
            .filter(|m| m.project_id == project.id);
        let shells = menu.map_or(&[][..], |m| m.shells.as_slice());
        let mut labels: Vec<SharedString> = vec![t("commands.shell_default").into()];
        labels.extend(shells.iter().map(|s| SharedString::from(s.label)));
        let selected = project
            .default_shell
            .as_deref()
            .and_then(|id| shells.iter().position(|s| s.id == id))
            .map_or(0, |i| i + 1);
        let ids: Vec<&'static str> = shells.iter().map(|s| s.id).collect();
        let (toggle_id, select_id) = (project.id.clone(), project.id.clone());
        let this = cx.entity();
        let this_select = this.clone();
        icon_dropdown(
            format!("commands-shell-{}", project.id),
            Icon::Terminal,
            t("commands.default_shell"),
            labels,
            selected,
            menu.is_some(),
            move |open, _, cx| {
                this.update(cx, |this, cx| {
                    this.set_default_shell_menu(&toggle_id, open, cx)
                });
            },
            move |i, _, cx| {
                let shell = i.checked_sub(1).map(|n| ids[n].to_string());
                this_select.update(cx, |this, cx| {
                    this.close_default_shell_menu(&select_id, cx);
                    this.stores
                        .projects
                        .update(cx, |p, cx| p.set_default_shell(&select_id, shell, cx));
                });
            },
        )
    }

    /// Select the project and show the sessions page, where a new terminal appears.
    fn show_project(&mut self, project_id: &str, cx: &mut Context<Self>) {
        self.stores
            .projects
            .update(cx, |p, cx| p.select(project_id, cx));
        cx.emit(Navigate(Route::Sessions));
    }

    fn open_project_menu(
        &mut self,
        project: &Project,
        position: gpui::Point<gpui::Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let isolated = self.is_isolated(project);
        self.project_menu = Some(ProjectMenu {
            project_id: project.id.clone(),
            position,
            isolated,
        });
        window.focus(&self.menu_focus, cx);
        cx.notify();
    }

    fn is_isolated(&self, project: &Project) -> bool {
        *self
            .isolated
            .borrow_mut()
            .entry(project.id.clone())
            .or_insert_with(|| store::read_isolation(&settings_file(&project.path), &project.path))
    }

    fn toggle_focus(&mut self, project_id: &str, cx: &mut Context<Self>) {
        self.stores.projects.update(cx, |p, cx| {
            let next = (p.focused() != Some(project_id)).then_some(project_id);
            p.set_focus(next, cx);
        });
    }

    fn close_project_menu(&mut self, cx: &mut Context<Self>) {
        if self.project_menu.take().is_some() {
            cx.notify();
        }
    }

    fn toggle_isolate(&mut self, project_id: &str, cx: &mut Context<Self>) {
        let Some(path) = self
            .stores
            .projects
            .read(cx)
            .get(project_id)
            .map(|p| p.path.clone())
        else {
            return;
        };
        let file = settings_file(&path);
        let on = !store::read_isolation(&file, &path);
        let result = if on {
            store::apply_isolation(&file, &path)
        } else {
            store::remove_isolation(&file, &path)
        };
        match result {
            Ok(()) => {
                self.isolated
                    .borrow_mut()
                    .insert(project_id.to_string(), on);
                cx.notify();
            }
            Err(e) => eprintln!("isolate: {e}"),
        }
    }

    fn project_menu_popup(&self, menu: &ProjectMenu, cx: &mut Context<Self>) -> AnyElement {
        let id = menu.project_id.clone();
        let title: gpui::SharedString = self
            .stores
            .projects
            .read(cx)
            .get(&id)
            .map(|p| p.display_name().to_string())
            .unwrap_or_default()
            .into();
        let rename_id = id.clone();
        let projects = self.stores.projects.clone();
        let this = cx.entity();
        let close = this.clone();
        let focus_this = this.clone();
        let focus_id = id.clone();
        let bare_this = this.clone();
        let bare_id = id.clone();
        context_menu(
            menu.position,
            title,
            &self.menu_focus,
            vec![
                MenuItem {
                    id: "project-menu-bare".into(),
                    disabled: false,
                    icon: Some(Icon::Plus),
                    label: t("sidebar.new_bare_session").into(),
                    on_click: std::rc::Rc::new(move |_, cx| {
                        sessions::begin_bare(&bare_id, cx);
                        bare_this.update(cx, |this, cx| this.show_project(&bare_id, cx));
                    }),
                },
                MenuItem {
                    id: "project-menu-focus".into(),
                    disabled: false,
                    icon: Some(Icon::Eye),
                    label: t(
                        if self.stores.projects.read(cx).focused() == Some(id.as_str()) {
                            "sidebar.unfocus"
                        } else {
                            "sidebar.focus"
                        },
                    )
                    .into(),
                    on_click: std::rc::Rc::new(move |_, cx| {
                        focus_this.update(cx, |this, cx| this.toggle_focus(&focus_id, cx));
                    }),
                },
                MenuItem {
                    id: "project-menu-isolate".into(),
                    disabled: false,
                    icon: Some(if menu.isolated {
                        Icon::LockOpen
                    } else {
                        Icon::Lock
                    }),
                    label: t(if menu.isolated {
                        "sidebar.unisolate"
                    } else {
                        "sidebar.isolate"
                    })
                    .into(),
                    on_click: std::rc::Rc::new(move |_, cx| {
                        this.update(cx, |this, cx| this.toggle_isolate(&id, cx));
                    }),
                },
                MenuItem {
                    id: "project-menu-rename".into(),
                    disabled: false,
                    icon: Some(Icon::Pencil),
                    label: t("sidebar.rename").into(),
                    on_click: std::rc::Rc::new(move |_, cx| {
                        let project = projects.read(cx).get(&rename_id).cloned();
                        if let Some(project) = project {
                            project_rename::open(&project, cx);
                        }
                    }),
                },
            ],
            move |_, cx| close.update(cx, |this, cx| this.close_project_menu(cx)),
        )
    }

    fn close_shell_menu(&mut self, cx: &mut Context<Self>) {
        if self.shell_menu.take().is_some() {
            self.shell_menu_closed_at = Some(Instant::now());
            cx.notify();
        }
    }

    fn close_pages_menu(&mut self, cx: &mut Context<Self>) {
        if self.pages_menu {
            self.pages_menu = false;
            self.pages_menu_closed_at = Some(Instant::now());
            cx.notify();
        }
    }

    fn toggle_pages_menu(&mut self, cx: &mut Context<Self>) {
        if self.pages_menu {
            return self.close_pages_menu(cx);
        }
        if self
            .pages_menu_closed_at
            .is_none_or(|t| t.elapsed().as_millis() > REOPEN_GUARD_MS)
        {
            self.pages_menu = true;
            cx.notify();
        }
    }

    fn pages_popup(&self, hidden: &[String], cx: &mut Context<Self>) -> AnyElement {
        let mut popup = div()
            .id("pages-menu")
            .occlude()
            .absolute()
            .top(px(38.0))
            .left((theme::sidebar_width() - px(PAGES_MENU_W)) / 2.0)
            .w(px(PAGES_MENU_W))
            .p(px(8.0))
            .flex()
            .flex_col()
            .gap(px(8.0))
            .rounded(px(8.0))
            .border_1()
            .border_color(theme::border_subtle())
            .bg(theme::bg_modal())
            .shadow(theme::shadow_float())
            .text_color(theme::text())
            .on_mouse_down_out(cx.listener(|this, _, _, cx| this.close_pages_menu(cx)))
            .child(
                div()
                    .text_size(px(11.0))
                    .text_color(theme::text_muted())
                    .child(t("sidebar.pages.title")),
            );
        for (id, label) in PAGES {
            let prefs = self.stores.prefs.clone();
            popup = popup.child(checkbox(
                format!("page-toggle-{id}"),
                t(label),
                !hidden.iter().any(|h| h == id),
                move |visible, _, cx| {
                    prefs.update(cx, |p, cx| {
                        p.update(cx, |p| {
                            p.hidden_sidebar_pages.retain(|h| h != id);
                            if !visible {
                                p.hidden_sidebar_pages.push(id.to_string());
                            }
                        })
                    })
                },
            ));
        }
        deferred(popup).with_priority(1).into_any_element()
    }

    /// Shells to open in the project folder, then the agent worktrees to open the default one in.
    fn shell_menu_popup(&self, menu: &ShellMenu, cx: &mut Context<Self>) -> AnyElement {
        let remembered = self.stores.prefs.read(cx).prefs.last_shell.clone();
        let default_id = shells::pick(&menu.shells, &remembered).map(|s| s.id);
        let worktrees: Vec<(String, PathBuf)> = self
            .stores
            .sessions
            .read(cx)
            .agents(&menu.project_id)
            .filter_map(|s| {
                s.worktree
                    .as_ref()
                    .map(|w| (s.name.clone(), w.path.clone()))
            })
            .collect();
        let pid = menu.project_id.clone();

        let item = |id: gpui::SharedString| {
            div()
                .id(id)
                .flex()
                .items_center()
                .gap(px(8.0))
                .h(px(28.0))
                .px(px(8.0))
                .rounded(px(5.0))
                .text_size(px(12.5))
                .cursor_pointer()
                .hover(|s| s.bg(theme::hover()))
        };

        let mut popup = div()
            .id("shell-menu")
            .occlude()
            .absolute()
            .top(px(26.0))
            .right_0()
            .w(px(220.0))
            .p(px(4.0))
            .flex()
            .flex_col()
            .rounded(px(8.0))
            .border_1()
            .border_color(theme::border_subtle())
            .bg(theme::bg_modal())
            .shadow(theme::shadow_float())
            .text_color(theme::text())
            .on_mouse_down_out(cx.listener(|this, _, _, cx| this.close_shell_menu(cx)));

        if menu.shells.is_empty() {
            popup = popup.child(
                div()
                    .px(px(8.0))
                    .py(px(6.0))
                    .text_size(px(12.5))
                    .text_color(theme::text_muted())
                    .child(t("sidebar.no_shell")),
            );
        }
        for shell in &menu.shells {
            let (project_id, shell_id) = (pid.clone(), shell.id);
            popup = popup.child(
                item(format!("shell-{pid}-{}", shell.id).into())
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.close_shell_menu(cx);
                        this.show_project(&project_id, cx);
                        sessions::begin_shell(&project_id, Some(shell_id), ShellDir::Project, cx);
                    }))
                    .child(icon(Icon::Terminal, px(14.0)).text_color(theme::text_muted()))
                    .child(div().flex_1().truncate().child(shell.label))
                    .when(default_id == Some(shell.id), |s| {
                        s.child(
                            div()
                                .text_size(px(11.0))
                                .text_color(theme::text_muted())
                                .child(t("sidebar.default_shell")),
                        )
                    }),
            );
        }
        if !worktrees.is_empty() && !menu.shells.is_empty() {
            popup = popup.child(
                div()
                    .px(px(8.0))
                    .pt(px(6.0))
                    .pb(px(2.0))
                    .text_size(px(11.0))
                    .font_weight(gpui::FontWeight::SEMIBOLD)
                    .text_color(theme::text_muted())
                    .child(t("sidebar.open_in_worktree")),
            );
            for (ix, (name, path)) in worktrees.into_iter().enumerate() {
                let project_id = pid.clone();
                popup = popup.child(
                    item(format!("shell-wt-{pid}-{ix}").into())
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.close_shell_menu(cx);
                            this.show_project(&project_id, cx);
                            sessions::begin_shell(
                                &project_id,
                                None,
                                ShellDir::Worktree(path.clone()),
                                cx,
                            );
                        }))
                        .child(icon(Icon::Branch, px(14.0)).text_color(theme::text_muted()))
                        .child(div().flex_1().truncate().child(name)),
                );
            }
        }
        deferred(popup).with_priority(1).into_any_element()
    }

    fn add_project(&mut self, cx: &mut Context<Self>) {
        if self.picker_open {
            return;
        }
        self.picker_open = true;
        cx.spawn(async move |this, cx| {
            let picked = runtime::run(async {
                rfd::AsyncFileDialog::new()
                    .set_title(t("sidebar.add_project"))
                    .pick_folder()
                    .await
                    .map(|h| h.path().to_path_buf())
            })
            .await;
            this.update(cx, |this, cx| {
                this.picker_open = false;
                if let Some(path) = picked {
                    this.stores.projects.update(cx, |p, cx| {
                        p.set_focus(None, cx);
                        p.add(path, cx);
                    });
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    fn remove_project(&mut self, id: String, cx: &mut Context<Self>) {
        let stores = self.stores.clone();
        let running = stores
            .sessions
            .read(cx)
            .for_project(&id)
            .filter(|s| s.status != SessionStatus::Exited)
            .count();
        let remove = move |cx: &mut gpui::App| {
            stores.sessions.update(cx, |s, cx| s.close_project(&id, cx));
            stores.projects.update(cx, |p, cx| p.remove(&id, cx));
        };
        if running == 0 {
            // Entity updates need an `App`; `Context` derefs to it.
            remove(cx);
            return;
        }
        let options = ConfirmOptions::new(
            t("sidebar.remove_project.title"),
            t_n("sidebar.remove_project.body", running),
        )
        .labels(t("common.remove"), t("common.cancel"));
        confirm::ask(cx, options, move |answer, _, cx| {
            if answer == Some(true) {
                remove(cx);
            }
        });
    }

    fn commands_section(&self, project: &Project, cx: &mut Context<Self>) -> (AnyElement, f32) {
        let pid = project.id.clone();
        let fold = self.commands_folds.get(&pid).copied();
        let animating = fold.filter(|f| f.running());
        let open = fold.is_some_and(|f| f.open());
        let show_body = animating.is_some() || open;
        let detected = self
            .stores
            .projects
            .read(cx)
            .detected
            .get(&pid)
            .cloned()
            .unwrap_or_default();
        let custom = project.commands.clone();
        let body_h = ROW_H * (detected.len() + custom.len()) as f32;
        let height = ROW_H + if show_body { body_h } else { 0.0 };

        let row = |id: String| {
            div()
                .id(gpui::SharedString::from(id))
                .flex()
                .items_center()
                .gap(px(8.0))
                .h(px(ROW_H))
                .ml(px(38.0))
                .px(px(6.0))
                .rounded(px(6.0))
                .cursor_pointer()
                .hover(|s| s.bg(theme::hover()))
        };
        let tool = |id: String, glyph: Icon| {
            div()
                .id(gpui::SharedString::from(id))
                .flex_none()
                .size(px(20.0))
                .flex()
                .items_center()
                .justify_center()
                .rounded(px(4.0))
                .cursor_pointer()
                .hover(|s| s.bg(theme::hover()))
                .child(icon(glyph, px(12.0)).text_color(theme::text_muted()))
        };
        let label = |text: String| {
            div()
                .flex_1()
                .min_w_0()
                .truncate()
                .text_size(px(12.5))
                .text_color(theme::text())
                .child(text)
        };

        let toggle_id = pid.clone();
        let add_id = pid.clone();
        let restore = (open && !project.hidden_detected.is_empty()).then(|| {
            let restore_pid = pid.clone();
            tool(format!("commands-restore-{pid}"), Icon::Undo)
                .tooltip(tooltip(t("commands.restore_tooltip")))
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.stores
                        .projects
                        .update(cx, |p, cx| p.restore_detected(&restore_pid, cx));
                }))
        });
        let shell_picker = open.then(|| self.default_shell_picker(project, cx));
        let chevron = fold_chevron(11.0, format!("commands-chevron-{pid}"), fold, open);
        let header = div()
            .id(gpui::SharedString::from(format!("commands-header-{pid}")))
            .flex()
            .items_center()
            .h(px(ROW_H))
            .ml(px(26.0))
            .px(px(6.0))
            .rounded(px(6.0))
            .hover(|s| s.bg(theme::hover()))
            .child(
                div()
                    .id(gpui::SharedString::from(format!("commands-toggle-{pid}")))
                    .flex()
                    .flex_1()
                    .items_center()
                    .gap(px(6.0))
                    .h_full()
                    .cursor_pointer()
                    .text_size(px(10.5))
                    .font_weight(gpui::FontWeight::SEMIBOLD)
                    .text_color(theme::text_muted())
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.toggle_commands(&toggle_id, cx);
                    }))
                    .child(chevron)
                    .child(t("sidebar.commands")),
            )
            .children(restore)
            .children(shell_picker)
            .child(
                tool(format!("commands-add-{pid}"), Icon::Plus)
                    .tooltip(tooltip(t("commands.add")))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        if !this.commands_open(&add_id) {
                            this.toggle_commands(&add_id, cx);
                        }
                        command_editor::open(&add_id, None, cx);
                    })),
            );

        let mut body = div().flex().flex_col();
        if show_body {
            for (ix, d) in detected.into_iter().enumerate() {
                let (run_pid, del_pid, line) = (pid.clone(), pid.clone(), d.command);
                let del_label = d.label.clone();
                body = body.child(
                    row(format!("command-detected-{pid}-{ix}"))
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.show_project(&run_pid, cx);
                            sessions::begin_command(&run_pid, &line, None, cx);
                        }))
                        .child(icon(Icon::Play, px(12.0)).text_color(theme::text_muted()))
                        .child(label(d.label))
                        .child(
                            tool(format!("command-detected-delete-{pid}-{ix}"), Icon::Trash)
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    cx.stop_propagation();
                                    this.stores.projects.update(cx, |p, cx| {
                                        p.hide_detected(&del_pid, &del_label, cx)
                                    });
                                })),
                        ),
                );
            }
            for c in custom {
                let (run_pid, edit_pid, del_pid) = (pid.clone(), pid.clone(), pid.clone());
                let (line, shell) = (c.command.clone(), c.shell.clone());
                let (del_id, cid) = (c.id.clone(), c.id.clone());
                let edited = c.clone();
                body = body.child(
                    row(format!("command-custom-{pid}-{cid}"))
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.show_project(&run_pid, cx);
                            sessions::begin_command(&run_pid, &line, shell.as_deref(), cx);
                        }))
                        .child(icon(Icon::Play, px(12.0)).text_color(theme::accent()))
                        .child(label(c.name))
                        .child(tool(format!("command-edit-{cid}"), Icon::Pencil).on_click(
                            cx.listener(move |_, _, _, cx| {
                                cx.stop_propagation();
                                command_editor::open(&edit_pid, Some(&edited), cx);
                            }),
                        ))
                        .child(tool(format!("command-delete-{cid}"), Icon::Trash).on_click(
                            cx.listener(move |this, _, _, cx| {
                                cx.stop_propagation();
                                this.stores
                                    .projects
                                    .update(cx, |p, cx| p.delete_command(&del_pid, &del_id, cx));
                            }),
                        )),
                );
            }
        }
        let body = match animating {
            Some(f) => div()
                .overflow_hidden()
                .child(body)
                .with_animation(
                    (
                        gpui::SharedString::from(format!("commands-fold-{pid}")),
                        f.id,
                    ),
                    Animation::new(f.duration).with_easing(ease_out_cubic),
                    move |el, t| el.h(px(body_h * (f.from + (f.to - f.from) * t))),
                )
                .into_any_element(),
            None => body.into_any_element(),
        };
        let section = div().flex().flex_col().child(header).child(body);
        (section.into_any_element(), height)
    }

    /// `query` is the lowercase search text, empty when not searching. `None` when the project
    /// and everything under it fail the filter.
    fn project_block(
        &self,
        project: &Project,
        query: &str,
        cx: &mut Context<Self>,
    ) -> Option<gpui::AnyElement> {
        let projects = self.stores.projects.read(cx);
        let selected = projects.selected.as_deref() == Some(project.id.as_str());
        let fold = self.folds.get(&project.id).copied();
        let name_matches = name_matches(project, query);
        let keep = |name: &str| name_matches || name.to_lowercase().contains(query);
        let sessions: Vec<_> = self
            .stores
            .sessions
            .read(cx)
            .agents(&project.id)
            .filter(|s| keep(&s.name))
            .map(|s| (s.id.clone(), s.name.clone(), s.status, s.worktree.is_some()))
            .collect();
        let terminals: Vec<_> = self
            .stores
            .sessions
            .read(cx)
            .for_project(&project.id)
            .filter(|s| s.kind == SessionKind::Shell && keep(&s.name))
            .map(|s| (s.id.clone(), s.name.clone()))
            .collect();
        let child_match = !query.is_empty() && (!sessions.is_empty() || !terminals.is_empty());
        if !name_matches && !child_match {
            return None;
        }
        // Compact mode hides the header, so an idle project would be an empty box that still takes a list gap.
        if self.compact && sessions.is_empty() && terminals.is_empty() {
            return None;
        }
        let menu_open = self
            .shell_menu
            .as_ref()
            .is_some_and(|m| m.project_id == project.id);
        let active = self.stores.sessions.read(cx).active.clone();

        let (toggle_id, select_id, new_id, menu_id, remove_id) = (
            project.id.clone(),
            project.id.clone(),
            project.id.clone(),
            project.id.clone(),
            project.id.clone(),
        );

        let skills_active = self.route == Route::Skills(project.id.clone());
        let docs_active =
            matches!(&self.route, Route::Docs(id) | Route::DocPreview(id, _) if *id == project.id);
        let git_active = self.route == Route::Git(project.id.clone());
        let git_count = self.stores.git.read(cx).count(&project.id);
        let github_active = self.route == Route::Github(project.id.clone());
        let github_id = project.id.clone();
        let accounts_active = self.route == Route::Accounts(project.id.clone());
        let accounts_id = project.id.clone();
        let history_active = self.route == Route::SessionHistory(project.id.clone());
        let on_sessions = self.route == Route::Sessions;
        let skills_id = project.id.clone();
        let docs_id = project.id.clone();
        let git_id = project.id.clone();
        let history_id = project.id.clone();
        let workflows_active = self.route == Route::Workflows(project.id.clone());
        let workflows_id = project.id.clone();
        let graphify_active = self.route == Route::Graphify(project.id.clone());
        let graphify_id = project.id.clone();
        let office_active = self.route == Route::Office(project.id.clone());
        let office_id = project.id.clone();
        let claude_settings_active = self.route == Route::ClaudeSettings;

        let is_global = project.is_global();
        let display_name = if is_global {
            t("sidebar.global").to_string()
        } else {
            project.display_name().to_string()
        };
        let compact = self.compact;
        let hidden = self
            .stores
            .prefs
            .read(cx)
            .prefs
            .hidden_sidebar_pages
            .clone();
        let shown =
            |id: &str| !compact && page_applies(id, is_global) && !hidden.iter().any(|h| h == id);
        let page_rows = PAGES
            .iter()
            .filter(|(id, _)| *id != "commands" && shown(id))
            .count() as f32;
        let has_extras = page_rows > 0.0 || shown("commands");
        let extras_open = !project.extras_collapsed;
        let extras_fold = self.extras_folds.get(&project.id).copied();
        let extras_anim = extras_fold.filter(|f| f.running());
        let extras_body = has_extras && (extras_open || extras_anim.is_some());
        let commands =
            (extras_body && shown("commands")).then(|| self.commands_section(project, cx));
        let commands_h = commands.as_ref().map_or(0.0, |(_, h)| *h);
        let extras_body_h = ROW_H * page_rows + commands_h;

        let full_h = if has_extras { ROW_H } else { 0.0 }
            + if extras_body { extras_body_h } else { 0.0 }
            + if sessions.is_empty() {
                0.0
            } else {
                SECTION_HEADER_H + ROW_H * sessions.len() as f32
            }
            + if terminals.is_empty() {
                0.0
            } else {
                SECTION_HEADER_H + ROW_H * terminals.len() as f32
            };
        let animating = fold.filter(|f| f.running());
        let chevron = fold_chevron(
            14.0,
            format!("fold-chevron-{}", project.id),
            fold,
            fold.is_some_and(|f| f.open()),
        );
        let show_list =
            self.compact || child_match || animating.is_some() || fold.is_some_and(|f| f.open());
        let agent_count = sessions.len();
        let animating = animating.filter(|_| !self.compact && !child_match);

        let (drag_id, drag_name) = (project.id.clone(), display_name.clone());
        let (move_id, drop_id) = (project.id.clone(), project.id.clone());
        let hint = self
            .drop_hint
            .as_ref()
            .filter(|(t, _)| *t == project.id)
            .map(|(_, after)| *after);

        let context_open = self
            .project_menu
            .as_ref()
            .is_some_and(|m| m.project_id == project.id);
        let header = div()
            .id(gpui::SharedString::from(format!("header-{}", project.id)))
            .relative()
            .flex()
            .items_center()
            .h(px(32.0))
            .px(px(6.0))
            .rounded(px(6.0))
            .hover(|s| s.bg(theme::hover()))
            .when(selected || context_open, |s| s.bg(theme::hover()))
            .when(!is_global, |s| {
                let menu_project = project.clone();
                s.on_mouse_down(
                    gpui::MouseButton::Right,
                    cx.listener(move |this, e: &gpui::MouseDownEvent, window, cx| {
                        this.open_project_menu(&menu_project, e.position, window, cx);
                    }),
                )
            })
            .when_some(
                self.project_menu
                    .as_ref()
                    .filter(|m| m.project_id == project.id),
                |s, m| s.child(self.project_menu_popup(m, cx)),
            )
            .on_drag(
                DraggedProject {
                    id: drag_id,
                    name: drag_name,
                },
                |d, _, _, cx| cx.new(|_| DragGhost(d.name.clone())),
            )
            .on_drag_move(cx.listener(
                move |this, ev: &gpui::DragMoveEvent<DraggedProject>, _, cx| {
                    let dragging_self = ev.drag(cx).id == move_id;
                    let inside = ev.bounds.contains(&ev.event.position);
                    let next = (inside && !dragging_self)
                        .then(|| (move_id.clone(), ev.event.position.y > ev.bounds.center().y));
                    if next.is_some() {
                        if this.drop_hint != next {
                            this.drop_hint = next;
                            cx.notify();
                        }
                    } else if this.drop_hint.as_ref().is_some_and(|(t, _)| *t == move_id) {
                        this.drop_hint = None;
                        cx.notify();
                    }
                },
            ))
            .on_drop(cx.listener(move |this, dragged: &DraggedProject, _, cx| {
                if let Some((target, after)) = this.drop_hint.take()
                    && target == drop_id
                {
                    this.stores
                        .projects
                        .update(cx, |p, cx| p.move_project(&dragged.id, &target, after, cx));
                }
                cx.notify();
            }))
            .when_some(hint, |s, after| {
                s.child(
                    div()
                        .absolute()
                        .left_0()
                        .right_0()
                        .h(px(2.0))
                        .rounded(px(1.0))
                        .bg(theme::accent())
                        .when(after, |l| l.bottom(px(-1.0)))
                        .when(!after, |l| l.top(px(-1.0))),
                )
            })
            .child(
                div()
                    .id(gpui::SharedString::from(format!(
                        "chevron-{}",
                        project.id.clone()
                    )))
                    .flex_none()
                    .size(px(20.0))
                    .flex()
                    .items_center()
                    .justify_center()
                    .cursor_pointer()
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.toggle_fold(&toggle_id, cx);
                    }))
                    .child(chevron),
            )
            .when(
                self.stores.projects.read(cx).focused() == Some(project.id.as_str()),
                |s| {
                    s.child(
                        icon(Icon::Eye, px(12.0))
                            .mr(px(4.0))
                            .text_color(theme::accent()),
                    )
                },
            )
            .when(!is_global && self.is_isolated(project), |s| {
                s.child(
                    icon(Icon::Lock, px(12.0))
                        .mr(px(4.0))
                        .text_color(theme::text_muted()),
                )
            })
            .child(
                div()
                    .id(gpui::SharedString::from(format!(
                        "project-{}",
                        project.id.clone()
                    )))
                    .flex()
                    .flex_1()
                    .min_w_0()
                    .items_center()
                    .gap(px(8.0))
                    .h_full()
                    .cursor_pointer()
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.stores
                            .projects
                            .update(cx, |p, cx| p.select(&select_id, cx));
                        cx.emit(Navigate(Route::Sessions));
                        let _ = window;
                    }))
                    .child(if is_global {
                        div()
                            .flex_none()
                            .size(px(20.0))
                            .flex()
                            .items_center()
                            .justify_center()
                            .child(icon(Icon::Globe, px(16.0)).text_color(theme::text_muted()))
                    } else {
                        avatar(&project.id, &display_name)
                    })
                    .child(
                        div()
                            .truncate()
                            .text_size(px(13.0))
                            .text_color(theme::text())
                            .child(display_name),
                    )
                    .when(agent_count > 0 && !show_list, |s| {
                        s.child(
                            div()
                                .flex_none()
                                .px(px(6.0))
                                .rounded(px(8.0))
                                .bg(theme::accent_soft())
                                .text_size(px(10.5))
                                .text_color(theme::accent())
                                .child(agent_count.to_string()),
                        )
                    }),
            )
            .child(
                div()
                    .relative()
                    .flex()
                    .flex_none()
                    .items_center()
                    .child(
                        div()
                            .id(gpui::SharedString::from(format!(
                                "new-session-{}",
                                project.id.clone()
                            )))
                            .flex_none()
                            .size(px(24.0))
                            .flex()
                            .items_center()
                            .justify_center()
                            .rounded(px(4.0))
                            .cursor_pointer()
                            .hover(|s| s.bg(theme::hover()))
                            .on_click(cx.listener(move |this, event: &gpui::ClickEvent, _, cx| {
                                this.stores
                                    .projects
                                    .update(cx, |p, cx| p.select(&new_id, cx));
                                cx.emit(Navigate(Route::Sessions));
                                // Alt-click: this session only, the other way round from the
                                // project's remembered choice.
                                let remembered = this
                                    .stores
                                    .projects
                                    .read(cx)
                                    .get(&new_id)
                                    .and_then(|p| p.use_worktree);
                                match remembered {
                                    Some(worktree) if event.modifiers().alt => {
                                        sessions::begin_new_with(&new_id, !worktree, cx)
                                    }
                                    _ => sessions::begin_new(&new_id, cx),
                                }
                            }))
                            .child(icon(Icon::Plus, px(15.0)).text_color(theme::text())),
                    )
                    .child(
                        div()
                            .id(gpui::SharedString::from(format!(
                                "new-terminal-{}",
                                project.id.clone()
                            )))
                            .flex_none()
                            .w(px(16.0))
                            .h(px(24.0))
                            .flex()
                            .items_center()
                            .justify_center()
                            .rounded(px(4.0))
                            .cursor_pointer()
                            .hover(|s| s.bg(theme::hover()))
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.toggle_shell_menu(&menu_id, cx)
                            }))
                            .child(
                                icon(Icon::ChevronDown, px(12.0)).text_color(theme::text_muted()),
                            ),
                    )
                    .children(
                        self.shell_menu
                            .as_ref()
                            .filter(|_| menu_open)
                            .map(|m| self.shell_menu_popup(m, cx)),
                    ),
            )
            .when(!is_global, |s| {
                s.child(
                    div()
                        .id(gpui::SharedString::from(format!(
                            "remove-project-{}",
                            project.id.clone()
                        )))
                        .flex_none()
                        .size(px(24.0))
                        .flex()
                        .items_center()
                        .justify_center()
                        .rounded(px(4.0))
                        .cursor_pointer()
                        .hover(|s| s.bg(theme::hover()))
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.remove_project(remove_id.clone(), cx)
                        }))
                        .child(icon(Icon::Trash, px(14.0)).text_color(theme::text_muted())),
                )
            });

        let extras_header = has_extras.then(|| {
            let toggle_id = project.id.clone();
            let chevron = fold_chevron(
                11.0,
                format!("extras-chevron-{}", project.id),
                extras_fold,
                extras_open,
            );
            div()
                .id(gpui::SharedString::from(format!(
                    "extras-toggle-{}",
                    project.id
                )))
                .flex()
                .items_center()
                .gap(px(6.0))
                .h(px(ROW_H))
                .ml(px(26.0))
                .px(px(6.0))
                .rounded(px(6.0))
                .cursor_pointer()
                .hover(|s| s.bg(theme::hover()))
                .text_size(px(10.5))
                .font_weight(gpui::FontWeight::SEMIBOLD)
                .text_color(theme::text_muted())
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.toggle_extras(&toggle_id, cx);
                }))
                .child(chevron)
                .child(t("sidebar.extras"))
        });

        let extras = extras_body.then(|| {
            let column = div()
                .flex()
                .flex_col()
                .when(shown("skills"), |s| {
                    s.child(
                        div()
                            .id(gpui::SharedString::from(format!("skills-{}", project.id)))
                            .flex()
                            .items_center()
                            .gap(px(8.0))
                            .h(px(ROW_H))
                            .ml(px(26.0))
                            .px(px(6.0))
                            .rounded(px(6.0))
                            .cursor_pointer()
                            .map(row_highlight(skills_active))
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.stores
                                    .projects
                                    .update(cx, |p, cx| p.select(&skills_id, cx));
                                cx.emit(Navigate(Route::Skills(skills_id.clone())));
                            }))
                            .child(icon(Icon::Puzzle, px(13.0)).text_color(theme::text_muted()))
                            .child(
                                div()
                                    .text_size(px(12.5))
                                    .text_color(theme::text())
                                    .child(t("sidebar.skills")),
                            ),
                    )
                })
                .when(shown("claude-settings"), |s| {
                    s.child(
                        div()
                            .id("claude-settings")
                            .flex()
                            .items_center()
                            .gap(px(8.0))
                            .h(px(ROW_H))
                            .ml(px(26.0))
                            .px(px(6.0))
                            .rounded(px(6.0))
                            .cursor_pointer()
                            .map(row_highlight(claude_settings_active))
                            .on_click(cx.listener(|_, _, _, cx| {
                                cx.emit(Navigate(Route::ClaudeSettings));
                            }))
                            .child(icon(Icon::Gear, px(13.0)).text_color(theme::text_muted()))
                            .child(
                                div()
                                    .text_size(px(12.5))
                                    .text_color(theme::text())
                                    .child(t("sidebar.claude_settings")),
                            ),
                    )
                })
                .when(shown("docs"), |s| {
                    s.child(
                        div()
                            .id(gpui::SharedString::from(format!("docs-{}", project.id)))
                            .flex()
                            .items_center()
                            .gap(px(8.0))
                            .h(px(ROW_H))
                            .ml(px(26.0))
                            .px(px(6.0))
                            .rounded(px(6.0))
                            .cursor_pointer()
                            .map(row_highlight(docs_active))
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.stores
                                    .projects
                                    .update(cx, |p, cx| p.select(&docs_id, cx));
                                cx.emit(Navigate(Route::Docs(docs_id.clone())));
                            }))
                            .child(icon(Icon::File, px(13.0)).text_color(theme::text_muted()))
                            .child(
                                div()
                                    .text_size(px(12.5))
                                    .text_color(theme::text())
                                    .child(t("sidebar.docs")),
                            ),
                    )
                })
                .when(shown("git"), |s| {
                    s.child(
                        div()
                            .id(gpui::SharedString::from(format!("git-{}", project.id)))
                            .flex()
                            .items_center()
                            .gap(px(8.0))
                            .h(px(ROW_H))
                            .ml(px(26.0))
                            .px(px(6.0))
                            .rounded(px(6.0))
                            .cursor_pointer()
                            .map(row_highlight(git_active))
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.stores
                                    .projects
                                    .update(cx, |p, cx| p.select(&git_id, cx));
                                cx.emit(Navigate(Route::Git(git_id.clone())));
                            }))
                            .child(icon(Icon::Branch, px(13.0)).text_color(theme::text_muted()))
                            .child(
                                div()
                                    .flex_1()
                                    .text_size(px(12.5))
                                    .text_color(theme::text())
                                    .child(t("sidebar.git")),
                            )
                            .when(git_count > 0, |s| {
                                s.child(
                                    div()
                                        .px(px(6.0))
                                        .rounded(px(8.0))
                                        .bg(theme::accent_soft())
                                        .text_size(px(10.5))
                                        .text_color(theme::accent())
                                        .child(git_count.to_string()),
                                )
                            }),
                    )
                })
                .when(shown("github"), |s| {
                    s.child(
                        div()
                            .id(gpui::SharedString::from(format!("github-{}", project.id)))
                            .flex()
                            .items_center()
                            .gap(px(8.0))
                            .h(px(ROW_H))
                            .ml(px(26.0))
                            .px(px(6.0))
                            .rounded(px(6.0))
                            .cursor_pointer()
                            .map(row_highlight(github_active))
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.stores
                                    .projects
                                    .update(cx, |p, cx| p.select(&github_id, cx));
                                cx.emit(Navigate(Route::Github(github_id.clone())));
                            }))
                            .child(icon(Icon::Github, px(13.0)).text_color(theme::text_muted()))
                            .child(
                                div()
                                    .text_size(px(12.5))
                                    .text_color(theme::text())
                                    .child(t("sidebar.github")),
                            ),
                    )
                })
                .when(shown("accounts"), |s| {
                    s.child(
                        div()
                            .id(gpui::SharedString::from(format!("accounts-{}", project.id)))
                            .flex()
                            .items_center()
                            .gap(px(8.0))
                            .h(px(ROW_H))
                            .ml(px(26.0))
                            .px(px(6.0))
                            .rounded(px(6.0))
                            .cursor_pointer()
                            .map(row_highlight(accounts_active))
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.stores
                                    .projects
                                    .update(cx, |p, cx| p.select(&accounts_id, cx));
                                cx.emit(Navigate(Route::Accounts(accounts_id.clone())));
                            }))
                            .child(icon(Icon::User, px(13.0)).text_color(theme::text_muted()))
                            .child(
                                div()
                                    .text_size(px(12.5))
                                    .text_color(theme::text())
                                    .child(t("sidebar.accounts")),
                            ),
                    )
                })
                .when(shown("history"), |s| {
                    s.child(
                        div()
                            .id(gpui::SharedString::from(format!("history-{}", project.id)))
                            .flex()
                            .items_center()
                            .gap(px(8.0))
                            .h(px(ROW_H))
                            .ml(px(26.0))
                            .px(px(6.0))
                            .rounded(px(6.0))
                            .cursor_pointer()
                            .map(row_highlight(history_active))
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.stores
                                    .projects
                                    .update(cx, |p, cx| p.select(&history_id, cx));
                                cx.emit(Navigate(Route::SessionHistory(history_id.clone())));
                            }))
                            .child(icon(Icon::History, px(13.0)).text_color(theme::text_muted()))
                            .child(
                                div()
                                    .text_size(px(12.5))
                                    .text_color(theme::text())
                                    .child(t("sidebar.history")),
                            ),
                    )
                })
                .when(shown("workflows"), |s| {
                    s.child(
                        div()
                            .id(gpui::SharedString::from(format!(
                                "workflows-{}",
                                project.id
                            )))
                            .flex()
                            .items_center()
                            .gap(px(8.0))
                            .h(px(ROW_H))
                            .ml(px(26.0))
                            .px(px(6.0))
                            .rounded(px(6.0))
                            .cursor_pointer()
                            .map(row_highlight(workflows_active))
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.stores
                                    .projects
                                    .update(cx, |p, cx| p.select(&workflows_id, cx));
                                cx.emit(Navigate(Route::Workflows(workflows_id.clone())));
                            }))
                            .child(icon(Icon::Play, px(13.0)).text_color(theme::text_muted()))
                            .child(
                                div()
                                    .text_size(px(12.5))
                                    .text_color(theme::text())
                                    .child(t("sidebar.workflows")),
                            ),
                    )
                })
                .when(shown("graphify"), |s| {
                    s.child(
                        div()
                            .id(gpui::SharedString::from(format!("graphify-{}", project.id)))
                            .flex()
                            .items_center()
                            .gap(px(8.0))
                            .h(px(ROW_H))
                            .ml(px(26.0))
                            .px(px(6.0))
                            .rounded(px(6.0))
                            .cursor_pointer()
                            .map(row_highlight(graphify_active))
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.stores
                                    .projects
                                    .update(cx, |p, cx| p.select(&graphify_id, cx));
                                cx.emit(Navigate(Route::Graphify(graphify_id.clone())));
                            }))
                            .child(icon(Icon::Globe, px(13.0)).text_color(theme::text_muted()))
                            .child(
                                div()
                                    .text_size(px(12.5))
                                    .text_color(theme::text())
                                    .child(t("sidebar.graphify")),
                            ),
                    )
                })
                .when(shown("office"), |s| {
                    s.child(
                        div()
                            .id(gpui::SharedString::from(format!("office-{}", project.id)))
                            .flex()
                            .items_center()
                            .gap(px(8.0))
                            .h(px(ROW_H))
                            .ml(px(26.0))
                            .px(px(6.0))
                            .rounded(px(6.0))
                            .cursor_pointer()
                            .map(row_highlight(office_active))
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.stores
                                    .projects
                                    .update(cx, |p, cx| p.select(&office_id, cx));
                                cx.emit(Navigate(Route::Office(office_id.clone())));
                            }))
                            .child(icon(Icon::Rows, px(13.0)).text_color(theme::text_muted()))
                            .child(
                                div()
                                    .text_size(px(12.5))
                                    .text_color(theme::text())
                                    .child(t("sidebar.office")),
                            ),
                    )
                })
                .children(commands.map(|(el, _)| el));
            match extras_anim {
                Some(f) => div()
                    .overflow_hidden()
                    .child(column)
                    .with_animation(
                        (
                            gpui::SharedString::from(format!("extras-fold-{}", project.id)),
                            f.id,
                        ),
                        Animation::new(f.duration).with_easing(ease_out_cubic),
                        move |el, t| el.h(px(extras_body_h * (f.from + (f.to - f.from) * t))),
                    )
                    .into_any_element(),
                None => column.into_any_element(),
            }
        });

        let list = div()
            .flex()
            .flex_col()
            .flex_none()
            .children(extras_header)
            .children(extras)
            .when(!compact && !sessions.is_empty(), |s| {
                s.child(section_header(t("sidebar.agents")))
            })
            .children(sessions.into_iter().map(|(id, name, status, worktree)| {
                let (pick_id, close_id) = (id.clone(), id.clone());
                let is_active = on_sessions && active.as_deref() == Some(id.as_str());
                div()
                    .id(gpui::SharedString::from(format!("session-row-{id}")))
                    .flex()
                    .items_center()
                    .h(px(ROW_H))
                    .ml(px(26.0))
                    .px(px(6.0))
                    .rounded(px(6.0))
                    .map(row_highlight(is_active))
                    .child(
                        div()
                            .id(gpui::SharedString::from(format!("session-{}", id.clone())))
                            .flex()
                            .flex_1()
                            .min_w_0()
                            .items_center()
                            .gap(px(8.0))
                            .h_full()
                            .cursor_pointer()
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.stores
                                    .sessions
                                    .update(cx, |s, cx| s.select(&pick_id, cx));
                                cx.emit(Navigate(Route::Sessions));
                            }))
                            .child(status_dot(status))
                            .child(
                                div()
                                    .truncate()
                                    .text_size(px(12.5))
                                    .text_color(if status == SessionStatus::Exited {
                                        theme::text_muted()
                                    } else {
                                        theme::text()
                                    })
                                    .child(name),
                            )
                            .when(worktree, |s| {
                                s.child(
                                    icon(Icon::Branch, px(12.0)).text_color(theme::text_muted()),
                                )
                            }),
                    )
                    .child(
                        div()
                            .id(gpui::SharedString::from(format!(
                                "close-session-{}",
                                id.clone()
                            )))
                            .flex_none()
                            .size(px(20.0))
                            .flex()
                            .items_center()
                            .justify_center()
                            .rounded(px(4.0))
                            .cursor_pointer()
                            .hover(|s| s.bg(theme::hover()))
                            .on_click(cx.listener(move |_, _, _, cx| {
                                sessions::request_close(&close_id, cx);
                            }))
                            .child(icon(Icon::Close, px(12.0)).text_color(theme::text_muted())),
                    )
            }))
            .when(!compact && !terminals.is_empty(), |s| {
                s.child(section_header(t("sidebar.terminals")))
            })
            .children(terminals.into_iter().map(|(id, name)| {
                let (pick_id, close_id) = (id.clone(), id.clone());
                let is_active = on_sessions && active.as_deref() == Some(id.as_str());
                div()
                    .id(gpui::SharedString::from(format!("terminal-row-{id}")))
                    .flex()
                    .items_center()
                    .h(px(ROW_H))
                    .ml(px(26.0))
                    .px(px(6.0))
                    .rounded(px(6.0))
                    .map(row_highlight(is_active))
                    .child(
                        div()
                            .id(gpui::SharedString::from(format!("terminal-{id}")))
                            .flex()
                            .flex_1()
                            .min_w_0()
                            .items_center()
                            .gap(px(8.0))
                            .h_full()
                            .cursor_pointer()
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.stores
                                    .sessions
                                    .update(cx, |s, cx| s.select(&pick_id, cx));
                                cx.emit(Navigate(Route::Sessions));
                            }))
                            .child(icon(Icon::Terminal, px(13.0)).text_color(theme::text_muted()))
                            .child(
                                div()
                                    .truncate()
                                    .text_size(px(12.5))
                                    .text_color(theme::text())
                                    .child(name),
                            ),
                    )
                    .child(
                        div()
                            .id(gpui::SharedString::from(format!("close-terminal-{id}")))
                            .flex_none()
                            .size(px(20.0))
                            .flex()
                            .items_center()
                            .justify_center()
                            .rounded(px(4.0))
                            .cursor_pointer()
                            .hover(|s| s.bg(theme::hover()))
                            .on_click(cx.listener(move |_, _, _, cx| {
                                sessions::request_close(&close_id, cx);
                            }))
                            .child(icon(Icon::Close, px(12.0)).text_color(theme::text_muted())),
                    )
            }));

        Some(
            div()
                .flex()
                .flex_col()
                .when(!compact, |s| s.child(header))
                .when(show_list, |s| {
                    let clip = div().flex().flex_col().overflow_hidden().child(list);
                    s.child(match animating {
                        Some(f) => clip
                            .with_animation(
                                (
                                    gpui::SharedString::from(format!("fold-{}", project.id)),
                                    f.id,
                                ),
                                Animation::new(f.duration).with_easing(ease_out_cubic),
                                move |el, t| el.h(px(full_h * (f.from + (f.to - f.from) * t))),
                            )
                            .into_any_element(),
                        None => clip.into_any_element(),
                    })
                })
                .into_any_element(),
        )
    }
}

impl Sidebar {
    /// The "Modify Agentory" group, kept apart from the projects. `None` unless self-build is on.
    fn modify_block(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        if !self.stores.prefs.read(cx).prefs.self_build_enabled {
            return None;
        }
        let rows: Vec<_> = self
            .stores
            .sessions
            .read(cx)
            .modifying()
            .map(|s| (s.id.clone(), s.name.clone(), s.status))
            .collect();
        let active = self.stores.sessions.read(cx).active.clone();
        let on_sessions = self.route == Route::Sessions;
        let update = self
            .stores
            .selfbuild
            .read(cx)
            .update_available()
            .map(str::to_string);
        Some(
            div()
                .flex()
                .flex_col()
                .pb(px(6.0))
                .mb(px(4.0))
                .border_b_1()
                .border_color(theme::border_subtle())
                .child(
                    div()
                        .flex()
                        .items_center()
                        .justify_between()
                        .h(px(30.0))
                        .px(px(6.0))
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap(px(8.0))
                                .child(icon(Icon::Pencil, px(14.0)).text_color(theme::text_muted()))
                                .child(
                                    div()
                                        .text_size(px(11.0))
                                        .font_weight(gpui::FontWeight::SEMIBOLD)
                                        .text_color(theme::text_muted())
                                        .child(t("sidebar.modify")),
                                ),
                        )
                        .child(
                            div()
                                .id("new-modify-session")
                                .flex_none()
                                .size(px(24.0))
                                .flex()
                                .items_center()
                                .justify_center()
                                .rounded(px(4.0))
                                .cursor_pointer()
                                .hover(|s| s.bg(theme::hover()))
                                .on_click(cx.listener(|_, _, _, cx| {
                                    cx.emit(Navigate(Route::Sessions));
                                    sessions::begin_modify(cx);
                                }))
                                .child(icon(Icon::Plus, px(15.0)).text_color(theme::text())),
                        ),
                )
                .when_some(update, |s, tag| {
                    s.child(
                        div()
                            .id("upstream-update-available")
                            .ml(px(26.0))
                            .px(px(6.0))
                            .h(px(ROW_H))
                            .flex()
                            .items_center()
                            .rounded(px(6.0))
                            .cursor_pointer()
                            .hover(|s| s.bg(theme::hover()))
                            .text_size(px(12.0))
                            .text_color(theme::warning())
                            .on_click(cx.listener(|_, _, _, cx| cx.emit(Navigate(Route::Settings))))
                            .child(t_args("selfbuild.upstream.available", &[("tag", &tag)])),
                    )
                })
                .children(rows.into_iter().map(|(id, name, status)| {
                    let (pick_id, close_id, review_id) = (id.clone(), id.clone(), id.clone());
                    let is_active = on_sessions && active.as_deref() == Some(id.as_str());
                    div()
                        .id(gpui::SharedString::from(format!("modify-row-{id}")))
                        .flex()
                        .items_center()
                        .h(px(ROW_H))
                        .ml(px(26.0))
                        .px(px(6.0))
                        .rounded(px(6.0))
                        .map(row_highlight(is_active))
                        .child(
                            div()
                                .id(gpui::SharedString::from(format!("modify-{id}")))
                                .flex()
                                .flex_1()
                                .min_w_0()
                                .items_center()
                                .gap(px(8.0))
                                .h_full()
                                .cursor_pointer()
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.stores
                                        .sessions
                                        .update(cx, |s, cx| s.select(&pick_id, cx));
                                    cx.emit(Navigate(Route::Sessions));
                                }))
                                .child(status_dot(status))
                                .child(
                                    div()
                                        .truncate()
                                        .text_size(px(12.5))
                                        .text_color(if status == SessionStatus::Exited {
                                            theme::text_muted()
                                        } else {
                                            theme::text()
                                        })
                                        .child(name),
                                ),
                        )
                        .child(
                            div()
                                .id(gpui::SharedString::from(format!("review-modify-{id}")))
                                .flex_none()
                                .size(px(20.0))
                                .flex()
                                .items_center()
                                .justify_center()
                                .rounded(px(4.0))
                                .cursor_pointer()
                                .hover(|s| s.bg(theme::hover()))
                                .on_click(cx.listener(move |_, _, _, cx| {
                                    cx.emit(Navigate(Route::Review(review_id.clone())));
                                }))
                                .child(
                                    icon(Icon::Branch, px(13.0)).text_color(theme::text_muted()),
                                ),
                        )
                        .child(
                            div()
                                .id(gpui::SharedString::from(format!("close-modify-{id}")))
                                .flex_none()
                                .size(px(20.0))
                                .flex()
                                .items_center()
                                .justify_center()
                                .rounded(px(4.0))
                                .cursor_pointer()
                                .hover(|s| s.bg(theme::hover()))
                                .on_click(cx.listener(move |_, _, _, cx| {
                                    sessions::request_close(&close_id, cx);
                                }))
                                .child(icon(Icon::Close, px(12.0)).text_color(theme::text_muted())),
                        )
                }))
                .into_any_element(),
        )
    }
}

impl Render for Sidebar {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let projects: Vec<Project> = self.stores.projects.read(cx).items.clone();
        let query = if self.compact {
            String::new()
        } else {
            self.search.read(cx).value().trim().to_lowercase()
        };
        let searching = !query.is_empty();
        let modify = if searching {
            None
        } else {
            self.modify_block(cx)
        };
        let focused = self.stores.projects.read(cx).focused().map(str::to_string);
        let (ids, blocks): (Vec<_>, Vec<_>) = projects
            .iter()
            .filter(|p| p.is_global() || focused.as_ref().is_none_or(|f| f == &p.id))
            .filter_map(|p| Some((p.id.as_str(), self.project_block(p, &query, cx)?)))
            .unzip();
        if let Some(id) = &self.scroll_after_fold
            && !self.folds.get(id).is_some_and(Fold::running)
        {
            if let Some(ix) = ids.iter().position(|shown| shown == id) {
                let before = usize::from(modify.is_some());
                self.scrollbar.handle().scroll_to_item(before + ix);
            }
            self.scroll_after_fold = None;
        }
        let empty = projects.iter().all(Project::is_global) && !searching;
        let no_match = searching && blocks.is_empty();
        let pages_popup = (self.pages_menu && !self.compact).then(|| {
            let hidden = self
                .stores
                .prefs
                .read(cx)
                .prefs
                .hidden_sidebar_pages
                .clone();
            self.pages_popup(&hidden, cx)
        });

        div()
            .flex()
            .flex_col()
            .flex_none()
            .w(theme::sidebar_width())
            .h_full()
            .bg(theme::bg_sidebar())
            .border_r_1()
            .border_color(theme::sidebar_border())
            .child(self.inbox.clone())
            .child(
                div()
                    .flex()
                    .flex_none()
                    .relative()
                    .items_center()
                    .justify_between()
                    .h(px(44.0))
                    .px(px(14.0))
                    .child(
                        div()
                            .text_size(px(11.0))
                            .font_weight(gpui::FontWeight::BOLD)
                            .text_color(theme::text_muted())
                            .child(t("sidebar.projects")),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(2.0))
                            .when(!self.compact, |s| {
                                s.child(
                                    div()
                                        .id("pages-toggle")
                                        .flex()
                                        .items_center()
                                        .justify_center()
                                        .size(px(26.0))
                                        .rounded(px(6.0))
                                        .cursor_pointer()
                                        .when(self.pages_menu, |s| s.bg(theme::accent_soft()))
                                        .hover(|s| s.bg(theme::hover()))
                                        .on_click(
                                            cx.listener(|this, _, _, cx| {
                                                this.toggle_pages_menu(cx)
                                            }),
                                        )
                                        .child(icon(Icon::Eye, px(16.0)).text_color(theme::text())),
                                )
                            })
                            .child(
                                div()
                                    .id("compact-toggle")
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .size(px(26.0))
                                    .rounded(px(6.0))
                                    .cursor_pointer()
                                    .when(self.compact, |s| s.bg(theme::accent_soft()))
                                    .hover(|s| s.bg(theme::hover()))
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.compact = !this.compact;
                                        cx.notify();
                                    }))
                                    .child(icon(Icon::Rows, px(16.0)).text_color(theme::text())),
                            )
                            .child(
                                div()
                                    .id("add-project")
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .size(px(26.0))
                                    .rounded(px(6.0))
                                    .cursor_pointer()
                                    .hover(|s| s.bg(theme::hover()))
                                    .on_click(cx.listener(|this, _, _, cx| this.add_project(cx)))
                                    .child(
                                        icon(Icon::FolderPlus, px(16.0)).text_color(theme::text()),
                                    ),
                            ),
                    )
                    .children(pages_popup),
            )
            .when(!self.compact, |s| {
                s.child(
                    div()
                        .flex()
                        .flex_none()
                        .items_center()
                        .gap(px(8.0))
                        .h(px(30.0))
                        .mx(px(10.0))
                        .mb(px(8.0))
                        .px(px(10.0))
                        .rounded(px(8.0))
                        .border_1()
                        .border_color(theme::border_subtle())
                        .bg(theme::bg_panel())
                        .child(icon(Icon::Search, px(13.0)).text_color(theme::text_faint()))
                        .child(self.search.clone()),
                )
            })
            .child(
                self.scrollbar.overlay(
                    div()
                        .id("projects-scroll")
                        .flex()
                        .flex_col()
                        .gap(px(2.0))
                        .px(px(8.0))
                        .pb(px(8.0))
                        .overflow_y_scroll()
                        .children(modify)
                        .children(blocks)
                        .when(empty, |s| {
                            s.child(
                                div()
                                    .px(px(8.0))
                                    .py(px(12.0))
                                    .text_size(px(12.5))
                                    .text_color(theme::text_muted())
                                    .child(t("sidebar.empty_hint")),
                            )
                        })
                        .when(no_match, |s| {
                            s.child(
                                div()
                                    .px(px(8.0))
                                    .py(px(12.0))
                                    .text_size(px(12.5))
                                    .text_color(theme::text_muted())
                                    .child(t("sidebar.search_empty")),
                            )
                        }),
                ),
            )
            .child(
                div()
                    .id("sidebar-footer")
                    .flex()
                    .flex_none()
                    .items_center()
                    .justify_center()
                    .gap(px(4.0))
                    .h(px(32.0))
                    .border_t_1()
                    .border_color(theme::border_subtle())
                    .text_size(px(11.0))
                    .text_color(theme::text_muted())
                    .cursor_pointer()
                    .hover(|s| s.text_color(theme::text()))
                    .on_click(|_, _, cx| cx.open_url(REPO_URL))
                    .child(t("sidebar.made_with"))
                    .child(icon(Icon::Heart, px(11.0)).text_color(gpui::rgb(0xe5484d)))
                    .child(t("sidebar.made_by")),
            )
    }
}
