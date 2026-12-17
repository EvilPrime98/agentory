# Orchestrator visual design

Give the voice orchestrator a premium look. Today its card, mic and log feel flat and generic. The redesign is visual only. A first pass is implemented in `src/ui/orchestrator_panel.rs`, after a Hallmark audit (see Direction and Verification).

## Decisions

- **Problem:** the overall look is flat and generic. The surface, typography, spacing, depth and color read as a default panel. The mic states and the log were not named as the main problem.
- **Relation to the app:** distinct but on-theme. The orchestrator gets a richer treatment of its own, built from theme tokens, so it still follows every theme and light/dark. New dedicated colors and a fully consistent restyle were not chosen.
- **Mood:** a quiet, refined instrument. Hairline borders, soft layered shadows, a tight type hierarchy, and an accent glow only while listening or speaking. A luminous AI orb and a tactile hardware look were not chosen.
- **Scope of change:** visual only. The elements, views and behavior stay as they are. Layout regrouping and UX changes were not chosen.
- **Surfaces covered:** the collapsed mic button with its warning badge, the compact card with its header, notices and dock, the history and confirmation views, and the terminal view.
- **Hallmark's role:** it defines the design direction (palette use, type, depth, motion, states). That direction is translated to gpui constraints and theme tokens in this doc, and code comes afterward. An HTML mockup was not chosen.

## Findings from the code

- `src/ui/orchestrator_panel.rs` holds the whole UI in `OrchestratorPanel`, with these pieces:
  - `surface` is the shared card chrome: `bg_chrome`, a 1px `border_subtle` border, and one 10px/32px `float_shadow` shadow.
  - `icon_button` is a 28px icon button with a hover and pressed background and an accent color when active.
  - `rings` and `mic_button` draw the mic: a 60px button with accent rings that ripple while speaking and a rotating arc while busy.
  - `entry_row` styles the Heard, Action, Reply and Problem log rows.
  - `header`, `notices`, `pending`, `latest`, `history`, `closed` and `dock` build the card sections and the collapsed button.
  - The card is 380px wide (`CARD_W`), or 640px for the terminal (`TERMINAL_W`), and enters with a 180ms slide and fade (`ENTER`).
- The surface, buttons and text use theme tokens from `src/ui/theme.rs`: `bg_chrome`, `bg_terminal`, `border_subtle`, `float_shadow`, `accent`, `on_accent`, `text_muted`, `warning`, `hover` and `pressed`.
- The header title is 12px muted text. The mic status is 12.5px and the hotkey 11px muted. Replies are 15px, other log rows 12px.
- Confirmation buttons use `button` from `src/ui/components/button.rs` (`ButtonVariant::Classic` and `Secondary`).
- `CLAUDE.md` rules for the port:
  - Scrollable areas use `Scrollbar::overlay` and a pinned scroll element.
  - Performance is measured before layout changes, with render, layout and paint timed separately.
  - New `t()` keys are added to both `assets/locales/en.json` and `assets/locales/es.json`.

## Direction (from the Hallmark audit)

- **One accent signal per state.** Live means an accent border on the card, a filled mic and the ripple rings. No card glow, no mic glow.
- **Type scale:** 12 (rows, hints, hotkey, header title), 13 (status, heard text, empty state), 15 (replies, confirmation title). Header title is a quiet label; the status line is the louder of the two.
- **Spacing** snaps to 4, 8, 16 and 32.
- **Hierarchy:** what the user said is secondary text, not the faintest, because it is what they check. Actions stay muted, replies are primary.
- **Warning colour means something went wrong** (Problem rows, badge). A waiting session is a neutral clickable row with a warning icon.
- **One container layer:** the terminal is a filled well without a border; the collapsed mic has no border or shadow of its own inside its circular card.
- **Motion:** the ripple is three fixed rings pulsing in opacity, the enter is a fade. Nothing animates size or position. gpui's `with_animation` already honours `reduce_motion`.
- **Keyboard:** controls are focusable with a text-coloured ring on keyboard focus; the card handles Tab and Shift+Tab (gpui does not).
- **Destructive action:** "Start fresh" arms on the first click and clears on the second.

## Implementation

Only the intended shape was settled, not a step-by-step plan.

### `src/ui/orchestrator_panel.rs`

- Restyle the surface, header, log rows, dock, mic and collapsed button to the chosen mood, using theme tokens.
- Keep the structure, views and state handling unchanged.

### `src/ui/theme.rs`

- Add tokens only if a treatment cannot be built from the existing ones. Any new token needs light and dark values.

## Edge cases

- Every theme and light/dark must look right, since the treatment is built from tokens.
- The glow appears only while listening or speaking, so the idle card stays calm.
- The collapsed button, the compact card, history, confirmation and the terminal card (640px wide) must share one visual language.

## Out of scope

- Behavior, state, views and features of the orchestrator.
- Layout regrouping, a waveform, inline action cards or another collapsed form.
- Spoken replies, a wake word and other items listed as not done in `adr/0034-voice-orchestrator-is-a-limited-claude-session.md`.
- A fully bespoke palette, a luminous orb look and a tactile hardware look.

## Verification

Run on a debug build with an isolated `AGENTORY_CONFIG_DIR`, `voiceOrchestrator` on, 1256x958 window, driven with posted window messages and captured with `PrintWindow`.

- Checked, light and dark: collapsed button (single circle), compact card, empty state, terminal view (one container layer), history view, header focus ring, the "Start fresh" armed tint and second-click clear, Tab and Shift+Tab traversal across the header buttons.
- Not checked: listening, speaking, transcribing and working mic states (they need the speech model and a live session), the notice rows and badge, the confirmation view, other themes, windows shorter than the 720px terminal card.
- Not done: timing render, layout and paint before and after, as `CLAUDE.md` asks. The ripple no longer changes layout, but that is by construction, not measured.

## Open questions

- Whether the terminal card shrinks correctly on a short window.
- Whether the existing theme tokens hold in every theme and in the live state.
- Tab first has to be inside the card: focus enters it on a click, not on the open hotkey.
