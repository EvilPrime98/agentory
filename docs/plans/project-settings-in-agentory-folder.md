# Store project settings in `.agentory/project.json`

Planned against commit `a5f2274` (`dev`) **plus uncommitted work** that adds `skillEfforts` and
`docEfforts` to `Project`. Land that work first. Line numbers below include it.

## Goal

A project's Agentory settings travel with its folder. Copying, moving or cloning the folder (when
`.agentory` is committed) and adding it in Agentory brings them back.

Acceptance criteria:

1. Custom name, commands, hidden detected commands, default shell, worktree choice, docs and issues
   folders, and the arguments, models and efforts of skills and docs are saved in
   `<project>/.agentory/project.json`.
2. Adding a folder that has this file, on any machine, restores those settings.
3. Existing settings move on the first start after the upgrade, with a backup and no user action. A
   project whose folder is missing or read-only loses nothing.
4. The file cannot set the project's id, path, GitHub account or commit author.
5. A file that is not valid JSON, for example with merge conflict markers, is never overwritten.
6. CLI commands, arguments and JSON output are unchanged, and the running app still picks up CLI
   changes.
7. `scripts/check.sh` passes.

## Current state

Every per-project setting is a field of `Project` (`src/model/mod.rs:70`), saved in one list,
`<config dir>/projects.json`. The config dir is `%APPDATA%\Agentory` on Windows, or
`AGENTORY_CONFIG_DIR` (`config_dir`, `src/state/prefs.rs:253`).

| Data | Today | After |
|---|---|---|
| `customName`, `useWorktree`, `defaultShell`, `docsDir`, `issuesDir` | `projects.json` | project file |
| `commands`, `hiddenDetected` | `projects.json` | project file |
| `skillArgs`, `skillModels`, `skillEfforts`, `docModels`, `docEfforts` | `projects.json` | project file |
| `id`, `name` (folder name), `path`, list order | `projects.json` | stays: describes this machine |
| `githubAccount`, `gitAuthor` | `projects.json` | stays: personal identity |
| `extrasCollapsed` | `projects.json` | stays: view state, would dirty git on each fold |
| Everything of the Global project | `projects.json` | stays: its path is the home folder |
| Task board, plan, workflows | `.agentory/` already | unchanged |
| Workflow runs (`runs_dir`, `src/backend/workflow.rs:168`), inbox and ideas (`src/state/focus.rs`) | config dir | out of scope: history and notes, not settings |

How it is read and written:

- `read_saved` and `write_saved` (`src/state/projects.rs:31`, `:45`) are the only file access.
  `write_saved` rewrites the whole list through a temp file and a rename.
- `ProjectsStore` (`:14`) keeps the list in memory. Each setter ends in `save()` (`:206`).
  `watch` (`:108`) watches the config dir and calls `reload` (`:146`).
- The CLI reads the list, changes one entry and calls `commands::save` (`src/cli/commands.rs:70`).
  Callers: `commands::dispatch` (`:138`), `name` and `extras` in `src/cli/project.rs`, and
  `ProjectFolder` with `set_in_project` (`src/cli.rs:282`, `:322`).
- Everything else reads `Project` fields from memory and needs no change.

Patterns to reuse:

- `Prefs::save_changes` (`src/state/prefs.rs`) writes only the keys that changed and keeps unknown
  ones. `read_map_at` (`:271`) and `write_map_at` (`:290`) do the file work, refuse a file that is not a
  JSON object, and write atomically.
- `ProjectsStore::select` (`src/state/projects.rs:502`) re-reads detected commands from the folder, with no watcher.
- `string_or_none` and `author_or_none` (`src/model/mod.rs`) tolerate values of the wrong type.

## Approach

Keep `Project` flat in memory and split it only when it is read or written. One list of JSON keys
decides which ones live in the project file.

```json
{
  "customName": "My API",
  "useWorktree": true,
  "defaultShell": "pwsh",
  "commands": [{ "id": "dev", "name": "Dev", "command": "npm run dev" }],
  "skillModels": { "deploy": "opus" }
}
```

The format is the same as in `projects.json`, and an unset key is absent.

**Reading.** Start from the `projects.json` entry and overlay the listed keys found in the project
file. The project file wins; the entry fills keys it lacks, which covers data not migrated yet. Any
other key in the project file is ignored, which gives criterion 4. If the file is unreadable or has the
wrong shape, log a warning and use the entry alone.

