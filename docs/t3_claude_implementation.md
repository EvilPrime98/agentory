# How T3 Code implements Claude

How T3 Code runs Claude on a subscription sign-in and draws the conversation in a GUI, as a reference for our own apps. Read from the T3 Code source at commit `103704d80d`, with `@anthropic-ai/claude-agent-sdk` `^0.3.321`. Source paths below are relative to that repository.

## Core idea

T3 Code has no Claude OAuth code. It drives the unmodified Claude Code CLI installed on the machine, which holds the credentials and does the billing. T3 Code never reads, stores or sends a token.

```
app ─┬─ Agent SDK query() ─┐
     ├─ claude -p ─────────┼─> claude (installed, unmodified) ─> Anthropic
     └─ claude auth ... ───┘     credentials in CLAUDE_CONFIG_DIR or the OS keychain
```

## Policy limits

Quoted from Anthropic's pages as read on 2026-12-14. Recheck before shipping.

- [Legal and compliance](https://code.claude.com/docs/en/legal-and-compliance): "Developers building products or services that interact with Claude's capabilities, including those using the Agent SDK, should use API key authentication [...] Anthropic does not permit third-party developers to offer Claude.ai login into their own applications, or to route requests through Free, Pro, Max, or Ultra plan credentials on behalf of their users."
- Same page: this does not "prevent an end user from signing in to the unmodified Claude Code binary with their own Claude subscription". Running Claude Code inside a product has separate conditions there, including Commercial Terms.
- [Agent SDK overview](https://code.claude.com/docs/en/agent-sdk/overview): no claude.ai login or rate limits in third-party products "unless previously approved".

| App | Sign-in |
| --- | --- |
| Only its author runs it, on their own plan | Subscription. Neither page explicitly permits or bans SDK use for this. |
| Other people use it | API key or cloud provider, unless Anthropic's conditions for the case are checked or approval is given. |

## Running Claude

Paths in this table are under `apps/server/src`.

| Job | Method | Source |
| --- | --- | --- |
| Sign in | Spawn `claude auth login --claudeai`, feed the pasted code to stdin, confirm with exit code 0 and `claude auth status --json`. | `provider/ClaudeAuth.ts` |
| Several accounts | One `CLAUDE_CONFIG_DIR` each. Never change `HOME`: that hides the macOS Keychain sign-in. | `provider/Drivers/ClaudeHome.ts` |
| Environment | Remove the variables of a parent Claude Code session and `ELECTRON_RUN_AS_NODE`. Set `CLAUDE_CODE_ENTRYPOINT`. | `provider/Drivers/ClaudeHome.ts` |
| Binary | On Windows the SDK cannot spawn `.cmd` or `.ps1` shims, so resolve the real `.exe`. | `provider/Drivers/ClaudeExecutable.ts` |
| Account, plan, models | `query()` with a prompt that never yields, then `initializationResult()`. No model request. | `provider/ClaudeProvider.ts` |
| Usage limits | An experimental SDK call (percent 0-100) plus `rate_limit_event` messages during turns (0-1). | `provider/claudeUsageLimits.ts` |
| Chat | One long-lived `query()` per thread fed by a queue. `sessionId` when new, `resume` later, `claude_code` system prompt preset with `append`. | `orchestration-v2/Adapters/ClaudeAdapterV2.ts` |
| Approvals | `canUseTool` becomes a UI prompt. "For session" adds permission rules with `destination: "session"`. | same |
| Titles, commit messages | `claude -p --json-schema` with tools, MCP, hooks and persistence off, prompt on stdin. | `textGeneration/ClaudeTextGeneration.ts` |
| Token accounting | Parse the JSONL transcripts under `<config>/projects`, deduplicated by message and request id. | `provider/Drivers/claudeUsage.ts` |

### Traps

- An idle conversation should not keep a CLI process. T3 Code closes it after 2 minutes and resumes later (`orchestration-v2/ProviderSessionManager.ts`).
- Iterate the `Query` object itself. Its raw generator's `return()` can deadlock an interrupt.
- MCP servers that carry tokens go in through `setMcpServers()` after init, which keeps them out of process arguments.
- Keep the tail of stderr to explain startup failures, but do not show it to users as is: it can hold private text.
- Sign-in and limit failures can arrive as a `success` result with `is_error` set.

### Forcing subscription billing

T3 Code passes `ANTHROPIC_API_KEY` and the other provider variables through, because it supports them. An app meant to run only on a subscription should delete them from the child environment:

```ts
for (const name of [
  "ANTHROPIC_API_KEY",
  "ANTHROPIC_AUTH_TOKEN",
  "ANTHROPIC_BASE_URL",
  "CLAUDE_CODE_USE_BEDROCK",
  "CLAUDE_CODE_USE_VERTEX",
  "CLAUDE_CODE_USE_FOUNDRY",
  // Set by a parent Claude Code session; see ClaudeHome.ts for the full list.
  "CLAUDECODE",
  "CLAUDE_CODE_SESSION_ID",
  "CLAUDE_CODE_MESSAGING_SOCKET",
  "CLAUDE_CODE_MESSAGING_TOKEN",
]) delete env[name];
```

Claude settings files can still override this, so also check that the account reports a `subscriptionType` and no `apiKeySource`.

### Minimal session

```ts
const inbox: SDKUserMessage[] = [];
let wake: (() => void) | undefined;
async function* prompt() {
  for (;;) {
    const next = inbox.shift();
    if (next) yield next;
    else await new Promise<void>((resolve) => (wake = resolve));
  }
}

const q = query({
  prompt: prompt(),
  options: {
    pathToClaudeCodeExecutable: claudePath,
    env,
    cwd,
    settingsDelivery: "initialize", // needs Claude Code 2.1.327+
    includePartialMessages: true,
    canUseTool,
    systemPrompt: { type: "preset", preset: "claude_code" },
  },
});

async function send(text: string) {
  inbox.push({ type: "user", message: { role: "user", content: text }, parent_tool_use_id: null });
  wake?.();
  // next() by hand: breaking out of for-await would close the session.
  for (;;) {
    const { value, done } = await q.next();
    if (done) throw new Error("Claude Code exited.");
    if (value.type === "result") return value;
  }
}
```

This sketch handles one turn at a time and ignores the extra results that background tasks can produce, which T3 Code tracks.

## Drawing the conversation

A terminal receives characters and draws them in a grid. T3 Code turns the SDK's structured messages into typed objects, each with its own React component.

```
SDK messages ─> adapter ─> turn items ─> WebSocket ─> client state ─> rows ─> React
               (server)     (typed)                                  (virtualized)
```

### Turn items

The UI depends on these types, not on Claude's message format (`packages/contracts/src/orchestrationV2.ts`). The main ones:

| Claude produces | Turn item | Shown as |
| --- | --- | --- |
| Text | `assistant_message` | Markdown |
| Thinking | `reasoning` | Thinking row |
| `Bash` | `command_execution` | Command, output, exit status |
| `Edit`, `Write` | `file_change` | File name and diff |
| Web search or fetch | `web_search` | Queries and results |
| Other tools | `dynamic_tool` | Generic tool entry |
| Permission request | `approval_request` | Approve and deny controls |

### Streaming

- The server batches text into 50 ms updates instead of one per token (`orchestration-v2/Adapters/ProviderTextDeltaCoalescer.ts`, `orchestration-v2/ThreadLiveEventCoalescer.ts`, under `apps/server/src`).
- A text delta carries an offset. The client appends it only if the offset matches, and otherwise resyncs (`packages/client-runtime/src/state/orchestrationV2Projection.ts`).
- Large bodies can be left off the wire and fetched when needed.

### Rows and performance

Paths are under `apps/web/src/components`.

- Items are not rows. `chat/MessagesTimeline.logic.ts` groups tool calls into work logs and folds the work of earlier turns.
- The list is virtualized with `LegendList` and follows the bottom unless the reader scrolls up (`chat/MessagesTimeline.tsx`).
- While a reply streams, Markdown is split into blocks and only the last is re-parsed (`chat/markdownStreamBlocks.ts`). Syntax that spans blocks falls back to the whole message.
- Parsed Markdown is cached, so scrolling back or switching threads does not parse again (`chat/markdownRenderer.ts`).

### What to copy

1. A small union of item types: text, tool call, approval, error.
2. A reducer that updates items by id as messages arrive.
3. One component per type, with a generic fallback for unknown tools.
4. Batched text updates and block-by-block Markdown.
5. List virtualization once long conversations feel slow.

`MessagesTimeline.tsx` and `ChatMarkdown.tsx` are each about 2,400 lines, so copy the structure rather than the files. T3 Code is MIT licensed; keep its copyright notice if copying source.

## Verification status

- **Run** (Windows 11, Claude Code 2.1.346, subscription sign-in): a standalone version of the pattern above passed the account and usage check, a `claude -p` structured answer, a two-turn chat, resume and a type check. The snippets here are trimmed from it and were not run separately.
- **Not tested:** `claude auth login` from an app, `canUseTool` on a real tool call, `interrupt`, a second `CLAUDE_CONFIG_DIR`.
- **Read from source only:** everything under "Drawing the conversation".
- **Open:** whether personal use of the Agent SDK on one's own subscription is permitted. The two policy pages do not say.
