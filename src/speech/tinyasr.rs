use std::path::Path;

use ::tinyasr::{DEFAULT_BEAM, Files, Models, Transcription};

use super::config::{ASR_MODEL, VAD_MODEL};
use super::engine::SpeechEngine;

/// What Auto-detect chooses from. Allowing every language of the model makes it pick wrong more often.
const AUTO_DETECT: [&str; 2] = ["en", "es"];

pub struct TinyAsrEngine {
    models: Models,
    language: Option<String>,
}

impl TinyAsrEngine {
    pub fn new(model_dir: &Path, language: Option<&str>) -> Result<Self, String> {
        let read = |name: &str| {
            std::fs::read(model_dir.join(name)).map_err(|e| format!("cannot read {name}: {e}"))
        };
        let models = Models::load(Files {
            asr: &read(ASR_MODEL)?,
            vad: &read(VAD_MODEL)?,
        })
        .map_err(|e| format!("cannot load the speech model: {e}"))?;
        Ok(Self {
            models,
            language: language.map(str::to_string),
        })
    }
}

impl SpeechEngine for TinyAsrEngine {
    fn transcribe(&mut self, samples: &[f32]) -> Result<String, String> {
        let langs = match &self.language {
            Some(language) => vec![language.as_str()],
            None => AUTO_DETECT.to_vec(),
        };
        let words: Vec<String> = Transcription::new(&self.models, samples, &langs, DEFAULT_BEAM)
            .flatten()
            .map(|word| word.text)
            .collect();
        Ok(without_ellipsis(&words.join(" ")).to_string())
    }
}

/// The recognizer ends a phrase cut by a pause with "...", which the user never said.
fn without_ellipsis(text: &str) -> &str {
    let text = text.trim();
    text.strip_suffix("...").map_or(text, str::trim_end)
}

#[cfg(test)]
mod tests {
    use super::super::engine::SAMPLE_RATE;
    use super::super::vad::Vad;
    use super::*;
    use std::time::Duration;

    #[test]
    fn only_a_trailing_ellipsis_is_removed() {
        assert_eq!(without_ellipsis("open the file..."), "open the file");
        assert_eq!(without_ellipsis(" wait... what? "), "wait... what?");
        assert_eq!(without_ellipsis("Done."), "Done.");
        assert_eq!(without_ellipsis("¡Hecho!"), "¡Hecho!");
        assert_eq!(without_ellipsis("..."), "");
    }

    fn read_wav(path: &str) -> Vec<f32> {
        let bytes = std::fs::read(path).expect("wav");
        assert_eq!((&bytes[..4], &bytes[8..12]), (&b"RIFF"[..], &b"WAVE"[..]));
        let u16_at = |i: usize| u16::from_le_bytes([bytes[i], bytes[i + 1]]);
        let u32_at = |i: usize| u32::from_le_bytes(bytes[i..i + 4].try_into().unwrap());
        let mut at = 12;
        loop {
            let (id, body) = (&bytes[at..at + 4], at + 8);
            let len = u32_at(at + 4) as usize;
            match id {
                b"fmt " => assert_eq!(
                    (u16_at(body + 2), u32_at(body + 4), u16_at(body + 14)),
                    (1, SAMPLE_RATE, 16),
                    "needs 16 kHz mono 16-bit"
                ),
                b"data" => {
                    return bytes[body..body + len]
                        .as_chunks::<2>()
                        .0
                        .iter()
                        .map(|s| f32::from(i16::from_le_bytes(*s)) / 32_768.0)
                        .collect();
                }
                _ => {}
            }
            at = body + len.next_multiple_of(2);
        }
    }

    #[test]
    #[ignore]
    fn vad_and_tinyasr_transcribe_a_wav() {
        let dir = std::env::var("AGENTORY_SPEECH_MODEL_DIR").expect("AGENTORY_SPEECH_MODEL_DIR");
        let wav = std::env::var("AGENTORY_SPEECH_WAV").expect("AGENTORY_SPEECH_WAV");
        let language = std::env::var("AGENTORY_SPEECH_LANG").ok();
        let dir = Path::new(&dir);
        let samples = read_wav(&wav);

        let mut vad = Vad::new(dir, Duration::from_millis(800)).unwrap();
        let mut engine = TinyAsrEngine::new(dir, language.as_deref()).unwrap();
        let silence = vec![0.0; SAMPLE_RATE as usize * 2];
        for chunk in samples.chunks(1600).chain(silence.chunks(1600)) {
            vad.accept(chunk);
        }
        vad.flush();
        let mut phrases = Vec::new();
        while let Some(segment) = vad.next_segment() {
            phrases.push(engine.transcribe(&segment).unwrap());
        }
        println!("transcript: {phrases:?}");
        assert!(phrases.iter().any(|p| !p.is_empty()));
        assert!(phrases.iter().all(|p| !p.ends_with("...")));
    }
}
