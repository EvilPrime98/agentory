# The voice orchestrator is a Claude Code session limited to the CLI

The orchestrator that drives the app by voice is its own Claude Code session in a docked panel, not an entry of the sessions list: a session tab would disappear as soon as it opened another page. It reuses dictation and the user's Claude subscription. A built-in model-API assistant, and a fast command router in front of Claude, were rejected.

Speech gets misheard and agent output can carry instructions, so the app enforces the limits, not the prompt:

- The session gets `agentory` and read-only tools, `--permission-mode dontAsk`, no settings files (their allow rules would widen the shell) and no MCP servers. It therefore does not load user or project skills.
- It always runs `claude` from `PATH`, not the `claude-command` setting: a wrapper could drop those flags.
- The CLI reaches the app over a loopback socket with a key made at startup and given only to this session.
- Risky actions wait in the app for a click, or a spoken yes that the app reads from the transcript itself. The orchestrator has no way to answer. Writes that the app would later execute (`commands add|set`, `claude-command`) are risky too.
- A prompt is never typed while the target shows a dialog, cannot start with `!`, and carries no control characters.

Not done: spoken replies, a wake word, an always-on microphone, a system-wide hotkey.
