# 25. Parked ideas are not tasks

## Status

Accepted

## Context

The project task board is claimed by agents. A parked idea is a note the user has not decided to act on. Both parked ideas and the inbox live in focus.json.

## Decision

Ideas are kept apart from the task board, and nothing claims them on its own. An unreadable focus.json is renamed to focus.json.bad before the app continues with an empty board.

## Consequences

An idea is only started by the user. The next save cannot overwrite ideas held in a file the app failed to read.
