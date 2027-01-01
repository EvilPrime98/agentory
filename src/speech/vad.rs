use std::collections::VecDeque;
use std::path::Path;
use std::time::Duration;

use ::tinyasr::VadState;

use super::config::VAD_MODEL;
use super::engine::SAMPLE_RATE;

/// Samples the model scores at a time.
const CHUNK: usize = 512;

const SPEECH_ABOVE: f32 = 0.5;
const QUIET_UP_TO: f32 = 0.35;

const MIN_SPEECH: usize = samples(250);
const MARGIN: usize = samples(300);
const LONG_SPEECH: usize = samples(25_000);
const SHORT_PAUSE: usize = samples(100);
const MAX_SPEECH: usize = samples(60_000);

const fn samples(ms: usize) -> usize {
    ms * SAMPLE_RATE as usize / 1000
}

pub struct Vad {
    model: ::tinyasr::Vad,
    state: VadState,
    partial_chunk: Vec<f32>,
    endpointer: Endpointer,
}

impl Vad {
    pub fn new(model_dir: &Path, silence: Duration) -> Result<Self, String> {
        let bytes = std::fs::read(model_dir.join(VAD_MODEL))
            .map_err(|e| format!("cannot read the voice activity model: {e}"))?;
        let model = ::tinyasr::Vad::from_onnx(&bytes)
            .map_err(|e| format!("cannot load the voice activity model: {e}"))?;
        Ok(Self {
            model,
            state: VadState::new(),
            partial_chunk: Vec::new(),
            endpointer: Endpointer::new(silence),
        })
    }

    pub fn accept(&mut self, samples: &[f32]) {
        self.partial_chunk.extend_from_slice(samples);
        let whole = self.partial_chunk.len() / CHUNK * CHUNK;
        for chunk in self.partial_chunk.as_chunks::<CHUNK>().0 {
            let p = self.model.chunk(&mut self.state, chunk);
            self.endpointer.push(chunk, p);
        }
        self.partial_chunk.drain(..whole);
    }

    pub fn speaking(&self) -> bool {
        self.endpointer.speaking()
    }

    pub fn flush(&mut self) {
        if !self.partial_chunk.is_empty() {
            self.accept(&vec![0.0; CHUNK - self.partial_chunk.len()]);
        }
        self.endpointer.flush();
    }

    pub fn next_segment(&mut self) -> Option<Vec<f32>> {
        self.endpointer.segments.pop_front()
    }
}

struct Endpointer {
    silence: usize,
    audio: Vec<f32>,
    phrase: Option<Phrase>,
    segments: VecDeque<Vec<f32>>,
}

struct Phrase {
    start: usize,
    voiced_end: usize,
    voiced: usize,
}

impl Endpointer {
    fn new(silence: Duration) -> Self {
        Self {
            silence: samples(silence.as_millis() as usize),
            audio: Vec::new(),
            phrase: None,
            segments: VecDeque::new(),
        }
    }

    fn push(&mut self, chunk: &[f32], p: f32) {
        let start = self.audio.len();
        self.audio.extend_from_slice(chunk);
        let now = self.audio.len();
        if self.phrase.is_none() && p > SPEECH_ABOVE {
            self.phrase = Some(Phrase {
                start,
                voiced_end: start,
                voiced: 0,
            });
        }
        let Some(phrase) = &mut self.phrase else {
            self.trim();
            return;
        };
        if p > QUIET_UP_TO {
            phrase.voiced_end = now;
            phrase.voiced += chunk.len();
        }
        let length = now - phrase.start;
        let quiet = now - phrase.voiced_end;
        if quiet >= self.silence
            || (length >= LONG_SPEECH && quiet >= SHORT_PAUSE)
            || length >= MAX_SPEECH
        {
            self.flush();
        }
    }

    /// True once a phrase is long enough to be kept, so that a cough does not count.
    fn speaking(&self) -> bool {
        self.phrase.as_ref().is_some_and(|p| p.voiced >= MIN_SPEECH)
    }

    fn flush(&mut self) {
        if let Some(phrase) = self.phrase.take()
            && phrase.voiced >= MIN_SPEECH
        {
            let from = phrase.start.saturating_sub(MARGIN);
            let to = (phrase.voiced_end + MARGIN).min(self.audio.len());
            self.segments.push_back(self.audio[from..to].to_vec());
            self.audio.drain(..to);
        }
        self.trim();
    }

