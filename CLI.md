# Agentory CLI

Agentory ships a small command-line interface on the same binary as the desktop app. It lets you (or an agent running inside an Agentory session) read and change app settings and manage project workflows without opening the UI. Changes apply live: the running app picks them up automatically.

```
agentory settings <command>
agentory workflow <command>
agentory graphify <command>
agentory commands <command>
agentory project <command>
agentory tasks <command>
agentory app <command>
```

Only `agentory` with no arguments, or `agentory --smoke [SECS]`, launches the desktop app. Inside the voice orchestrator session both are refused with exit code `2`.

| Invocation | Behavior |
| --- | --- |
| `agentory --help`, `-h`, `help` | List the areas and exit `0`. |
| `agentory --version` | Print the version and exit `0`. |
| `agentory --smoke [SECS]` | Launch the app and quit after `SECS`. Used by the self-build check. |
| Anything else | Print an error to stderr and exit `2`. |

Agent sessions started by Agentory get the CLI on their `PATH` (a small `agentory` / `agentory.cmd` shim is written to `<config dir>/cli`), so an agent can call it directly.

## Conventions

| Topic | Behavior |
| --- | --- |
| Output | Human-readable on a terminal. JSON when stdout is not a terminal, or when `--json` is passed. |
| `--help`, `-h` | After the area: print its help and exit `0`. Running an area with no command prints help and exits `2`. |
| Errors | Written to stderr (as `{"error": {"code", "message", "allowed"}}` in JSON mode). |
| Exit codes | `0` success, `1` file/IO error, `2` bad usage, invalid value or invalid workflow. |

## `agentory settings`

Read and change the app settings stored in `prefs.json` (in the Agentory config directory, e.g. `%APPDATA%\Agentory` on Windows).

| Command | Description |
| --- | --- |
| `agentory settings list` | Print every setting and its current value. With `--json`, also includes default, type, allowed values and description. |
| `agentory settings get KEY` | Print the current value of one setting. |
| `agentory settings set KEY VALUE` | Validate and save a new value. |
| `agentory settings reset KEY` | Restore the default value. |

```sh
agentory settings list
agentory settings set theme dark
agentory settings set terminal-font-size 15
agentory settings get notifications
agentory settings reset claude-command
```

### Per-project folders

`docs-dir` and `issues-dir` can also be overridden for one project: add `--project PATH` to `get`, `set` or `reset`. `PATH` must be inside a project already added in the app. No other key accepts the flag, and neither does `list`.

| Command | Description |
| --- | --- |
| `agentory settings get KEY --project PATH` | Print the folder in effect: the project's override, else the app-wide value. |
| `agentory settings set KEY VALUE --project PATH` | Save an override. An empty value removes it. |
| `agentory settings reset KEY --project PATH` | Remove the override. |

```sh
agentory settings set docs-dir documentation
agentory settings set docs-dir notes/specs --project .
agentory settings reset docs-dir --project .
```

A folder is a relative path inside the project. Absolute paths, `..` and the project root (`.`) are rejected. Changing a folder never moves or creates files.

### Settings

| Key | Type | Allowed | Default | Description |
| --- | --- | --- | --- | --- |
| `theme` | choice | `system`, `light`, `dark` | `system` | Light or dark palette. `system` follows the OS appearance. |
| `language` | choice | `system`, `english`, `spanish` | `system` | Interface language. `system` follows the OS locale. |
| `claude-command` | string | any | empty | Program started in each agent session. Empty means `claude` from `PATH`. |
| `ask-worktree` | bool | `true`, `false` | `true` | Offer a git worktree when starting a session in a git project. |
| `show-stashes` | bool | `true`, `false` | `true` | Show the stash box and stash list on the Git page. |
| `send-doc-prompt` | bool | `true`, `false` | `false` | Submit the prompt, not just type it, when running a doc from the Docs page. |
| `doc-prompt` | string | any | `@{doc} -> implement` | Prompt for running a doc from the Docs page. `{doc}` is the doc path relative to the project. Empty restores the default. |
| `docs-dir` | folder | relative path | `docs` | Docs folder, relative to the project root. Empty restores the default. |
| `issues-dir` | folder | relative path | `issues` | Local issues folder (used without a GitHub remote), relative to the project root. Empty restores the default. |
| `notifications` | bool | `true`, `false` | `true` | Toast when a session needs input or finishes. |
| `chimes` | bool | `true`, `false` | `true` | Play a sound when a session finishes, needs input or fails. Sounds and volume come from `~/.donechime.json`. |
| `fullscreen-agents` | bool | `true`, `false` | `true` | Launch agent sessions in Claude Code's fullscreen renderer. |
| `terminal-font-size` | number | `9` to `28` | `13` | Terminal font size in points. |

