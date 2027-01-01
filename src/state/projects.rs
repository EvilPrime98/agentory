//! The project list shown in the sidebar, persisted in `<config dir>/Agentory/projects.json`. The
//! settings of each project but Global live in its folder (see `project_file`).

use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};

use gpui::Context;

use crate::backend::account;
use crate::backend::scripts::{self, DetectedCommand};
use crate::i18n::t_args;
use crate::model::{CustomCommand, Folder, GLOBAL_ID, GitAuthor, Project, new_id};
use crate::state::prefs::{self, Map};
use crate::state::project_file::{self, KEYS};
use crate::ui::toast;

#[derive(Default)]
pub struct ProjectsStore {
    pub items: Vec<Project>,
    /// The list as last loaded or saved, to tell which settings a save changes.
    saved: Vec<Project>,
    pub selected: Option<String>,
    /// The only project the sidebar lists besides Global. Not saved.
    focused: Option<String>,
    /// Bumped on every change so observers can memoize.
    pub revision: u64,
    pub detected: HashMap<String, Vec<DetectedCommand>>,
    watcher: Option<notify::RecommendedWatcher>,
}

const FILE_NAME: &str = "projects.json";

fn path() -> Option<PathBuf> {
    Some(prefs::config_dir()?.join(FILE_NAME))
}

struct Saved {
    projects: Vec<Project>,
    unreadable: Vec<String>,
}

fn read_entries(p: &Path) -> std::io::Result<Vec<Project>> {
    match std::fs::read_to_string(p) {
        Ok(s) => serde_json::from_str(&s).map_err(|e| {
            std::io::Error::new(
                std::io::ErrorKind::InvalidData,
                format!("{} is not valid: {e}", p.display()),
            )
        }),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Vec::new()),
        Err(e) => Err(e),
    }
}

fn read_saved_at(p: &Path) -> std::io::Result<Saved> {
    let mut unreadable = Vec::new();
    let projects = read_entries(p)?
        .into_iter()
        .map(|entry| {
            if entry.is_global() {
                return entry;
            }
            project_file::overlay(&entry).unwrap_or_else(|e| {
                tracing::warn!("could not read the settings of {}: {e}", entry.name);
                unreadable.push(entry.id.clone());
                entry
            })
        })
        .collect();
    Ok(Saved {
        projects,
        unreadable,
    })
}

pub fn read_saved() -> std::io::Result<Vec<Project>> {
    let p = path().ok_or_else(|| std::io::Error::other("no config directory"))?;
    Ok(read_saved_at(&p)?.projects)
}

fn raw_entries(p: &Path) -> Vec<Map> {
    std::fs::read_to_string(p)
        .ok()
        .and_then(|s| serde_json::from_str(&s).ok())
        .unwrap_or_default()
}

fn has_unmoved_settings(p: &Path) -> bool {
    raw_entries(p).iter().any(|entry| {
        entry.get("id").and_then(|id| id.as_str()) != Some(GLOBAL_ID)
            && KEYS.iter().any(|k| entry.contains_key(*k))
    })
}

/// Saves the settings that differ between `before` and `after` to the project files, then the list.
pub fn write_saved(before: &[Project], after: &[&Project]) -> std::io::Result<()> {
    let p = path().ok_or_else(|| std::io::Error::other("no config directory"))?;
    write_saved_at(&p, before, after)
}

