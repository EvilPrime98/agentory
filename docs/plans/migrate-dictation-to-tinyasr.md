# Migrate voice dictation from Whisper to TinyASR

Planned against commit `d6059de` (`dev`).

## Goal

Dictation, in sessions and for the voice orchestrator, recognizes speech with
[TinyASR](https://github.com/dkaraush/tinyasr) instead of Whisper small through sherpa-onnx. It stays
fully local.

Acceptance criteria:

1. English, Spanish, App language and Auto-detect work, with the same microphone button, shortcut, pause and
   auto-enter settings, and orchestrator behaviour as today. Existing preferences load unchanged.
2. The model download is about 34 MB instead of 375 MB, pinned to a revision and checked by SHA-256.
3. `sherpa-onnx` is gone from `Cargo.toml` and `Cargo.lock`, and the staged app has no `onnxruntime*.dll` or
   `sherpa-onnx*.dll`.
4. A phrase cut by a pause is never typed with an invented trailing `...`.
5. `scripts/check.sh` passes, and so do Clippy and the tests with `--features speech`, which the script does
   not cover.

## Current state

The microphone feeds a voice activity detector (VAD), which cuts phrases. Each phrase is transcribed whole
and pasted.

| Part | Where | Uses sherpa-onnx |
|---|---|---|
| Capture (cpal, mono `f32`, device rate) | `start`, `src/platform/audio.rs` | no |
| Threads, resampling, segmenting | `run`, `src/speech/pipeline.rs:55` | `LinearResampler`, `:117` |
| VAD | `Vad`, `src/speech/vad.rs:13` | yes |
| Recognizer | `WhisperEngine`, `src/speech/sherpa.rs:10` | yes |
| Engine interface | `SpeechEngine`, `src/speech/engine.rs:3` | no |
| Model catalog | `WHISPER_SMALL`, `src/speech/config.rs:23` | file names |
| Download and install check | `download`, `complete`, `src/speech/model.rs:29`, `:17` | no |
| State, pasting, auto-enter | `SpeechController`, `src/speech/controller.rs` | no |

- The UI (`mic_button`, `src/ui/pages/sessions.rs:332`; `speech_tab`, `src/ui/pages/settings.rs:1307`;
  `src/ui/orchestrator_panel.rs`) and `src/state/orchestrator.rs` depend only on the controller,
  `model::total_size` and `AVAILABLE`. They need no code change.
- `Prefs::speech_language_code` (`src/state/prefs.rs:126`) returns `en`, `es`, or `None` for Auto-detect.
- The `speech` Cargo feature is off by default and turned on by `packaging/stage.sh:26` and
  `scripts/build-installer.ps1:91`. Neither `scripts/check.sh` nor self-build
  (`src/selfbuild/build.rs:74`) enables it.
- Packaging copies the DLLs at `packaging/stage.sh:36`, `scripts/build-installer.ps1:108-110` and
  `packaging/windows/agentory.iss:44`. The PowerShell script fails if there are none.

### What was measured

Release builds on an Intel i3-12100. The speech is 12 clips per language from the
[FLEURS](https://huggingface.co/datasets/google/fleurs) test set, plus 6 synthetic developer phrases per
language. WER is word error rate, lower is better. The samples are small: treat WER as "about equal", not as
a ranking.

| | TinyASR 0.1.0 (1 thread) | Whisper small (4 threads) |
|---|---:|---:|
| WER, English / Spanish | 9.2% / 4.1% | 8.8% / 5.0% |
| WER, developer phrases, English / Spanish | 0% / 14.3% | 1.8% / 17.9% |
| Processing time per second of audio, English / Spanish | 0.02 s / 0.03 s | 0.30 s / 0.44 s |
| Model load | about 0.2 s | about 1.5 s |
| Text produced from faint noise | none | garbage |

Other findings that shape the design:

- **Auto-detect needs no extra model.** Given `["en", "es"]`, the recognizer chose the right language in all
  40 clips tried (32 English, 8 Spanish), with WER within 0.6 points, at about 2 to 3 times the cost. Allowing
  all four of the model's languages raised Spanish WER from 2.4% to 12.2% on 8 clips.
- **Cut phrases get `...`.** Audio cut mid-sentence ended in `...` in 27 of 32 English clips and 1 of 8
  Spanish ones.
- **Mixed-language terms stay weak.** In Spanish speech both engines mangled "worktree" and "merge".
- **Old CPUs work.** With SIMD limited to SSE2, one phrase per language took 0.5 to 0.6 s.

## Approach

Add the `tinyasr` crate from crates.io, pinned to `=0.1.0`, and replace all three uses of sherpa-onnx with
it. Capture, threads, events, controller and UI stay as they are. The crate is pure Rust with no
dependencies, so the DLLs disappear.

**Which TinyASR.** The published crate is older than the repository, and they differ:

| | crates.io 0.1.0 | Repository at `c2e03f2` |
|---|---|---|
| Library version (`tinyasr::version()`) | 9 | 10 |
| Licence | GPL-3.0-or-later | Apache-2.0 |
| `Transcription::new` | `(models, audio, langs, beam)` | `(models, lang, beam)`, then `push` and `finish` |
| Fetch cost | small crate | about 2 GB of git history with models |

The README and documentation in the repository describe version 10. Use the
[0.1.0 sources](https://docs.rs/tinyasr/0.1.0) as the reference. Its GPL licence is compatible with
Agentory's own (`Cargo.toml`), and it loads the pinned model files.

Alternatives that lost:

- **Git dependency on the repository:** every fresh Cargo cache, including CI, would clone about 2 GB.
- **Vendor the repository source (776 KB):** gives the newer API, but adds about 17,000 lines to maintain with
  no accuracy gain in the test. It is the fallback if 0.1.0 has a bug that blocks us.
- **The [ONNX export](https://huggingface.co/istupakov/tinyasr-onnx):** targets a Python package and would keep
  the ONNX runtime DLLs.
- **TinyASR's streaming `Session`:** decides on its own when a sentence ends, which would bypass the user's
  pause setting, and a terminal cannot revise partial text.
- **Offer both engines in Settings:** keeps the DLLs and two code paths without a clear accuracy benefit.

## Steps

Before starting, run `cargo clippy --locked --all-targets --features speech -- -D warnings` for a baseline,
since no script runs it. "Speech checks" below means that command plus
`cargo test --locked --features speech speech::`.

### 1. Replace the resampler

- `Cargo.toml`: add `tinyasr = { version = "=0.1.0", optional = true }` and `"dep:tinyasr"` to `speech`.
  Keep `sherpa-onnx` for now.
- `src/speech/resample.rs` (new, behind `speech`): a stateful `Resampler` over
  `tinyasr::lid::resample(input, from, to)`. That function handles a whole buffer, so calling it on each
  microphone chunk would distort the joins.
  - With `g = gcd(from, 16000)`, `down = from / g` and `up = 16000 / g`, keep a margin of
    `ceil(16 * max(from / 16000, 1)) + 1` input samples, rounded up to a multiple of `down`.
  - Buffer at least 50 ms, then process a body whose length is a multiple of `down`, with the margin on both
    sides. Discard the output that belongs to the margins and keep the last margin as history.
  - `finish()` processes what is left, without a right margin.
  - `new` returns an error if the rate is outside `tinyasr::lid::RATES`.
- `src/speech/pipeline.rs` (`run`): use it instead of `LinearResampler`. After the final `try_recv` loop, feed
  the output of `finish()` to the segmenter before `segmenter.finish()`.

**Proof:** a unit test feeds a generated signal in 480-sample chunks at 8000, 44100, 48000 and 96000 Hz, and
gets the same samples as one `resample` call. A prototype of this algorithm matched exactly at all four
rates. Speech checks pass, and dictation still works with Whisper.

### 2. Switch the model, VAD and recognizer

These change together because both engines read `silero_vad.onnx`, and TinyASR needs the newer v5 or v6 file.

**Catalog** (`src/speech/config.rs`)

- Replace `WHISPER_SMALL` with `TINYASR`, `dir: "tinyasr-en-es-it-pt"`. A new folder keeps the two VAD files
  apart. Replace `ENCODER`, `DECODER` and `TOKENS` with `ASR_MODEL`.
- Add `unpacked: u64` to `ModelFile`. `size` and `sha256` describe the `.gz` download.

Base URL:
`https://huggingface.co/TelegramMessenger/TinyASR/resolve/0b8ad96c026b90e3d47e20fa2b3d7b0c87a68239/models/`

| `name` | Remote file | `size` | `unpacked` | `sha256` |
|---|---|---:|---:|---|
| `en-es-it-pt.tzf` | `en-es-it-pt.tzf.gz` | 32201841 | 36923569 | `7f2dcfcf16abd076769291aff538afa48ae08697c1ec69b90c7b9896f28b2e20` |
| `silero_vad.onnx` | `silero_vad.onnx.gz` | 1936861 | 2204103 | `4f4fd094f7d05a852d037c5c190c91fd2c0b87047f4f788da63ad7322e7fbc13` |

**Download** (`src/speech/model.rs`)

- `Cargo.toml`: add `flate2 = "1"`, already in `Cargo.lock` through gpui. It is not optional, because
  `model.rs` compiles without the feature.
- `download`: fetch to `<name>.gz.part` and check the hash as now. Then unpack to `<name>.part` inside
  `tokio::task::spawn_blocking`, check the length against `unpacked`, rename to `<name>`, and delete the
  `.gz.part`. Remove both partial files on any error.
- `complete` and the skip check in `download` compare with `unpacked`. `total_size` and progress keep using
  `size`.

**VAD** (`src/speech/vad.rs`)

- Keep the methods `accept`, `speaking`, `flush` and `next_segment`, now taking `&mut self` where needed.
- Split the logic in two: `Vad` runs `tinyasr::Vad::chunk` with a `VadState` on 512-sample chunks and buffers
  the remainder; a private `Endpointer` takes each probability and decides the segments, so it can be tested
  without a model.
- Rules for `Endpointer`:
  - Speech starts above 0.5. A chunk is quiet at or below 0.35.
  - A segment ends after `silence` of continuous quiet. Drop it if its speech is shorter than 0.25 s.
  - Include 0.3 s of audio before and after the speech, never overlapping the previous segment.
  - `speaking()` turns true only once 0.25 s of speech has been heard, as now, so a cough does not cancel
    auto-enter.
  - After 25 s of speech, end at the first 0.1 s of quiet. At 60 s, cut regardless.
  - `flush` closes the open segment. Audio older than the margin is discarded while nobody speaks.

**Recognizer** (`src/speech/tinyasr.rs`, new; delete `src/speech/sherpa.rs`)

- `TinyAsrEngine::new(model_dir, language: Option<&str>)` reads both files and calls
  `tinyasr::Models::load(Files { asr, vad })`. Leave the default single thread.
- `transcribe` iterates `Transcription::new(&models, samples, &langs, DEFAULT_BEAM)` and joins the words with
  spaces. `langs` is the chosen language, or `["en", "es"]` for `None`.
- Remove a trailing `...` from the result, and leave `.`, `?` and `!`. Put this in a small function with its
  own test.
- Refer to the crate as `::tinyasr` in this module, since the module has the same name.

**Wiring and text**

- `src/speech/mod.rs`: replace the `sherpa` module. `src/speech/pipeline.rs:78`: build `TinyAsrEngine`.
- `assets/locales/en.json` and `es.json`, lines 701 and 706: the hints become "TinyASR, about 34 MB…" and say
  that Auto-detect chooses between English and Spanish.

**Proof**

- Unit tests for `Endpointer`: one phrase, two phrases, a pause shorter than `silence`, a cough, flush during
  speech, and the 25 s and 60 s limits.
- Unit tests for `model.rs`: a small gzip unpacks and installs; a wrong hash or length leaves no file behind.
- Port the ignored test `vad_and_whisper_transcribe_a_wav` (`src/speech/sherpa.rs:56`) with the same
  `AGENTORY_SPEECH_MODEL_DIR` and `AGENTORY_SPEECH_WAV` variables, and run it with `-- --ignored`.
- Speech checks and `scripts/check.sh` pass.
- By hand in a release build with `--features speech`: download from the microphone button; dictate in English,
  Spanish and Auto-detect; pause mid-sentence and check there is no `...`; check auto-enter; stop while
  speaking; talk to the orchestrator; use a microphone that is not 16 kHz.

### 3. Remove sherpa-onnx and its DLLs

- `Cargo.toml`: remove `sherpa-onnx` from the dependencies and from `speech`, and rewrite the comment at
  `:12-13`. Let Cargo update only the affected entries of `Cargo.lock`.
- `packaging/stage.sh:36`: delete the DLL copy. A reused `target/release` still holds the old DLLs, so the line
  would keep shipping them.
- `scripts/build-installer.ps1:108-110`: delete the DLL check and copy, and fix the description at `:12`.
- `packaging/windows/agentory.iss:42-44`: delete the DLL entry and its comment. Add `[InstallDelete]` entries
  for the four files in `{app}` only: `onnxruntime.dll`, `onnxruntime_providers_shared.dll`,
  `sherpa-onnx-c-api.dll` and `sherpa-onnx-cxx-api.dll`.
- **Do not delete the DLLs in `{userappdata}\Agentory\bin`.** `known-good.exe`, or a kept `active.exe`, may be
  an older build that needs them to start (`launch`, `agentory-helper/src/lib.rs:72`).

**Proof:** `cargo tree --features speech -i sherpa-onnx` finds no package. After `packaging/stage.sh`,
`dist/Agentory` has DLLs only in `conpty/`. An installer upgrade over 0.3.0 starts, dictates, and leaves
`{app}` without the four files. `scripts/build-installer.ps1` builds `origin/dev`, so check it after the merge.

### 4. Remove the old Whisper model

- `src/speech/model.rs`: after `download` succeeds, delete the four known files in
  `models/speech/whisper-small-int8` (names at `src/speech/config.rs:18-21`), then the folder if it is empty.
  Log failures and ignore them: another running Agentory may have the files open.

**Irreversible**, but an older version can download its model again.

**Proof:** a unit test on a temporary folder removes the four files and keeps the folder when it holds
anything else.

### 5. Documentation

- `README.md:61`: "fully local (TinyASR, English and Spanish)".
- `packaging/NOTICE.txt`: name TinyASR (GPL-3.0-or-later) next to the other crates.
- `docs/blood_migration.md:81`: replace `sherpa-onnx` with `tinyasr`, a pure Rust crate.
- `adr/` (new, next free number, `0042` today): why TinyASR replaced Whisper, why the crate is pinned to an
  older version than the repository, and why `...` is removed.
- Run `graphify update .`.

**Proof:** `scripts/check.sh` passes, and
`git grep -niE "sherpa|whisper" -- src assets packaging scripts README.md Cargo.toml` finds only the old model
clean-up and the installer's delete entries. Open the pull request into `dev`.

## Risks

- **Users must download again.** After updating, the microphone button shows "Install voice model" until the
  user clicks it. This keeps the rule that nothing downloads without a click.
- **Auto-detect covers less.** Whisper could detect many languages; Auto-detect will cover English and Spanish,
  the app's own languages.
- **Real voices may differ.** Accents, noisy rooms and real Spanish and English mixing were not measured. The
  manual checks in step 2 are the gate before removing sherpa-onnx in step 3.
- **Young dependency.** The crate was first published on 2026-12-16 and has one release, and its API has
  already changed upstream. The exact version, `Cargo.lock` and the pinned model revision protect the build;
  `SpeechEngine` keeps a later replacement small.
- **Model host.** If the Hugging Face files disappear, new installs cannot download. Installed models keep
  working. The same is true of the current model.
- **Rollback.** Revert the commits. Preferences do not change format. Users who completed step 4's clean-up
  download Whisper again.

## Assumptions

- Windows is the only released platform (`.github/workflows/release.yml`).
- The `speech` feature stays, because `cpal` needs system audio libraries on Linux. Enabling it by default,
  in `scripts/check.sh` or in self-build is a separate change.
- Italian and Portuguese, which the model also covers, are not offered.
- Biasing recognition toward terms such as "worktree" is out of scope: 0.1.0 does not have that feature.

## Open questions

1. Is it acceptable for Auto-detect to cover only English and Spanish? The plan assumes yes.
2. Should the old 375 MB model be deleted automatically (step 4), or left on disk? The plan assumes deleted.
