# 21. Error prompts drop control characters

## Status

Accepted

## Context

An error is submitted to a new agent session as a bracketed paste followed by Enter. The error can carry command output, and an escape sequence or carriage return in it could end the paste early or press keys.

## Decision

Every control character except newline and tab is removed from the error before it is pasted.

## Consequences

Command output cannot drive the terminal. Escape sequences lose their escape byte and the rest stays in the prompt as plain text.