The exact list is always available from `agentory settings --help`.

## `agentory workflow`

Manage the workflows of a project: multi-step prompt pipelines stored as JSON under `<project>/.agentory/workflows/`.

The project is the current directory, or the nearest parent containing a `.agentory` folder. Pass `--project PATH` to point elsewhere.

| Command | Description |
| --- | --- |
| `agentory workflow list` | List workflows (id, name, step count). |
| `agentory workflow show ID` | Show a workflow with all its steps. |
| `agentory workflow create NAME --prompt TEXT [--step-name N] [--model M] [--skill S]...` | Create a workflow with a first step. `--prompt` is required. The id is derived from the name and made unique. |
| `agentory workflow apply ID\|- [--file PATH]` | Replace a whole definition from JSON (stdin by default). `-` takes the id from the JSON. Unknown ids are created. |
| `agentory workflow rename ID NAME` | Rename a workflow. |
| `agentory workflow delete ID [--yes]` | Delete a workflow. `--yes` is required when running on a terminal. |
| `agentory workflow step add ID [--at POS] [--name N] [--prompt P] [--model M] [--skill S]...` | Insert a step (appended unless `--at` is given). |
| `agentory workflow step set ID POS [--name N] [--prompt P] [--model M] [--skill S]... [--clear-skills]` | Edit fields of one step. Only the flags you pass change. |
| `agentory workflow step rm ID POS` | Remove a step. |
| `agentory workflow step move ID FROM TO` | Move a step to another position. |

### Flags

| Flag | Description |
| --- | --- |
| `--project PATH` | Project directory (default: auto-detected from the current directory). |
| `--json` | JSON output. |
| `--yes` | Confirm `delete` on a terminal. |
| `--skill S` | Repeatable. Setting skills on `step set` replaces the existing list. |
| `--clear-skills` | Remove all skills from a step. |

Step positions are **1-based**.

### Workflow JSON

```json
{
  "id": "review",
  "name": "Review",
  "steps": [
    { "name": "Analyze", "prompt": "Analyze: {{input}}", "model": "", "skills": [] },
    { "name": "Summarize", "prompt": "Summarize this:\n{{prev}}", "model": "", "skills": [] }
  ]
}
```

### Prompt variables

| Variable | Replaced with |
| --- | --- |
| `{{input}}` | The input given when the workflow is run. |
| `{{prev}}` | Output of the previous step. |
| `{{stepN}}` | Output of step `N`. Only earlier steps are allowed. |

### Validation

A workflow is rejected (exit `2`) when:

- the id contains anything other than letters, digits, `-` or `_`;
- the name is empty;
- there are no steps;
- a step has an empty name or prompt;
- a prompt references `{{stepN}}` for a step that has not run yet.

### Examples

```sh
# Create, then extend
agentory workflow create "Bug triage" --prompt "Reproduce: {{input}}" --step-name Reproduce
agentory workflow step add bug-triage --name Fix --prompt "Fix the bug found in:\n{{prev}}"
agentory workflow step move bug-triage 2 1

# Replace from a file or stdin
agentory workflow apply bug-triage --file triage.json
cat triage.json | agentory workflow apply -

# Work on another project
agentory workflow list --project ~/code/my-app

# Delete without a prompt
agentory workflow delete bug-triage --yes
```

## `agentory graphify`

Show and refresh a project's [graphify](https://github.com/safishamsi/graphify) knowledge graph. The project is the current directory (or the nearest parent with a `.agentory` folder); `--project PATH` overrides. It shells out to `graphify` on `PATH`.

| Command | Does |
| --- | --- |
| `agentory graphify status` | Installed version, graph present, node count, last built (unix seconds), stale |
| `agentory graphify update` | Runs `graphify update .` (AST only, no API cost) |

A full build uses an LLM, so it is started from the Graphify page in the app (or with `/graphify` in a session), not from the CLI.

`status` JSON: `{"installed": bool, "version": str|null, "graph": bool, "nodes": int|null, "built_at": int|null, "stale": bool, "report": path|null}`.

If `graphify` is missing, `status` reports `installed: false` and `update` fails with error code `not_installed` (exit 2).

```sh
agentory graphify status
agentory graphify update --project ~/code/my-app
```

