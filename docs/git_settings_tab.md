# Git settings tab

Settings gets a new Git tab for git options. Its first option, "Show stashes", controls the stash UI on the Git page and is on by default, which keeps the current behaviour. Not implemented yet.

## Decisions

- **Off hides all stash UI**: the stash message input, the "Stash" button and the "Stashes" list. This avoids creating stashes that the app then does not show.
- **No stash listing when off**: a Git page refresh skips `git stash list`. Existing stashes stay untouched in the repository.
- **App-wide only**: one setting stored in `prefs.json` with the other preferences, with no per-project override.
- **One option for now**: the tab holds only "Show stashes". The worktree option stays in the Sessions tab.
- **Exposed in the CLI**: `agentory settings` reads and changes it as `show-stashes` (bool, default `true`), so agents and scripts can use it.
- **Preference name and default**: `showStashes`, default `true`, so existing users see no change.
- **Tab position**: after Projects, giving General, Sessions, Projects, Git, Terminal, Speech, Shortcuts, Data. It sits with the project and workflow tabs.
- **Hint**: the option has a hint line, "Show the stash box and stash list on the Git page", in English and Spanish.
- **Live changes**: a change made through the CLI applies to an open Git page without a restart.

## Findings from the code

- `SettingsTab` in `src/ui/pages/settings.rs` lists the tabs in `SettingsTab::ALL` (7 entries) with a label key per tab from `label_key()`. `SettingsPage::render` matches each tab to its content method.
- The only existing git-related setting is `ask-worktree`, a checkbox built in `sessions_tab`.
- `checkbox` in `src/ui/components/checkbox.rs` takes no hint. `label_block` in `src/ui/pages/settings.rs` renders a label with a hint.
- In `src/ui/pages/git.rs`, `load` calls `git::stash_list` on every refresh, and the page polls every 3 seconds (`POLL`).
- `commit_box` always includes `stash_box` (input and button). `left_pane` adds `stash_rows` when the stash list is not empty.
- `stash_push` is reached from the "Stash" button and from submitting the stash input.
- `PrefsStore` in `src/state/prefs.rs` watches the preferences directory and notifies when it reloads.
- Every entry in `SETTINGS` (`src/registry.rs`) must map to a `Prefs` field whose name matches the key without dashes. `CLI.md` has a table of the keys.

## Implementation

### `src/state/prefs.rs`

Add `show_stashes: bool` to `Prefs`, `true` in `Default`.

### `src/registry.rs`

Add a `Kind::Bool` entry to `SETTINGS`: key `show-stashes`, field `showStashes`.

### `src/ui/pages/settings.rs`

- Add a `Git` variant to `SettingsTab` after `Projects`, update `ALL` and `label_key()`.
- Add the tab's content method, with the "Show stashes" checkbox and its hint, and match it in `render`.

### `src/ui/pages/git.rs`

- Pass the preference from `refresh` into `load`; when it is off, skip `git::stash_list` and return an empty list.
- When it is off, leave `stash_box` out of `commit_box` and `stash_rows` out of `left_pane`.

### `assets/locales/en.json` and `assets/locales/es.json`

Add keys for the tab label, the option label and the hint to both files.

### `CLI.md`

Add `show-stashes` to the settings table.

## Edge cases

- A `prefs.json` without `showStashes` behaves as on.
- Turning the option off leaves existing stashes in the repository; the app only stops showing them.
- Turning it back on brings the list back by the next refresh.

## Out of scope

- Per-project override of "Show stashes".
- Moving or duplicating the worktree option into the Git tab.
- Other git options.

## Open questions

- Spanish wording of the option label and hint.
- How the hint is laid out with the checkbox, since `checkbox` takes no hint.
