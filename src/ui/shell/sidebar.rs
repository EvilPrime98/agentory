//! Hallmark · redesign: full · scope: app · shape: app screen · theme: project (theme.rs) · v2.0.0
//! pre-emit critique, scored after the build: P4 H4 E3 S4 R4 V3 · weakest: E, keyboard path tried on Windows only
//! gates walked by hand · finish-review: subagent · fix · 8 findings · 6 resolved 2 partial (macOS Tab, focus after removing a row) · gap: none
//! sloplint: not run, it reads only web files · scores are the builder's own, against recaptures
//! waive 39b · 28px sidebar rows and 20 to 26px row buttons · a dense desktop sidebar used mostly by mouse
//!
//! Sidebar: projects with their sessions nested underneath, each with a status dot.

use std::cell::Cell;
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::time::{Duration, Instant};

use gpui::{
    AnyElement, Context, EventEmitter, Focusable, InteractiveElement, IntoElement, ParentElement,
    Render, Rgba, SharedString, StatefulInteractiveElement, Styled, Window, deferred, div,
    prelude::*, px,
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
use crate::ui::components::focus::{focus_ring, keep_focus, tabbable};
use crate::ui::components::fold::fold_chevron;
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
/// Height of the Agents / Terminals label above their rows.
const SECTION_HEADER_H: f32 = 24.0;
const GROUP_GAP: f32 = 6.0;
const ROW_GROUP: &str = "sidebar-row";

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

/// The label above a group of rows in a project's list.
fn section_header(label: String) -> gpui::Div {
    div()
        .h(px(SECTION_HEADER_H))
        .flex()
        .items_end()
        .px(px(6.0))
        .pb(px(2.0))
        .text_size(px(11.0))
        .text_color(theme::text_muted())
        .child(label)
}

fn nested() -> gpui::Div {
    div()
        .flex()
        .flex_col()
        .ml(px(16.0))
        .pl(px(9.0))
        .border_l_1()
        .border_color(theme::border_subtle())
}

/// The border is always there so selecting never shifts content.
fn row(id: impl Into<SharedString>, active: bool) -> gpui::Stateful<gpui::Div> {
    div()
        .id(id.into())
        .group(ROW_GROUP)
        .flex()
        .items_center()
        .gap(px(8.0))
        .h(px(ROW_H))
        .px(px(6.0))
        .rounded(px(6.0))
        .border_1()
        .border_color(gpui::transparent_black())
        .map(row_highlight(active))
}

fn open_area(
    kind: &str,
    session_id: &str,
    lead: impl IntoElement,
    name: String,
    cx: &mut Context<Sidebar>,
) -> gpui::Stateful<gpui::Div> {
    let pick_id = session_id.to_string();
    pressable(div().id(SharedString::from(format!("{kind}-{session_id}"))))
        .rounded(px(4.0))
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
        .child(lead)
        .child(div().truncate().text_size(px(12.5)).child(name))
}

fn close_button(
    kind: &str,
    session_id: &str,
    pinned: bool,
    cx: &mut Context<Sidebar>,
) -> gpui::Stateful<gpui::Div> {
    let close_id = session_id.to_string();
    let id = format!("close-{kind}-{session_id}");
    reveal(icon_button(id, Icon::Close, 20.0, 12.0), pinned).on_click(cx.listener(
        move |this, _, window, cx| {
            this.keep_keyboard(window, cx);
            sessions::request_close(&close_id, cx);
        },
    ))
}

fn pressable(element: gpui::Stateful<gpui::Div>) -> gpui::Stateful<gpui::Div> {
    tabbable(element).active(|s| s.bg(theme::pressed()))
}

/// Transparent rather than hidden, which would drop the actions from the Tab order.
fn reveal<E: Styled + InteractiveElement>(el: E, pinned: bool) -> E {
    if pinned {
        el
    } else {
        el.opacity(0.0)
            .group_hover(ROW_GROUP, |s| s.opacity(1.0))
            .focus_visible(|s| focus_ring(s).opacity(1.0))
    }
}

fn icon_button(
    id: impl Into<SharedString>,
    glyph: Icon,
    size: f32,
    glyph_size: f32,
) -> gpui::Stateful<gpui::Div> {
    pressable(div().id(id.into()))
        .flex_none()
        .size(px(size))
        .flex()
        .items_center()
        .justify_center()
        .rounded(px(4.0))
        .cursor_pointer()
        .hover(|s| s.bg(theme::hover()))
        .child(icon(glyph, px(glyph_size)).text_color(theme::text_muted()))
}

fn badge(count: usize, color: Rgba) -> gpui::Div {
    let mut tint = color;
    tint.alpha = 0.35;
    div()
        .flex_none()
        .px(px(6.0))
        .rounded(px(8.0))
        .bg(tint)
        .text_size(px(11.0))
        .text_color(theme::text())
        .child(count.to_string())
}

fn urgency_color(statuses: impl Iterator<Item = SessionStatus> + Clone) -> Rgba {
    [SessionStatus::NeedsInput, SessionStatus::Working]
        .into_iter()
        .find(|wanted| statuses.clone().any(|s| s == *wanted))
        .map_or_else(theme::text_muted, status_color)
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

const PAGES: [(&str, &str); 10] = [
    ("skills", "sidebar.skills"),
    ("claude-settings", "sidebar.claude_settings"),
    ("docs", "sidebar.docs"),
    ("git", "sidebar.git"),
    ("github", "sidebar.github"),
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

/// `commands` is a section, not a page.
fn page_target(page: &str, project_id: &str) -> Option<(Icon, Route)> {
    let id = project_id.to_string();
    Some(match page {
        "skills" => (Icon::Puzzle, Route::Skills(id)),
        "claude-settings" => (Icon::Gear, Route::ClaudeSettings),
        "docs" => (Icon::File, Route::Docs(id)),
        "git" => (Icon::Branch, Route::Git(id)),
        "github" => (Icon::Github, Route::Github(id)),
        "history" => (Icon::History, Route::SessionHistory(id)),
        "workflows" => (Icon::Play, Route::Workflows(id)),
        "graphify" => (Icon::Globe, Route::Graphify(id)),
        "office" => (Icon::Rows, Route::Office(id)),
        _ => return None,
    })
}

struct BlockFocus {
    scope: gpui::FocusHandle,
    index: usize,
}

pub struct Sidebar {
    stores: Stores,
    drop_hint: Option<(String, bool)>,
    folds: HashSet<String>,
    picker_open: bool,
    shell_menu: Option<ShellMenu>,
    project_menu: Option<ProjectMenu>,
    isolated: std::cell::RefCell<HashMap<String, bool>>,
    focused: Option<String>,
    menu_focus: gpui::FocusHandle,
    commands_folds: HashSet<String>,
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
    block_focus: std::cell::RefCell<HashMap<String, BlockFocus>>,
    focus_scope: gpui::FocusHandle,
    focus_before_sidebar: Option<gpui::FocusHandle>,
    focus_before_popup: Option<gpui::FocusHandle>,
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
        let search = cx.new(|cx| TextInput::new(t("sidebar.search_placeholder"), cx).tab_stop());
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
            drop_hint: None,
            folds: HashSet::new(),
            picker_open: false,
            shell_menu: None,
            project_menu: None,
            isolated: Default::default(),
            focused: None,
            menu_focus: cx.focus_handle(),
            commands_folds: HashSet::new(),
            block_focus: Default::default(),
            focus_scope: cx.focus_handle(),
            focus_before_sidebar: None,
            focus_before_popup: None,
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

    pub fn toggle_keyboard_focus(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.focus_scope.contains_focused(window, cx) {
            return self.leave_keyboard(window, cx);
        }
        self.focus_before_sidebar = window.focused(cx);
        window.focus(&self.focus_scope, cx);
        window.on_next_frame(|window, cx| window.focus_next(cx));
        cx.notify();
    }

    fn leave_keyboard(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(handle) = self.focus_before_sidebar.take() {
            window.focus(&handle, cx);
        }
    }

    /// Runs before the focused child, which would otherwise take Tab (the search field inserts
    /// it on macOS) or drop the focus on Escape.
    fn on_key_capture(
        &mut self,
        e: &gpui::KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match e.keystroke.key.as_str() {
            "tab" => self.step_focus(e.keystroke.modifiers.shift, window, cx),
            "escape"
                if self.focus_before_sidebar.is_some()
                    && self.search.focus_handle(cx).is_focused(window) =>
            {
                self.search.update(cx, |input, cx| input.set_value("", cx));
                self.leave_keyboard(window, cx);
                cx.notify();
            }
            _ => return,
        }
        cx.stop_propagation();
    }

    fn on_key(&mut self, e: &gpui::KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        if e.keystroke.key != "escape" {
            return;
        }
        if self.shell_menu.is_some()
            || self.pages_menu
            || self.default_shell_menu.is_some()
            || self.project_menu.is_some()
        {
            self.close_shell_menu(cx);
            self.close_pages_menu(cx);
            self.close_project_menu(cx);
            self.default_shell_menu = None;
            self.restore_focus(window, cx);
            cx.notify();
        } else {
            self.leave_keyboard(window, cx);
        }
        cx.stop_propagation();
    }

    fn step_focus(&mut self, back: bool, window: &mut Window, cx: &mut Context<Self>) {
        // The window's tab order also holds controls outside the sidebar: walk past them.
        for _ in 0..1000 {
            if back {
                window.focus_prev(cx);
            } else {
                window.focus_next(cx);
            }
            if self.focus_scope.contains_focused(window, cx) {
                break;
            }
        }
        let shown = self
            .block_focus
            .borrow()
            .iter()
            .find(|(_, block)| block.scope.contains_focused(window, cx))
            .map(|(_, block)| block.index);
        if let Some(ix) = shown {
            self.scrollbar.handle().scroll_to_item(ix);
            cx.notify();
        }
    }

    /// After a key press removed the focused control, keeps the keyboard in the sidebar.
    fn keep_keyboard(&self, window: &mut Window, cx: &mut Context<Self>) {
        if window.last_input_was_keyboard() {
            window.focus(&self.focus_scope, cx);
        }
    }

    fn focus_popup(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.focus_before_popup = window.focused(cx);
        window.focus(&self.menu_focus, cx);
    }

    fn restore_focus(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let handle = self
            .focus_before_popup
            .take()
            .unwrap_or(self.focus_scope.clone());
        window.focus(&handle, cx);
    }

    fn toggle_fold(&mut self, project_id: &str, cx: &mut Context<Self>) {
        if !self.folds.remove(project_id) {
            self.folds.insert(project_id.to_string());
        }
        cx.notify();
    }

    fn toggle_commands(&mut self, project_id: &str, cx: &mut Context<Self>) {
        if self.commands_folds.remove(project_id) {
            self.close_default_shell_menu(project_id, cx);
        } else {
            self.commands_folds.insert(project_id.to_string());
        }
        cx.notify();
    }

    fn commands_open(&self, project_id: &str) -> bool {
        self.commands_folds.contains(project_id)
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
            &self.menu_focus,
            move |open, window, cx| {
                this.update(cx, |this, cx| {
                    this.set_default_shell_menu(&toggle_id, open, cx);
                    if open && window.last_input_was_keyboard() {
                        this.focus_popup(window, cx);
                    }
                });
            },
            move |i, window, cx| {
                let shell = i.checked_sub(1).map(|n| ids[n].to_string());
                this_select.update(cx, |this, cx| {
                    this.close_default_shell_menu(&select_id, cx);
                    if window.last_input_was_keyboard() {
                        this.restore_focus(window, cx);
                    }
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
        self.focus_popup(window, cx);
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
        self.focused = if self.focused.as_deref() == Some(project_id) {
            None
        } else {
            Some(project_id.to_string())
        };
        cx.notify();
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
                    icon: Icon::Plus,
                    label: t("sidebar.new_bare_session").into(),
                    on_click: std::rc::Rc::new(move |_, cx| {
                        sessions::begin_bare(&bare_id, cx);
                        bare_this.update(cx, |this, cx| this.show_project(&bare_id, cx));
                    }),
                },
                MenuItem {
                    id: "project-menu-focus".into(),
                    disabled: false,
                    icon: Icon::Eye,
                    label: t(if self.focused.as_deref() == Some(id.as_str()) {
                        "sidebar.unfocus"
                    } else {
                        "sidebar.focus"
                    })
                    .into(),
                    on_click: std::rc::Rc::new(move |_, cx| {
                        focus_this.update(cx, |this, cx| this.toggle_focus(&focus_id, cx));
                    }),
                },
                MenuItem {
                    id: "project-menu-isolate".into(),
                    disabled: false,
                    icon: if menu.isolated {
                        Icon::LockOpen
                    } else {
                        Icon::Lock
                    },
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
                    icon: Icon::Pencil,
                    label: t("sidebar.rename").into(),
                    on_click: std::rc::Rc::new(move |_, cx| {
                        let project = projects.read(cx).get(&rename_id).cloned();
                        if let Some(project) = project {
                            project_rename::open(&project, cx);
                        }
                    }),
                },
            ],
            move |window, cx| {
                close.update(cx, |this, cx| {
                    this.close_project_menu(cx);
                    if this.menu_focus.contains_focused(window, cx) {
                        this.restore_focus(window, cx);
                    }
                })
            },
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
            .track_focus(&self.menu_focus)
            .map(keep_focus)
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
            pressable(div().id(id))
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
            .track_focus(&self.menu_focus)
            .map(keep_focus)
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
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.close_shell_menu(cx);
                        this.keep_keyboard(window, cx);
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
                        .on_click(cx.listener(move |this, _, window, cx| {
                            this.close_shell_menu(cx);
                            this.keep_keyboard(window, cx);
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
                    this.focused = None;
                    this.stores.projects.update(cx, |p, cx| {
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

    fn commands_section(&self, project: &Project, cx: &mut Context<Self>) -> gpui::Div {
        let pid = project.id.clone();
        let open = self.commands_open(&pid);
        let detected = self
            .stores
            .projects
            .read(cx)
            .detected
            .get(&pid)
            .cloned()
            .unwrap_or_default();
        let custom = project.commands.clone();

        let tool = |id: String, glyph: Icon| icon_button(id, glyph, 20.0, 12.0);
        let label = |text: String| {
            div()
                .flex_1()
                .min_w_0()
                .truncate()
                .text_size(px(12.5))
                .text_color(theme::text())
                .child(text)
        };
        let command_row = |id: String| pressable(row(id, false)).ml(px(12.0)).cursor_pointer();

        let toggle_id = pid.clone();
        let add_id = pid.clone();
        let restore = (open && !project.hidden_detected.is_empty()).then(|| {
            let restore_pid = pid.clone();
            tool(format!("commands-restore-{pid}"), Icon::Undo)
                .tooltip(tooltip(t("commands.restore_tooltip")))
                .on_click(cx.listener(move |this, _, window, cx| {
                    this.keep_keyboard(window, cx);
                    this.stores
                        .projects
                        .update(cx, |p, cx| p.restore_detected(&restore_pid, cx));
                }))
        });
        let shell_picker = open.then(|| self.default_shell_picker(project, cx));
        let chevron = fold_chevron(11.0, format!("commands-chevron-{pid}"), None, open);
        let header = div()
            .id(gpui::SharedString::from(format!("commands-header-{pid}")))
            .flex()
            .items_center()
            .h(px(ROW_H))
            .px(px(6.0))
            .rounded(px(6.0))
            .hover(|s| s.bg(theme::hover()))
            .child(
                pressable(div().id(SharedString::from(format!("commands-toggle-{pid}"))))
                    .rounded(px(4.0))
                    .flex()
                    .flex_1()
                    .items_center()
                    .gap(px(6.0))
                    .h_full()
                    .cursor_pointer()
                    .text_size(px(11.0))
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
        if open {
            for (ix, d) in detected.into_iter().enumerate() {
                let (run_pid, del_pid, line) = (pid.clone(), pid.clone(), d.command);
                let del_label = d.label.clone();
                body = body.child(
                    command_row(format!("command-detected-{pid}-{ix}"))
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.show_project(&run_pid, cx);
                            sessions::begin_command(&run_pid, &line, None, cx);
                        }))
                        .child(icon(Icon::Play, px(12.0)).text_color(theme::text_muted()))
                        .child(label(d.label))
                        .child(
                            reveal(
                                tool(format!("command-detected-delete-{pid}-{ix}"), Icon::Trash),
                                false,
                            )
                            .on_click(cx.listener(
                                move |this, _, window, cx| {
                                    this.keep_keyboard(window, cx);
                                    cx.stop_propagation();
                                    this.stores.projects.update(cx, |p, cx| {
                                        p.hide_detected(&del_pid, &del_label, cx)
                                    });
                                },
                            )),
                        ),
                );
            }
            for c in custom {
                let (run_pid, edit_pid, del_pid) = (pid.clone(), pid.clone(), pid.clone());
                let (line, shell) = (c.command.clone(), c.shell.clone());
                let (del_id, cid) = (c.id.clone(), c.id.clone());
                let edited = c.clone();
                body = body.child(
                    command_row(format!("command-custom-{pid}-{cid}"))
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.show_project(&run_pid, cx);
                            sessions::begin_command(&run_pid, &line, shell.as_deref(), cx);
                        }))
                        .child(icon(Icon::Play, px(12.0)).text_color(theme::accent()))
                        .child(label(c.name))
                        .child(
                            reveal(tool(format!("command-edit-{cid}"), Icon::Pencil), false)
                                .on_click(cx.listener(move |_, _, _, cx| {
                                    cx.stop_propagation();
                                    command_editor::open(&edit_pid, Some(&edited), cx);
                                })),
                        )
                        .child(
                            reveal(tool(format!("command-delete-{cid}"), Icon::Trash), false)
                                .on_click(cx.listener(move |this, _, window, cx| {
                                    this.keep_keyboard(window, cx);
                                    cx.stop_propagation();
                                    this.stores.projects.update(cx, |p, cx| {
                                        p.delete_command(&del_pid, &del_id, cx)
                                    });
                                })),
                        ),
                );
            }
        }
        div().flex().flex_col().child(header).child(body)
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
        let open = self.folds.contains(&project.id);
        let name_matches = query.is_empty()
            || if project.is_global() {
                t("sidebar.global").to_lowercase().contains(query)
            } else {
                [project.display_name(), &project.name]
                    .iter()
                    .any(|n| n.to_lowercase().contains(query))
            };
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
        let on_sessions = self.route == Route::Sessions;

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
        let pages: Vec<(&str, &str)> = PAGES
            .into_iter()
            .filter(|(id, _)| *id != "commands" && shown(id))
            .collect();
        let commands = shown("commands").then(|| self.commands_section(project, cx));
        let pages_gap = if pages.is_empty() || (sessions.is_empty() && terminals.is_empty()) {
            0.0
        } else {
            GROUP_GAP
        };
        let chevron = fold_chevron(14.0, format!("fold-chevron-{}", project.id), None, open);
        let show_list = self.compact || child_match || open;
        let agents_badge = (!sessions.is_empty() && !show_list)
            .then(|| badge(sessions.len(), urgency_color(sessions.iter().map(|s| s.2))));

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
        let pinned = menu_open || context_open || selected;
        let keyboard_menu_anchor = Rc::new(Cell::new(gpui::Point::default()));
        let anchor_set = keyboard_menu_anchor.clone();
        let header = div()
            .id(gpui::SharedString::from(format!("header-{}", project.id)))
            .group(ROW_GROUP)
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
                gpui::canvas(
                    move |bounds, _, _| anchor_set.set(bounds.bottom_left()),
                    |_, _, _, _| {},
                )
                .absolute()
                .size_full(),
            )
            .child(
                pressable(div().id(SharedString::from(format!("chevron-{}", project.id))))
                    .rounded(px(4.0))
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
            .when(self.focused.as_deref() == Some(project.id.as_str()), |s| {
                s.child(
                    icon(Icon::Eye, px(12.0))
                        .mr(px(4.0))
                        .text_color(theme::text()),
                )
            })
            .when(!is_global && self.is_isolated(project), |s| {
                s.child(
                    icon(Icon::Lock, px(12.0))
                        .mr(px(4.0))
                        .text_color(theme::text_muted()),
                )
            })
            .child(
                pressable(div().id(SharedString::from(format!("project-{}", project.id))))
                    .rounded(px(4.0))
                    .flex()
                    .flex_1()
                    .min_w_0()
                    .items_center()
                    .gap(px(8.0))
                    .h_full()
                    .cursor_pointer()
                    .when(!is_global, |s| {
                        let menu_project = project.clone();
                        s.on_key_down(cx.listener(
                            move |this, e: &gpui::KeyDownEvent, window, cx| {
                                let key = &e.keystroke;
                                if key.key == "menu" || (key.key == "f10" && key.modifiers.shift) {
                                    cx.stop_propagation();
                                    this.open_project_menu(
                                        &menu_project,
                                        keyboard_menu_anchor.get(),
                                        window,
                                        cx,
                                    );
                                }
                            },
                        ))
                    })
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
                            .when(selected, |s| s.font_weight(gpui::FontWeight::SEMIBOLD))
                            .child(display_name),
                    )
                    .children(agents_badge),
            )
            .child(
                div()
                    .relative()
                    .flex()
                    .flex_none()
                    .items_center()
                    .h(px(24.0))
                    .child(
                        reveal(
                            icon_button(
                                format!("new-session-{}", project.id),
                                Icon::Plus,
                                24.0,
                                15.0,
                            ),
                            pinned,
                        )
                        .tooltip(tooltip(t("sidebar.new_session")))
                        .on_click(cx.listener(
                            move |this, event: &gpui::ClickEvent, _, cx| {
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
                            },
                        )),
                    )
                    .child(
                        reveal(
                            icon_button(
                                format!("new-terminal-{}", project.id),
                                Icon::ChevronDown,
                                24.0,
                                12.0,
                            ),
                            pinned,
                        )
                        .w(px(16.0))
                        .on_click(cx.listener(
                            move |this, e: &gpui::ClickEvent, window, cx| {
                                this.toggle_shell_menu(&menu_id, cx);
                                if e.is_keyboard() && this.shell_menu.is_some() {
                                    this.focus_popup(window, cx);
                                }
                            },
                        )),
                    )
                    .when(!is_global, |s| {
                        s.child(
                            reveal(
                                icon_button(
                                    format!("remove-project-{}", project.id),
                                    Icon::Trash,
                                    24.0,
                                    13.0,
                                ),
                                pinned,
                            )
                            .tooltip(tooltip(t("sidebar.remove_project.title")))
                            .on_click(cx.listener(
                                move |this, _, window, cx| {
                                    this.keep_keyboard(window, cx);
                                    this.remove_project(remove_id.clone(), cx)
                                },
                            )),
                        )
                    })
                    // Outside the revealed group: the open menu must outlive the row's hover.
                    .children(
                        self.shell_menu
                            .as_ref()
                            .filter(|_| menu_open)
                            .map(|m| self.shell_menu_popup(m, cx)),
                    ),
            );

        let mut list = if compact {
            div().flex().flex_col()
        } else {
            nested().pb(px(GROUP_GAP))
        }
        .flex_none();

        if !compact && !sessions.is_empty() {
            list = list.child(section_header(t("sidebar.agents")));
        }
        list = list.children(sessions.into_iter().map(|(id, name, status, worktree)| {
            let is_active = on_sessions && active.as_deref() == Some(id.as_str());
            row(format!("session-row-{id}"), is_active)
                .child(
                    open_area("session", &id, status_dot(status), name, cx)
                        .text_color(if status == SessionStatus::Exited {
                            theme::text_muted()
                        } else {
                            theme::text()
                        })
                        .when(worktree, |s| {
                            s.child(icon(Icon::Branch, px(12.0)).text_color(theme::text_muted()))
                        }),
                )
                .child(close_button("session", &id, is_active, cx))
        }));

        if !compact && !terminals.is_empty() {
            list = list.child(section_header(t("sidebar.terminals")));
        }
        list = list.children(terminals.into_iter().map(|(id, name)| {
            let is_active = on_sessions && active.as_deref() == Some(id.as_str());
            let glyph = icon(Icon::Terminal, px(13.0)).text_color(theme::text_muted());
            row(format!("terminal-row-{id}"), is_active)
                .child(open_area("terminal", &id, glyph, name, cx).text_color(theme::text()))
                .child(close_button("terminal", &id, is_active, cx))
        }));

        if !pages.is_empty() {
            let mut grid = div().flex().flex_col().pt(px(pages_gap));
            for pair in pages.chunks(2) {
                let mut line = div().flex().gap(px(2.0));
                for (page, label) in pair {
                    line = line.children(self.page_cell(&project.id, page, label, cx));
                }
                // Keeps a lone last page at column width.
                if pair.len() == 1 {
                    line = line.child(div().flex_1());
                }
                grid = grid.child(line);
            }
            list = list.child(grid);
        }
        let list = list.children(commands);

        let scope = self
            .block_focus
            .borrow_mut()
            .entry(project.id.clone())
            .or_insert_with(|| BlockFocus {
                scope: cx.focus_handle(),
                index: 0,
            })
            .scope
            .clone();
        Some(
            div()
                .track_focus(&scope)
                .map(keep_focus)
                .flex()
                .flex_col()
                .when(!compact, |s| s.child(header))
                .when(show_list, |s| s.child(list))
                .into_any_element(),
        )
    }
}

impl Sidebar {
    fn page_cell(
        &self,
        project_id: &str,
        page: &str,
        label: &str,
        cx: &mut Context<Self>,
    ) -> Option<gpui::Stateful<gpui::Div>> {
        let (glyph, route) = page_target(page, project_id)?;
        let active = match (&self.route, &route) {
            (Route::DocPreview(open, _), Route::Docs(id)) => open == id,
            (current, target) => current == target,
        };
        let changes = if page == "git" {
            self.stores.git.read(cx).count(project_id)
        } else {
            0
        };
        // Claude settings belong to no project, so opening them keeps the selection.
        let select = (route != Route::ClaudeSettings).then(|| project_id.to_string());
        Some(
            pressable(row(format!("{page}-{project_id}"), active))
                .flex_1()
                .min_w_0()
                .cursor_pointer()
                .on_click(cx.listener(move |this, _, _, cx| {
                    if let Some(id) = &select {
                        this.stores.projects.update(cx, |p, cx| p.select(id, cx));
                    }
                    cx.emit(Navigate(route.clone()));
                }))
                .child(icon(glyph, px(13.0)).text_color(theme::text_muted()))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .truncate()
                        .text_size(px(12.5))
                        .text_color(theme::text())
                        .child(t(label)),
                )
                .when(changes > 0, |s| s.child(badge(changes, theme::accent()))),
        )
    }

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
                                        .text_size(px(12.0))
                                        .font_weight(gpui::FontWeight::SEMIBOLD)
                                        .text_color(theme::text_muted())
                                        .child(t("sidebar.modify")),
                                ),
                        )
                        .child(
                            icon_button("new-modify-session", Icon::Plus, 24.0, 15.0)
                                .tooltip(tooltip(t("sidebar.new_session")))
                                .on_click(cx.listener(|_, _, _, cx| {
                                    cx.emit(Navigate(Route::Sessions));
                                    sessions::begin_modify(cx);
                                })),
                        ),
                )
                .child(
                    nested()
                        .when_some(update, |s, tag| {
                            s.child(
                                pressable(row("upstream-update-available", false))
                                    .cursor_pointer()
                                    .text_size(px(12.0))
                                    .text_color(theme::warning())
                                    .on_click(
                                        cx.listener(|_, _, _, cx| {
                                            cx.emit(Navigate(Route::Settings))
                                        }),
                                    )
                                    .child(t_args(
                                        "selfbuild.upstream.available",
                                        &[("tag", &tag)],
                                    )),
                            )
                        })
                        .children(rows.into_iter().map(|(id, name, status)| {
                            let review_id = id.clone();
                            let is_active = on_sessions && active.as_deref() == Some(id.as_str());
                            row(format!("modify-row-{id}"), is_active)
                                .gap(px(0.0))
                                .child(
                                    open_area("modify", &id, status_dot(status), name, cx)
                                        .text_color(if status == SessionStatus::Exited {
                                            theme::text_muted()
                                        } else {
                                            theme::text()
                                        }),
                                )
                                .child(
                                    reveal(
                                        icon_button(
                                            format!("review-modify-{id}"),
                                            Icon::Branch,
                                            20.0,
                                            13.0,
                                        ),
                                        is_active,
                                    )
                                    .tooltip(tooltip(t("sidebar.review")))
                                    .on_click(cx.listener(
                                        move |_, _, _, cx| {
                                            cx.emit(Navigate(Route::Review(review_id.clone())));
                                        },
                                    )),
                                )
                                .child(close_button("modify", &id, is_active, cx))
                        })),
                )
                .into_any_element(),
        )
    }
}