## `agentory commands`

Manage a project's custom commands and default shell (the commands section of the sidebar). The project is the registered project containing the current directory; `--project PATH` overrides. The CLI never registers projects: add them in the app. Running a command stays in the app.

Commands, hidden detected commands and the default shell are stored in `<project>/.agentory/project.json`. If that file is not valid JSON, the commands fail with error code `io` (exit `1`) and leave it as it is.

| Command | Does |
| --- | --- |
| `agentory commands list` | Custom commands, then detected ones (package.json, Cargo.toml, pyproject, Makefile, ...) |
| `agentory commands add NAME --command CMD [--shell S] [--model M] [--effort E]` | Add a custom command; the id is derived from the name and made unique |
| `agentory commands set ID [--name N] [--command CMD] [--shell S] [--clear-shell] [--model M] [--effort E]` | Edit a custom command |
| `agentory commands rm ID [--yes]` | Remove a custom command (`--yes` required on a terminal) |
| `agentory commands shell [NAME\|--clear]` | Read, set or clear the project's default shell |

Shell values are the ids available on this machine: `pwsh`, `powershell`, `cmd`, `git-bash`, `wsl` on Windows, `shell` elsewhere. Others fail with error code `invalid` and the allowed list.

A command that starts with a slash command, such as `/deploy --prod` or `/plugin:skill`, and has no shell of its own runs in a new Claude session instead of a terminal, with the whole line submitted. The project's default shell does not change this; `--shell` does. A first word with a second `/`, such as `/usr/bin/env`, is a path and runs in a terminal.

Such a command can name the model (`fable`, `opus`, `sonnet`, `haiku`) and effort (`low`, `medium`, `high`, `xhigh`, `max`) its session starts with. Without them, or after `--model default` or `--effort default`, Claude Code's settings decide. Passing either for a terminal command fails with `invalid`, and `set` drops them when it turns a command into a terminal one.

Git Bash rewrites an argument that starts with `/` into a Windows path, so there put `MSYS_NO_PATHCONV=1` in front of `agentory commands add` or `set`.

`list` JSON: an array of `{"id", "name", "command", "shell", "model", "effort", "source"}` where `source` is `custom` or `detected`. Detected commands have `id: null` and are read-only.

Errors (all exit `2`): `not_registered` (directory is not inside a registered project), `not_found` (no custom command with that id), `read_only` (the id given is a detected command), `invalid`, `usage`, `confirm_required`.

```sh
agentory commands add "Dev server" --command "npm run dev" --shell pwsh
agentory commands add "Deploy" --command "/deploy --prod" --model opus --effort high   # runs in Claude
agentory commands set dev-server --clear-shell
agentory commands shell git-bash
agentory commands rm dev-server --yes
```

## `agentory project`

Read or change how Agentory shows a project: its name, and whether its extras are folded. The project is the registered project containing the current directory; `--project PATH` overrides. It works whether or not the app is running.

The custom name is stored in `<project>/.agentory/project.json`, like the other settings that travel with the folder. Whether the extras are folded stays in `projects.json` in the Agentory config directory.

### Name

Renaming leaves the folder and its worktrees alone. Global cannot be renamed.

| Command | Does |
| --- | --- |
| `agentory project name` | Print the name shown: the custom name, else the folder name |
| `agentory project name NAME` | Set a custom name |
| `agentory project name --clear` | Go back to the folder name |

Surrounding spaces are trimmed and line breaks become spaces. A blank name, or the folder name, removes the custom name. Open sessions keep their names.

JSON output, for all three: `{"name", "folderName"}`. Errors (all exit `2`): `not_registered`, `usage`.

```sh
agentory project name "My API"
agentory project name --clear --project ~/code/my-app
```

### Extras

Extras are the page rows under a project's `EXTRAS` header in the sidebar. Folding them leaves COMMANDS and the sessions.

| Command | Does |
| --- | --- |
| `agentory project extras` | Print `expanded` or `collapsed` |
| `agentory project extras collapse` | Fold the extras |
| `agentory project extras expand` | Unfold them |

All three accept `--global` instead of `--project PATH`, for the Global project. JSON output: `{"extrasCollapsed": bool}`. Setting the current value again succeeds. Errors (all exit `2`): `not_registered`, `usage`.

```sh
agentory project extras collapse
agentory project extras expand --global
```

## `agentory tasks`

