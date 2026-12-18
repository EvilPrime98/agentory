# 29. Dialog state is inferred from keys and the screen

## Status

Accepted

## Context

Claude Code fires no hook when a dialog is answered or refused. It also notifies about a finished turn left idle, which asks nothing new.

## Decision

A dialog counts as answered once Enter, Escape, Shift+Tab or an option number is sent to the terminal. Arrows, mouse reports and wheel paging do not count. A notification for an idle session with no dialog on screen is ignored. Only the last lines of a permission dialog's detail are kept, because earlier lines can belong to the conversation above it.

## Consequences

Detection depends on how Claude Code draws and answers its dialogs, and has to follow changes to them.
