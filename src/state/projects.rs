//! The project list shown in the sidebar, persisted in `<config dir>/Agentory/projects.json`.

use std::collections::{BTreeMap, HashMap};
use std::path::PathBuf;

use gpui::Context;

use crate::backend::account;
use crate::backend::scripts::{self, DetectedCommand};
use crate::model::{CustomCommand, Folder, GLOBAL_ID, GitAuthor, Project, new_id};
use crate::state::prefs;

#[derive(Default)]
pub struct ProjectsStore {
    pub items: Vec<Project>,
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

pub fn read_saved() -> std::io::Result<Vec<Project>> {
    let p = path().ok_or_else(|| std::io::Error::other("no config directory"))?;
    match std::fs::read_to_string(&p) {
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

pub fn write_saved(projects: &[&Project]) -> std::io::Result<()> {
    let p = path().ok_or_else(|| std::io::Error::other("no config directory"))?;
    if let Some(dir) = p.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let json = serde_json::to_string_pretty(projects).map_err(std::io::Error::other)?;
    let tmp = p.with_extension(format!("json.tmp{}", std::process::id()));
    std::fs::write(&tmp, json)?;
    std::fs::rename(&tmp, &p).inspect_err(|_| {
        let _ = std::fs::remove_file(&tmp);
    })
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
            items,
            ..Self::default()
        };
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
        let Ok(saved) = read_saved() else { return };
        let items = assemble(saved);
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

    pub fn hide_detected(&mut self, id: &str, label: &str, cx: &mut Context<Self>) {
        let Some(project) = self.items.iter_mut().find(|p| p.id == id) else {
            return;
        };
        if project.hidden_detected.iter().any(|l| l == label) {
            return;
        }
        project.hidden_detected.push(label.to_string());
        self.detect(id);
        self.save();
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
        self.save();
        self.revision += 1;
        cx.notify();
    }

    fn save(&self) {
        account::register(&self.items);
        let kept: Vec<&Project> = self
            .items
            .iter()
            .filter(|p| !p.is_global() || has_global_data(p))
            .collect();
        if let Err(e) = write_saved(&kept) {
            tracing::warn!("could not save projects: {e}");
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
                let project = Project::from_path(path);
                let id = project.id.clone();
                self.items.push(project);
                self.detect(&id);
                self.save();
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
        self.save();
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
        self.save();
        self.revision += 1;
        cx.notify();
    }

    pub fn set_custom_name(&mut self, id: &str, name: &str, cx: &mut Context<Self>) {
        let Some(project) = self.items.iter_mut().find(|p| p.id == id) else {
            return;
        };
        if project.set_custom_name(name) {
            self.save();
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
        self.save();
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
        self.save();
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
            self.save();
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
            self.save();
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
            self.save();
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
            self.save();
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
            self.save();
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
        self.save();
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
        self.save();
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
        self.save();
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
        self.save();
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
        self.save();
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
            self.save();
            self.revision += 1;
            cx.notify();
        }
    }

    pub fn select(&mut self, id: &str, cx: &mut Context<Self>) {
        if self.selected.as_deref() != Some(id) && self.get(id).is_some() {
            self.selected = Some(id.to_string());
            self.detect(id);
            self.revision += 1;
            cx.notify();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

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