fn write_saved_at(p: &Path, before: &[Project], after: &[&Project]) -> std::io::Result<()> {
    let on_disk = raw_entries(p);
    let mut entries = Vec::with_capacity(after.len());
    let mut failed = None;
    let mut moved = false;
    for project in after {
        let mut entry = project_file::to_map(project)?;
        if !project.is_global() {
            let mut unmoved = on_disk
                .iter()
                .find(|e| e.get("id").and_then(|id| id.as_str()) == Some(&project.id))
                .cloned()
                .unwrap_or_default();
            unmoved.retain(|k, _| KEYS.contains(&k.as_str()));
            let previous = match before.iter().find(|b| b.id == project.id) {
                Some(b) => project_file::settings_of(b)?,
                None => Map::new(),
            };
            let next = project_file::settings_of(project)?;
            let differs = |k: &str| previous.get(k) != next.get(k);
            let changed: Vec<&str> = KEYS
                .into_iter()
                .filter(|k| differs(k) || unmoved.contains_key(*k))
                .collect();
            entry.retain(|k, _| !KEYS.contains(&k.as_str()));
            if !changed.is_empty()
                && let Err(e) = project_file::apply(&project.path, &changed, &next)
            {
                // An existing file wins on the next read, so a change it did not take is lost.
                // Without one, the entry is the store.
                if KEYS.into_iter().any(differs) && project_file::path(&project.path).exists() {
                    entry.extend(unmoved.clone());
                    failed = Some(e);
                } else {
                    tracing::warn!("kept the settings of {} in the list: {e}", project.name);
                    entry.extend(next);
                }
            }
            moved |= unmoved.keys().any(|k| !entry.contains_key(k));
        }
        entries.push(entry);
    }

    if let Some(dir) = p.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let backup = p.with_extension("json.bak");
    if moved && !backup.exists() {
        std::fs::copy(p, &backup)?;
    }
    let json = serde_json::to_string_pretty(&entries).map_err(std::io::Error::other)?;
    let tmp = p.with_extension(format!("json.tmp{}", std::process::id()));
    std::fs::write(&tmp, json)?;
    std::fs::rename(&tmp, p).inspect_err(|_| {
        let _ = std::fs::remove_file(&tmp);
    })?;
    failed.map_or(Ok(()), Err)
}

fn new_project(path: PathBuf) -> Project {
    let project = Project::from_path(path);
    project_file::overlay(&project).unwrap_or_else(|e| {
        tracing::warn!("could not read the settings of {}: {e}", project.name);
        project
    })
}

fn keep_unreadable(items: &mut [Project], saved: &[Project], unreadable: &[String]) {
    for item in items.iter_mut().filter(|p| unreadable.contains(&p.id)) {
        if let Some(known) = saved.iter().find(|p| p.id == item.id) {
            project_file::replace_settings(item, known);
        }
    }
}

/// Global is rebuilt on load, so it is saved only when it holds what `assemble` copies over.
fn has_global_data(global: &Project) -> bool {
    !global.skill_args.is_empty()
        || !global.skill_models.is_empty()
        || !global.skill_efforts.is_empty()
        || !global.doc_models.is_empty()
        || !global.doc_efforts.is_empty()
        || global.extras_collapsed
}

fn set_entry(map: &mut BTreeMap<String, String>, key: &str, value: Option<&str>) -> bool {
    match value {
        Some(v) => map.insert(key.to_string(), v.to_string()).as_deref() != Some(v),
        None => map.remove(key).is_some(),
    }
}

fn assemble(saved: Vec<Project>) -> Vec<Project> {
    let (globals, rest): (Vec<_>, Vec<_>) = saved.into_iter().partition(Project::is_global);
    let mut global = Project::global();
    if let Some(saved) = globals.into_iter().next() {
        global.skill_args = saved.skill_args;
        global.skill_models = saved.skill_models;
        global.skill_efforts = saved.skill_efforts;
        global.doc_models = saved.doc_models;
        global.doc_efforts = saved.doc_efforts;
        global.extras_collapsed = saved.extras_collapsed;
    }
    let mut items = vec![global];
    items.extend(rest);
    items
}

impl ProjectsStore {
    pub fn load() -> Self {
        let items = assemble(read_saved().unwrap_or_default());
        let selected = items.get(1).unwrap_or(&items[0]).id.clone();
        let mut store = Self {
            selected: Some(selected),
            saved: items.clone(),
            items,
            ..Self::default()
        };
        if path().is_some_and(|p| has_unmoved_settings(&p))
            && let Err(e) = store.persist()
        {
            tracing::warn!("could not move the project settings: {e}");
        }
        let ids: Vec<String> = store.items.iter().map(|p| p.id.clone()).collect();
        for id in ids {
            store.detect(&id);
        }
        account::register(&store.items);
        store
    }

