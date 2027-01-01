use serde_json::json;

use super::commands::{find_project, io, save};
use super::workflow::take_value;
use super::{SettingError, err, pretty, take_flag};
use crate::model::Project;
use crate::state::projects;

fn usage(message: &str) -> SettingError {
    err("usage", format!("{message}. See `agentory project --help`"))
}

pub fn dispatch(args: &mut Vec<&str>, json: bool) -> Result<String, SettingError> {
    let project_arg = take_value(args, "--project")?;
    match args.split_first() {
        Some((&"name", rest)) => name(project_arg.as_deref(), &mut rest.to_vec(), json),
        Some((&"extras", rest)) => extras(project_arg.as_deref(), &mut rest.to_vec(), json),
        Some((other, _)) => Err(usage(&format!("unknown command `{other}`"))),
        None => Err(usage("missing command")),
    }
}

fn name(
    project_arg: Option<&str>,
    rest: &mut Vec<&str>,
    json: bool,
) -> Result<String, SettingError> {
    let clear = take_flag(rest, "--clear");
    if let Some(flag) = rest.iter().find(|a| a.starts_with("--")) {
        return Err(usage(&format!("unknown flag `{flag}` for `name`")));
    }
    let next = match (rest.as_slice(), clear) {
        ([], false) => None,
        ([], true) => Some(""),
        ([value], false) => Some(*value),
        _ => return Err(usage("pass either a name or --clear, not both")),
    };
    let mut all = projects::read_saved().map_err(|e| io(&e))?;
    let at = find_project(&all, project_arg)?;
    let before = all.clone();
    if let Some(value) = next
        && all[at].set_custom_name(value)
    {
        save(&before, &all)?;
    }
    let project = &all[at];
    Ok(if json {
        pretty(&json!({ "name": project.display_name(), "folderName": project.name }))
    } else {
        project.display_name().to_string()
    })
}

fn extras(
    project_arg: Option<&str>,
    rest: &mut Vec<&str>,
    json: bool,
) -> Result<String, SettingError> {
    let global = take_flag(rest, "--global");
    if let Some(flag) = rest.iter().find(|a| a.starts_with("--")) {
        return Err(usage(&format!("unknown flag `{flag}` for `extras`")));
    }
    let next = match rest.as_slice() {
        [] => None,
        ["collapse"] => Some(true),
        ["expand"] => Some(false),
        _ => return Err(usage("pass `collapse`, `expand` or nothing")),
    };
    if global && project_arg.is_some() {
        return Err(usage("pass either --global or --project, not both"));
    }
    let mut all = projects::read_saved().map_err(|e| io(&e))?;
    let at = if global {
        // Global is saved only once it holds something, so it is often not in the file.
        all.iter().position(Project::is_global).unwrap_or_else(|| {
            all.push(Project::global());
            all.len() - 1
        })
    } else {
        find_project(&all, project_arg)?
    };
    let before = all.clone();
    if let Some(value) = next
        && all[at].extras_collapsed != value
    {
        all[at].extras_collapsed = value;
        save(&before, &all)?;
    }
    let collapsed = all[at].extras_collapsed;
    Ok(if json {
        pretty(&json!({ "extrasCollapsed": collapsed }))
    } else if collapsed {
        "collapsed".to_string()
    } else {
        "expanded".to_string()
    })
}

pub fn help_text() -> String {
    "Read or change how Agentory shows a project: its name, and whether its extras (the page \
     rows under the EXTRAS header) are folded. The project is the registered project containing the \
     current directory; pass --project <path> to override. The running app reloads changes.\n\n\
     USAGE:\n  \
     agentory project name              print the name shown\n  \
     agentory project name NAME         set a custom name\n  \
     agentory project name --clear      back to the folder name\n  \
     agentory project extras            print `expanded` or `collapsed`\n  \
     agentory project extras collapse   fold the extras\n  \
     agentory project extras expand     unfold them\n\n\
     FLAGS:\n  \
     --project PATH   project directory\n  \
     --global         the Global project (`extras` only)\n  \
     --json           JSON output (the default when stdout is not a terminal)\n\n\
     A name is trimmed and its line breaks become spaces. A blank name, or the folder name, \
     removes the custom name. Renaming leaves the folder and its worktrees alone, open sessions \
     keep their names, and Global cannot be renamed. JSON output is {\"name\", \"folderName\"} \
     for `name` and {\"extrasCollapsed\"} for `extras`.\n\n\
     Errors go to stderr with a non-zero exit code (1 file error, 2 bad usage, including \
     not_registered)."
        .to_string()
}
