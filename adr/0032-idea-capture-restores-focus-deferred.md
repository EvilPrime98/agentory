# 32. Idea capture restores focus after the frame

## Status

Accepted

## Context

In gpui, focus moved while a frame is being drawn does not repaint what lost or gained it.

## Decision

Closing the idea box restores the previous focus in a deferred callback.

## Consequences

Focus returns one step after the box closes, and both ends repaint.
