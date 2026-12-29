# Chat view

Close the gaps between the chat view of agent sessions and the Claude Code terminal UI, and bring in the conversation features of T3 Code and OpenCode. All five phases are implemented in `src/ui/chat/`; [how it differs from the proposal](#as-built) is at the end. The sections before it describe the view and the plan as they were beforehand.

## How it works today

- An agent session is always a real Claude Code process in a pseudo-terminal. The chat view (`ChatView` in `src/ui/chat.rs`) is a second face on that process, switched with the Terminal/Chat control in `src/ui/pages/sessions.rs`.
- **Reading:** `Tail` in `src/backend/transcripts.rs` polls the session's `.jsonl` transcript every 400 ms, and `parse_chat_line` turns each line into user text, assistant text, a tool call or a tool result.
- **Writing:** `SessionsStore::submit` in `src/state/sessions.rs` types the message into the terminal and presses Enter 400 ms later.
- **Status:** the hooks in `src/platform/status.rs` (`Notification`, `Stop`, `UserPromptSubmit`) write the event name to a file that the app polls.
- **Dialogs:** `detect_prompt` in `src/ui/chat.rs` reads the terminal screen. It is also used by `state/sessions.rs`, `state/orchestrator.rs` and `state/control_commands.rs`, so a change to it reaches the inbox and the orchestrator too.
- **Already there:** `@` file and `/` command completion, recalling sent messages with Up, Shift+Tab to change permission mode, Escape or a button to interrupt, Allow/Deny for permission prompts, collapsible tool cards, and text selection across messages.

## Decisions

- **Keep the terminal session, add structured hooks.** The chat stays on top of the interactive process and gets approvals, questions and streamed text from Claude Code hooks.
- **Headless `stream-json` was rejected.** It gives token streaming, but built-in commands that only run in the terminal UI, such as `/login`, are not available there. It would also remove the Terminal view, which focus, dictation, the orchestrator and dialog detection rely on.
- **A terminal drawer is the fallback for every dialog.** Anything the chat cannot draw shows the live terminal inside the chat, so no Claude Code feature is out of reach and native cards can be added one at a time.
- **Screen detection stays as a fallback.** It covers dialogs without a hook, and hooks that fail.
- **Rewind stays in the drawer.** Driving its menu with keystrokes was judged too fragile.

## Findings

### Problems in the current view

These come from reading the code and sampling transcripts, not from reproducing them in the running app.

| Problem | Cause |
| --- | --- |
| Claude's questions are not shown | `detect_prompt` returns nothing unless a line starts with `1. Yes`. `AskUserQuestion` was called 60 times in the 40 most recent transcripts sampled. |
| A message can be typed into an open dialog | `ChatView::send` only refuses when the session has exited. The orchestrator already refuses to type while a dialog is open ([ADR 34](../adr/0034-voice-orchestrator-is-a-limited-claude-session.md)). |
| Reading older messages jumps to the bottom | `refresh` sets `stick = 3` on every change, wherever the user has scrolled. |
| Messages sent mid-turn are missing | They are recorded as `queue-operation` lines and `queued_command` attachments, which `parse_chat_line` ignores. |
| Slash commands and their output are missing | `prompt_text` drops text starting with `<`, the wrapper Claude Code writes around commands. |
| Older messages cannot be reached | Only the last `MAX_RENDERED` (150) entries are drawn, with no way to load more. |
| Plugin skills are missing from the `/` menu | `command_candidates` in `src/backend/completions.rs` reads only the project and user `.claude` folders, plus a fixed list of 34 built-in commands. |

### What the transcript offers

The format is internal and undocumented ([ADR 16](../adr/0016-context-report-reads-an-undocumented-transcript.md)). Seen with Claude Code 2.1.x:

| Record | Use |
| --- | --- |
| `toolUseResult.structuredPatch` on edits and writes | Real diffs |
| `toolUseResult.stdout` / `stderr` / `interrupted` on Bash | Command output cards |
| `AskUserQuestion` tool call | Question card. The call was the row just before its answer in the samples checked, with a gap of seconds, so it appears to be written before the user answers. |
| `system` / `turn_duration` | Turn footer |
| `permission-mode` | Current permission mode |
| `message.model`, `effort` and `message.usage` on assistant lines | Model, effort and context use |
| `queue-operation` (`enqueue`, `dequeue`, `remove`, `popAll`) | Queued messages |
| `pr-link` | Pull request chip |
| `<session id>/subagents/agent-*.jsonl` | Subagent activity. The main transcript had no `isSidechain` lines in the sample. |

- **Thinking text is mostly absent:** 566 of 594 thinking blocks were empty. Show thinking as a state, not as content.
- **Files are large:** up to 12.5 MB, with a median of 0.8 MB. `Tail` reads the whole file on the first poll.
- **Context percentage:** `SessionUsage::context_window` in `src/state/usage.rs` uses the size a hook reported. Before the first report it goes by the model name (`has_large_window`). The composer, the usage popover and the office measure against the point where Claude Code compacts (`SessionUsage::compacts_at`), not the whole window.

### What the hooks offer

From the [hooks reference](https://code.claude.com/docs/en/hooks):

| Hook | Input | What it can do |
| --- | --- | --- |
| `PermissionRequest` | `tool_name`, `tool_input`, optional `permission_suggestions` | Return `decision.behavior` `allow` or `deny`. Allow can carry `updatedInput` and `updatedPermissions` (rules, permission mode, directories). |
| `PreToolUse` on `AskUserQuestion` | The questions | Answer with `permissionDecision: "allow"` and `updatedInput` holding the original `questions` plus `answers`, keyed by question text. Several choices are joined with commas. |
| `PreToolUse` on `ExitPlanMode` | The plan | Approve with `permissionDecision: "allow"` and the received input as `updatedInput`. |
| `MessageDisplay` | `turn_id`, `message_id`, `index`, `final`, `delta` | Receive assistant text as it is written, in batches of completed lines rather than tokens. |

- Command and HTTP hooks time out after 600 seconds by default. `MessageDisplay` defaults to 10 seconds.
- An HTTP hook returns a decision in a 2xx JSON body. By default, a failed connection does not block the call.

### What the other apps do

- **T3 Code:** follow-ups either queue or steer, and queued messages can be sent now, edited or removed. It has context chips, "Edit from here" with a choice to revert files too, `/fork`, per-thread permission modes, and checkpoints in hidden git refs ([composer](https://github.com/pingdotgg/t3code/blob/main/docs/user/composer.md), [permission modes](https://github.com/pingdotgg/t3code/blob/main/docs/user/permission-modes.md), [architecture](https://github.com/pingdotgg/t3code/blob/main/docs/internals/01_architecture.md)).
- **OpenCode:** groups exploration calls, and has a last-turn diff source, find in session, timeline, export, fork from a message, a command palette, and undo/redo ([keybinds](https://opencode.ai/docs/keybinds/), [TUI](https://opencode.ai/docs/tui/)).
- **Claude Code terminal UI:** image paste, `!` shell mode, prompt history search and stash, background tasks, task list, model, effort and thinking switches, queued messages, and rewind ([interactive mode](https://code.claude.com/docs/en/interactive-mode), [checkpointing](https://code.claude.com/docs/en/checkpointing)).

## Implementation

Each phase can ship as its own pull request into `dev`.

### 1. Reliable basics

- Split `src/ui/chat.rs` into `src/ui/chat/` with `mod.rs`, `timeline.rs`, `tools.rs`, `prompts.rs` and `composer.rs`. Keep `Prompt` and `detect_prompt` exported for their other users.
- `src/backend/transcripts.rs`: add chat items for queued messages, slash commands and their output, and turn duration. `recap_at` also uses `parse_chat_line` and must keep ignoring what it does not need.
- Follow new content only while already at the bottom, and show a "Jump to latest" button otherwise.
- Load older messages on demand.
- Refuse to send while a dialog is open, keep the draft, and point to the dialog.
- Add the terminal drawer. The chat already holds the `Terminal` entity. Check how the narrower size affects the running process, which is resized with the view.
- Draw a question card from an `AskUserQuestion` call that has no result yet. It is answered in the drawer until phase 2.

### 2. Approvals and questions

- `src/platform/status.rs`: register `PermissionRequest`, and `PreToolUse` matched to `AskUserQuestion` and `ExitPlanMode`, in `settings_json`.
- `src/cli.rs`: add a hook command beside `bare-hook` and `clear-hook`. It forwards the hook's input to the app and prints the decision. With no app or no answer it exits 0 with no output, so Claude Code can ask as usual.
- Give the app a separate loopback endpoint following `src/control.rs`, with a key per session:
  - The orchestrator's address and key must not be reused. `src/platform/pty.rs` strips them from other sessions on purpose.
  - A session's key may only submit requests. Answers come only from a click in the app, so an agent cannot approve itself.
  - `MAX_REQUEST` in `control.rs` is 64 KB, which is too small for a large file write.
- **Approval card:** the command or diff, with Allow, Always allow (from `permission_suggestions`), and Deny with a reason.
- **Question card:** one or several choices per question, plus free text.
- **Plan card:** the plan as markdown, with Approve or Keep planning.
- `src/state/sessions.rs`: feed the same requests to the inbox. Dialog state is inferred from keys and the screen today ([ADR 29](../adr/0029-dialog-state-is-inferred-from-keys-and-screen.md)), so answers given through a hook need their own "handled" signal and a new decision record.

### 3. Timeline

- Group consecutive reads and searches into one line, such as "Explored 6 files".
- Edit cards draw `structuredPatch` using the `DiffLine` type from `src/backend/git.rs`. Bash cards show the command and its output.
- Add subagent cards, a turn footer with duration and files changed, and copy buttons on messages and code blocks.
- `src/ui/components/markdown.rs`: highlight fenced code, which is plain monospace today. This needs a highlighter, and none has been chosen.
- Move to gpui's virtualized `list`. Its `FollowMode::Tail` follows new content only while scrolled to the bottom, which could replace the `stick` counter. Two things need adapting:
  - `Scrollbar::overlay` works with a `ScrollHandle`, while `list` has its own `ListState`.
  - Selection and copying use the blocks registered while drawing, so rows that are not drawn would be missing from a copy.
- Measure render, layout and paint separately before and after.

### 4. Composer

- Grow with the text instead of the fixed `COMPOSER_H`, and keep drafts per session.
- Accept pasted images and dropped files. gpui's clipboard has image and file entries. Save an image to a temporary file and reference its path in the message.
- Bottom bar with model, effort, permission mode and context use. Model and effort send `/model` and `/effort`, which Claude Code runs immediately even while working. Mode sends Shift+Tab and reads the result from `permission-mode`.
- Show queued messages as chips, with "send now" and "take back".
- Show Stop and Send separately while Claude works. Today Stop replaces Send, although Enter still sends.
- Add `!` shell mode, prompt history search, and plugin skills in the `/` menu.

### 5. Streaming and navigation

- Show `MessageDisplay` text in a provisional message, and replace it when the finished one reaches the transcript. The hook's `message_id` is not the API message id, so the two cannot be matched on it.
- Find in the conversation, jump between prompts, a command palette, and markdown export.
- A "Changes this turn" panel.
- Fork, and "Edit from here".

Every new string goes in both `assets/locales/en.json` and `assets/locales/es.json`.

## Edge cases

- `/clear` changes the conversation id and drops the chat view ([ADR 31](../adr/0031-clear-moves-a-session-to-a-new-conversation.md)), so a draft must be stored outside the view to survive it.
- Agentory closes while a request is waiting: the hook must end without a decision.
- A dialog is answered in the terminal while its card is showing: the card must go away.
- The transcript shrinks: `Tail` resets, and the timeline is rebuilt.
- Bare sessions use the same generated settings, so they get the new hooks too.
- The orchestrator session is started with the same `write_settings`, so the approval hooks must be left out for it. It must not gain a way to answer approvals either (ADR 34).

## Verification

- Parser tests with sanitized transcript samples for each new record type.
- Tests for the hook command: a decision, no app running, a timeout, and a wrong key.
- In the app: an approval, a denial with a reason, a multiple-choice question and a plan, each answered once in the chat and once in the terminal.
- In the app: scroll up while Claude writes, and check that the view stays put.
- In the app: open the longest transcript available, and compare frame times with the current view.
- Run `scripts/check.sh`.

## As built

The open questions were answered with a prototype against Claude Code 2.1.358; see [ADR 35](../adr/0035-approvals-are-answered-through-http-hooks.md).

Differences from the plan above:

- **HTTP hooks, no hook command.** `src/platform/hooks.rs` serves them, and `src/cli.rs` is unchanged.
- **Only `PermissionRequest`** is registered for approvals, questions and plans, not `PreToolUse`.
- **No "load older" button.** The virtualized list reaches every message.
- **"Edit from here"** puts the message in the composer and opens `/rewind` in the drawer.
- **Queued messages** are taken back all at once, because Claude Code's Up key does the same. "Send now" is Escape.
- **Context percentage** counts up to compaction. Until Claude Code reports the sizes, the bar uses the defaults for the model.
- **Highlighting** is a small lexer of our own (`src/ui/components/highlight.rs`), not a highlighting library.

Frame times on a 102 MB transcript, debug build, median over about 70 frames:

| | Render | Layout | Paint |
| --- | --- | --- | --- |
| Before (last 150 messages) | 1.1 ms | 10.6 ms | 1.3 ms |
| After (all messages) | 0.15 ms | 1.9 ms | 0.5 ms |

Not yet checked by hand in the app: denial with a reason, multiple-choice questions, the plan card, answering each in the terminal, scrolling up while Claude writes, text selection, find, the command palette, paste and drop, queued messages, export and fork.