    pub fn watch(&mut self, cx: &mut Context<Self>) {
        use futures_util::StreamExt as _;
        use notify::Watcher as _;

        let Some(dir) = prefs::config_dir() else {
            return;
        };
        if std::fs::create_dir_all(&dir).is_err() {
            return;
        }
        let (tx, mut rx) = futures_channel::mpsc::unbounded::<()>();
        let watcher = notify::recommended_watcher(move |ev: notify::Result<notify::Event>| {
            if ev.is_ok() {
                let _ = tx.unbounded_send(());
            }
        });
        let mut watcher = match watcher {
            Ok(w) => w,
            Err(e) => return tracing::warn!("could not watch projects: {e}"),
        };
        if let Err(e) = watcher.watch(&dir, notify::RecursiveMode::NonRecursive) {
            return tracing::warn!("could not watch {}: {e}", dir.display());
        }
        self.watcher = Some(watcher);
        cx.spawn(async move |this, cx| {
            while rx.next().await.is_some() {
                cx.background_executor()
                    .timer(std::time::Duration::from_millis(150))
                    .await;
                while rx.try_recv().is_ok() {}
                if this.update(cx, |this, cx| this.reload(cx)).is_err() {
                    break;
                }
            }
        })
        .detach();
    }

    fn reload(&mut self, cx: &mut Context<Self>) {
        let Some(Ok(read)) = path().map(|p| read_saved_at(&p)) else {
            return;
        };
        let mut items = assemble(read.projects);
        keep_unreadable(&mut items, &self.saved, &read.unreadable);
        self.saved = items.clone();
        if items == self.items {
            return;
        }
        self.items = items;
        account::register(&self.items);
        let ids: Vec<String> = self.items.iter().map(|p| p.id.clone()).collect();
        self.detected.retain(|id, _| ids.contains(id));
        for id in &ids {
            self.detect(id);
        }
        if self.selected_project().is_none() {
            self.selected = self
                .items
                .get(1)
                .or(self.items.first())
                .map(|p| p.id.clone());
        }
        self.revision += 1;
        cx.notify();
    }

    fn detect(&mut self, id: &str) {
        let Some(project) = self.get(id).filter(|p| !p.is_global()) else {
            return;
        };
        let found = scripts::detect_visible(&project.path, &project.hidden_detected);
        self.detected.insert(id.to_string(), found);
    }

    /// Re-reads a project's settings, which a pull or a hand edit may have changed.
    fn refresh(&mut self, id: &str) {
        let Some(Ok(entries)) = path().map(|p| read_entries(&p)) else {
            return;
        };
        let Some(entry) = entries.iter().find(|p| p.id == id && !p.is_global()) else {
            return;
        };
        match project_file::overlay(entry) {
            Ok(fresh) => {
                let known = self.items.iter_mut().chain(self.saved.iter_mut());
                for project in known.filter(|p| p.id == id) {
                    project_file::replace_settings(project, &fresh);
                }
            }
            Err(e) => tracing::warn!("could not read the settings of {}: {e}", entry.name),
        }
    }

    pub fn hide_detected(&mut self, id: &str, label: &str, cx: &mut Context<Self>) {
        let Some(project) = self.items.iter_mut().find(|p| p.id == id) else {
            return;
        };
        if project.hidden_detected.iter().any(|l| l == label) {
            return;
        }
        project.hidden_detected.push(label.to_string());
        self.detect(id);
        self.save(cx);
        self.revision += 1;
        cx.notify();
    }

    pub fn restore_detected(&mut self, id: &str, cx: &mut Context<Self>) {
        let Some(project) = self.items.iter_mut().find(|p| p.id == id) else {
            return;
        };
        if project.hidden_detected.is_empty() {
            return;
        }
        project.hidden_detected.clear();
        self.detect(id);
        self.save(cx);
        self.revision += 1;
        cx.notify();
    }

    fn persist(&mut self) -> std::io::Result<()> {
        account::register(&self.items);
        let kept: Vec<&Project> = self
            .items
            .iter()
            .filter(|p| !p.is_global() || has_global_data(p))
            .collect();
        write_saved(&self.saved, &kept)?;
        self.saved = self.items.clone();
        Ok(())
    }

    fn save(&mut self, cx: &mut Context<Self>) {
        if let Err(e) = self.persist() {
            tracing::warn!("could not save projects: {e}");
            toast::error(
                cx,
                t_args("projects.save_failed", &[("error", &e.to_string())]),
            );
            self.reload(cx);
        }
    }

    pub fn get(&self, id: &str) -> Option<&Project> {
        self.items.iter().find(|p| p.id == id)
    }