The shared task board of a project, stored in `.agentory/tasks.json` and shown in the agent office. Agents use it like an issue tracker: claim a task, do the work, close it. The project is `$AGENTORY_PROJECT` (set in Agentory sessions), else the nearest directory with `.agentory`; `--project PATH` overrides. Claiming and closing are done as `$AGENTORY_SESSION` (as `user` outside a session).

| Command | Description |
| --- | --- |
| `agentory tasks list [--status open\|claimed\|done]` | List tasks. |
| `agentory tasks show ID` | Print one task with its body and result. |
| `agentory tasks post TITLE [--body TEXT] [--write]` | Add an open task. `--write` marks a task that changes files: the app gives its worker a worktree. |
| `agentory tasks claim [ID]` | Claim a task, or the oldest open one when `ID` is omitted. Prints `no open tasks` (`null` in JSON) when none is left. |
| `agentory tasks close ID [--summary TEXT]` | Mark a task done. Only its assignee can. |
| `agentory tasks release ID` | Put a claimed task back on the board. Only its assignee can. |

Error codes: `not_found`, `taken`, `not_owner`, `closed`, `invalid`, `usage`, `io`. The board file is locked while it is rewritten, so concurrent claims never give one task to two agents.

## `agentory app`

Drives the running app. It works only inside the [voice orchestrator](adr/0034-voice-orchestrator-is-a-limited-claude-session.md) session, which gets a loopback address and a key in `AGENTORY_CONTROL` and `AGENTORY_CONTROL_KEY`. Turn the orchestrator on with `agentory settings set voice-orchestrator true`; `ctrl-alt-o` opens its panel and toggles the microphone.

| Command | Description |
| --- | --- |
| `agentory app state` | Page, selected project, focused project and active session. |
| `agentory app projects` | Projects with their ids, and whether each one is expanded in the sidebar. |
| `agentory app focus [--project P]` | Like **Focus** on a project: the sidebar lists only it and Global. The selected project when `--project` is omitted. |
| `agentory app unfocus` | List every project again. |
| `agentory app expand [--project P]` | Open the project's fold in the sidebar. If its rows would still be hidden, it also shows the sidebar, leaves compact mode, drops another project's focus or clears the search, and says which. |
| `agentory app collapse [--project P]` | Close the project's fold. |
| `agentory app open PAGE [--project P]` | `sessions`, `settings`, `claude-settings`, `skills`, `docs`, `git`, `github`, `history`, `workflows`, `graphify` or `office`. |
| `agentory app session list\|show\|new\|prompt\|select\|close` | Read, start, prompt, switch and close sessions. |
| `agentory app session approve\|deny\|answer` | Answer another agent's dialog. |
| `agentory app skill list\|search\|install\|enable\|disable\|remove` | Manage a project's skills. |
| `agentory app command list\|run\|stop` | Run custom and detected commands in a terminal. A custom [slash command](#agentory-commands) starts an agent session instead. |
| `agentory app terminal open [--project P] [--shell S]` | Open a terminal (`pwsh`, `powershell`, `cmd`, `git-bash`, `wsl` or `shell`) and wait for its prompt. Without `--shell`, the project's default or the last used one. |
| `agentory app terminal run ID TEXT` | Type one command line at an empty prompt. |
| `agentory app terminal send ID TEXT` | Type one line to answer what a running program asks. |
| `agentory app terminal key ID KEY` | Press `enter`, `esc`, `tab`, `up`, `down`, `left`, `right`, `ctrl-c` or `ctrl-d`. |
| `agentory app memory list` | The facts the orchestrator remembers, numbered. |
| `agentory app memory add TEXT` | Remember one fact. |
| `agentory app memory set N TEXT` | Replace entry `N` of `list`. |
| `agentory app memory rm N` | Forget entry `N`. |

The app asks the user before closing a working session, approving a permission, installing or removing a skill. In the orchestrator session it also asks before `commands add|set|rm`, `workflow apply|delete`, `workflow step rm` and changing `claude-command`.

The `terminal` commands work on any shell terminal, not on agent sessions. Everything they type waits for a yes to the exact text, except `ctrl-c`. Each one returns up to 200 lines of output with a `state`: `finished` (back at the prompt), `waiting_or_silent` (no new output for 8 seconds and no prompt) or `running` (still going after 60 seconds, or less when the confirmation took long).

The memory is `orchestrator/memory.md` in the app's config folder, one bullet per fact, limited to 4 KB and loaded each time the orchestrator starts. `memory add`, `set` and `rm` always ask the user, showing the exact text. **Settings** has a button that opens the file.
