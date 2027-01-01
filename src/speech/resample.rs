use ::tinyasr::lid::{RATES, resample};

use super::engine::SAMPLE_RATE;

/// Converts a stream to 16 kHz with the same result as resampling it whole.
///
/// `resample` treats the ends of its input as the ends of the signal, so each block is processed with
/// real neighbouring audio (`margin`) on both sides and only its own output is kept.
pub struct Resampler {
    from: u32,
    /// `down` input samples become `up` output samples. Blocks start at multiples of `down`, which
    /// keeps the filter phase of the whole signal.
    down: usize,
    up: usize,
    margin: usize,
    min_body: usize,
    buffer: Vec<f32>,
    converted_len: usize,
}

impl Resampler {
    pub fn new(from: u32) -> Result<Self, String> {
        if !RATES.contains(&from) {
            return Err(format!("unsupported microphone sample rate: {from} Hz"));
        }
        let g = gcd(from, SAMPLE_RATE);
        let down = (from / g) as usize;
        let ratio = f64::from(from) / f64::from(SAMPLE_RATE);
        let reach = (16.0 * ratio.max(1.0)).ceil() as usize + 1;
        Ok(Self {
            from,
            down,
            up: (SAMPLE_RATE / g) as usize,
            margin: reach.next_multiple_of(down),
            min_body: (from / 20) as usize,
            buffer: Vec::new(),
            converted_len: 0,
        })
    }

    pub fn push(&mut self, samples: &[f32]) -> Vec<f32> {
        self.buffer.extend_from_slice(samples);
        let ready = self
            .buffer
            .len()
            .saturating_sub(self.converted_len + self.margin);
        if ready < self.min_body.max(self.down) {
            return Vec::new();
        }
        let body = ready / self.down * self.down;
        let done = self.converted_len + body;
        let mut out = resample(&self.buffer[..done + self.margin], self.from, SAMPLE_RATE);
        out.truncate(self.output_len(done));
        out.drain(..self.output_len(self.converted_len));
        self.converted_len = self.margin.min(done);
        self.buffer.drain(..done - self.converted_len);
        out
    }

    pub fn finish(&mut self) -> Vec<f32> {
        let mut out = resample(&self.buffer, self.from, SAMPLE_RATE);
        out.drain(..self.output_len(self.converted_len));
        self.buffer.clear();
        self.converted_len = 0;
        out
    }

    fn output_len(&self, input: usize) -> usize {
        input / self.down * self.up
    }
}

fn gcd(a: u32, b: u32) -> u32 {
    if b == 0 { a } else { gcd(b, a % b) }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn chunks_give_the_same_samples_as_the_whole_signal() {
        for rate in [8_000, 44_100, 48_000, 96_000] {
            let signal: Vec<f32> = (0..rate + 123)
                .map(|i| {
                    let t = i as f32 / rate as f32;
                    (t * 2_000.0).sin() * 0.5 + (t * t * 9_000.0).sin() * 0.3
                })
                .collect();
            let mut resampler = Resampler::new(rate).unwrap();
            let mut got = Vec::new();
            for chunk in signal.chunks(480) {
                got.extend(resampler.push(chunk));
            }
            assert!(!got.is_empty(), "{rate} Hz waits for the end");
            got.extend(resampler.finish());
            assert!(
                got == resample(&signal, rate, SAMPLE_RATE),
                "{rate} Hz differs"
            );
        }
    }

    #[test]
    fn a_stream_shorter_than_one_block_comes_out_at_the_end() {
        let mut resampler = Resampler::new(48_000).unwrap();
        assert!(resampler.push(&[0.1; 300]).is_empty());
        assert_eq!(resampler.finish().len(), 100);
        assert!(resampler.finish().is_empty());
    }

    #[test]
    fn unsupported_rates_are_an_error() {
        assert!(Resampler::new(500).is_err());
        assert!(Resampler::new(1_000_000).is_err());
    }
}
