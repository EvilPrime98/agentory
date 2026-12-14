# Sidebar redesign and keyboard access

How the sidebar (`src/ui/shell/sidebar.rs`) is laid out, how it is driven from the keyboard, and why. Parts of the keyboard support are untested; see [Verification](#verification).

## Layout

The redesign kept every action and route, the colour tokens in `src/ui/theme.rs`, the font and the 260px width. It addressed three problems: every project row showed three buttons all the time (remove included), an open project listed about nine page links before its agents, and section labels were in all caps.

- **Order inside a project:** agents, terminals, pages, commands. Sessions are what the sidebar is opened for, so they lead.
- **Pages:** a two-column grid, about half the height of the old list.
- **Grouping:** a guide line drops from the project's chevron (`nested()`). The selected project's name is semibold.
- **Row actions:** new session, terminal menu and remove show on the hovered row, the selected project, or the button that has keyboard focus. Session, terminal and command row actions follow the same rule.
- **Collapsed project:** shows its agent count, amber if an agent needs input, coral if one is working, neutral otherwise (`urgency_color`). The number itself uses the normal text colour; coral text on a coral tint fell to 1.89:1 on the light theme.
- **Labels:** sentence case in `en.json` and `es.json`, the inbox headings included.

Row actions are made transparent (`opacity(0.0)`), not `invisible()`: an invisible element is not painted, so it drops out of the Tab order.

## No fold animation

Opening a project or Commands is instant. The old fold animated height and there is no reduced-motion setting to turn it off. `src/ui/components/fold.rs` is still used by the Context page. The sidebar's own show and hide slide (`src/app.rs`) is unchanged.

## Keyboard

| Key | Effect |
| --- | --- |
| F6 | Moves into the sidebar, opening it if hidden, and back to where focus was |
| Tab, Shift+Tab | Next or previous control, wrapping inside the sidebar |
| Enter, Space | Activates the focused control |
| Escape | Closes an open popup, otherwise leaves the sidebar |
| Shift+F10, Menu | Opens the focused project's menu |

F6 is a fixed binding, not listed in Settings. It is bound app-wide, so programs in the terminal no longer receive it, although `src/ui/terminal.rs` maps it. Tab was not available as the entry key because it belongs to the terminal.

### How it works

- `tabbable()` (`src/ui/components/focus.rs`) makes an element a tab stop with a focus ring. Its mouse-down handler calls `window.prevent_default()`, so a click does not take focus from the terminal. Clicks on blank sidebar space and popup padding are prevented the same way.
- Tab is handled in the capture phase (`on_key_capture`). Otherwise the search field inserts a tab character on macOS. Escape in the search field is caught there too, because `TextInput` blurs itself on Escape.
- `step_focus` wraps by stepping through the window's tab order until focus is inside the sidebar again.
- Popups are drawn last, so their items would sit at the end of the Tab order. Opening one from the keyboard focuses the popup (`focus_popup`), and `restore_focus` returns to the button that opened it. `icon_dropdown` takes a focus handle for this.
- Scrolling to the focused control works per project block (`ScrollHandle::scroll_to_item`). gpui-ce 0.2.2 offers no scroll-to-element for a plain scrolling `div`, so a project block taller than the viewport can still leave the ring off screen.

The checkbox, context menu and icon dropdown components and `src/ui/shell/inbox.rs` also use `tabbable()`.

## Verification

`bash scripts/check.sh` passes. No automated test covers the sidebar's layout or focus behaviour.

Seen working in the running app on Windows:

- Dark and light themes, with placeholder agents.
- F6, Tab with a visible ring, wrap-around, and scrolling to the footer in a short window.
- Enter on a project chevron, the terminal menu from the keyboard, and Escape closing it.
- The default-shell list: opening it, tabbing into it, Escape, and the next Tab.
- Escape from the search field, and a click on blank space leaving focus in place.

Not verified:

- Focus after choosing an entry in the shell or default-shell list, or after closing or removing a row (`keep_keyboard`, `restore_focus`).
- Anything on macOS or Linux, including Tab in the search field.
- Shift+Tab, Shift+F10 and the project menu, the pages popup, compact view, the Spanish layout, the "Modify Agentory" group, and expanded terminals.

## Open questions

- Identical Tab sequences after F6 sometimes ended two controls apart between app launches. The cause is unknown; `toggle_keyboard_focus` moving to the first control on the next frame is one suspect.
- The working-status dot is 2.53:1 against the light sidebar, under the 3:1 usual for icons. It uses the accent colour.
- Removing a project with no running sessions, or a saved command, takes one click with no confirmation. This predates the redesign.
- Rows are 28px and row buttons 20 to 26px, below common touch-target sizes. Accepted for a dense, mostly mouse-driven desktop sidebar.

## Design checklist notes

The comment at the top of `sidebar.rs` records a Hallmark design pass. Its linter reads only web files, so the rules were checked by hand and there is no automated verdict. `.hallmark/` holds that tool's local cache and log, and is not needed to build.
