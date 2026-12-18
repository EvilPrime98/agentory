# Usage limits

Make the 5-hour and weekly plan usage reliable. Today the app often shows "Usage unavailable — showing last known values", because its only source is an undocumented endpoint and a single failed request raises the warning. Not implemented yet.

## Decisions

- **"The day":** the 5-hour window. The Pro plan has no daily limit. Today's share of the weekly limit and today's token count were not chosen.
- **Source:** the `rate_limits` data Claude Code passes to a status line command is the main source, with the usage endpoint as fallback. The status line alone only updates while a session is active; the endpoint alone may keep failing.
- **Warning:** the popover always shows the age of the numbers ("updated 3m ago"). It greys out and warns, giving the reason, only when they are older than about 15 minutes. A window past its reset time shows 0%.
- **Expired sign-in:** Agentory stays read-only on Claude Code's credentials and shows the last numbers with "sign-in expired, start a session to update". Renewing the token was not chosen, because a mistake or a race can sign the user out of Claude Code.
- **Existing status line:** Agentory records the numbers, then runs the user's own status line command and shows its output.
- **Fallback timing:** the endpoint is asked only when no session has reported for 5 minutes, at most every 5 minutes, waiting longer after each 429.
- **Fallback identity:** requests identify as `agentory/<version>`. Sending Claude Code's User-Agent was not chosen, because it is impersonation.
- **Header:** the pill shows both windows, compactly.

## Findings from the code

- `UsageStore` in `src/state/usage.rs` polls `https://api.anthropic.com/api/oauth/usage` every 120 s (`LIMITS_INTERVAL`). Opening the popover also asks, with a 30 s debounce (`LIMITS_DEBOUNCE`).
- `refresh_limits` sets `unavailable` on any failure: unreadable credentials, expired token, network error or timeout, a non-success status, or an unrecognised response.
- The failure reason is logged with `tracing::debug!`, and the default log filter is `info` (`src/platform/logging.rs`), so the actual failures are not in the log.
- `fetch_limits` reads the token from `~/.claude/.credentials.json`, never renews it, and sends no `User-Agent`.
- The last numbers are held in memory only.
- The popover shows `usage.stale` whenever `unavailable` is set. The header pill shows the 5-hour window only and greys out on the same flag (`src/ui/shell/usage_pill.rs`).
- Sessions are started with `claude --settings <generated file>`, built by `settings_json` and written by `write_settings` in `src/platform/status.rs`. It holds hooks and no `statusLine`.
- One manual request to the endpoint returned 200, with 5-hour and weekly values. That account had no global status line set.
- The [status line documentation](https://code.claude.com/docs/en/statusline) gives `rate_limits.five_hour` and `rate_limits.seven_day`, each with `used_percentage` and `resets_at`. They appear only for claude.ai subscribers (or behind a Claude apps gateway with a spend limit), after the session's first API response, and each window can be absent.
- Users report persistent 429 responses from the endpoint ([#31021](https://github.com/anthropics/claude-code/issues/31021), [#31637](https://github.com/anthropics/claude-code/issues/31637)). Anthropic has not confirmed a cause.

## Implementation

### `src/platform/status.rs`

- Add a `statusLine` command to the generated settings. It records the reported limits, then runs the user's own status line command, found in the global or project settings, and shows its output.

### `src/state/usage.rs`

- Take the limits reported by sessions as the main source.
- Ask the endpoint only under the fallback timing above, as `agentory/<version>`.
- Track the age of the numbers and the reason for the last failure.
- Show a window past its reset time as 0%.

### `src/ui/shell/usage_pill.rs`

- Show both windows in the header pill.
- Show the age in the popover. Grey out and give the reason only for old numbers.

### `assets/locales/en.json` and `assets/locales/es.json`

- Add the strings for the age, the reasons and the weekly label in the header.

## Edge cases

- No session has had a response yet: the endpoint fallback provides the numbers.
- The sign-in has expired and no session is reporting: the last numbers stay, with their age.
- A window resets while nothing is reporting: it shows 0%.
- The user already has a status line: its output still appears.
- The endpoint answers 429: the wait before the next request grows.

## Out of scope

- A daily figure, whether a share of the weekly limit or a token count.
- Renewing or writing Claude Code's sign-in token.
- Sending Claude Code's User-Agent.

## Verification

- In the app: start a session, get one response, and check that both windows update and match Claude Code's `/usage`.
- In the app: with a custom status line set, check that its output still appears in a session.
- In the app: leave it idle past the warning threshold with the endpoint failing, and check the age and the reason.
- Run `scripts/check.sh`.

## Open questions

- The full plan was summarised but not explicitly confirmed.
- These proposed details were not confirmed: saving the last numbers across restarts; logging fetch failures as warnings with their reason; the newest report winning when several sessions report; doing the work on its own branch off `dev` with a PR into `dev`.
- Which failure has been causing the warning is not known. Rate limiting and an expired sign-in are the likely ones.
- Whether the orchestrator session, which also uses `write_settings` (`src/state/orchestrator.rs`), should report limits or chain a status line was not discussed.
- What a session's status line shows when the user has none of their own was not discussed.
