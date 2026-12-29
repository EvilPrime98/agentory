//! Git page: a VS Code style Source Control view of the project's repo. Changed files in three
//! groups (staged, changes, conflicts) on the left with a commit box, the unified diff of the
//! selected file on the right, and the branch with sync in the header.
//!
//! State comes from `git status`, polled while the page is open: git itself skips what
//! `.gitignore` ignores, so build directories do not cause refreshes.

use std::collections::{HashMap, HashSet};
use std::future::Future;
use std::path::PathBuf;
use std::time::Duration;

use gpui::{
    AnyElement, Context, Entity, EventEmitter, FocusHandle, InteractiveElement, IntoElement,
    MouseButton, MouseDownEvent, ParentElement, Pixels, Point, Render, Rgba, ScrollHandle,
    SharedString, StatefulInteractiveElement, Styled, Subscription, Window, div, prelude::*, px,
};

use super::skills::{icon_button, muted_note};
use crate::backend::git::{
    self, Attempt, Branch, Change, ChangeKind, Commit, DiffLine, LineKind, Stash, Status,
};
use crate::i18n::{t, t_args, t_n};
use crate::route::{GoBack, Navigate};
use crate::runtime;
use crate::state::Stores;
use crate::ui::components::button::{ButtonVariant, button, small_button};
use crate::ui::components::context_menu::{MenuItem, context_menu};
use crate::ui::components::scrollbar::Scrollbar;
use crate::ui::components::spinner::spinner_line;
use crate::ui::components::text_area::{TextArea, TextAreaEvent};
use crate::ui::components::text_input::{TextInput, TextInputEvent};
use crate::ui::confirm::{self, ConfirmOptions};
use crate::ui::icons::{Icon, icon};
use crate::ui::{theme, toast};

/// How often the status is re-read while the page is open.
const POLL: Duration = Duration::from_secs(3);
/// Diff lines drawn; a bigger diff is cut with a note.
pub(super) const MAX_DIFF_LINES: usize = 3000;
const LEFT_PANE_W: f32 = 340.0;
const DIFF_ROW_H: f32 = 18.0;
const DIFF_FONT_SIZE: f32 = 12.0;
const DIFF_OVERSCAN: usize = 8;
const DIFF_GUTTER_W: f32 = 44.0 * 2.0 + 14.0 + 8.0;

enum Repo {
    Loading,
    Missing,
    Ready,
    Failed(String),
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Group {
    Staged,
    Changes,
    Conflicts,
}

impl Group {
    fn key(self) -> &'static str {
        match self {
            Self::Staged => "staged",
            Self::Changes => "changes",
            Self::Conflicts => "conflicts",
        }
    }
}