    pub fn path_of(&self, id: &str) -> Option<PathBuf> {
        self.get(id).map(|p| p.path.clone())
    }

    pub fn focused(&self) -> Option<&str> {
        self.focused.as_deref().filter(|id| self.get(id).is_some())
    }

    pub fn set_focus(&mut self, id: Option<&str>, cx: &mut Context<Self>) {
        if self.focused.as_deref() != id {
            self.focused = id.map(str::to_string);
            cx.notify();
        }
    }

    pub fn selected_project(&self) -> Option<&Project> {
        self.selected.as_deref().and_then(|id| self.get(id))
    }

    /// Add a folder (no-op for one already listed) and select it. Returns the project id.
    pub fn add(&mut self, path: PathBuf, cx: &mut Context<Self>) -> String {
        let id = match self.items.iter().find(|p| !p.is_global() && p.path == path) {
            Some(existing) => existing.id.clone(),
            None => {
                let project = new_project(path);
                let id = project.id.clone();
                // Known as saved, so adding a folder does not rewrite its file.
                self.saved.push(project.clone());
                self.items.push(project);
                self.detect(&id);
                self.save(cx);
                id
            }
        };
        self.selected = Some(id.clone());
        self.revision += 1;
        cx.notify();
        id
    }

    pub fn remove(&mut self, id: &str, cx: &mut Context<Self>) {
        if self.get(id).is_none_or(Project::is_global) {
            return;
        }
        self.items.retain(|p| p.id != id);
        self.detected.remove(id);
        if self.selected.as_deref() == Some(id) {
            self.selected = self.items.first().map(|p| p.id.clone());
        }
        self.save(cx);
        self.revision += 1;
        cx.notify();
    }

    pub fn move_project(&mut self, id: &str, target_id: &str, after: bool, cx: &mut Context<Self>) {
        if id == GLOBAL_ID || (target_id == GLOBAL_ID && !after) {
            return;
        }
        let (Some(from), Some(target)) = (
            self.items.iter().position(|p| p.id == id),
            self.items.iter().position(|p| p.id == target_id),
        ) else {
            return;
        };
        let to = target + usize::from(after);
        if to == from || to == from + 1 {
            return;
        }
        let project = self.items.remove(from);
        self.items
            .insert(if to > from { to - 1 } else { to }, project);
        self.save(cx);
        self.revision += 1;
        cx.notify();
    }

    pub fn set_custom_name(&mut self, id: &str, name: &str, cx: &mut Context<Self>) {
        let Some(project) = self.items.iter_mut().find(|p| p.id == id) else {
            return;
        };
        if project.set_custom_name(name) {
            self.save(cx);
            self.revision += 1;
            cx.notify();
        }
    }

    /// Remember (or with `None` forget) whether new sessions of a project use a worktree.
    pub fn set_use_worktree(&mut self, id: &str, value: Option<bool>, cx: &mut Context<Self>) {
        let Some(project) = self.items.iter_mut().find(|p| p.id == id) else {
            return;
        };
        if project.use_worktree == value {
            return;
        }
        project.use_worktree = value;
        self.save(cx);
        self.revision += 1;
        cx.notify();
    }

    pub fn set_extras_collapsed(&mut self, id: &str, value: bool, cx: &mut Context<Self>) {
        let Some(project) = self.items.iter_mut().find(|p| p.id == id) else {
            return;
        };
        if project.extras_collapsed == value {
            return;
        }
        project.extras_collapsed = value;
        self.save(cx);
        self.revision += 1;
        cx.notify();
    }

    pub fn set_skill_args(&mut self, id: &str, skill: &str, args: &str, cx: &mut Context<Self>) {
        let Some(project) = self.items.iter_mut().find(|p| p.id == id) else {
            return;
        };
        let args = args.trim();
        let value = (!args.is_empty()).then_some(args);
        if set_entry(&mut project.skill_args, skill, value) {
            self.save(cx);
            self.revision += 1;
            cx.notify();
        }
    }

    pub fn set_skill_model(
        &mut self,
        id: &str,
        skill: &str,
        model: Option<&str>,
        cx: &mut Context<Self>,
    ) {
        let Some(project) = self.items.iter_mut().find(|p| p.id == id) else {
            return;
        };
        if set_entry(&mut project.skill_models, skill, model) {
            self.save(cx);
            self.revision += 1;
            cx.notify();
        }
    }