**Writing.** `write_saved` gets the state before and after the change. For each project except Global:

1. Changed keys are the listed keys that differ between before and after, plus any listed key still in
   the `projects.json` entry on disk. The second part is the migration.
2. With no changed keys, leave the project file alone.
3. Otherwise read the file, set or remove only those keys, and write it if the result differs. Create
   `.agentory` only when the project folder exists, so an unplugged drive does not become an empty
   folder.
4. On success, save the `projects.json` entry without the listed keys. On failure, keep them in the
   entry.

Then write `projects.json`, always and last, as today. Its watcher event is what tells the running app
about a CLI change, and a crash in between leaves the data in both files, not in neither.

Alternatives rejected:

- **Keep `projects.json` and add export/import:** needs a manual step before the old machine is gone, and
  the copies diverge.
- **Write both files:** two sources of truth for the same value, with no way to tell which is newer.
- **Move the settings into a nested struct in `Project`:** touches every reader for no gain in behaviour.
- **One file per setting:** more files and watchers for values that are small and edited together.
- **Watch every `.agentory` folder:** open directory handles can block renaming a project folder on
  Windows. Selecting the project re-reads the file instead.

## Steps

### 1. Give each CLI command one save point

Files: `src/cli/commands.rs`, `src/cli/project.rs`, `src/cli.rs`.

- In `commands::dispatch`, clone the list after reading it. Run the command, and save once if it
  succeeded and the list changed. Remove the `save` calls from `add`, `set`, `rm`, `restore` and `shell`.
- Do the same in `name`, `extras` and `set_in_project`, so each has the list before and after.
- `io` (`src/cli/commands.rs:24`) says "could not access projects.json". Change it to "could not access
  the project settings".

Proof: `cargo test --locked --test commands_cli --test project_cli --test settings_cli` passes with
the tests unchanged.

### 2. Read and write the project file

Files: `src/state/project_file.rs` (new), `src/state/mod.rs`, `src/state/projects.rs`,
`src/state/prefs.rs`, and the CLI callers from step 1.

- Make `read_map_at` and `write_map_at` `pub(crate)`.
- Add the new module:

  ```rust
  pub const KEYS: [&str; 12] = [
      "customName", "useWorktree", "defaultShell", "docsDir", "issuesDir",
      "commands", "hiddenDetected",
      "skillArgs", "skillModels", "skillEfforts", "docModels", "docEfforts",
  ];

  /// `<project>/.agentory/project.json`
  pub fn path(project: &Path) -> PathBuf;
  /// `entry` with the keys of the project file laid over it. A missing file is not an error.
  pub fn overlay(entry: &Project) -> io::Result<Project>;
  /// Sets or removes `changed` in the file, taking the values from `values`.
  pub fn apply(project: &Path, changed: &[&str], values: &Map) -> io::Result<()>;
  ```

- `read_saved` overlays every project except Global.
- Change the writer to `write_saved(before: &[Project], after: &[&Project]) -> io::Result<()>` with the
  rules above. A project missing from `before` counts as having no settings.
- Return an error, after writing `projects.json`, when a real change failed and the project file exists:
  the old file would win on the next read. With no file, as in a read-only folder, the entry is the
  store, so log a warning and succeed.
- Before the first write that removes listed keys from `projects.json`, copy it to `projects.json.bak`
  unless that exists.
- `ProjectsStore` gets a `saved: Vec<Project>` field holding the list as last loaded or saved. `save`
  passes it as `before`, then updates it. Update it in `load` and `reload` too.
- `find_project` (`src/cli/commands.rs:47`) returns an `io` error when the found project's file is
  unreadable, so `commands list` does not print an empty list as if it were the truth.

Unit tests, in temp folders:

- Each key of a fully populated `Project` is either in `KEYS` or in an explicit list of keys that stay.
  A future field then fails the test until someone decides where it belongs.
- Round trip; unknown keys survive; clearing a value removes its key; no change means no write.
- `id`, `path`, `githubAccount` and `gitAuthor` in the project file are ignored.
- A missing project folder is not created, and its settings stay in `projects.json`.
- Invalid JSON is left byte for byte as it was.
- Two writers that start from the same state and change different keys both keep their change.
- Global never writes `~/.agentory/project.json`.

