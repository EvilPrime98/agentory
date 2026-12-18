# 24. Inbox items leave only when handled

## Status

Accepted

## Context

A conversation enters the inbox when Claude finishes or asks something. Seeing it on screen does not mean the user acted on it.

## Decision

An item leaves only when the user replies, dismisses it or closes the session. Closing a session keeps the item while another copy of the same conversation, such as a resumed one, is still listed. Items are saved across restarts, except those whose session cannot be resumed.

## Consequences

Looking at a session does not clear its item. Items that could never be resumed are gone after a restart.