    fn trim(&mut self) {
        let excess = self.audio.len().saturating_sub(MARGIN);
        self.audio.drain(..excess);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SPEECH: f32 = 0.9;
    const QUIET: f32 = 0.1;

    /// Numbers the samples, so that a segment shows where it came from.
    struct Feed {
        endpointer: Endpointer,
        at: usize,
    }

    impl Feed {
        fn new() -> Self {
            Self {
                endpointer: Endpointer::new(Duration::from_millis(800)),
                at: 0,
            }
        }

        fn push(&mut self, ms: usize, p: f32) -> usize {
            let chunks = samples(ms).div_ceil(CHUNK);
            for _ in 0..chunks {
                let chunk: Vec<f32> = (self.at..self.at + CHUNK).map(|i| i as f32).collect();
                self.endpointer.push(&chunk, p);
                self.at += CHUNK;
            }
            chunks * CHUNK
        }

        fn segments(&mut self) -> Vec<(usize, usize)> {
            self.endpointer
                .segments
                .drain(..)
                .map(|s| (s[0] as usize, *s.last().unwrap() as usize + 1))
                .collect()
        }
    }

    #[test]
    fn one_phrase_keeps_a_margin_on_both_sides() {
        let mut feed = Feed::new();
        let start = feed.push(2_000, QUIET);
        assert!(feed.endpointer.audio.len() <= MARGIN);
        let end = start + feed.push(1_000, SPEECH);
        assert!(feed.endpointer.speaking());
        feed.push(700, QUIET);
        assert!(feed.endpointer.speaking());
        assert_eq!(feed.segments(), vec![]);
        feed.push(200, QUIET);
        assert!(!feed.endpointer.speaking());
        assert_eq!(feed.segments(), vec![(start - MARGIN, end + MARGIN)]);
    }

    #[test]
    fn two_phrases_do_not_overlap() {
        let mut feed = Feed::new();
        feed.endpointer.silence = samples(400);
        let first_end = feed.push(1_000, SPEECH);
        let second = first_end + feed.push(450, QUIET);
        let second_end = second + feed.push(1_000, SPEECH);
        feed.push(450, QUIET);
        assert_eq!(
            feed.segments(),
            vec![
                (0, first_end + MARGIN),
                (first_end + MARGIN, second_end + MARGIN)
            ]
        );
    }

    #[test]
    fn a_short_pause_does_not_split_a_phrase() {
        let mut feed = Feed::new();
        feed.push(1_000, SPEECH);
        feed.push(600, QUIET);
        feed.push(1_000, SPEECH);
        let end = feed.at;
        feed.push(900, QUIET);
        assert_eq!(feed.segments(), vec![(0, end + MARGIN)]);
    }

    #[test]
    fn middling_probability_continues_speech_but_does_not_start_it() {
        let mut feed = Feed::new();
        feed.push(2_000, 0.45);
        assert!(!feed.endpointer.speaking());
        feed.push(100, SPEECH);
        feed.push(2_000, 0.45);
        assert!(feed.endpointer.speaking());
        assert_eq!(feed.segments(), vec![]);
    }

    #[test]
    fn a_cough_is_dropped_and_never_counts_as_speaking() {
        let mut feed = Feed::new();
        feed.push(1_000, QUIET);
        feed.push(150, SPEECH);
        assert!(!feed.endpointer.speaking());
        feed.push(1_000, QUIET);
        assert!(!feed.endpointer.speaking());
        assert_eq!(feed.segments(), vec![]);
        assert!(feed.endpointer.audio.len() <= MARGIN);
    }

    #[test]
    fn flush_closes_the_open_phrase() {
        let mut feed = Feed::new();
        let end = feed.push(1_000, SPEECH);
        feed.endpointer.flush();
        assert!(!feed.endpointer.speaking());
        assert_eq!(feed.segments(), vec![(0, end)]);
        feed.endpointer.flush();
        assert_eq!(feed.segments(), vec![]);
    }

    #[test]
    fn a_long_phrase_ends_at_the_first_short_pause() {
        let mut feed = Feed::new();
        feed.push(20_000, SPEECH);
        feed.push(200, QUIET);
        feed.push(6_000, SPEECH);
        assert_eq!(feed.segments(), vec![]);
        let end = feed.at;
        let pause = feed.push(100, QUIET);
        assert_eq!(feed.segments(), vec![(0, end + pause)]);
    }

    #[test]
    fn a_phrase_without_pauses_is_cut_at_the_limit() {
        let mut feed = Feed::new();
        let end = feed.push(60_000, SPEECH);
        assert_eq!(feed.segments(), vec![(0, end)]);
        feed.push(1_000, SPEECH);
        feed.endpointer.flush();
        assert_eq!(feed.segments(), vec![(end, feed.at)]);
    }
}
