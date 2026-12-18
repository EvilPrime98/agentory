# 26. AI summaries are written only for unwatched turns

## Status

Accepted

## Context

A summary of a waiting session costs Claude usage, and a user watching the session does not need one.

## Decision

Summaries are a preference. One is written right away for a turn the user did not watch, otherwise when they leave the session. It runs the installed claude CLI once with a small model, no tools, no settings and no saved transcript. A permission dialog is shown in its own words instead of the summary.

## Consequences

The recap taken from the transcript stays on screen until a summary arrives, and when summarising fails.
