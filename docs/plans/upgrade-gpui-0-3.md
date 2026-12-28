# Upgrade gpui-ce to 0.3.0 and fix wrapping before closing punctuation

Planned against commit `2d40786` (`dev`). Paths starting with `gpui-ce-0.3.0/`, `gpui_ce_parley-0.3.0/`
or `parley-0.11.1/` are the published crate sources under `$CARGO_HOME/registry/src/*/`.

## Goal

Wrapped text never starts a line with closing punctuation. Today "…can read its token (GH_TOKEN)."
can wrap as `(GH_TOKEN` / `).`.

Acceptance criteria:

1. No soft wrap falls directly before `)`, `]`, `}`, `!`, `?`, `>` or a closing `"` that follows a word.
2. A word wider than its container (URL, path, hash) still splits instead of overflowing, as it does now.
3. The text area and text input keep their caret, selection, click, drag, scroll and IME behaviour.
4. `scripts/check.sh` passes and `agentory --smoke` exits cleanly.
5. Dragging the window over a long list, and typing in a long file, are not visibly slower than before.

## Current state

**Root cause.** In gpui-ce 0.2.2, `LineLayout::compute_wrap_boundaries`
(`src/text_system/line_layout.rs:128`) records a break candidate before every character that
`LineWrapper::is_word_char` (`src/text_system/line_wrapper.rs:483`) rejects. That list has `.`, `,`, `:`
and `;`, but not `)`, `]`, `!`, `?`, `"` or `>`. The function is private to gpui, so the app cannot
override it. The reported text is `accounts.using` (`assets/locales/en.json:571`, drawn at
`src/ui/pages/accounts.rs:336`), but all wrapped text is affected, including chat markdown.