impl Render for Sidebar {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let search_focused = self.search.focus_handle(cx).is_focused(window);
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
        if self
            .focused
            .as_ref()
            .is_some_and(|f| !projects.iter().any(|p| &p.id == f))
        {
            self.focused = None;
        }
        let mut blocks = Vec::new();
        for p in projects
            .iter()
            .filter(|p| p.is_global() || self.focused.as_deref().is_none_or(|f| f == p.id.as_str()))
        {
            if let Some(block) = self.project_block(p, &query, cx) {
                if let Some(entry) = self.block_focus.borrow_mut().get_mut(&p.id) {
                    entry.index = usize::from(modify.is_some()) + blocks.len();
                }
                blocks.push(block);
            }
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
            .track_focus(&self.focus_scope)
            .tab_stop(false)
            .capture_key_down(cx.listener(Self::on_key_capture))
            .on_key_down(cx.listener(Self::on_key))
            // A click on blank space must not take the keyboard from the terminal.
            .map(keep_focus)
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
                    .h(px(40.0))
                    .pl(px(14.0))
                    .pr(px(10.0))
                    .child(
                        div()
                            .text_size(px(12.0))
                            .font_weight(gpui::FontWeight::SEMIBOLD)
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
                                    icon_button("pages-toggle", Icon::Eye, 26.0, 15.0)
                                        .when(self.pages_menu, |s| s.bg(theme::accent_soft()))
                                        .when(!self.pages_menu, |s| {
                                            s.tooltip(tooltip(t("sidebar.pages.title")))
                                        })
                                        .on_click(cx.listener(
                                            |this, e: &gpui::ClickEvent, window, cx| {
                                                this.toggle_pages_menu(cx);
                                                if e.is_keyboard() && this.pages_menu {
                                                    this.focus_popup(window, cx);
                                                }
                                            },
                                        )),
                                )
                            })
                            .child(
                                icon_button("compact-toggle", Icon::Rows, 26.0, 15.0)
                                    .when(self.compact, |s| s.bg(theme::accent_soft()))
                                    .tooltip(tooltip(t("sidebar.compact")))
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.compact = !this.compact;
                                        cx.notify();
                                    })),
                            )
                            .child(
                                icon_button("add-project", Icon::FolderPlus, 26.0, 15.0)
                                    .tooltip(tooltip(t("sidebar.add_project")))
                                    .on_click(cx.listener(|this, _, _, cx| this.add_project(cx))),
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
                        .border_color(if search_focused {
                            theme::text_muted()
                        } else {
                            theme::border_subtle()
                        })
                        .bg(theme::hover_soft())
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
                    .flex_none()
                    .border_t_1()
                    .border_color(theme::border_subtle())
                    .child(
                        pressable(div().id("sidebar-footer"))
                            .flex()
                            .items_center()
                            .justify_center()
                            .gap(px(4.0))
                            .h(px(32.0))
                            .text_size(px(11.0))
                            .text_color(theme::text_muted())
                            .cursor_pointer()
                            .hover(|s| s.text_color(theme::text()))
                            .on_click(|_, _, cx| cx.open_url(REPO_URL))
                            .child(t("sidebar.made_with"))
                            .child(icon(Icon::Heart, px(11.0)).text_color(theme::error()))
                            .child(t("sidebar.made_by")),
                    ),
            )
    }
}
