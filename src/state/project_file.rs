//! The settings that travel with a project's folder, in `<project>/.agentory/project.json`.

use std::io;
use std::path::{Path, PathBuf};

use crate::model::Project;
use crate::state::prefs::{self, Map};

/// The `Project` keys saved in the project file. Every other key stays in `projects.json`.
pub const KEYS: [&str; 12] = [
    "customName",
    "useWorktree",
    "defaultShell",
    "docsDir",
    "issuesDir",
    "commands",
    "hiddenDetected",
    "skillArgs",
    "skillModels",
    "skillEfforts",
    "docModels",
    "docEfforts",
];

pub fn path(project: &Path) -> PathBuf {
    project.join(".agentory").join("project.json")
}

pub fn to_map(project: &Project) -> io::Result<Map> {
    match serde_json::to_value(project).map_err(io::Error::other)? {
        serde_json::Value::Object(map) => Ok(map),
        _ => Err(io::Error::other("a project is not a JSON object")),
    }
}

pub fn settings_of(project: &Project) -> io::Result<Map> {
    let mut map = to_map(project)?;
    map.retain(|k, _| KEYS.contains(&k.as_str()));
    Ok(map)
}

fn lay(entry: &Project, settings: &Map) -> io::Result<Project> {
    let mut map = to_map(entry)?;
    for key in KEYS {
        if let Some(value) = settings.get(key) {
            map.insert(key.to_string(), value.clone());
        }
    }
    serde_json::from_value(map.into()).map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))
}

/// Gives `into` the settings of `from`, including the unset ones.
pub fn replace_settings(into: &mut Project, from: &Project) {
    let replaced = to_map(into).and_then(|mut map| {
        map.retain(|k, _| !KEYS.contains(&k.as_str()));
        map.extend(settings_of(from)?);
        serde_json::from_value(map.into()).map_err(io::Error::other)
    });
    match replaced {
        Ok(project) => *into = project,
        Err(e) => tracing::warn!("could not copy the settings of {}: {e}", from.name),
    }
}

/// The whole file, refused when its settings do not have the expected shape.
fn read(project: &Path) -> io::Result<Map> {
    let file = path(project);
    let map = prefs::read_map_at(&file)?;
    lay(&Project::from_path(project.to_path_buf()), &map).map_err(|e| {
        io::Error::new(
            io::ErrorKind::InvalidData,
            format!("{} is not valid: {e}", file.display()),
        )
    })?;
    Ok(map)
}

/// `entry` with the keys of the project file laid over it. A missing file is not an error.
pub fn overlay(entry: &Project) -> io::Result<Project> {
    lay(entry, &read(&entry.path)?)
}

pub fn apply(project: &Path, changed: &[&str], values: &Map) -> io::Result<()> {
    // Writing would recreate the folder of a project on an unplugged drive.
    if !project.is_dir() {
        return Err(io::Error::new(
            io::ErrorKind::NotFound,
            format!("{} is not a folder", project.display()),
        ));
    }
    let old = read(project)?;
    let mut new = old.clone();
    for &key in changed {
        match values.get(key) {
            Some(value) => {
                new.insert(key.to_string(), value.clone());
            }
            None => {
                new.remove(key);
            }
        }
    }
    if new == old {
        return Ok(());
    }
    prefs::write_map_at(&path(project), &new)
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;

    use super::*;
    use crate::model::{CustomCommand, GitAuthor};

    #[test]
    fn every_key_of_a_project_has_a_place() {
        let map = BTreeMap::from([("a".to_string(), "b".to_string())]);
        let set = Some("x".to_string());
        // No `..`, so a new field has to be filled in here.
        let project = Project {
            id: "p".into(),
            name: "n".into(),
            custom_name: set.clone(),
            path: "x".into(),
            use_worktree: Some(true),
            skill_args: map.clone(),
            skill_models: map.clone(),
            skill_efforts: map.clone(),
            doc_models: map.clone(),
            doc_efforts: map,
            default_shell: set.clone(),
            commands: vec![CustomCommand {
                id: "c".into(),
                name: "c".into(),
                command: "c".into(),
                shell: None,
                model: None,
                effort: None,
            }],
            hidden_detected: vec!["h".into()],
            extras_collapsed: true,
            docs_dir: set.clone(),
            issues_dir: set.clone(),
            github_account: set,
            git_author: GitAuthor::parse("a", "a@b"),
        };
        let stays = [
            "id",
            "name",
            "path",
            "extrasCollapsed",
            "githubAccount",
            "gitAuthor",
        ];
        let keys: Vec<String> = to_map(&project).unwrap().keys().cloned().collect();
        assert_eq!(keys.len(), KEYS.len() + stays.len());
        for key in keys {
            assert!(
                KEYS.contains(&key.as_str()) != stays.contains(&key.as_str()),
                "{key}"
            );
        }
    }
}
