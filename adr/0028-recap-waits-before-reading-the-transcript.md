# 28. The recap waits before reading the transcript

## Status

Accepted

## Context

Claude Code may still be writing the transcript when its hook fires.

## Decision

The recap is read a short delay after the hook event.

## Consequences

The goal and result of a new inbox item appear slightly after the item.