CLI tests: `stored` in `tests/commands_cli.rs:51` and `tests/project_cli.rs` reads `projects.json`. Point
the assertions on moved keys at the project file, and keep `extrasCollapsed` on `projects.json`. In
`tests/settings_cli.rs:91`, `defaultShell` starts in `projects.json`: assert that it moves when
`docs-dir` is set. Also cover the backup, and an unreadable file giving exit code 1 without being changed.

Proof: `cargo test --locked --workspace`.

### 3. Finish the app side

Files: `src/state/projects.rs`, `assets/locales/en.json`, `assets/locales/es.json`.

- `load`: if the `projects.json` on disk still has listed keys on a project other than Global, save
  once. This moves everyone's settings at the first start.
- `add`: overlay the new `Project` before it is listed and saved. This is what restores settings on
  another machine.
- `select`: re-read the project's file before `detect`, and update `saved` with it, so a `git pull`
  or a hand edit shows up.
- `reload`: when a project's file is unreadable, keep the settings in memory instead of showing none.
- `save`: take `cx`. On an error, show a toast with a new key, `projects.save_failed`, besides the
  existing log line, then let `reload` bring back what is on disk.
- `sidebar.remove_project.keeps_files` says the commands and settings are lost. Say instead that they
  stay in the folder's `.agentory`, while the GitHub account and commit author are forgotten.

Proof: unit tests for the overlay on add and for keeping settings on an unreadable reload. Then, with
`AGENTORY_CONFIG_DIR` set to a scratch folder holding an old-format `projects.json`:

1. Start the app. The settings are in `.agentory/project.json`, gone from `projects.json`, and in
   `projects.json.bak`.
2. Close it, move the project folder, start with an empty config dir and add the folder. Name, commands,
   shell and skill choices are back. GitHub account and author are not.
3. With the app open, run `agentory commands add` in the project. The command appears in the sidebar.
4. Put invalid text in the project file and edit a command. A toast appears and the file is unchanged.

### 4. Document it

- `CLI.md`: under `agentory commands` and `agentory project`, say where the settings are stored.
- `README.md:121`: app data no longer holds most project settings. Explain how to migrate: copy or commit
  `.agentory/`, add the folder, then pick the account and author again.
- `adr/0042-project-settings-live-in-the-project.md` (new): which keys move, why identity stays, and the
  limits under Risks.
- `adr/0038-skill-models-are-launch-flags.md`: the choice is now saved in the project file. Its limit
  about older versions dropping the fields no longer holds for that file.

Proof: `scripts/check.sh`, then `graphify update .`.

## Risks

- **New untracked file.** Migration adds `.agentory/project.json` to each project that has settings, and
  it shows in `git status` unless `.agentory` is ignored. Committing it shares commands with the team, so
  the README must warn against secrets in command lines.
- **Commands from a cloned repository.** A cloned project can now bring its own custom commands, skill
  arguments and models. They run only when clicked or asked for, like the `package.json` scripts and
  `.agentory/workflows` Agentory already reads. The sidebar shows a command's name, not its line.
- **Nearest `.agentory` lookup.** `workflow`, `graphify` and `tasks` use the nearest parent that has an
  `.agentory` folder (`project`, `src/cli/workflow.rs:67`). A registered subfolder of a monorepo that
  gains the folder becomes that project instead of its parent. `tasks` is unaffected in Agentory
  sessions, which set `$AGENTORY_PROJECT`.
- **Older versions.** An older app sees the projects without the moved settings. If it is running during
  the migration, it can write its copy back: the project file still wins, but a key cleared since may
  return. Close older copies before upgrading.
- **Rollback.** Restore `projects.json.bak` over `projects.json`. Changes made after the migration are
  only in the project files.
- **Shell ids differ between systems.** `shells::pick` (`src/platform/shells.rs:76`) already falls back
  to the first shell available.

## Assumptions

- "Migrate" means moving a project to another folder or computer. App-wide preferences (`prefs.json`) are
  out of scope.
- Agentory does not edit the user's `.gitignore`. Whether to commit `.agentory` stays their choice. This
  repository ignores it, so its own settings travel only with a folder copy.
- When both files hold the same key, the project file wins whole. Lists and maps are not merged.

## Open questions

1. Should the GitHub account and commit author travel too? The plan keeps them out: a committed file would
   publish an email address, and a cloned repository could choose the identity used for commits. If they
   should survive a folder copy, a separate, git-ignored `.agentory/project.local.json` is the way.
2. Is it acceptable that the first start writes to every project that has settings? The alternative is to
   move each project at its next change, which leaves untouched projects behind when migrating.