    pub fn set_skill_effort(
        &mut self,
        id: &str,
        skill: &str,
        effort: Option<&str>,
        cx: &mut Context<Self>,
    ) {
        let Some(project) = self.items.iter_mut().find(|p| p.id == id) else {
            return;
        };
        if set_entry(&mut project.skill_efforts, skill, effort) {
            self.save(cx);
            self.revision += 1;
            cx.notify();
        }
    }

    pub fn set_doc_model(
        &mut self,
        id: &str,
        path: &str,
        model: Option<&str>,
        cx: &mut Context<Self>,
    ) {
        let Some(project) = self.items.iter_mut().find(|p| p.id == id) else {
            return;
        };
        if set_entry(&mut project.doc_models, path, model) {
            self.save(cx);
            self.revision += 1;
            cx.notify();
        }
    }

    pub fn set_doc_effort(
        &mut self,
        id: &str,
        path: &str,
        effort: Option<&str>,
        cx: &mut Context<Self>,
    ) {
        let Some(project) = self.items.iter_mut().find(|p| p.id == id) else {
            return;
        };
        if set_entry(&mut project.doc_efforts, path, effort) {
            self.save(cx);
            self.revision += 1;
            cx.notify();
        }
    }

    pub fn set_folder(
        &mut self,
        id: &str,
        folder: Folder,
        value: Option<String>,
        cx: &mut Context<Self>,
    ) {
        let Some(project) = self.items.iter_mut().find(|p| p.id == id) else {
            return;
        };
        if project.is_global() || project.folder_override(folder) == value.as_deref() {
            return;
        }
        *project.folder_override_mut(folder) = value;
        self.save(cx);
        self.revision += 1;
        cx.notify();
    }

    pub fn set_github_account(&mut self, id: &str, login: Option<String>, cx: &mut Context<Self>) {
        let Some(project) = self.items.iter_mut().find(|p| p.id == id) else {
            return;
        };
        if project.is_global() || project.github_account == login {
            return;
        }
        project.github_account = login;
        self.save(cx);
        self.revision += 1;
        cx.notify();
    }

    pub fn set_git_author(&mut self, id: &str, author: Option<GitAuthor>, cx: &mut Context<Self>) {
        let Some(project) = self.items.iter_mut().find(|p| p.id == id) else {
            return;
        };
        if project.is_global() || project.git_author == author {
            return;
        }
        project.git_author = author;
        self.save(cx);
        self.revision += 1;
        cx.notify();
    }

    pub fn set_default_shell(&mut self, id: &str, shell: Option<String>, cx: &mut Context<Self>) {
        let Some(project) = self.items.iter_mut().find(|p| p.id == id) else {
            return;
        };
        if project.default_shell == shell {
            return;
        }
        project.default_shell = shell;
        self.save(cx);
        self.revision += 1;
        cx.notify();
    }

    pub fn save_command(&mut self, id: &str, mut command: CustomCommand, cx: &mut Context<Self>) {
        let Some(project) = self.items.iter_mut().find(|p| p.id == id) else {
            return;
        };
        match project.commands.iter_mut().find(|c| c.id == command.id) {
            Some(existing) => *existing = command,
            None => {
                command.id = new_id("c");
                project.commands.push(command);
            }
        }
        self.save(cx);
        self.revision += 1;
        cx.notify();
    }

    pub fn delete_command(&mut self, id: &str, command_id: &str, cx: &mut Context<Self>) {
        let Some(project) = self.items.iter_mut().find(|p| p.id == id) else {
            return;
        };
        let before = project.commands.len();
        project.commands.retain(|c| c.id != command_id);
        if project.commands.len() != before {
            self.save(cx);
            self.revision += 1;
            cx.notify();
        }
    }

