# 17. Bare sessions are built from CLI flags and marked by session id

## Status

Accepted

## Context

A bare session has no tools, MCP servers or settings files, and replaces Claude Code's system prompt. `--safe-mode` would also skip the status hooks. A command line through a `.cmd` shim does not keep line breaks, long text or empty arguments intact. `/clear` starts a new transcript. Output of a `SessionStart` hook on stdout is added to the model's context.

## Decision

Pass the individual flags instead of `--safe-mode`, attach empty values with `=`, and pass the system prompt with `--system-prompt-file`. Mark a transcript as bare with one empty file named after its session id, written by both the app and the `agentory bare-hook` process that runs after `/clear`. The hook prints nothing on stdout. A new bare session always starts in the project folder, never in a worktree.

## Consequences

A bare session resumes bare from the history. Marker files are never removed.
