# 16. The context report reads an undocumented transcript format

## Status

Accepted

## Context

The Context page is built from the Claude Code transcript, whose format is internal and undocumented. Observed behaviour: some `prompt_snapshot` entries carry the opening line of the system prompt (`cliPrefix`) and some do not; the snapshot stores a `__SYSTEM_PROMPT_DYNAMIC_BOUNDARY__` separator the model never sees; plain `hook_success` output reaches the model only for `SessionStart` and `UserPromptSubmit`, other hook output being reported as `hook_additional_context`; a `queued_command` is a message still waiting to be sent.

## Decision

Anything unrecognised is kept and shown, except the attachment types known to put no text in front of the model. The opening line is kept apart until the end so that snapshots without it are not read as other versions. The separator is dropped. The section Agentory appends is recognised by how it starts, which must match older versions too. Skill files are looked up only in the session's project and the user's folder, not for plugin or built-in skills.

## Consequences

A format change in Claude Code can show extra entries. Rewording the start of `AGENT_PROMPT` breaks the split for new or old sessions.