    pub fn select(&mut self, id: &str, cx: &mut Context<Self>) {
        if self.selected.as_deref() != Some(id) && self.get(id).is_some() {
            self.selected = Some(id.to_string());
            self.refresh(id);
            self.detect(id);
            self.revision += 1;
            cx.notify();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Env {
        list: PathBuf,
        folder: PathBuf,
        entry: Project,
    }

    impl Env {
        fn new(name: &str) -> Self {
            let base =
                std::env::temp_dir().join(format!("agentory-store-{name}-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&base);
            let folder = base.join("project");
            std::fs::create_dir_all(&folder).unwrap();
            Self {
                list: base.join("projects.json"),
                entry: Project::from_path(folder.clone()),
                folder,
            }
        }

        fn project(&self) -> Project {
            self.entry.clone()
        }

        fn save(&self, before: &Project, after: &Project) -> std::io::Result<()> {
            write_saved_at(&self.list, std::slice::from_ref(before), &[after])
        }

        fn load(&self) -> Project {
            read_saved_at(&self.list).unwrap().projects.remove(0)
        }

        fn load_from_file(&self) -> Project {
            project_file::overlay(&self.project()).unwrap()
        }

        fn file(&self) -> PathBuf {
            project_file::path(&self.folder)
        }

        fn write_file(&self, text: &str) {
            std::fs::create_dir_all(self.file().parent().unwrap()).unwrap();
            std::fs::write(self.file(), text).unwrap();
        }

        fn file_json(&self) -> serde_json::Value {
            serde_json::from_str(&std::fs::read_to_string(self.file()).unwrap()).unwrap()
        }
    }

    #[test]
    fn settings_move_to_the_project_file_and_back() {
        let env = Env::new("round");
        let mut project = env.project();
        project.custom_name = Some("My API".into());
        project.extras_collapsed = true;
        project.github_account = Some("me".into());
        env.save(&env.project(), &project).unwrap();

        assert_eq!(
            env.file_json(),
            serde_json::json!({ "customName": "My API" })
        );
        let entry = &raw_entries(&env.list)[0];
        assert!(!entry.contains_key("customName"));
        assert_eq!(entry["githubAccount"], "me");
        assert_eq!(entry["extrasCollapsed"], true);
        assert_eq!(env.load(), project);
    }

    #[test]
    fn an_old_entry_is_moved_and_backed_up() {
        let env = Env::new("move");
        let mut project = env.project();
        project.default_shell = Some("pwsh".into());
        let old = serde_json::to_string(&[&project]).unwrap();
        std::fs::write(&env.list, &old).unwrap();
        assert!(has_unmoved_settings(&env.list));

        env.save(&project, &project).unwrap();
        assert!(!has_unmoved_settings(&env.list));
        assert_eq!(env.file_json()["defaultShell"], "pwsh");
        let backup = env.list.with_extension("json.bak");
        assert_eq!(std::fs::read_to_string(backup).unwrap(), old);
    }

    #[test]
    fn unknown_keys_survive_and_cleared_ones_are_removed() {
        let env = Env::new("unknown");
        env.write_file(r#"{"later":1,"useWorktree":true}"#);
        let before = env.load_from_file();
        let mut after = before.clone();
        after.use_worktree = None;
        env.save(&before, &after).unwrap();
        assert_eq!(env.file_json(), serde_json::json!({ "later": 1 }));
    }

    #[test]
    fn no_change_leaves_the_file_alone() {
        let env = Env::new("same");
        let text = r#"{"useWorktree":true}"#;
        env.write_file(text);
        let project = env.load_from_file();
        env.save(&project, &project).unwrap();
        assert_eq!(std::fs::read_to_string(env.file()).unwrap(), text);
    }

    #[test]
    fn the_file_cannot_set_identity() {
        let env = Env::new("identity");
        env.write_file(
            r#"{"id":"x","path":"/x","githubAccount":"x","gitAuthor":{"name":"a","email":"a@b"}}"#,
        );
        let project = env.project();
        assert_eq!(project_file::overlay(&project).unwrap(), project);
    }

    #[test]
    fn a_missing_folder_is_not_created() {
        let env = Env::new("missing");
        std::fs::remove_dir(&env.folder).unwrap();
        let mut project = env.project();
        project.default_shell = Some("pwsh".into());
        env.save(&env.project(), &project).unwrap();
        assert!(!env.folder.exists());
        assert_eq!(raw_entries(&env.list)[0]["defaultShell"], "pwsh");
    }

    #[test]
    fn invalid_json_is_not_overwritten() {
        let env = Env::new("invalid");
        let text = "<<<<<<< ours\n{}\n";
        env.write_file(text);
        let before = env.project();
        let mut after = before.clone();
        after.default_shell = Some("pwsh".into());
        assert!(env.save(&before, &after).is_err());
        assert_eq!(std::fs::read_to_string(env.file()).unwrap(), text);
        assert!(!raw_entries(&env.list)[0].contains_key("defaultShell"));
        assert_eq!(read_saved_at(&env.list).unwrap().unreadable.len(), 1);
    }

    #[test]
    fn two_writers_keep_both_changes() {
        let env = Env::new("writers");
        let start = env.project();
        let (mut a, mut b) = (start.clone(), start.clone());
        a.default_shell = Some("pwsh".into());
        b.use_worktree = Some(false);
        env.save(&start, &a).unwrap();
        env.save(&start, &b).unwrap();
        let loaded = env.load();
        assert_eq!(loaded.default_shell, a.default_shell);
        assert_eq!(loaded.use_worktree, b.use_worktree);
    }

    #[test]
    fn global_has_no_project_file() {
        let env = Env::new("global");
        let mut global = Project::global();
        global.path = env.folder.clone();
        global.skill_args.insert("com".into(), "--apply".into());
        env.save(&Project::global(), &global).unwrap();
        assert!(!env.file().exists());
        assert!(raw_entries(&env.list)[0].contains_key("skillArgs"));
    }

    #[test]
    fn an_added_folder_brings_its_settings() {
        let env = Env::new("add");
        env.write_file(r#"{"customName":"My API"}"#);
        let added = new_project(env.folder.clone());
        assert_eq!(added.custom_name.as_deref(), Some("My API"));
    }

    #[test]
    fn an_unreadable_file_keeps_the_settings_in_memory() {
        let mut known = Project::from_path("x".into());
        known.default_shell = Some("pwsh".into());
        let mut read = known.clone();
        read.default_shell = None;
        read.extras_collapsed = true;
        let mut items = [read];
        keep_unreadable(
            &mut items,
            std::slice::from_ref(&known),
            std::slice::from_ref(&known.id),
        );
        assert_eq!(items[0].default_shell, known.default_shell);
        assert!(items[0].extras_collapsed);
    }

    #[test]
    fn assemble_keeps_what_global_saved() {
        let mut saved = Project::global();
        saved.skill_args.insert("com".into(), "--apply".into());
        saved.skill_models.insert("com".into(), "haiku".into());
        saved.doc_models.insert("docs/a.md".into(), "opus".into());
        saved.skill_efforts.insert("com".into(), "low".into());
        saved.doc_efforts.insert("docs/a.md".into(), "max".into());
        saved.extras_collapsed = true;
        let global = assemble(vec![saved.clone()]).remove(0);
        assert_eq!(global.skill_args, saved.skill_args);
        assert_eq!(global.skill_models, saved.skill_models);
        assert_eq!(global.doc_models, saved.doc_models);
        assert_eq!(global.skill_efforts, saved.skill_efforts);
        assert_eq!(global.doc_efforts, saved.doc_efforts);
        assert!(global.extras_collapsed);
    }

    #[test]
    fn global_is_saved_for_collapsed_extras_alone() {
        let mut global = Project::global();
        global.extras_collapsed = true;
        assert!(has_global_data(&global));
    }

    #[test]
    fn global_is_saved_for_a_model_alone() {
        let mut global = Project::global();
        assert!(!has_global_data(&global));
        assert!(set_entry(&mut global.doc_models, "docs/a.md", Some("opus")));
        assert!(has_global_data(&global));
        assert!(!set_entry(
            &mut global.doc_models,
            "docs/a.md",
            Some("opus")
        ));
        assert!(set_entry(&mut global.doc_models, "docs/a.md", None));
        assert!(!has_global_data(&global));
    }

    #[test]
    fn global_is_saved_for_an_effort_alone() {
        type Efforts = fn(&mut Project) -> &mut BTreeMap<String, String>;
        let maps: [Efforts; 2] = [|p| &mut p.skill_efforts, |p| &mut p.doc_efforts];
        for map in maps {
            let mut global = Project::global();
            assert!(set_entry(map(&mut global), "a", Some("high")));
            assert!(has_global_data(&global));
        }
    }
}