**What 0.3.0 changes.** Text layout moved to [Parley](https://github.com/linebender/parley)
([changelog](https://github.com/gpui-ce/gpui-ce/blob/v0.3.0/CHANGELOG.md),
[PR 267](https://github.com/gpui-ce/gpui-ce/pull/267)). Breaks come from the ICU line segmenter plus
`CHROMIUM_LINE_BREAK_OVERRIDE` (`gpui_ce_parley-0.3.0/src/text_system.rs:1859`), so they should follow
browser rules and meet criterion 1. This was read from source, not observed; step 2 proves it.

**Regression in 0.3.0.** `gpui_ce_parley` never sets Parley's `OverflowWrap`, whose default is `Normal`
(`parlance-0.1.1/src/text.rs:55`). Long words are therefore not split and overflow.
`WindowTextSystem::shape_text` documents it: "A word wider than that is not split, so it overflows"
(`gpui-ce-0.3.0/src/text_system/window_text_system.rs`). No gpui style exposes the setting, and a search
of the upstream repository found no use of `OverflowWrap`. Without a remedy, criterion 2 fails.

**App code affected.** A trial compile with gpui-ce 0.3.0 and the platform crate still at 0.1.0 gave 19
errors. More may appear once these are fixed, because later compiler passes did not run.

| Location | Change in 0.3.0 |
|---|---|
| `src/ui/editor/layout.rs` (`WrapLayout`, `shape`, `line_breaks`) | `WrappedLine` is gone; `shape_text` returns one `ShapedText`, not one item per line |
| `src/ui/components/text_input.rs:202`, `:451` | `closest_index_for_x` and `x_for_index` are gone |
| `src/ui/components/text_input.rs:445`, `src/ui/components/text_area.rs:1038` | `shape_line` lost its fourth argument |
| `src/ui/components/text_input.rs:253` | `Window::blur` takes `cx` |
| `context_menu.rs:102`, `dropdown.rs:54`, `:94` (in `src/ui/components/`), `src/ui/pages/git.rs:1153`, `src/ui/shell/sidebar.rs:702`, `:815`, `src/ui/shell/usage_pill.rs:254` | `Deferred::with_priority` is now `priority` |
| `src/ui/components/smooth_scroll.rs:64` | `App::notify` is now a method of the `AppContext` trait |
| `src/ui/theme.rs:292` | `BoxShadow::color` is a `Background` |
| `src/main.rs:87` | `Window::activate_window` is now `activate` |
| `src/main.rs:52`, `:53` | Probably only the platform version mismatch; `with_assets` still accepts an `AssetSource` |
| `text_area.rs:937`, `:942`, `:956`, `text_input.rs:480`, `:485` (in `src/ui/components/`), `src/ui/pages/office_art.rs:88` | `fill` is deprecated, which `scripts/check.sh` rejects through `-D warnings` |

## Approach

Move both gpui crates to 0.3.0 together, and carry a one-property patch of `gpui_ce_parley` in the
repository so long words still split. The patch sets `OverflowWrap::BreakWord` as the default paragraph
style, which covers every text element and the editor. The crate is about 440 KB.

Alternatives that lost:

- **Upgrade without the patch:** replaces a cosmetic fault with text that overflows or is clipped.
- **Insert zero-width spaces into long words:** shifts byte offsets, so selection and copying break.
- **Split long rows inside `WrapLayout`:** fixes only the editor, not chat, dialogs or pages.
- **Stay on 0.2.2 with a patched gpui-ce:** the smallest change, but it carries a 7.6 MB crate or a fork
  of a text engine that upstream has replaced.
- **Reword the string:** leaves every other text as it is.

## Steps

The version bump cannot be split: the old and new APIs do not coexist. Step 1 is one commit.

### 1. Bump, patch and port

**Dependencies**

- `Cargo.toml`: set `gpui-ce = "0.3.0"` and `gpui_ce_platform = "0.3.0"`.
- `vendor/gpui_ce_parley/` (new): copy the published 0.3.0 crate without its `Cargo.lock`, `benches/`
  and `src/text_system/tests/`. Remove the matching `[[bench]]` and `mod` declarations, and add the
  Apache-2.0 licence text and a short note stating what was changed.
- `vendor/gpui_ce_parley/src/text_system.rs`: next to `set_line_break_override` (line 1859), add
  `builder.push_default(StyleProperty::OverflowWrap(OverflowWrap::BreakWord));` and import `OverflowWrap`
  from `parley`.
- `Cargo.toml`: add `[patch.crates-io] gpui_ce_parley = { path = "vendor/gpui_ce_parley" }`, and
  `exclude = ["vendor/gpui_ce_parley"]` under `[workspace]` so the workspace checks skip it.
- Let Cargo update `Cargo.lock` for these crates only; do not run a blanket `cargo update`.
- `packaging/NOTICE.txt`: mention the modified `gpui_ce_parley`.

**Editor layout** (`src/ui/editor/layout.rs`)

- Keep the public methods of `WrapLayout`, so `text_area.rs` changes little.
- `lines` becomes `Vec<ShapedText>`: call `shape_text` once per buffer line, including empty lines. This
  replaces the padding with `WrappedLine::default()`. `placeholder` becomes `Vec<ShapedText>` the same way.
- Take the row starts from each `ShapedText::visual_lines()`, using `text_range`. `breaks` no longer needs
  x offsets, because positions are already relative to the row.
- `x_in_row` uses `visual_position_for_caret`. When `col` is the end of row `k` and another row follows,
  pass `CaretPosition::attached_to_previous_cluster(col)`; otherwise `attached_to_next_cluster(col)`.
  Without this, a selection that ends at a soft wrap measures its right edge on the next row.
- `offset_at` uses `closest_byte_index_for_pixel_point` with `y` in the middle of row `k`. Accept both
  `Ok` and `Err`, and keep the existing clamp that stops the caret from moving to the next row.
- `placeholder_rows` uses `line_count()`.

**Single-line input** (`src/ui/components/text_input.rs`)

- `ShapedLine` dereferences to `LineLayout`. Get x from `platform_layout.caret_bounds` and the index from
  `platform_layout.caret_from_pixel_point`, with `y` in the middle of the line.

**Mechanical changes**

- Apply the remaining rows of the table above. Replace `fill(b, c)` with `PaintQuad::new(b).background(c)`,
  convert the shadow colour with `.into()`, and import `gpui::AppContext as _` for `cx.notify(view)`.

**Proof:** `scripts/check.sh` passes, `cargo tree -i gpui_ce_parley` shows the `vendor/` path,
`cargo tree -d` lists no second gpui-ce, and `agentory --smoke` exits cleanly.

### 2. Lock the wrapping rules with tests

Add tests to `src/ui/editor/layout.rs`. Its layout code has none today. The default `TestApp` shaper is a
simplification, so build the app with `TestApp::with_text_system` and the text system of
`gpui_ce_platform::current_platform(true)`, and register the embedded fonts through
`theme::register_fonts`. Enable gpui's `test-support` feature in `[dev-dependencies]`, which `TestApp` needs.

- The English and Spanish `accounts.using` texts, shaped at every width from 80 to 700 px, never start a
  row with closing punctuation, except where a word had to be split because it is wider than the row.
- A 300-character word without spaces gives several rows, none wider than the wrap width.
- `locate` and `offset_at` round-trip on a wrapped line, an empty line and a line with accents and emoji.
- `range_rects` for a range that ends at a soft wrap reaches the end of that row.

**Proof:** `cargo test --locked --workspace`. Removing the `OverflowWrap` line makes the second test fail.

### 3. Check the running app

Compare against a build of `2d40786`:

- Project accounts page: resize the window until the message wraps, in both languages.
- Chat and docs: long URLs, inline code, tables, lists, and selecting and copying across wrapped lines.
- Text area: placeholder, line numbers, multiple carets, drag selection, IME input, scrolling to the caret.
- Text input: click, double-click, horizontal scrolling, and Escape removing focus.
- Terminal: column alignment, bold, wide characters and box drawing. It draws text runs in fixed-width
  cells (`src/ui/terminal.rs:1503`) sized from `advance`, so changed font metrics would show here.
- Layering of dropdowns, context menus, the branch menu, the sidebar popups and the usage pill.
- Truncated labels, shadows, tooltips, embedded font weights, and a notification click raising the window.
- Performance: time render, layout and paint separately, as `CLAUDE.md` describes, on the GitHub pull
  request list and on a text area with several thousand lines. If shaping per line is slow, measure before
  changing it: Parley caches paragraphs, so an edit should reshape only the edited line.

### 4. Record the decision

- `adr/0041-gpui-parley-is-patched-to-split-long-words.md` (new): why the vendored patch exists, and that it
  goes away when upstream sets or exposes `OverflowWrap`. Take the next free number if 0041 is used.
- `CLAUDE.md`, "gpui layout": recheck the claim that gpui never caches `.truncate()` text and the quoted
  frame times, and correct them if step 3 shows otherwise.
- Run `graphify update .`.

**Proof:** `scripts/check.sh` passes; open the pull request into `dev`.

## Risks

- **The exact version matters.** The patch applies only while Cargo resolves `gpui_ce_parley` to 0.3.0. A
  later version bump would drop it with just an "unused patch" warning; the long-word test catches that.
- **Text metrics move.** Line heights, widths and truncation points can shift slightly across the app. Step 3
  is the only check for this.
- **Self-build.** Existing installations build `origin/dev` from source, so their first build after the merge
  recompiles most dependencies. The vendored crate is in the repository and needs no extra download.
- **Rollback.** Revert the step 1 commit and those after it. No stored data or CLI contract changes.

## Assumptions

- Rust 1.100.1 (`rust-toolchain.toml`) is enough; gpui-ce 0.3.0 declares 1.95.
- Windows is the only released platform (`.github/workflows/release.yml`), so Linux and macOS are not checked.
- Breaking inside a long word is acceptable even directly before punctuation, because no better break exists.

## Open questions

1. Is a vendored crate in `vendor/` acceptable, or should the patch live in a fork pinned by commit, like
   `claude-spm` and `donechime`? The plan assumes `vendor/`, which publishes nothing.
2. Should the `OverflowWrap` change also be proposed upstream, so the patch can be dropped later?
