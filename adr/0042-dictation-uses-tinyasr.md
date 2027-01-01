# Dictation uses TinyASR instead of Whisper

Voice dictation recognized speech with Whisper small through sherpa-onnx. It now uses the `tinyasr`
crate and its English, Spanish, Italian and Portuguese model. Accuracy was about equal on a small
English and Spanish test, with about a tenth of the processing time, a 34 MB download instead of
375 MB, and no text invented from faint noise. The crate is pure Rust, so the ONNX runtime DLLs are
no longer shipped.

- The crate is pinned to `=0.1.0`, which is older than its repository. The repository has a newer
  API, but a git dependency on it would clone about 2 GB of model history into every fresh Cargo
  cache. Its README describes the newer API: use the 0.1.0 sources as the reference.
- A trailing `...` is removed from every phrase. The recognizer adds it when the audio stops in the
  middle of a sentence, which here only means that the user paused.
- Auto-detect chooses between English and Spanish only. Allowing all four languages of the model made
  Spanish clearly worse.
- Phrases are cut by our own voice activity rules, not by TinyASR's streaming `Session`. That one
  decides by itself when a sentence ends, which would bypass the user's pause setting.
- The old DLLs stay in `%APPDATA%\Agentory\bin`, because an older build kept there needs them to
  start. Only the copies in the install folder are deleted.
