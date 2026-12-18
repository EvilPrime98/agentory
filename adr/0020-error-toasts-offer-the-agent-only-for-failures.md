# 20. Error toasts offer the agent only for failures

## Status

Accepted

## Context

Error toasts can start an agent session with the error as its prompt. A refused action, such as missing input, a busy page or an unavailable feature, leaves an agent nothing to fix.

## Decision

Failures use `toast::error` or `toast::error_detail`, which offer "Send to agent". Refused actions use `toast::invalid`, which does not.

## Consequences

Every new error toast has to be classified as a failure or a refusal.
