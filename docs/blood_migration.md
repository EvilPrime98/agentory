# Migration from Rust to Blood

Rewrite Agentory in [Blood](https://github.com/anomalyco/blood). Not started. This is the plan, the order of work and the conditions for each step.

**Baseline (2026-12-23):** Agentory at `13b4092`, Blood at `930e3f3` (latest release `v0.0.19`). The Blood findings come from reading its source, docs and issues. Nothing has been built or run with Blood yet; phase 1 does that.

## Summary

- **Agentory cannot ship on Blood today.** Blood is pre-alpha, its Windows support is experimental, and several things Agentory relies on are missing there. See [Blockers](#blockers).
- **The hard parts do have counterparts.** Blood has its own ConPTY, terminal emulator, embeddable terminal pane, GPU UI on Direct3D 12, file watcher and Markdown parser. This is a port, not research into whether it is possible.
- **Start now:** phase 0 (preparation in Rust, useful even if the migration stops) and phase 1 (a throwaway trial).
- **Wait for the gates:** everything after that. Rust stays the shipped app until the Blood app passes the last gate.

## Decisions

- **Two apps side by side, one cutover.** gpui and Blood's `ui` each own their window and event loop, so pages cannot be moved one at a time inside one window. The Blood app grows as a separate executable, `agentory-next.exe`, until it replaces the Rust one.
- **No Rust-to-Blood FFI bridge.** Blood can build a Windows DLL, but a bridge would need a C ABI for every type that crosses it, and would be deleted at the end. The two apps share file formats and the CLI contract instead.
- **Bottom-up order:** CLI, then core logic, then Windows integration, then UI. The CLI comes first because it needs no window and already has black-box tests.
- **`agentory-helper` stays in Rust.** It is the protected core: it swaps the executable and reverts a failed start. It has 383 lines with its tests and example, and it must not depend on the compiler it protects against. Its contract (paths and the ready marker) does not depend on the language.
- **Same files on disk.** The Blood app reads and writes the same `%APPDATA%\Agentory` files, `spm.json` and Claude settings. A user can go back to the Rust version without converting anything.
- **No secrets over Blood's TLS.** Blood calls its TLS and cryptography unaudited and says not to use them in production. HTTPS goes through WinHTTP.
- **Pinned compiler.** `toolchain` in `workspace.blood` names one exact version. An upgrade is its own pull request with no other change.
- **Port behaviour, not structure.** Entities and event emitters become one state and one message type. The behaviour recorded in `adr/` still applies.
- **Windows only at first,** as today.

## Blockers

State on 2026-12-23. Check each again before its gate.

| Blocker | Effect on Agentory | Upstream | If it stays open |
|---|---|---|---|
| No Windows archive in any release | The first compiler must be cross-built from macOS, Linux or WSL2. Self-build users cannot be asked to do that. | [#187](https://github.com/anomalyco/blood/issues/187), PR [#1504](https://github.com/anomalyco/blood/pull/1504) open | Build it once in WSL2 for development. Blocks shipping. |
| Cannot build a GUI-subsystem executable | A console window opens behind the app | [#353](https://github.com/anomalyco/blood/issues/353), PR [#401](https://github.com/anomalyco/blood/pull/401) open | `editbin /SUBSYSTEM:WINDOWS` after the build |
| No app-drawn title bar on Windows | Standard windows always get the system frame (`pkg/ui/win/shell_win.c`). Agentory draws its own header and window buttons. | No Windows issue found; [#1901](https://github.com/anomalyco/blood/issues/1901) covers Linux | Use the system title bar, or ask upstream |
| Right and middle clicks are dropped | Agentory handles right click in 3 files and middle click in 1. Terminal programs with mouse tracking lose them too. | [#168](https://github.com/anomalyco/blood/issues/168) | None without patching `ui` |
| `ui.desktop` does not build on Windows with Clang 21 | No file dialogs or open-URL | [#214](https://github.com/anomalyco/blood/issues/214), PR [#248](https://github.com/anomalyco/blood/pull/248) open | Try an older Clang, or make the calls in our own package |
| No toast notifications on Windows | "Waiting on you" alerts | [#350](https://github.com/anomalyco/blood/issues/350) | Own C source in `agentory.win` |
| Executables need `VCRUNTIME140.dll` | The app may not start on a clean PC | [#1470](https://github.com/anomalyco/blood/issues/1470) | Ship the VC++ runtime in the installer |
| Icon and version information cannot be set | Task Manager shows the product as "Blood" | [#1162](https://github.com/anomalyco/blood/issues/1162) | Patch the resources after the build |
| Text in labels cannot be selected or copied | `components/selectable.rs`, chat and Markdown | [#477](https://github.com/anomalyco/blood/issues/477) | Build it on `on_input` and `paint_text` |
| Ownership checker accepts some unsafe programs | Possible memory corruption in safe code | Stated in Blood's `SECURITY.md` | Accept as a risk, or wait |

Blood also requires a CPU with AVX2 by default. `BLOOD_CPU=generic` is meant for older ones; test it before shipping.

## What moves

57,677 lines of Rust under `src/`:

| Part | Lines | Uses gpui | Notes |
|---|---:|---|---|
| `ui/` | 29,812 | yes | `pages/` alone is 15,905. Rewritten, not translated. |
| `backend/` | 10,193 | no | git, gh, spm, tasks, transcripts, workflows |
| `state/` | 7,854 | 15 of 17 files | Logic is mixed with gpui entities |
| Files directly in `src/` | 3,579 | 5 files | App root, CLI entry, control channel, i18n |
| `selfbuild/` | 2,317 | no | Tied to `cargo` |
| `cli/` | 1,669 | no | |
| `speech/` | 988 | 1 file | Optional feature |
| `platform/` | 839 | 1 file | PTY, shells, hooks, notifications |
| `model/` | 426 | no | |

There are 379 Rust tests: 353 in `src/`, 25 in `tests/` and 1 in the helper. The 25 in `tests/` run the built executable and check its output and files, so they can test the Blood CLI too.

### Dependencies

| Rust | Blood | Notes |
|---|---|---|
| `gpui-ce` | `ui`, `ui.app`, `ui.kit` | Different model; see [UI](#ui) |
| `portable-pty` | `pty` | ConPTY in pure Blood. Rejects `.cmd` and `.bat`: keep starting them through `cmd.exe`, using `raw_win_args`. |
| `vt100` | `vt`, `ui.terminal` | Adds reflow, search and input method support, which today's terminal lacks |
| `serde_json` | `std.json`, `@derive(std.Json)` | Use the object value that keeps member order: files must not be reordered |
| `tokio`, `futures-*` | `std.tasks`, `std.sync.Channel` | Structured tasks in place of detached ones |
| `reqwest` (3 files) | WinHTTP in `agentory.win` | One call sends the user's Claude token (`state/usage.rs`) |
| `notify` | `watch` | `ReadDirectoryChangesExW` on Windows |
| `pulldown-cmark` | `md` | Parser only; drawing stays ours |
| `regex`, `sha1`, `sha2`, `getrandom` | `regex`, `std.crypto`, `std.sys.Random` | Hashes identify content only. Check them against known values. |
| `ropey`, `unicode-segmentation` | `ui.SharedDocument`, `std.unicode` | Confirm in phase 5 |
| `rfd`, `open` | `ui.desktop` | Blocked by #214 |
| `trash`, `sysinfo`, `windows`, `sys-locale` | `agentory.win` | Recycle Bin, process tree, registry, console, locale |
| `rust-embed` | None found | `ui` loads fonts by path or family name: ship the files next to the executable |
| `tracing` | `std.log` or the `log` package | File rotation may need writing |
| `cpal`, `tinyasr` | Own FFI package | No microphone input yet ([#610](https://github.com/anomalyco/blood/issues/610)). `tinyasr` is a pure Rust crate with a C API (feature `c-api`). |
| `winresource`, `build.rs` | Packaging script | The build id becomes a generated `.blood` file |

## Target structure

In this repository, next to the Rust code until the cutover:

```
blood/
  workspace.blood      toolchain pin, members
  core/                agentory.core: model, backend, state logic. No FFI.
  win/                 agentory.win: every Windows call and C source
  cli/                 agentory.cli: builds the CLI executable
  app/                 agentory.app: UI, builds agentory-next.exe
  speech/              agentory.speech: optional
```

- **`agentory.win` is the only package of ours that declares `ffi`.** `agentory.speech` is the one exception. Everything unsafe is in one place to review.
- **Services for the outside world.** `Git`, `Gh`, `Claude`, `Http`, `Trash` and `Notify` are Blood services with a live layer and a test layer. Files, clock and processes use the ones in `std.sys`.
- **State:** one `State` struct with a part per current store, and one `Msg` enum with a nested enum per area.

| gpui | Blood |
|---|---|
| `Entity<Store>` | A field of `State` |
| `cx.emit`, `cx.subscribe`, `cx.observe` (117 uses) | `cmds.send(msg)`, or a direct function call |
| `cx.spawn` (100 uses) | A worker task that sends its result through a `Channel` and wakes the window |
| `Render::render` | A draw function that takes the state |
| `actions!` and `KeyBinding` | `v.key(...)`, resolved from the preferences |

## Phases

Each phase ends with something that can be checked. No phase starts before its gate.

### 0. Prepare in Rust

Worth doing even if the migration never continues.

1. **Let the CLI tests run another executable.** `tests/*.rs` use `CARGO_BIN_EXE_agentory`; read `AGENTORY_TEST_BIN` first.
2. **Split the CLI into its own executable.** Today the GUI executable also serves the CLI. The shims written by `shim_dir` in `src/cli.rs` point to the new one, so it can be replaced alone. The session hooks go through the same shims.
3. **Move logic out of gpui in `state/`.** File formats, parsing and decisions become plain functions; the entities only call them. Start with `prefs.rs`, `projects.rs` and `sessions.rs`, the ones the CLI and terminal need.
4. **Record fixtures** in `tests/fixtures/`: transcripts, `spm.json`, preferences, workflows, tasks, hook events and terminal byte streams, each with its expected result as JSON. Remove personal data first.
5. **Write the self-build bridge.** See [Self-build](#self-build). It must reach users well before the cutover.

**Done when:** the Rust app behaves as before and the fixtures pass in Rust.

### 1. Trial

Throwaway code, to replace reading with evidence.

1. Install LLVM, build the Windows compiler and record the exact steps. `clang` and `lld-link` are not on `PATH` on the development PC.
2. Build and use `apps/bterm`, Blood's own terminal app, to run a real `claude` session: permission prompts, resizing, pasting, long output, `Ctrl+C`, Git Bash and PowerShell.
3. Build one window with a sidebar, a terminal pane and a list of 1,000 rows. Measure frame time while scrolling and while dragging the window, plus memory and start time, against the Rust release build.
4. Call one Windows function that takes a pointer to a buffer, to learn the ownership rules ([#717](https://github.com/anomalyco/blood/issues/717)).

**Done when:** the results are added to this document with a go or no-go.

### 2. CLI

**Gate A:** the trial was a go, and a pinned compiler builds on Windows from written steps.

Port `model/`, `registry.rs`, `cli/`, the parts of `backend/` they use, the client half of `control.rs`, and the `bare-hook` and `clear-hook` commands.

**Done when:** the 25 tests in `tests/` pass against the Blood CLI, and the output and exit codes match the Rust CLI on the fixtures. It ships only as an opt-in.

### 3. Core

Port the rest of `backend/` and the logic taken out of `state/`. Suggested order: `tasks`, `workflow`, `scripts`, `claude_settings`, `transcripts`, `context`, `git`, `gh`, `spm`, `completions`, `graphify`.

- **Keep calling the `git` and `gh` executables.** Blood's `git` package is read-only and would behave differently.
- **Port the tests with each module.** `backend/` has 114.

**Done when:** the ported tests and all fixtures pass in Blood.

### 4. Windows integration

Build `agentory.win`: WinHTTP, Recycle Bin, process tree, registry, console attachment, locale and notifications. Then the PTY wrapper (`platform/pty.rs`), including these behaviours:

- `has_children` and `runs_program`, which ignore the processes Git Bash and WSL always keep.
- Removing `AGENTORY_CONTROL` and `AGENTORY_CONTROL_KEY` from the environment of ordinary sessions. Blood's `Overlay` environment only adds or replaces, so pass a filtered copy with `Clear`.
- Closing a PTY off the UI thread, as Blood's docs require.

**Done when:** a console test program starts, resizes, reads and ends each supported shell without leaving processes behind.

### 5. App shell and sessions

**Gate B:** right click works (#168), a GUI executable can be built (#353), there is a decision on the title bar, and `ui.desktop` builds or has a replacement.

Build in this order: window and theme, routing, sidebar, terminal page, session status from hooks, toasts and confirmations, preferences and shortcuts, i18n from the existing `en.json` and `es.json`, and the server half of the control channel.

**Done when:** `agentory-next.exe` can replace the Rust app for a full working day of Claude sessions.

### 6. Pages

One pull request per page, most used first:

1. Sessions history, git, GitHub, review
2. Settings, Claude settings, skills and the skill editor
3. Docs and preview, workflows, context, graphify
4. Orchestrator panel, inbox, ideas, recaps
5. Office
6. Voice dictation (`agentory.speech`)

New features stop in Rust when this phase starts; only fixes continue, and each one is ported in the same week.

**Done when:** every page passes its checklist in both languages and both themes.

### 7. Cutover

**Gate C, all of these:**

- An official Windows release of Blood exists and is the pinned version.
- No open Blood bug is known to corrupt memory or data in code Agentory uses.
- The app starts on a clean Windows 10 1809 and Windows 11 PC.
- The self-build bridge shipped in an earlier Rust release, at least a month before.
- Two weeks of daily use without a crash or lost data.
- Frame time is no worse than the Rust app on the GitHub list (about 5 ms today) and while dragging the window.

Then: switch `scripts/build-installer.ps1`, `packaging/`, `scripts/check.sh` and `release.yml` to Blood, publish a beta, publish the release, and keep the last Rust installer available. Delete the Rust app only after one more release without a rollback.

## UI

The largest part and the one most likely to go wrong.

- **Lists:** use `v.list`. It builds only the visible rows, but rebuilds the whole frame on every resize, so measure resizing too. The pinned scroll rule in `CLAUDE.md` is specific to gpui and does not carry over.
- **Redraw cost:** `v.col_rev` and `v.row_rev` reuse a container while its `rev` is unchanged. Forgetting to change `rev` shows old content, so derive it from the data.
- **Icons:** draw the 36 SVG files with the `svg` package and upload them as images. A window holds at most 256 images, shared with the terminal's own.
- **Fonts:** register the Cascadia Mono files from the install folder.
- **Office:** its pixel art is many small rectangles on one canvas, and a Blood canvas holds 256 strokes and 128 triangles. Use `paint_rect` or `v.tris`.
- **Drag and drop:** `v.on_drag` reports the movement only. Finding the target under the pointer is our code.
- **Editor:** compare `v.editor` with `ui/editor/` (1,913 lines) before porting it. Syntax colours and completions decide it.
- **Tests:** Blood can draw a page without a window (`ui.FakeShell`). Cover each page's main actions this way; the Rust UI has nothing equivalent.

## Self-build

Users can change Agentory's source and rebuild it, so the build tool is part of the product.

- **The problem:** the installed app builds the source clone with `cargo build --release` and `cargo test` (`selfbuild/build.rs`, `selfbuild/gate.rs`). An installed Rust version that merges the first Blood release would run `cargo` on a tree that no longer has a Rust app, and fail.
- **The bridge:** a Rust release that chooses the build commands from the clone: `workspace.blood` means Blood, otherwise `cargo`. It also updates the preflight check, the modify prompt and the protected file list in `selfbuild/review.rs`.
- **User changes do not carry over.** They are patches to Rust files. Before the upstream merge, the app says so, keeps the user branch and offers a Modify session that reapplies each change in Blood.
- **More to install:** Blood needs LLVM and the Visual Studio C++ tools. If [#1442](https://github.com/anomalyco/blood/issues/1442) ships, that becomes one download. Until then the preflight check must explain it.
- **One file is no longer enough.** The helper swaps one executable. Fonts and runtime libraries stay in the install folder, and a build that needs new ones requires a new installer.

## Working rules

- **Rust stays releasable** at every step. Blood code lives under `blood/` and cannot break the Rust build.
- **Checks:** from phase 2, `scripts/check.sh` also runs `blood check`, `blood lint` and `blood test`, only when `blood/` changed.
- **Write for the version in use.** Agents read the skill that comes with the pinned compiler, since Blood changes without backward compatibility.
- **Known traps in 0.0.19:**
  - In `f(p, g(mut p))`, `f` can receive the changed `p`. Copy it first.
  - A buffer can be freed after its last use while C still holds its address. Keep using it until the C call is over.
  - `std.Map` has a predictable hash. Use `std.SecureMap` for keys that come from outside.
- **Report upstream.** Blood takes issues but not outside pull requests, so a missing feature is a wait or our own package, never a patch we expect to merge.
- **graphify:** check that it reads `.blood` files. If not, `CLAUDE.md` needs an exception for `blood/`.

## Risks

| Risk | Response |
|---|---|
| Blood stalls or is abandoned. It was published 11 days before this was written. | Rust ships until gate C. Phases 1 to 4 do not change the shipped app. |
| Breaking changes between versions | Pinned compiler, separate upgrade pull requests |
| Windows stays second-class | Gates B and C depend on it. Do not start phase 5 on workarounds alone. |
| The two versions drift apart | Shared fixtures, and no new Rust features from phase 6 |
| Memory bugs in safe code | Two weeks of daily use, crash reports, and atomic file writes as in ADR 2 |
| Slower or heavier UI | Measured in phase 1 before any UI is written |

**Stop and stay on Rust if** the trial fails on running `claude` reliably, or gate B is still closed when phase 4 ends. The work from phase 0 keeps its value; the CLI and core would be set aside.

## Open questions

1. **Why migrate?** The reason is not recorded, and it decides what counts as success. Smaller builds, faster checks and easier testing lead to different priorities.
2. **Is the system title bar acceptable** if Blood does not support a custom one on Windows?
3. **Can voice dictation arrive after the cutover?** It is optional and depends on the least mature part.
4. **How many people use self-build?** That decides how much work the bridge deserves.

## Next steps

1. Answer question 1.
2. Do phase 0, items 1 and 2: small, and useful in any case.
3. Run the trial in phase 1 and record the result here.
