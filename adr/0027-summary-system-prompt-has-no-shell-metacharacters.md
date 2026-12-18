# 27. The summary system prompt has no shell metacharacters

## Status

Accepted

## Context

A claude launcher that is a .cmd or .bat file runs through cmd.exe, which interprets quotes and metacharacters in arguments.

## Decision

The system prompt passed as an argument contains neither. The conversation excerpt is sent on stdin.

## Consequences

Edits to the system prompt must keep to plain words and punctuation that cmd.exe passes through.
