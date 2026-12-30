# Skills page design audit

What is inconsistent on the Skills page (`src/ui/pages/skills.rs`), which shared component should fix it, and what is deliberate. Checked against commit `d6059de` (`dev`). Nothing here is implemented yet.

Spacing and colour mostly hold together. The weak spots are control states that do not exist, and shared components that either live inside this page or exist elsewhere and are not used here.

All four tabs were rendered with a sample project: dark theme at 1240×950 and at the 900×600 minimum, light theme at 1240×950. Findings marked *(code)* come from reading the source and were not seen on screen.

## Order of work

Change tokens first, then components, then the page. Start with findings 1, 2 and 6: they land in shared code and help every page.

## Findings

Ordered by effect on the user.

| # | Finding | Fix |
| --- | --- | --- |
| 1 | Buttons look active but do nothing while a task runs *(code)*. `SkillsStore` returns early when `busy` is set (`src/state/skills.rs`); only the checkbox rows dim. | A disabled state in `small_button` and `icon_button`, which have none, set from `busy`. |
| 2 | Controls cannot be reached or seen with the keyboard *(code)*. In `src/ui`, only `orchestrator_panel.rs` uses `tab_stop` and `focus_visible`. A focused text field shows only its caret. | Both in the shared button, checkbox, dropdown and field (WCAG 2.1.1, 2.4.7). |
| 3 | Removing a skill has its own pattern. Remove and Cancel replace the trash icon inside the row, look identical, and push the model selector 112 px left. "Remove project copy" opens them at the far side of the row. Removing a repo asks nothing *(code)*. | `confirm::ask`, as Docs, Git and Workflows do. |
| 4 | The arguments dialog (`args_modal`) ignores Escape and does not focus its input *(code)*. | One shared modal shell. `project_rename.rs` and `command_editor.rs` already focus their first field. |
| 5 | Errors in the New tab are easy to miss. "Enter a name." shows about 580 px below the Name field, in the warning colour, and stays until the next submit. | An error slot in `labelled` using `theme::error()`, cleared on change. |
| 6 | Control outlines and light placeholders are below WCAG AA. See [Contrast](#contrast). | A `border_control` token, a darker light `text_faint`, and both covered by the theme's contrast test. |
| 7 | Marketplace search is hidden. With text typed, the tab still says "Filters your repos as you type. Press Enter to search the marketplace.", and there is no button. Results keep "+" on skills already installed *(code)*. | A Search button and an "Installed" state on results. |
| 8 | A filter with no matches leaves an empty framed bar under "No skills match". | Skip `SmoothScroll::framed` when the list is empty, or put the message inside the frame. |
| 9 | Fetch errors use `muted_note`, the same as hints, and "Nothing to install" can show beside one *(code)*. | Separate shared notes for empty, loading and error. `spinner_line` already covers loading. |
| 10 | Discover stacks three look-alike selectors: page tab, install target and source. The selected source and tab names are then repeated as headings. | The shared `segmented` for target and source, and no repeated headings. |
| 11 | "Create" looks like "Measure", while the dialog's Save is solid accent, so the New tab has no primary action. | A compact accent variant of the button. |
| 12 | "Sync to pinned", "Measure" and "tok" need insider knowledge. The total beside the title also counts global skills (`src/backend/spm/doctor.rs`), which the Installed list does not show. | Clearer strings in both locale files, for example "Restore pinned versions" and "Measure token cost", and a statement of what the total covers. |

### Smaller inconsistencies

- `group_heading` and `muted_note` carry their own top margin, so headings sit about 3 px below the buttons beside them. Parents should own that gap.
- Token counts shift sideways on rows that have a sync icon.
- Text inputs are 26 px high beside 32 px dropdowns.
- The bordered field box is written five times, with 4 or 6 px corners: `skills.rs`, `workflows.rs`, `settings.rs`, `command_editor.rs` and `chat/prompts.rs`.
- At 900×600, "Also available globally" is cut to "Als…", and the list scrolls inside a page that also scrolls.
- The repo list is the only list on the page without a frame.
- `card`, `icon_button`, `row_base` and `muted_note` are defined in this page and imported by seven others: `accounts`, `claude_settings`, `docs`, `git`, `github`, `graphify` and `workflows`. They belong in `src/ui/components/`.

## Contrast

Computed from the tokens in `src/ui/theme.rs`, with translucent colours blended over their background.

| Use | Token | Dark | Light | Minimum |
| --- | --- | --- | --- | --- |
| Field and dropdown outline on the page | `border_subtle` | 1.32 | 1.31 | 3 |
| Unchecked checkbox on the page | `border_strong` | 2.58 | 2.48 | 3 |
| Unchecked checkbox on a panel | `border_strong` | 2.49 | 2.53 | 3 |
| Placeholder on the page | `text_faint` | 5.50 | 4.34 | 4.5 |

`text_meets_wcag_aa_in_both_modes` does not catch these because it checks neither `text_faint` nor any border. `border_subtle` is also the hairline between rows and around cards, where 3:1 is not required, so a new token is better than darkening it.

## Values in use

Literal values in `skills.rs`, with the number of uses.

| Property | Values |
| --- | --- |
| Text size | 11 (11), 12 (8), 12.5 (2), 13 (2), 11.5, 14, 15, 20 |
| Gap | 8 (8), 6 (8), 12 (4), 4 (2), 10 (2), 2, 16 |
| Radius | 4 (5), 6 (3), 8 (2), 10, 14 |
| Top margin | 6 (3), 10 |

## Deliberate exceptions

Keep these when snapping values to a scale:

- The empty 24 px slot on installed rows without arguments keeps the model selectors in one column.
- The install target's 6 px outer and 4 px inner corners nest correctly around its 2 px padding.
- Dialogs have 14 px corners, and icon buttons are 24 px, the WCAG 2.2 minimum target.

## Open decisions

Type and icon changes reach other pages, so they need a decision before any code.

| Problem | Recommended | Alternative |
| --- | --- | --- |
| Section headings (12 px) are smaller than the rows they title (13 px). | 13 px semibold, like `group_title` in Settings. Changes `group_heading` and `card`, so other pages too. | Keep 12 px and rely on spacing. |
| Eight text sizes, some 0.5 px apart. | Named sizes of 11, 12, 13, 15 and 20 across the UI, where 12.5 alone is used 45 times. | Name the current sizes and only stop new ones. |
| One circular arrow means both "reload the page" and "sync this skill", which changes files. | Keep it for reload and use another icon for sync. | Keep the icon and add a visible "Sync" label. |

## Not verified

- On screen: the busy state, marketplace results, inherited skills, and the setup and no-project views.
- Spanish strings, larger text spacing, and the light theme at 900×600.
