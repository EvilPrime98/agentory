# Skill models are launch flags

The model picked for a skill on the Skills page, or for a doc on the Docs page, is saved in the
project file (ADR 0043) and passed to the new session as `claude --model`. It is not written to `SKILL.md`.

- Syncing or updating a skill replaces its folder with the repo's copy, which would lose the
  choice.
- A project's `SKILL.md` may be committed, and a synced skill that was edited looks locally
  changed.
- Typing `/model` ahead of the skill would need two timed submissions into the terminal.

The limits that follow:

- It applies to the Skills page's Run and the Docs page's Play only. `/skill` typed in a running
  session, and skills dropped on an office worker, keep that session's model.
- It lasts for the whole session, not only the skill's turn.
- The Global project's choices are in `projects.json`, and a version of the app without these fields
  drops them the next time it saves that file.

A skill can name its own `model` in `SKILL.md`. Until another model is picked, the selector shows
that one and Run passes it, so the whole session starts on it.

Claude Code applies the field to the turn that runs `/skill`, over `--model`. So another choice for
such a skill takes effect after that turn only, and the selector's tooltip says so. This was seen
with Claude Code 2.1.358 in an interactive session. Headless mode (`claude -p`) ignored the field.

A custom command that is a slash command has its own model and effort, saved with the command and
passed as `--model` and `--effort`. It does not follow the choice made for that skill on the Skills
page, and the limits above about the session and the skill's own `model` hold for it too.
