# 31. /clear moves a session to a new conversation

## Status

Accepted

## Context

Claude Code's /clear starts a new conversation under a new id inside the same process.

## Decision

A SessionStart hook runs agentory clear-hook, which leaves the new id for the app to consume. The old conversation counts as handled, and its chat view is dropped so one starts over for the new id.

## Consequences

A session's conversation id can change while it runs.
