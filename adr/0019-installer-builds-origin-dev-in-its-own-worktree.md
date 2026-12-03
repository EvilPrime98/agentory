# 19. The installer is built from origin/dev in its own worktree

## Status

Accepted

## Context

The installer script resets and cleans the worktree it builds in. A leftover folder without its `.git` file makes `git -C` act on the surrounding checkout.

## Decision

The script reuses the worktree only when its `.git` file exists, and otherwise prunes and adds it again.

## Consequences

A damaged build folder never causes the developer's checkout to be reset or cleaned.
