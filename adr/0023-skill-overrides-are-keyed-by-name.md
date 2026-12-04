# 23. Inherited skill overrides respect global and project skills of the same name

## Status

Accepted

## Context

A skill override in the project settings is keyed by name, so an `"off"` meant for an inherited skill also disables a global skill or a project copy with that name.

## Decision

Names shared with a global skill are left to isolation: stopping inheritance does not turn them off, and the inherited row cannot be toggled. Installing a project copy of an inherited skill lifts its `"off"`.

## Consequences

An inherited skill that shares its name with a global skill cannot be turned off on its own.
