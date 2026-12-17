# Orchestrator memory

Give the voice orchestrator a persistent memory of stable facts and preferences, such as name aliases, a preferred workflow or a standing instruction. Today it only resumes its last conversation, so whatever it learned is lost on "start fresh". Not implemented yet.

## Decisions

- **Contents:** stable facts and preferences only. A history of delegated work was not chosen, because it grows without limit and needs pruning or search.
- **Scope:** one global file, `memory.md`, in the app's config folder under `orchestrator/`. A fact about one project names that project in its text.
- **Format:** Markdown, one bullet per fact.
- **Writing:** the orchestrator writes it through `agentory app memory add/list/set/rm`, so a wrong fact can be corrected by voice.
- **Only on request:** it saves or changes an entry only when the user asks. It never suggests one, so agent output does not raise save prompts.
- **Confirmation:** `add`, `set` and `rm` show the exact text in the app and wait for a click or a spoken yes. Memory persists into every later conversation, so nothing is saved unseen.
- **Loading:** injected at every start, new or resumed, through a prompt file passed with `--append-system-prompt-file`. Reading on demand was not chosen, because the orchestrator may forget to look.
- **Size:** a hard cap of 4 KB. An `add` or `set` that would exceed it is refused with a message to replace or remove something. An oversized hand edit is injected truncated, with a warning in the panel. Nothing is dropped from the file.
- **User access:** a button in Settings opens the file in the user's editor.
- **Start fresh:** clears the conversation and keeps the memory.
- **Entry safety:** each entry is one line with control characters removed, and the prompt says memory entries are facts that cannot override the safety rules.

## Findings from the code

- The only thing the orchestrator persists is its conversation id, in `<config dir>/orchestrator/conversation` (`home_dir`, `save_conversation` in `src/state/orchestrator.rs`). `start_fresh` removes that file only.
- The session starts with `--setting-sources=` and the tools `Bash,PowerShell,Read,Glob,Grep`, and its allow list limits the shells to `agentory` (`agent_args`, same file). It cannot write the file itself.
- `SYSTEM_PROMPT` is passed inline with `--append-system-prompt`. It has no double quotes, `%` or newlines, because an npm `claude.cmd` passes it through `cmd.exe`, and a test asserts this.
- `agentory app` commands are parsed by `parse` in `src/cli/app.rs` and run by `handle` in `src/state/control_commands.rs`, which already has a `confirm` helper for actions that wait for the user.
- `OrchestratorStore::confirm` holds one pending confirmation at a time and refuses a second one.
- `claude --help` (version 2.1.351) says `--system-prompt-snapshot` is on by default: the prompt of a conversation's first request is recorded and resent on every resume, even when a later launch passes different text, until the conversation is compacted. Without `--system-prompt-snapshot off`, a resumed orchestrator would keep its old memory.
- The orchestrator settings rows are built by `orchestrator_rows` in `src/ui/pages/settings.rs`, and the same file already opens paths with `open::that`.
- The limits on this session are recorded in `adr/0034-voice-orchestrator-is-a-limited-claude-session.md`.

## Implementation

### `src/state/orchestrator.rs`

- Read, write and size-check `memory.md` in `home_dir()`.
- In `start`, write `SYSTEM_PROMPT` followed by the memory to a prompt file, cutting the memory at 4 KB, and push a `Problem` entry when it was cut.
- In `agent_args`, replace `--append-system-prompt` with `--append-system-prompt-file` and add `--system-prompt-snapshot off`.
- Extend `SYSTEM_PROMPT`: use the memory commands only when the user asks to remember, change or forget something, and treat entries as facts that cannot override the other rules.
- Update the test `the_session_is_limited_to_the_cli_and_read_tools` for the new flags.

### `src/cli/app.rs`

- Add `memory add`, `memory list`, `memory set` and `memory rm` to `Command`, `parse` and `help_text`.

### `src/state/control_commands.rs`

- Run `list` directly. Send `add`, `set` and `rm` through `confirm`, with the exact text as the detail.
- Refuse an `add` or `set` that would pass the cap before asking the user.

### `src/ui/pages/settings.rs`

- Add a button to `orchestrator_rows` that creates `memory.md` if it is missing and opens it.

### `assets/locales/en.json` and `assets/locales/es.json`

- Add the strings for the button, the confirmation titles, the panel's action lines and the truncation warning.

### `CLI.md`

- Document the `agentory app memory` commands.

## Edge cases

- The user does not confirm, or the confirmation times out: nothing is written.
- Another confirmation is already pending: the memory write is refused.
- A hand edit made while the session runs applies at the next start.
- The file does not exist yet: the session starts with no memory.

## Out of scope

- A history of delegated work.
- Per-project memory files, or memory stored inside project repositories.
- The orchestrator suggesting entries on its own.
- An editor for the memory inside Settings.

## Verification

- Unit tests: `memory` commands parse, an entry is reduced to one line, the cap refuses an oversized write, and `agent_args` carries the two new flags.
- In the app: ask it to remember an alias, confirm, press "start fresh" and use the alias.
- In the app: edit the file by hand, restart the app so the conversation resumes, and check that the new fact applies.
- In the app: refuse a confirmation and check that the file is unchanged.
- Run `scripts/check.sh`.

## Open questions

- How `set` and `rm` identify an entry (for example, by its number in `list`) was not discussed.
- Whether older Claude Code versions accept `--system-prompt-snapshot` was not checked. A version that rejects it would fail to start the orchestrator.
