# 30. Hook events are told apart by write time

## Status

Accepted

## Context

The same event can be reported twice, such as two permission prompts in one turn, and the two reports differ only in when they were written.

## Decision

The status file's modification time is part of the event, and it is read before the contents.

## Consequences

A write landing between the two reads is seen again on the next poll instead of being lost.
