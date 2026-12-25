# Approvals are answered through HTTP hooks

The chat view answers permission requests, questions and plans from a `PermissionRequest` hook that
posts to a loopback endpoint of the app (`platform::hooks`). `MessageDisplay` posts to the same
endpoint, which gives the chat the text while it is written.

Checked against Claude Code 2.1.358:

- While a `PermissionRequest` hook waits, the terminal shows its dialog, and either side can answer.
  `PreToolUse` on `AskUserQuestion` hides the dialog until the hook returns, so it is not used.
- `PermissionRequest` also fires for `AskUserQuestion` and `ExitPlanMode`, and `updatedInput`
  answers them.
- HTTP hooks work for both events, so no process is started per batch of text, and a closed app is a
  refused connection that Claude Code ignores.
- Claude Code neither kills the hook nor closes the connection when the user answers in the terminal.

So the app has to notice a terminal answer itself. A request leaves when the transcript records the
result of the same call, when an answer key was pressed and the screen shows no dialog, or when the
turn ends. The dialog state of [ADR 29](0029-dialog-state-is-inferred-from-keys-and-screen.md) still
covers dialogs without a hook.

Each session gets its own key, in its generated settings file. The key only submits requests: a
decision comes from a click in the app, so an agent cannot approve itself. The orchestrator session
gets no hooks ([ADR 34](0034-voice-orchestrator-is-a-limited-claude-session.md)).
