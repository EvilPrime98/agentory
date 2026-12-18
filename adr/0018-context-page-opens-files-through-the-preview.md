# 18. The Context page reuses the document preview and has fixed-height rows

## Status

Accepted

## Context

A folding group animates its height, which must be known beforehand. Sources can live outside the project. A carriage return is drawn as a glyph.

## Decision

List rows have a fixed height. A source outside the project's skills opens in the document preview with its absolute path, which replaces the project folder when the two are joined. Line endings are normalised before the text is shown.

## Consequences

Rows cannot wrap onto more lines. The document preview must keep accepting absolute paths.
