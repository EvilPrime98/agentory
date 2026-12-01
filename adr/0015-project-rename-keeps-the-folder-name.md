# 15. Renaming a project keeps its folder name

## Status

Accepted

## Context

A project can be shown under a name the user chooses. Its worktree paths are built from the folder
name stored in `Project::name`.

## Decision

A rename stores the chosen name in `custom_name` and leaves `name` unchanged.

## Consequences

Text shown to the user reads `display_name()`. Code that builds worktree paths reads `name`.