#[derive(Clone, PartialEq, Eq)]
struct Pick {
    path: String,
    group: Group,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum View {
    Changes,
    History,
}

/// The output of the last failed git command.
struct Failure {
    op: String,
    output: String,
}

struct IgnoreMenu {
    position: Point<Pixels>,
    path: String,
    group: Group,
    enabled: bool,
}

pub struct GitPage {
    ignore_menu: Option<IgnoreMenu>,
    menu_focus: FocusHandle,
    changes_bar: Scrollbar,
    stores: Stores,
    project_id: String,
    repo: Repo,
    root: Option<PathBuf>,
    scope: String,
    status: Status,
    expanded_dirs: HashSet<String>,
    dir_files: HashMap<String, Vec<Change>>,
    pick: Option<Pick>,
    diff: Vec<DiffLine>,
    diff_hidden: usize,
    /// Bumped per diff request so a slow, stale answer is dropped.
    diff_gen: u64,
    diff_scroll: ScrollHandle,
    message: Entity<TextArea>,
    stashes: Vec<Stash>,
    stashes_open: bool,
    stash_input: Entity<TextInput>,
    /// The branch dropdown is open.
    branch_open: bool,
    branches: Vec<Branch>,
    /// The dropdown shows the new-branch name input.
    creating: bool,
    branch_input: Entity<TextInput>,
    /// A local command (stage, commit, discard…) is running.
    busy: bool,
    /// A fetch or sync is running.
    net_busy: bool,
    refreshing: bool,
    /// A refresh was asked for while one was running: run another when it ends.
    refresh_again: bool,
    failure: Option<Failure>,
    failure_open: bool,
    view: View,
    commits: Vec<Commit>,
    commits_more: bool,
    commits_loading: bool,
    commits_error: Option<String>,
    log_gen: u64,
    commit: Option<Commit>,
    commit_message: String,
    commit_files: Vec<Change>,
    commit_file: Option<usize>,
    commit_gen: u64,
    _subs: Vec<Subscription>,
}

impl EventEmitter<Navigate> for GitPage {}
impl EventEmitter<GoBack> for GitPage {}

type DirFiles = HashMap<String, Vec<Change>>;
type Loaded = Option<(PathBuf, String, Status, DirFiles, Vec<Stash>)>;

async fn load(
    path: PathBuf,
    expanded_dirs: HashSet<String>,
    show_stashes: bool,
) -> Result<Loaded, String> {
    let Some((root, scope)) = git::repo_root(&path).await? else {
        return Ok(None);
    };
    let status = git::status(&root, &scope).await?;
    let mut dirs = DirFiles::new();
    for c in &status.unstaged {
        if expanded_dirs.contains(&c.path) {
            let files = git::untracked_files(&root, &c.path).await?;
            dirs.insert(c.path.clone(), files);
        }
    }
    let stashes = if show_stashes {
        git::stash_list(&root).await.unwrap_or_default()
    } else {
        Vec::new()
    };
    Ok(Some((root, scope, status, dirs, stashes)))
}

/// Rows rendered per change group; the group header still shows the true total.
const MAX_ROWS: usize = 1000;

fn overflow_note(total: usize) -> Option<AnyElement> {
    (total > MAX_ROWS).then(|| {
        let n = (total - MAX_ROWS).to_string();
        muted_note(t_args("git.more_hidden", &[("count", &n)]).into()).into_any_element()
    })
}

fn row_label(path: &str, base: &str) -> (String, String) {
    let trimmed = path.strip_suffix('/').unwrap_or(path);
    let start = trimmed.rfind('/').map_or(0, |i| i + 1);
    let dir = trimmed[..start].trim_end_matches('/');
    let dir = match dir.strip_prefix(base) {
        Some(rest) if !base.is_empty() && (rest.is_empty() || rest.starts_with('/')) => {
            rest.trim_start_matches('/')
        }
        _ => dir,
    };
    (dir.to_string(), path[start..].to_string())
}

fn kind_color(kind: ChangeKind) -> Rgba {
    match kind {
        ChangeKind::Modified => theme::warning(),
        ChangeKind::Added | ChangeKind::Untracked => theme::success(),
        ChangeKind::Deleted | ChangeKind::Conflicted => theme::error(),
        ChangeKind::Renamed => theme::accent(),
    }
}

pub(super) fn tint(color: Rgba) -> Rgba {
    Rgba {
        alpha: 0.14,
        ..color
    }
}

impl GitPage {
    pub fn new(stores: Stores, project_id: String, cx: &mut Context<Self>) -> Self {
        let message = cx.new(TextArea::new);
        let stash_input = cx.new(|cx| TextInput::new(t("git.stash.placeholder"), cx));
        let branch_input = cx.new(|cx| TextInput::new(t("git.branch.name_placeholder"), cx));
        let mut show_stashes = stores.prefs.read(cx).prefs.show_stashes;
        let subs = vec![
            cx.observe(&stores.prefs, move |this: &mut Self, prefs, cx| {
                let show = prefs.read(cx).prefs.show_stashes;
                if std::mem::replace(&mut show_stashes, show) != show {
                    this.refresh(cx);
                    cx.notify();
                }
            }),
            cx.subscribe(&message, |this, _, ev: &TextAreaEvent, cx| {
                if matches!(ev, TextAreaEvent::Submit) {
                    this.commit(cx);
                }
            }),
            cx.subscribe(&stash_input, |this, _, ev: &TextInputEvent, cx| {
                if matches!(ev, TextInputEvent::Submit) {
                    this.stash_push(cx);
                }
            }),
            cx.subscribe(&branch_input, |this, _, ev: &TextInputEvent, cx| match ev {
                TextInputEvent::Submit => this.create_branch(cx),
                TextInputEvent::Cancel => this.close_branches(cx),
                TextInputEvent::Changed => {}
            }),
        ];
        let mut this = Self {
            ignore_menu: None,
            menu_focus: cx.focus_handle(),
            changes_bar: Scrollbar::new(),
            stores,
            project_id,
            repo: Repo::Loading,
            root: None,
            scope: String::new(),
            status: Status::default(),
            expanded_dirs: HashSet::new(),
            dir_files: HashMap::new(),
            pick: None,
            diff: Vec::new(),
            diff_hidden: 0,
            diff_gen: 0,
            diff_scroll: ScrollHandle::new(),
            message,
            stashes: Vec::new(),
            stashes_open: true,
            stash_input,
            branch_open: false,
            branches: Vec::new(),
            creating: false,
            branch_input,
            busy: false,
            net_busy: false,
            refreshing: false,
            refresh_again: false,
            failure: None,
            failure_open: false,
            view: View::Changes,
            commits: Vec::new(),
            commits_more: false,
            commits_loading: false,
            commits_error: None,
            log_gen: 0,
            commit: None,
            commit_message: String::new(),
            commit_files: Vec::new(),
            commit_file: None,
            commit_gen: 0,
            _subs: subs,
        };
        this.refresh(cx);
        cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(POLL).await;
                let alive = this.update(cx, |this, cx| {
                    if !this.busy && !this.net_busy {
                        this.refresh(cx);
                    }
                });
                if alive.is_err() {
                    break;
                }
            }
        })
        .detach();
        this
    }

    fn show_stashes(&self, cx: &gpui::App) -> bool {
        self.stores.prefs.read(cx).prefs.show_stashes
    }

    // ---- loading -----------------------------------------------------------------------------

    fn refresh(&mut self, cx: &mut Context<Self>) {
        if self.refreshing {
            self.refresh_again = true;
            return;
        }
        let Some(path) = self.stores.projects.read(cx).path_of(&self.project_id) else {
            return;
        };
        self.refreshing = true;
        let show_stashes = self.show_stashes(cx);
        let expanded = self.expanded_dirs.clone();
        cx.spawn(async move |this, cx| {
            let result = runtime::run(load(path, expanded, show_stashes)).await;
            this.update(cx, |this, cx| {
                this.refreshing = false;
                this.apply(result, cx);
                if std::mem::take(&mut this.refresh_again) {
                    this.refresh(cx);
                }
            })
            .ok();
        })
        .detach();
    }

    fn apply(&mut self, result: Result<Loaded, String>, cx: &mut Context<Self>) {
        match result {
            Ok(None) => {
                let changed = !matches!(self.repo, Repo::Missing);
                self.repo = Repo::Missing;
                self.root = None;
                self.scope.clear();
                self.status = Status::default();
                self.expanded_dirs.clear();
                self.dir_files.clear();
                self.stashes.clear();
                self.pick = None;
                self.diff.clear();
                self.set_badge(0, cx);
                if changed {
                    cx.notify();
                }
            }
            Ok(Some((root, scope, status, dirs, stashes))) => {
                let first = !matches!(self.repo, Repo::Ready);
                self.repo = Repo::Ready;
                self.root = Some(root);
                self.scope = scope;
                if stashes != self.stashes {
                    self.stashes = stashes;
                    cx.notify();
                }
                let changed = first || status != self.status || dirs != self.dir_files;
                if changed {
                    self.set_badge(status.total(), cx);
                    self.status = status;
                    self.dir_files = dirs;
                    self.follow_pick();
                    cx.notify();
                }
                // The same status can hide new edits to the selected file.
                self.load_diff(cx);
            }
            Err(e) => {
                tracing::warn!("git status failed: {e}");
                // A passing hiccup (index lock) must not replace a page that was working.
                if matches!(self.repo, Repo::Loading | Repo::Failed(_)) {
                    self.repo = Repo::Failed(e);
                    cx.notify();
                }
            }
        }
    }

    fn set_badge(&self, count: usize, cx: &mut Context<Self>) {
        let id = self.project_id.clone();
        self.stores
            .git
            .update(cx, |g, cx| g.set_count(&id, count, cx));
    }

    fn list(&self, group: Group) -> &[Change] {
        match group {
            Group::Staged => &self.status.staged,
            Group::Changes => &self.status.unstaged,
            Group::Conflicts => &self.status.conflicts,
        }
    }

    fn change_of(&self, pick: &Pick) -> Option<&Change> {
        let inside = self
            .dir_files
            .values()
            .flatten()
            .filter(|_| pick.group == Group::Changes);
        self.list(pick.group)
            .iter()
            .chain(inside)
            .find(|c| c.path == pick.path)
    }

    fn toggle_dir(&mut self, path: String, cx: &mut Context<Self>) {
        if self.expanded_dirs.remove(&path) {
            self.dir_files.remove(&path);
            let hidden = self.pick.as_ref().is_some_and(|p| {
                p.group == Group::Changes && p.path != path && p.path.starts_with(&path)
            });
            if hidden {
                self.pick = None;
                self.clear_diff();
            }
        } else {
            self.expanded_dirs.insert(path);
            self.refresh(cx);
        }
        cx.notify();
    }

    /// Keep the selection on its file after the lists changed: the file may have moved to another
    /// group (just staged), or be gone (just committed).
    fn follow_pick(&mut self) {
        let Some(pick) = self.pick.clone() else {
            return;
        };
        if self.change_of(&pick).is_some() {
            return;
        }
        let moved = [Group::Staged, Group::Changes, Group::Conflicts]
            .into_iter()
            .find(|g| self.list(*g).iter().any(|c| c.path == pick.path));
        match moved {
            Some(group) => {
                self.pick = Some(Pick {
                    path: pick.path,
                    group,
                })
            }
            None => {
                self.pick = None;
                self.diff.clear();
                self.diff_hidden = 0;
            }
        }
    }

    fn select(&mut self, pick: Pick, cx: &mut Context<Self>) {
        if self.pick.as_ref() == Some(&pick) {
            return;
        }
        self.pick = Some(pick);
        self.diff.clear();
        self.diff_hidden = 0;
        self.diff_scroll.set_offset(Point::default());
        self.load_diff(cx);
        cx.notify();
    }

    fn load_diff(&mut self, cx: &mut Context<Self>) {
        if self.view != View::Changes {
            return;
        }
        let (Some(root), Some(pick)) = (self.root.clone(), self.pick.clone()) else {
            return;
        };
        let Some(change) = self.change_of(&pick).cloned() else {
            return;
        };
        self.diff_gen += 1;
        let generation = self.diff_gen;
        let staged = pick.group == Group::Staged;
        cx.spawn(async move |this, cx| {
            let text =
                runtime::run(async move { git::file_diff(&root, &change, staged).await }).await;
            this.update(cx, |this, cx| {
                if this.diff_gen != generation {
                    return;
                }
                this.set_diff(text, cx);
            })
            .ok();
        })
        .detach();
    }

    fn set_diff(&mut self, text: Result<String, String>, cx: &mut Context<Self>) {
        let mut lines = match text {
            Ok(text) => git::parse_diff(&text),
            Err(e) => vec![DiffLine {
                kind: LineKind::Note,
                old: None,
                new: None,
                text: e,
            }],
        };
        let hidden = lines.len().saturating_sub(MAX_DIFF_LINES);
        lines.truncate(MAX_DIFF_LINES);
        if lines != self.diff || hidden != self.diff_hidden {
            self.diff = lines;
            self.diff_hidden = hidden;
            cx.notify();
        }
    }

    fn clear_diff(&mut self) {
        self.diff_gen += 1;
        self.diff.clear();
        self.diff_hidden = 0;
        self.diff_scroll.set_offset(Point::default());
    }

    fn set_view(&mut self, view: View, cx: &mut Context<Self>) {
        if self.view == view {
            return;
        }
        self.view = view;
        self.clear_diff();
        match view {
            View::Changes => self.load_diff(cx),
            View::History => self.load_log(true, cx),
        }
        cx.notify();
    }

    fn load_log(&mut self, reset: bool, cx: &mut Context<Self>) {
        let Some(root) = self.root.clone() else {
            return;
        };
        if self.commits_loading && !reset {
            return;
        }
        let skip = if reset { 0 } else { self.commits.len() };
        self.log_gen += 1;
        let generation = self.log_gen;
        self.commits_loading = true;
        cx.notify();
        cx.spawn(async move |this, cx| {
            let result = runtime::run(async move { git::log(&root, skip).await }).await;
            this.update(cx, |this, cx| {
                if this.log_gen != generation {
                    return;
                }
                this.commits_loading = false;
                match result {
                    Ok(page) => {
                        this.commits_error = None;
                        this.commits_more = page.len() == git::LOG_PAGE;
                        if reset {
                            this.commits = page;
                            let gone = this
                                .commit
                                .as_ref()
                                .is_some_and(|c| !this.commits.iter().any(|x| x.hash == c.hash));
                            if gone {
                                this.commit = None;
                                this.commit_files.clear();
                                this.commit_file = None;
                                this.clear_diff();
                            }
                        } else {
                            this.commits.extend(page);
                        }
                    }
                    Err(e) => this.commits_error = Some(e),
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    fn select_commit(&mut self, commit: Commit, cx: &mut Context<Self>) {
        if self.commit.as_ref() == Some(&commit) {
            return;
        }
        let Some(root) = self.root.clone() else {
            return;
        };
        self.commit_gen += 1;
        let generation = self.commit_gen;
        let hash = commit.hash.clone();
        self.commit = Some(commit);
        self.commit_message.clear();
        self.commit_files.clear();
        self.commit_file = None;
        self.clear_diff();
        cx.notify();
        cx.spawn(async move |this, cx| {
            let result = runtime::run(async move { git::commit_detail(&root, &hash).await }).await;
            this.update(cx, |this, cx| {
                if this.commit_gen != generation {
                    return;
                }
                match result {
                    Ok((message, files)) => {
                        this.commit_message = message;
                        this.commit_files = files;
                        if !this.commit_files.is_empty() {
                            this.select_commit_file(0, cx);
                        }
                    }
                    Err(e) => this.commit_message = e,
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    fn select_commit_file(&mut self, index: usize, cx: &mut Context<Self>) {
        let (Some(root), Some(commit), Some(change)) = (
            self.root.clone(),
            self.commit.clone(),
            self.commit_files.get(index).cloned(),
        ) else {
            return;
        };
        self.commit_file = Some(index);
        self.clear_diff();
        let generation = self.diff_gen;
        cx.notify();
        cx.spawn(async move |this, cx| {
            let text =
                runtime::run(
                    async move { git::commit_file_diff(&root, &commit.hash, &change).await },
                )
                .await;
            this.update(cx, |this, cx| {
                if this.diff_gen == generation {
                    this.set_diff(text, cx);
                }
            })
            .ok();
        })
        .detach();
    }

    // ---- commands ----------------------------------------------------------------------------

    /// Run a git command off the UI thread, then refresh. A failure becomes a toast plus the
    /// expandable output under the header.
    fn op<F, Fut>(
        &mut self,
        attempt: Attempt,
        net: bool,
        clear_message: bool,
        cx: &mut Context<Self>,
        f: F,
    ) where
        F: FnOnce(PathBuf) -> Fut,
        Fut: Future<Output = Result<(), String>> + Send + 'static,
    {
        self.op_notify(attempt, None, net, clear_message, cx, f);
    }

    fn op_notify<F, Fut>(
        &mut self,
        attempt: Attempt,
        success: Option<String>,
        net: bool,
        clear_message: bool,
        cx: &mut Context<Self>,
        f: F,
    ) where
        F: FnOnce(PathBuf) -> Fut,
        Fut: Future<Output = Result<(), String>> + Send + 'static,
    {
        let Some(root) = self.root.clone() else {
            return;
        };
        if if net { self.net_busy } else { self.busy } {
            return;
        }
        if net {
            self.net_busy = true;
        } else {
            self.busy = true;
        }
        self.failure = None;
        cx.notify();
        let fut = f(root.clone());
        let Attempt { label, facts } = attempt;
        cx.spawn(async move |this, cx| {
            let result =
                runtime::run(async move { git::with_context(fut.await, &root, &facts).await })
                    .await;
            this.update(cx, |this, cx| {
                if net {
                    this.net_busy = false;
                } else {
                    this.busy = false;
                }
                match result {
                    Ok(()) => {
                        if this.view == View::History {
                            this.load_log(true, cx);
                        }
                        if let Some(text) = success {
                            toast::success(cx, text);
                        }
                        if clear_message {
                            this.message.update(cx, |m, cx| m.set_value("", cx));
                        }
                    }
                    Err((output, context)) => {
                        let text = t_args("git.failed", &[("op", &label)]);
                        let detail = format!("{}\n\n{context}", git::clip(&output));
                        toast::error_detail(cx, text, &detail);
                        this.failure = Some(Failure { op: label, output });
                        this.failure_open = false;
                    }
                }
                this.refresh(cx);
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    fn current_branch(&self) -> String {
        self.status
            .branch
            .clone()
            .unwrap_or_else(|| "detached HEAD".into())
    }

    fn paths_of(change: &Change) -> Vec<String> {
        let mut paths = vec![change.path.clone()];
        paths.extend(change.from.clone());
        paths
    }

    fn stage(&mut self, paths: Vec<String>, cx: &mut Context<Self>) {
        let attempt = Attempt::new(t("git.stage"))
            .fact("Command", "git add")
            .fact("Files", paths.join(", "));
        self.op(attempt, false, false, cx, move |root| async move {
            git::stage(&root, &paths).await
        });
    }

    fn stage_all(&mut self, cx: &mut Context<Self>) {
        let scope = self.scope.clone();
        let attempt = Attempt::new(t("git.stage_all"))
            .fact("Command", "git add -A")
            .fact("Files", git::spec(&scope));
        self.op(attempt, false, false, cx, move |root| async move {
            git::stage_everything(&root, &scope).await
        });
    }

    fn unstage(&mut self, paths: Vec<String>, cx: &mut Context<Self>) {
        let attempt = Attempt::new(t("git.unstage"))
            .fact("Command", "git restore --staged")
            .fact("Files", paths.join(", "));
        self.op(attempt, false, false, cx, move |root| async move {
            git::unstage(&root, &paths).await
        });
    }

    fn unstage_all(&mut self, cx: &mut Context<Self>) {
        let scope = self.scope.clone();
        let attempt = Attempt::new(t("git.unstage_all"))
            .fact("Command", "git restore --staged")
            .fact("Files", git::spec(&scope));
        self.op(attempt, false, false, cx, move |root| async move {
            git::unstage_everything(&root, &scope).await
        });
    }

    fn ignore(&mut self, rule: String, cx: &mut Context<Self>) {
        let attempt = Attempt::new(t("git.ignore"))
            .fact("Action", "add to .gitignore")
            .fact("Rule", rule.as_str());
        self.op(attempt, false, false, cx, move |root| async move {
            git::ignore(&root, &rule).await
        });
    }

    fn close_ignore_menu(&mut self, cx: &mut Context<Self>) {
        if self.ignore_menu.take().is_some() {
            cx.notify();
        }
    }

    fn ignore_menu_popup(&self, menu: &IgnoreMenu, cx: &mut Context<Self>) -> AnyElement {
        let page = cx.entity();
        let close = page.clone();
        let name = menu
            .path
            .rsplit('/')
            .next()
            .unwrap_or(&menu.path)
            .to_string();
        let enabled = menu.enabled;
        let mut items = Vec::new();
        let exact = format!("/{}", menu.path);
        let p = page.clone();
        items.push(MenuItem {
            id: "git-ignore-exact".into(),
            icon: Some(Icon::Eye),
            disabled: !enabled,
            label: t_args("git.ignore.file", &[("name", &name)]).into(),
            on_click: std::rc::Rc::new(move |_, cx| {
                let rule = exact.clone();
                p.update(cx, |this, cx| this.ignore(rule, cx));
            }),
        });
        let ext = name
            .rsplit_once('.')
            .map(|(_, e)| e)
            .filter(|e| !e.is_empty() && name.len() > e.len() + 1);
        if let Some(ext) = ext {
            let rule = format!("*.{ext}");
            items.push(MenuItem {
                id: "git-ignore-ext".into(),
                icon: Some(Icon::Eye),
                disabled: !enabled,
                label: t_args("git.ignore.ext", &[("ext", ext)]).into(),
                on_click: std::rc::Rc::new(move |_, cx| {
                    let rule = rule.clone();
                    page.update(cx, |this, cx| this.ignore(rule, cx));
                }),
            });
        }
        context_menu(
            menu.position,
            name.into(),
            &self.menu_focus,
            items,
            move |_, cx| close.update(cx, |this, cx| this.close_ignore_menu(cx)),
        )
    }

    fn ask_discard(&mut self, change: Change, cx: &mut Context<Self>) {
        let key = if change.kind == ChangeKind::Untracked {
            "git.discard.body_untracked"
        } else {
            "git.discard.body"
        };
        let options = ConfirmOptions::new(
            t("git.discard.title"),
            t_args(key, &[("path", &change.path)]),
        )
        .labels(t("git.discard"), t("common.cancel"));
        let page = cx.entity();
        confirm::ask(cx, options, move |answer, _, cx| {
            if answer == Some(true) {
                page.update(cx, |this, cx| {
                    let command = if change.kind == ChangeKind::Untracked {
                        "git clean -f -d"
                    } else {
                        "git restore"
                    };
                    let attempt = Attempt::new(t("git.discard"))
                        .fact("Command", command)
                        .fact("Files", change.path.as_str());
                    this.op(attempt, false, false, cx, move |root| async move {
                        git::discard(&root, &change).await
                    });
                });
            }
        });
    }

    fn ask_discard_all(&mut self, cx: &mut Context<Self>) {
        let count = self.status.unstaged.len();
        let options =
            ConfirmOptions::new(t("git.discard.title"), t_n("git.discard_all.body", count))
                .labels(t("git.discard_all"), t("common.cancel"));
        let page = cx.entity();
        confirm::ask(cx, options, move |answer, _, cx| {
            if answer == Some(true) {
                page.update(cx, |this, cx| {
                    let scope = this.scope.clone();
                    let attempt = Attempt::new(t("git.discard_all"))
                        .fact("Command", "git restore, then git clean -f -d")
                        .fact("Files", git::spec(&scope));
                    this.op(attempt, false, false, cx, move |root| async move {
                        git::discard_everything(&root, &scope).await
                    });
                });
            }
        });
    }

    fn commit(&mut self, cx: &mut Context<Self>) {
        if self.busy {
            return;
        }
        let message = self.message.read(cx).value().trim().to_string();
        if message.is_empty() {
            toast::invalid(cx, t("git.commit.empty"));
            return;
        }
        if !self.status.staged.is_empty() {
            self.run_commit(message, false, cx);
            return;
        }
        if self.status.unstaged.is_empty() {
            toast::invalid(cx, t("git.commit.nothing"));
            return;
        }
        // Like VS Code: with nothing staged, offer to commit everything.
        let options = ConfirmOptions::new(
            t("git.commit.stage_all.title"),
            t("git.commit.stage_all.body"),
        )
        .labels(t("git.commit.stage_all.confirm"), t("common.cancel"));
        let page = cx.entity();
        confirm::ask(cx, options, move |answer, _, cx| {
            if answer == Some(true) {
                page.update(cx, |this, cx| this.run_commit(message, true, cx));
            }
        });
    }

    fn run_commit(&mut self, message: String, stage_all: bool, cx: &mut Context<Self>) {
        let scope = self.scope.clone();
        let mut attempt = Attempt::new(t("git.commit"))
            .fact("Command", "git commit")
            .fact("Branch", self.current_branch())
            .fact("Commit message", message.as_str());
        if stage_all {
            attempt = attempt.fact("Stage all first", "yes");
        }
        self.op(attempt, false, true, cx, move |root| async move {
            if stage_all {
                git::stage_everything(&root, &scope).await?;
            }
            git::commit(&root, &message).await
        });
    }

    fn fetch(&mut self, cx: &mut Context<Self>) {
        let attempt = Attempt::new(t("git.fetch"))
            .fact("Command", "git fetch")
            .fact("Branch", self.current_branch());
        self.op(attempt, true, false, cx, |root| async move {
            git::fetch(&root).await
        });
    }

    fn sync(&mut self, cx: &mut Context<Self>) {
        let status = self.status.clone();
        let branch = self.current_branch();
        let attempt = Attempt::new(t("git.sync")).fact("Branch", branch.as_str());
        let attempt = if status.has_upstream {
            attempt
                .fact("Ahead", status.ahead.to_string())
                .fact("Behind", status.behind.to_string())
        } else {
            attempt.fact("Publishing to", format!("origin/{branch}"))
        };
        self.op_notify(
            attempt,
            Some(t("git.synced")),
            true,
            false,
            cx,
            move |root| async move { git::sync(&root, &status).await },
        );
    }

    // ---- branches and stashes ----------------------------------------------------------------

    fn toggle_branches(&mut self, cx: &mut Context<Self>) {
        if self.branch_open {
            self.close_branches(cx);
            return;
        }
        self.branch_open = true;
        self.creating = false;
        cx.notify();
        let Some(root) = self.root.clone() else {
            return;
        };
        cx.spawn(async move |this, cx| {
            let result = runtime::run(async move { git::branches(&root).await }).await;
            this.update(cx, |this, cx| {
                match result {
                    Ok(list) => this.branches = list,
                    Err(e) => tracing::warn!("git branches failed: {e}"),
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    fn close_branches(&mut self, cx: &mut Context<Self>) {
        self.branch_open = false;
        self.creating = false;
        self.branch_input.update(cx, |i, cx| i.set_value("", cx));
        cx.notify();
    }

    fn switch_branch(&mut self, name: String, cx: &mut Context<Self>) {
        self.close_branches(cx);
        let mut to = name.clone();
        if let Some(remote) = self
            .branches
            .iter()
            .find(|b| b.name == name)
            .and_then(|b| b.remote.as_deref())
        {
            to.push_str(&format!(" (remote-only, {remote}/{name})"));
        }
        let attempt = Attempt::new(t("git.branch.switch"))
            .fact("Command", format!("git switch {name}"))
            .fact("From branch", self.current_branch())
            .fact("To branch", to);
        self.op(attempt, false, false, cx, move |root| async move {
            git::switch(&root, &name).await
        });
    }

    fn create_branch(&mut self, cx: &mut Context<Self>) {
        let name = self.branch_input.read(cx).value().trim().to_string();
        if name.is_empty() {
            return;
        }
        self.close_branches(cx);
        let attempt = Attempt::new(t("git.branch.create"))
            .fact("Command", format!("git switch -c {name}"))
            .fact("From branch", self.current_branch())
            .fact("New branch", name.as_str());
        self.op(attempt, false, false, cx, move |root| async move {
            git::create_branch(&root, &name).await
        });
    }

    fn stash_push(&mut self, cx: &mut Context<Self>) {
        if self.status.total() == 0 {
            toast::invalid(cx, t("git.stash.nothing"));
            return;
        }
        let message = self.stash_input.read(cx).value().trim().to_string();
        self.stash_input.update(cx, |i, cx| i.set_value("", cx));
        let attempt = Attempt::new(t("git.stash"))
            .fact("Command", "git stash push -u")
            .fact("Branch", self.current_branch())
            .fact("Stash message", message.as_str());
        self.op(attempt, false, false, cx, move |root| async move {
            git::stash_push(&root, &message).await
        });
    }

    fn stash_attempt(&self, key: &str, verb: &str, index: usize) -> Attempt {
        let message = self.stashes.iter().find(|s| s.index == index);
        Attempt::new(t(key))
            .fact("Command", format!("git stash {verb} stash@{{{index}}}"))
            .fact("Branch", self.current_branch())
            .fact(
                "Stash message",
                message.map(|s| s.message.as_str()).unwrap_or_default(),
            )
    }

    fn stash_apply(&mut self, index: usize, cx: &mut Context<Self>) {
        let attempt = self.stash_attempt("git.stash.apply", "apply", index);
        self.op(attempt, false, false, cx, move |root| async move {
            git::stash_apply(&root, index).await
        });
    }

    fn stash_pop(&mut self, index: usize, cx: &mut Context<Self>) {
        let attempt = self.stash_attempt("git.stash.pop", "pop", index);
        self.op(attempt, false, false, cx, move |root| async move {
            git::stash_pop(&root, index).await
        });
    }

    fn ask_stash_drop(&mut self, stash: Stash, cx: &mut Context<Self>) {
        let options = ConfirmOptions::new(
            t("git.stash.drop.title"),
            t_args("git.stash.drop.body", &[("message", &stash.message)]),
        )
        .labels(t("git.stash.drop"), t("common.cancel"));
        let page = cx.entity();
        confirm::ask(cx, options, move |answer, _, cx| {
            if answer == Some(true) {
                page.update(cx, |this, cx| {
                    let attempt = this.stash_attempt("git.stash.drop", "drop", stash.index);
                    this.op(attempt, false, false, cx, move |root| async move {
                        git::stash_drop(&root, stash.index).await
                    });
                });
            }
        });
    }

    fn init_repo(&mut self, cx: &mut Context<Self>) {
        let Some(path) = self.stores.projects.read(cx).path_of(&self.project_id) else {
            return;
        };
        if self.busy {
            return;
        }
        self.busy = true;
        self.failure = None;
        let Attempt { label: op, facts } = Attempt::new(t("git.init")).fact("Command", "git init");
        cx.spawn(async move |this, cx| {
            let result = runtime::run(async move {
                git::with_context(git::init(&path).await, &path, &facts).await
            })
            .await;
            this.update(cx, |this, cx| {
                this.busy = false;
                if let Err((output, context)) = result {
                    let text = t_args("git.failed", &[("op", &op)]);
                    let detail = format!("{}\n\n{context}", git::clip(&output));
                    toast::error_detail(cx, text, &detail);
                    this.failure = Some(Failure { op, output });
                }
                this.refresh(cx);
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    // ---- pieces ------------------------------------------------------------------------------

    fn header(&self, cx: &mut Context<Self>) -> AnyElement {
        let status = &self.status;
        let ready = matches!(self.repo, Repo::Ready);
        let branch = status.branch.clone().unwrap_or_else(|| t("git.detached"));
        let sync_label = if self.net_busy {
            "…".to_string()
        } else if status.has_upstream {
            format!("{}  ↓{} ↑{}", t("git.sync"), status.behind, status.ahead)
        } else {
            t("git.sync_publish")
        };
        div()
            .flex()
            .items_center()
            .gap(px(10.0))
            .child(
                div()
                    .flex_1()
                    .text_size(px(20.0))
                    .font_weight(gpui::FontWeight::SEMIBOLD)
                    .child(t("git.title")),
            )
            .when(ready, |s| {
                s.child(self.branch_picker(branch, cx))
                    .child(small_button(
                        "git-sync",
                        sync_label,
                        cx.listener(|this, _, _, cx| this.sync(cx)),
                    ))
                    .child(small_button(
                        "git-fetch",
                        t("git.fetch"),
                        cx.listener(|this, _, _, cx| this.fetch(cx)),
                    ))
            })
            .child(
                div()
                    .id("git-refresh")
                    .flex()
                    .items_center()
                    .justify_center()
                    .size(px(26.0))
                    .rounded(px(6.0))
                    .cursor_pointer()
                    .hover(|s| s.bg(theme::hover()))
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.refresh(cx);
                        if this.view == View::History {
                            this.load_log(true, cx);
                        }
                    }))
                    .child(icon(Icon::Refresh, px(15.0)).text_color(theme::text())),
            )
            .into_any_element()
    }

    fn branch_picker(&self, branch: String, cx: &mut Context<Self>) -> AnyElement {
        let pill = div()
            .id("git-branch")
            .flex()
            .items_center()
            .gap(px(6.0))
            .px(px(8.0))
            .h(px(26.0))
            .rounded(px(4.0))
            .bg(theme::hover())
            .cursor_pointer()
            .on_click(cx.listener(|this, _, _, cx| this.toggle_branches(cx)))
            .child(icon(Icon::Branch, px(13.0)).text_color(theme::text_muted()))
            .child(div().text_size(px(12.0)).child(branch))
            .child(icon(Icon::ChevronDown, px(12.0)).text_color(theme::text_muted()));
        div()
            .relative()
            .child(pill)
            .when(self.branch_open, |s| {
                s.child(gpui::deferred(self.branch_menu(cx)).with_priority(1))
            })
            .into_any_element()
    }

    fn branch_menu(&self, cx: &mut Context<Self>) -> AnyElement {
        let row = |id: SharedString| {
            div()
                .id(id)
                .flex()
                .items_center()
                .gap(px(8.0))
                .px(px(8.0))
                .h(px(28.0))
                .flex_none()
                .rounded(px(4.0))
                .cursor_pointer()
                .text_size(px(12.5))
                .hover(|s| s.bg(theme::hover()))
        };
        let mut rows: Vec<AnyElement> = Vec::new();
        if self.creating {
            rows.push(
                div()
                    .flex()
                    .flex_none()
                    .h(px(30.0))
                    .rounded(px(4.0))
                    .border_1()
                    .border_color(theme::border_subtle())
                    .bg(theme::bg_app())
                    .px(px(8.0))
                    .child(self.branch_input.clone())
                    .into_any_element(),
            );
        } else {
            rows.push(
                row("git-branch-create".into())
                    .text_color(theme::accent())
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.creating = true;
                        let handle = gpui::Focusable::focus_handle(&this.branch_input, cx);
                        window.focus(&handle, cx);
                        cx.notify();
                    }))
                    .child(icon(Icon::Plus, px(13.0)))
                    .child(t("git.branch.create_row"))
                    .into_any_element(),
            );
        }
        for b in &self.branches {
            let name = b.name.clone();
            let label = match &b.remote {
                Some(r) => format!("{r}/{}", b.name),
                None => b.name.clone(),
            };
            let current = b.current;
            let color = if b.remote.is_some() {
                theme::text_muted()
            } else {
                theme::text()
            };
            rows.push(
                row(format!("git-branch-{label}").into())
                    .when(current, |s| s.bg(theme::accent_soft()))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        if current {
                            this.close_branches(cx);
                        } else {
                            this.switch_branch(name.clone(), cx);
                        }
                    }))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .text_color(color)
                            .child(label),
                    )
                    .into_any_element(),
            );
        }
        div()
            .id("git-branch-menu")
            .occlude()
            .absolute()
            .top(px(30.0))
            .left_0()
            .w(px(260.0))
            .max_h(px(320.0))
            .overflow_y_scroll()
            .flex()
            .flex_col()
            .p(px(4.0))
            .rounded(px(6.0))
            .border_1()
            .border_color(theme::border_subtle())
            .bg(theme::bg_modal())
            .shadow(theme::shadow_float())
            .children(rows)
            .into_any_element()
    }

    fn stash_box(&self, cx: &mut Context<Self>) -> AnyElement {
        div()
            .flex()
            .items_center()
            .gap(px(8.0))
            .child(
                div()
                    .flex()
                    .flex_1()
                    .min_w_0()
                    .h(px(26.0))
                    .rounded(px(4.0))
                    .border_1()
                    .border_color(theme::border_subtle())
                    .bg(theme::bg_app())
                    .px(px(8.0))
                    .child(self.stash_input.clone()),
            )
            .child(small_button(
                "git-stash",
                t("git.stash"),
                cx.listener(|this, _, _, cx| this.stash_push(cx)),
            ))
            .into_any_element()
    }

    fn stash_rows(&self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let open = self.stashes_open;
        let chevron = if open {
            Icon::ChevronDown
        } else {
            Icon::ChevronRight
        };
        let header = div()
            .id("git-stashes-toggle")
            .flex()
            .items_center()
            .gap(px(6.0))
            .pt(px(6.0))
            .cursor_pointer()
            .on_click(cx.listener(|this, _, _, cx| {
                this.stashes_open = !this.stashes_open;
                cx.notify();
            }))
            .child(icon(chevron, px(12.0)).text_color(theme::text_muted()))
            .child(
                div()
                    .flex_1()
                    .text_size(px(11.0))
                    .font_weight(gpui::FontWeight::SEMIBOLD)
                    .text_color(theme::text_muted())
                    .child(t("git.group.stashes").to_uppercase()),
            )
            .child(
                div()
                    .px(px(6.0))
                    .rounded(px(8.0))
                    .bg(theme::hover())
                    .text_size(px(11.0))
                    .text_color(theme::text_muted())
                    .child(self.stashes.len().to_string()),
            )
            .into_any_element();
        let mut out = vec![header];
        if !open {
            return out;
        }
        for st in &self.stashes {
            let i = st.index;
            let dropped = st.clone();
            out.push(
                div()
                    .flex()
                    .items_center()
                    .gap(px(4.0))
                    .px(px(6.0))
                    .h(px(28.0))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .text_size(px(12.5))
                            .text_color(theme::text())
                            .child(st.message.clone()),
                    )
                    .child(small_button(
                        SharedString::from(format!("git-stash-apply-{i}")),
                        t("git.stash.apply"),
                        cx.listener(move |this, _, _, cx| this.stash_apply(i, cx)),
                    ))
                    .child(small_button(
                        SharedString::from(format!("git-stash-pop-{i}")),
                        t("git.stash.pop"),
                        cx.listener(move |this, _, _, cx| this.stash_pop(i, cx)),
                    ))
                    .child(icon_button(
                        SharedString::from(format!("git-stash-drop-{i}")),
                        Icon::Trash,
                        cx.listener(move |this, _, _, cx| this.ask_stash_drop(dropped.clone(), cx)),
                    ))
                    .into_any_element(),
            );
        }
        out
    }

    fn failure_banner(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let failure = self.failure.as_ref()?;
        let open = self.failure_open;
        Some(
            div()
                .flex()
                .flex_col()
                .gap(px(6.0))
                .p(px(10.0))
                .rounded(px(6.0))
                .border_1()
                .border_color(theme::error())
                .bg(tint(theme::error()))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(10.0))
                        .child(
                            div()
                                .flex_1()
                                .text_size(px(12.5))
                                .child(t_args("git.failed", &[("op", &failure.op)])),
                        )
                        .child(small_button(
                            "git-output-toggle",
                            t(if open {
                                "git.output_hide"
                            } else {
                                "git.output_show"
                            }),
                            cx.listener(|this, _, _, cx| {
                                this.failure_open = !this.failure_open;
                                cx.notify();
                            }),
                        ))
                        .child(icon_button(
                            "git-failure-close",
                            Icon::Close,
                            cx.listener(|this, _, _, cx| {
                                this.failure = None;
                                cx.notify();
                            }),
                        )),
                )
                .when(open, |s| {
                    s.child(
                        div()
                            .id("git-failure-output")
                            .max_h(px(180.0))
                            .overflow_y_scroll()
                            .font_family(theme::FONT)
                            .text_size(px(11.5))
                            .text_color(theme::text_secondary())
                            .child(failure.output.clone()),
                    )
                })
                .into_any_element(),
        )
    }

    fn commit_box(&self, cx: &mut Context<Self>) -> AnyElement {
        div()
            .flex()
            .flex_col()
            .gap(px(8.0))
            .child(
                div()
                    .flex()
                    .h(px(88.0))
                    .rounded(px(6.0))
                    .border_1()
                    .border_color(theme::border_subtle())
                    .bg(theme::bg_app())
                    .child(self.message.clone()),
            )
            .child(
                button(
                    "git-commit",
                    t("git.commit"),
                    ButtonVariant::Classic,
                    cx.listener(|this, _, _, cx| this.commit(cx)),
                )
                .w_full(),
            )
            .children(self.show_stashes(cx).then(|| self.stash_box(cx)))
            .into_any_element()
    }

    fn group_header(
        &self,
        group: Group,
        title: String,
        count: usize,
        actions: Vec<AnyElement>,
    ) -> AnyElement {
        let _ = group;
        div()
            .flex()
            .items_center()
            .gap(px(6.0))
            .pt(px(6.0))
            .child(
                div()
                    .flex_1()
                    .text_size(px(11.0))
                    .font_weight(gpui::FontWeight::SEMIBOLD)
                    .text_color(theme::text_muted())
                    .child(title.to_uppercase()),
            )
            .children(actions)
            .child(
                div()
                    .px(px(6.0))
                    .rounded(px(8.0))
                    .bg(theme::hover())
                    .text_size(px(11.0))
                    .text_color(theme::text_muted())
                    .child(count.to_string()),
            )
            .into_any_element()
    }

    fn file_row(
        &self,
        group: Group,
        change: &Change,
        parent: Option<&str>,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let pick = Pick {
            path: change.path.clone(),
            group,
        };
        let selected = self.pick.as_ref() == Some(&pick);
        let base = parent.map_or(self.scope.as_str(), |p| p.trim_end_matches('/'));
        let (dir, name) = row_label(&change.path, base);
        let folder = (group == Group::Changes
            && change.kind == ChangeKind::Untracked
            && change.path.ends_with('/'))
        .then(|| {
            (
                change.path.clone(),
                self.expanded_dirs.contains(&change.path),
            )
        });
        let id =
            |what: &str| SharedString::from(format!("git-{what}-{}-{}", group.key(), change.path));
        let mut actions: Vec<AnyElement> = Vec::new();
        match group {
            Group::Staged => {
                let paths = Self::paths_of(change);
                actions.push(
                    icon_button(
                        id("unstage"),
                        Icon::Minus,
                        cx.listener(move |this, _, _, cx| this.unstage(paths.clone(), cx)),
                    )
                    .into_any_element(),
                );
            }
            Group::Changes => {
                let for_discard = change.clone();
                let paths = Self::paths_of(change);
                actions.push(
                    icon_button(
                        id("discard"),
                        Icon::Undo,
                        cx.listener(move |this, _, _, cx| {
                            this.ask_discard(for_discard.clone(), cx)
                        }),
                    )
                    .into_any_element(),
                );
                actions.push(
                    icon_button(
                        id("stage"),
                        Icon::Plus,
                        cx.listener(move |this, _, _, cx| this.stage(paths.clone(), cx)),
                    )
                    .into_any_element(),
                );
            }
            Group::Conflicts => {
                let paths = Self::paths_of(change);
                actions.push(
                    icon_button(
                        id("resolve"),
                        Icon::Plus,
                        cx.listener(move |this, _, _, cx| this.stage(paths.clone(), cx)),
                    )
                    .into_any_element(),
                );
            }
        }
        let untracked = change.kind == ChangeKind::Untracked && group == Group::Changes;
        let menu_open = |m: &IgnoreMenu| m.path == change.path && m.group == group;
        let menu_path = change.path.clone();
        div()
            .id(id("wrap"))
            .flex()
            .items_center()
            .gap(px(4.0))
            .px(px(6.0))
            .when(parent.is_some(), |s| s.pl(px(22.0)))
            .h(px(28.0))
            .rounded(px(4.0))
            .when(selected, |s| s.bg(theme::accent_soft()))
            .when(
                !selected && self.ignore_menu.as_ref().is_some_and(menu_open),
                |s| s.bg(theme::hover()),
            )
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(move |this, e: &MouseDownEvent, window, cx| {
                    this.ignore_menu = Some(IgnoreMenu {
                        position: e.position,
                        path: menu_path.clone(),
                        group,
                        enabled: untracked,
                    });
                    window.focus(&this.menu_focus, cx);
                    cx.notify();
                }),
            )
            .when_some(
                self.ignore_menu.as_ref().filter(|m| menu_open(m)),
                |s, m| s.child(self.ignore_menu_popup(m, cx)),
            )
            .child(
                div()
                    .id(id("row"))
                    .flex()
                    .flex_1()
                    .min_w_0()
                    .items_center()
                    .gap(px(8.0))
                    .h_full()
                    .cursor_pointer()
                    .on_click(cx.listener({
                        let folder = folder.as_ref().map(|(path, _)| path.clone());
                        move |this, _, _, cx| {
                            this.select(pick.clone(), cx);
                            if let Some(path) = &folder {
                                this.toggle_dir(path.clone(), cx);
                            }
                        }
                    }))
                    .child(
                        div()
                            .w(px(12.0))
                            .flex_none()
                            .text_size(px(11.0))
                            .font_weight(gpui::FontWeight::SEMIBOLD)
                            .text_color(kind_color(change.kind))
                            .child(change.kind.letter()),
                    )
                    .children(folder.map(|(_, open)| {
                        let chevron = if open {
                            Icon::ChevronDown
                        } else {
                            Icon::ChevronRight
                        };
                        icon(chevron, px(12.0)).text_color(theme::text_muted())
                    }))
                    .child(
                        div()
                            .min_w_0()
                            .truncate()
                            .text_size(px(12.5))
                            .text_color(theme::text())
                            .child(name),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .text_size(px(11.0))
                            .text_color(theme::text_muted())
                            .child(dir),
                    ),
            )
            .children(actions)
            .into_any_element()
    }

    fn left_pane(&self, cx: &mut Context<Self>) -> AnyElement {
        let status = &self.status;
        let mut groups: Vec<AnyElement> = Vec::new();

        if !status.conflicts.is_empty() {
            groups.push(self.group_header(
                Group::Conflicts,
                t("git.group.conflicts"),
                status.conflicts.len(),
                Vec::new(),
            ));
            for c in status.conflicts.iter().take(MAX_ROWS) {
                groups.push(self.file_row(Group::Conflicts, c, None, cx));
            }
            groups.extend(overflow_note(status.conflicts.len()));
        }
        if !status.staged.is_empty() {
            let unstage_all = icon_button(
                "git-unstage-all",
                Icon::Minus,
                cx.listener(|this, _, _, cx| this.unstage_all(cx)),
            )
            .into_any_element();
            groups.push(self.group_header(
                Group::Staged,
                t("git.group.staged"),
                status.staged.len(),
                vec![unstage_all],
            ));
            for c in status.staged.iter().take(MAX_ROWS) {
                groups.push(self.file_row(Group::Staged, c, None, cx));
            }
            groups.extend(overflow_note(status.staged.len()));
        }
        if !status.unstaged.is_empty() {
            let discard_all = icon_button(
                "git-discard-all",
                Icon::Undo,
                cx.listener(|this, _, _, cx| this.ask_discard_all(cx)),
            )
            .into_any_element();
            let stage_all = icon_button(
                "git-stage-all",
                Icon::Plus,
                cx.listener(|this, _, _, cx| this.stage_all(cx)),
            )
            .into_any_element();
            groups.push(self.group_header(
                Group::Changes,
                t("git.group.changes"),
                status.unstaged.len(),
                vec![discard_all, stage_all],
            ));
            for c in status.unstaged.iter().take(MAX_ROWS) {
                groups.push(self.file_row(Group::Changes, c, None, cx));
                if let Some(files) = self.dir_files.get(&c.path) {
                    for f in files.iter().take(MAX_ROWS) {
                        groups.push(self.file_row(Group::Changes, f, Some(&c.path), cx));
                    }
                    groups.extend(overflow_note(files.len()));
                }
            }
            groups.extend(overflow_note(status.unstaged.len()));
        }
        if self.show_stashes(cx) && !self.stashes.is_empty() {
            groups.extend(self.stash_rows(cx));
        }
        if status.total() == 0 {
            groups.push(muted_note(t("git.clean").into()).into_any_element());
        }

        div()
            .flex()
            .flex_col()
            .flex_none()
            .w(px(LEFT_PANE_W))
            .min_h_0()
            .gap(px(8.0))
            .child(self.commit_box(cx))
            .child(
                self.changes_bar.overlay(
                    div()
                        .id("git-changes-scroll")
                        .flex()
                        .flex_col()
                        .flex_1()
                        .min_h_0()
                        .overflow_y_scroll()
                        .children(groups),
                ),
            )
            .into_any_element()
    }

    fn tabs(&self, cx: &mut Context<Self>) -> AnyElement {
        let tab = |id: &'static str, label: String, view: View| {
            let active = self.view == view;
            div()
                .id(id)
                .px(px(10.0))
                .h(px(24.0))
                .flex()
                .items_center()
                .rounded(px(4.0))
                .cursor_pointer()
                .text_size(px(12.5))
                .when(active, |s| {
                    s.bg(theme::accent_soft()).text_color(theme::accent())
                })
                .when(!active, |s| {
                    s.text_color(theme::text_muted())
                        .hover(|s| s.bg(theme::hover()))
                })
                .on_click(cx.listener(move |this, _, _, cx| this.set_view(view, cx)))
                .child(label)
        };
        div()
            .flex()
            .items_center()
            .gap(px(4.0))
            .child(tab("git-tab-changes", t("git.tab.changes"), View::Changes))
            .child(tab("git-tab-history", t("git.tab.history"), View::History))
            .into_any_element()
    }

    fn history_list(&self, cx: &mut Context<Self>) -> AnyElement {
        let mut rows: Vec<AnyElement> = Vec::new();
        for c in &self.commits {
            let selected = self.commit.as_ref().is_some_and(|s| s.hash == c.hash);
            let pick = c.clone();
            rows.push(
                div()
                    .id(SharedString::from(format!("git-commit-{}", c.hash)))
                    .flex()
                    .flex_col()
                    .flex_none()
                    .gap(px(2.0))
                    .px(px(8.0))
                    .py(px(5.0))
                    .rounded(px(4.0))
                    .cursor_pointer()
                    .when(selected, |s| s.bg(theme::accent_soft()))
                    .when(!selected, |s| s.hover(|s| s.bg(theme::hover())))
                    .on_click(
                        cx.listener(move |this, _, _, cx| this.select_commit(pick.clone(), cx)),
                    )
                    .child(
                        div()
                            .truncate()
                            .text_size(px(12.5))
                            .text_color(theme::text())
                            .child(c.subject.clone()),
                    )
                    .child(
                        div()
                            .flex()
                            .gap(px(8.0))
                            .text_size(px(11.0))
                            .text_color(theme::text_muted())
                            .child(
                                div()
                                    .font_family(theme::FONT)
                                    .child(c.short_hash().to_string()),
                            )
                            .child(div().flex_1().min_w_0().truncate().child(c.author.clone()))
                            .child(div().flex_none().child(c.date.clone())),
                    )
                    .into_any_element(),
            );
        }
        if let Some(e) = &self.commits_error {
            rows.push(
                muted_note(t_args("git.read_failed", &[("error", e)]).into()).into_any_element(),
            );
        } else if self.commits_loading && self.commits.is_empty() {
            rows.push(loading_note("git-history-spinner"));
        } else if self.commits.is_empty() {
            rows.push(muted_note(t("git.history.empty").into()).into_any_element());
        }
        if self.commits_more {
            let label = if self.commits_loading {
                "…".to_string()
            } else {
                t("git.history.load_more")
            };
            rows.push(
                div()
                    .flex_none()
                    .pt(px(6.0))
                    .child(small_button(
                        "git-history-more",
                        label,
                        cx.listener(|this, _, _, cx| this.load_log(false, cx)),
                    ))
                    .into_any_element(),
            );
        }
        div()
            .id("git-history-scroll")
            .flex()
            .flex_col()
            .flex_none()
            .w(px(LEFT_PANE_W))
            .min_h_0()
            .overflow_y_scroll()
            .children(rows)
            .into_any_element()
    }

    fn history_detail(&self, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        let Some(commit) = &self.commit else {
            return self.diff_pane(window, None, t("git.history.select"));
        };
        let files: Vec<AnyElement> = self
            .commit_files
            .iter()
            .enumerate()
            .map(|(i, f)| {
                let selected = self.commit_file == Some(i);
                div()
                    .id(SharedString::from(format!("git-commit-file-{i}")))
                    .flex()
                    .items_center()
                    .gap(px(8.0))
                    .flex_none()
                    .px(px(6.0))
                    .h(px(24.0))
                    .rounded(px(4.0))
                    .cursor_pointer()
                    .when(selected, |s| s.bg(theme::accent_soft()))
                    .when(!selected, |s| s.hover(|s| s.bg(theme::hover())))
                    .on_click(cx.listener(move |this, _, _, cx| this.select_commit_file(i, cx)))
                    .child(
                        div()
                            .w(px(12.0))
                            .flex_none()
                            .text_size(px(11.0))
                            .font_weight(gpui::FontWeight::SEMIBOLD)
                            .text_color(kind_color(f.kind))
                            .child(f.kind.letter()),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .text_size(px(12.0))
                            .text_color(theme::text())
                            .child(f.path.clone()),
                    )
                    .into_any_element()
            })
            .collect();
        let summary = div()
            .id("git-commit-summary")
            .flex()
            .flex_col()
            .flex_none()
            .max_h(px(220.0))
            .overflow_y_scroll()
            .gap(px(6.0))
            .p(px(10.0))
            .rounded(px(6.0))
            .border_1()
            .border_color(theme::border_subtle())
            .bg(theme::bg_panel())
            .shadow(theme::shadow_raised())
            .child(
                div()
                    .text_size(px(11.0))
                    .font_family(theme::FONT)
                    .text_color(theme::text_muted())
                    .child(format!(
                        "{} · {} · {}",
                        commit.short_hash(),
                        commit.author,
                        commit.date
                    )),
            )
            .child(
                div()
                    .text_size(px(12.5))
                    .text_color(theme::text())
                    .child(self.commit_message.clone()),
            )
            .children(files);
        let title = self
            .commit_file
            .and_then(|i| self.commit_files.get(i))
            .map(|f| f.path.clone());
        div()
            .flex()
            .flex_col()
            .flex_1()
            .min_w_0()
            .min_h_0()
            .gap(px(8.0))
            .child(summary)
            .child(self.diff_pane(window, title, t("git.no_diff")))
            .into_any_element()
    }

    fn diff_pane(&self, window: &Window, title: Option<String>, empty: String) -> AnyElement {
        diff_view(
            window,
            &self.diff,
            self.diff_hidden,
            &self.diff_scroll,
            title,
            empty,
        )
    }
}

pub(super) fn diff_view(
    window: &Window,
    diff: &[DiffLine],
    hidden: usize,
    scroll: &ScrollHandle,
    title: Option<String>,
    empty: String,
) -> AnyElement {
    let pane = div()
        .flex()
        .flex_col()
        .flex_1()
        .min_w_0()
        .min_h_0()
        .rounded(px(6.0))
        .border_1()
        .border_color(theme::border_subtle())
        .bg(theme::bg_panel())
        .shadow(theme::shadow_raised());
    let Some(title) = title else {
        return pane
            .items_center()
            .justify_center()
            .child(muted_note(empty.into()))
            .into_any_element();
    };
    let total = diff.len();
    let ts = window.text_system();
    let char_w = ts
        .advance(
            ts.resolve_font(&gpui::font(theme::FONT)),
            px(DIFF_FONT_SIZE),
            'm',
        )
        .map(|s| f32::from(s.width))
        .unwrap_or(7.0);
    let longest = diff
        .iter()
        .map(|l| l.text.chars().count())
        .max()
        .unwrap_or(0);
    let content_w = DIFF_GUTTER_W + longest as f32 * char_w;

    let view_h = f32::from(scroll.bounds().size.height);
    let visible = if view_h > 0.0 {
        (view_h / DIFF_ROW_H).ceil() as usize
    } else {
        60
    };
    let top = (-f32::from(scroll.offset().y)).max(0.0);
    let first = ((top / DIFF_ROW_H) as usize)
        .saturating_sub(DIFF_OVERSCAN)
        .min(total);
    let end = (first + visible + 2 * DIFF_OVERSCAN).min(total);
    let rows: Vec<AnyElement> = diff[first..end].iter().map(diff_row).collect();
    let above = div().flex_none().h(px(first as f32 * DIFF_ROW_H));
    let below = div().flex_none().h(px((total - end) as f32 * DIFF_ROW_H));
    pane.child(
        div()
            .px(px(12.0))
            .py(px(8.0))
            .border_b_1()
            .border_color(theme::border_subtle())
            .text_size(px(12.5))
            .font_weight(gpui::FontWeight::SEMIBOLD)
            .truncate()
            .child(title),
    )
    .child(
        div()
            .id("git-diff-scroll")
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .overflow_scroll()
            .track_scroll(scroll)
            .py(px(6.0))
            .when(total == 0, |s| s.child(muted_note(t("git.no_diff").into())))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .flex_none()
                    .min_w(px(content_w))
                    .child(above)
                    .children(rows)
                    .child(below),
            )
            .when(hidden > 0, |s| {
                s.child(muted_note(
                    t_args("git.diff_cut", &[("n", &hidden.to_string())]).into(),
                ))
            }),
    )
    .into_any_element()
}

/// One diff line: old and new line numbers, then the text, tinted by kind.
pub(super) fn diff_row(line: &DiffLine) -> AnyElement {
    let num = |n: Option<u32>| {
        div()
            .flex_none()
            .w(px(44.0))
            .pr(px(8.0))
            .flex()
            .justify_end()
            .text_color(theme::text_faint())
            .child(n.map(|n| n.to_string()).unwrap_or_default())
    };
    let (bg, color, sign) = match line.kind {
        LineKind::Add => (Some(tint(theme::success())), theme::text(), "+"),
        LineKind::Del => (Some(tint(theme::error())), theme::text(), "-"),
        LineKind::Hunk => (Some(theme::accent_soft()), theme::accent(), ""),
        LineKind::Note => (None, theme::text_muted(), ""),
        LineKind::Context => (None, theme::text_secondary(), " "),
    };
    let text = if line.text.is_empty() {
        " ".to_string()
    } else {
        line.text.clone()
    };
    div()
        .flex()
        .flex_none()
        .h(px(DIFF_ROW_H))
        .w_full()
        .font_family(theme::FONT)
        .text_size(px(DIFF_FONT_SIZE))
        .when_some(bg, |s, bg| s.bg(bg))
        .child(num(line.old))
        .child(num(line.new))
        .child(div().flex_none().w(px(14.0)).text_color(color).child(sign))
        .child(
            div()
                .flex_1()
                .whitespace_nowrap()
                .pr(px(8.0))
                .text_color(color)
                .child(text),
        )
        .into_any_element()
}

fn loading_note(id: &'static str) -> AnyElement {
    spinner_line(id, t("git.loading"))
        .mt(px(6.0))
        .text_size(px(12.0))
        .text_color(theme::text_muted())
        .into_any_element()
}

impl Render for GitPage {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let body: AnyElement = match &self.repo {
            Repo::Loading => loading_note("git-repo-spinner"),
            Repo::Failed(e) => div()
                .flex()
                .flex_col()
                .items_start()
                .gap(px(12.0))
                .child(muted_note(
                    t_args("git.read_failed", &[("error", e)]).into(),
                ))
                .child(button(
                    "git-retry",
                    t("git.retry"),
                    ButtonVariant::Classic,
                    cx.listener(|this, _, _, cx| {
                        this.repo = Repo::Loading;
                        this.refresh(cx);
                        cx.notify();
                    }),
                ))
                .into_any_element(),
            Repo::Missing => div()
                .flex()
                .flex_col()
                .items_start()
                .gap(px(12.0))
                .child(muted_note(t("git.not_repo").into()))
                .child(button(
                    "git-init",
                    t("git.init"),
                    ButtonVariant::Classic,
                    cx.listener(|this, _, _, cx| this.init_repo(cx)),
                ))
                .into_any_element(),
            Repo::Ready => div()
                .flex()
                .flex_1()
                .min_h_0()
                .gap(px(12.0))
                .child(match self.view {
                    View::Changes => self.left_pane(cx),
                    View::History => self.history_list(cx),
                })
                .child(match self.view {
                    View::Changes => self.diff_pane(
                        window,
                        self.pick.as_ref().map(|p| p.path.clone()),
                        t("git.select_file"),
                    ),
                    View::History => self.history_detail(window, cx),
                })
                .into_any_element(),
        };
        div()
            .flex()
            .flex_col()
            .flex_1()
            .min_w_0()
            .min_h_0()
            .p(px(24.0))
            .gap(px(12.0))
            .child(self.header(cx))
            .when(matches!(self.repo, Repo::Ready), |s| s.child(self.tabs(cx)))
            .children(self.failure_banner(cx))
            .child(body)
    }
}

#[cfg(test)]
mod tests {
    use super::row_label;

    #[test]
    fn row_label_keeps_a_folder_name() {
        let pair = |a: &str, b: &str| (a.to_string(), b.to_string());
        assert_eq!(row_label("tests/src/", ""), pair("tests", "src/"));
        assert_eq!(row_label("spm.json", ""), pair("", "spm.json"));
        assert_eq!(row_label("app/tests/a.js", "app"), pair("tests", "a.js"));
        assert_eq!(
            row_label("tests/src/a/b.js", "tests/src"),
            pair("a", "b.js")
        );
    }
}
