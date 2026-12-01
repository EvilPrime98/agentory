use serde_json::json;

use super::commands::{find_project, io, save};
use super::workflow::take_value;
use super::{SettingError, err, pretty, take_flag};
use crate::state::projects;

fn usage(message: &str) -> SettingError {
    err("usage", format!("{message}. See `agentory project --help`"))
}

pub fn dispatch(args: &mut Vec<&str>, json: bool) -> Result<String, SettingError> {
    let project_arg = take_value(args, "--project")?;
    match args.split_first() {
        Some((&"name", rest)) => name(project_arg.as_deref(), &mut rest.to_vec(), json),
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
    if let Some(value) = next
        && all[at].set_custom_name(value)
    {
        save(&all)?;
    }
    let project = &all[at];
    Ok(if json {
        pretty(&json!({ "name": project.display_name(), "folderName": project.name }))
    } else {
        project.display_name().to_string()
    })
}

pub fn help_text() -> String {
    "Read or change the name Agentory shows for a project. The folder and its worktrees are not \
     renamed. The project is the registered project containing the current directory; pass \
     --project <path> to override. Global cannot be renamed. The running app reloads changes; \
     open sessions keep their names.\n\n\
     USAGE:\n  \
     agentory project name              print the name shown\n  \
     agentory project name NAME         set a custom name\n  \
     agentory project name --clear      back to the folder name\n\n\
     FLAGS:\n  \
     --project PATH   project directory\n  \
     --json           JSON output (the default when stdout is not a terminal)\n\n\
     A name is trimmed and its line breaks become spaces. A blank name, or the folder name, \
     removes the custom name. JSON output is {\"name\", \"folderName\"}.\n\n\
     Errors go to stderr with a non-zero exit code (1 file error, 2 bad usage, including \
     not_registered)."
        .to_string()
}
