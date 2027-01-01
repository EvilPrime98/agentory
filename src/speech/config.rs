use std::path::PathBuf;
use std::time::Duration;

use crate::state::prefs::Prefs;

pub struct ModelFile {
    pub name: &'static str,
    pub url: &'static str,
    pub packed_sha256: &'static str,
    pub packed_size: u64,
    pub unpacked_size: u64,
}

pub struct ModelSpec {
    pub dir: &'static str,
    pub files: &'static [ModelFile],
}

pub const ASR_MODEL: &str = "en-es-it-pt.tzf";
pub const VAD_MODEL: &str = "silero_vad.onnx";

pub const TINYASR: ModelSpec = ModelSpec {
    dir: "tinyasr-en-es-it-pt",
    files: &[
        ModelFile {
            name: ASR_MODEL,
            url: "https://huggingface.co/TelegramMessenger/TinyASR/resolve/0b8ad96c026b90e3d47e20fa2b3d7b0c87a68239/models/en-es-it-pt.tzf.gz",
            packed_sha256: "7f2dcfcf16abd076769291aff538afa48ae08697c1ec69b90c7b9896f28b2e20",
            packed_size: 32_201_841,
            unpacked_size: 36_923_569,
        },
        ModelFile {
            name: VAD_MODEL,
            url: "https://huggingface.co/TelegramMessenger/TinyASR/resolve/0b8ad96c026b90e3d47e20fa2b3d7b0c87a68239/models/silero_vad.onnx.gz",
            packed_sha256: "4f4fd094f7d05a852d037c5c190c91fd2c0b87047f4f788da63ad7322e7fbc13",
            packed_size: 1_936_861,
            unpacked_size: 2_204_103,
        },
    ],
};

pub const OLD_MODEL_DIR: &str = "whisper-small-int8";
pub const OLD_MODEL_FILES: [&str; 4] = [
    "small-encoder.int8.onnx",
    "small-decoder.int8.onnx",
    "small-tokens.txt",
    "silero_vad.onnx",
];

pub fn models_root() -> Option<PathBuf> {
    Some(
        dirs::data_local_dir()?
            .join("Agentory")
            .join("models")
            .join("speech"),
    )
}

#[derive(Debug, Clone)]
pub struct PipelineConfig {
    pub model_dir: PathBuf,
    pub language: Option<String>,
    pub device: String,
    pub silence: Duration,
}

impl PipelineConfig {
    pub fn from_prefs(prefs: &Prefs, model_dir: PathBuf) -> Self {
        Self {
            model_dir,
            language: prefs.speech_language_code().map(str::to_string),
            device: prefs.mic_device.clone(),
            silence: Duration::from_millis(u64::from(prefs.vad_silence_ms)),
        }
    }
}
