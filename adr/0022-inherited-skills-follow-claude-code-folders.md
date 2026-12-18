# 22. Inherited skills come from parent folders up to the git root

## Status

Accepted

## Context

Claude Code loads `.claude/skills` from the folders above a project, up to the git root, as well as from the project and global folders.

## Decision

The inherited skills are those of the parent folders up to the git root. A project outside a repository, or at its root, has none. A parent whose skills folder is the global one is not counted.

## Consequences

The list has to change if Claude Code changes which folders it loads.
