use super::{Mouth, SAMPLE_RATE};
use std::ops::Range;

/// Per-utterance lip contacts in resampled PCM coordinates. Construct outside
/// the audio callback from the actual synthesis query, never character offsets.
#[derive(Debug)]
pub struct LipTrack {
	spans: Vec<Range<u64>>,
	vowels: Vec<(Range<u64>, usize)>,
	samples: u64,
}

impl LipTrack {
	/// Japanese phoneme sequence and exclusive end samples, including pauses.
	/// Reject unordered timing, overrun or an incomplete tail. Allow a trailing
	/// synthesized question rise only when the caller supplies it explicitly.
	pub fn from_japanese<'a>(phonemes: impl IntoIterator<Item = (&'a str, u64)>, samples: u64) -> Option<Self> {
		let mut spans = Vec::new();
		let mut vowels = Vec::new();
		let mut start = 0;
		let mut geminate = None;
		for (symbol, end) in phonemes {
			if symbol.is_empty() || end <= start || end > samples {
				return None;
			}
			if matches!(symbol, "p" | "py" | "m" | "my" | "b" | "by") {
				spans.push(geminate.unwrap_or(start)..end);
			}
			if symbol.len() == 1 {
				if let Some(index) = super::VOWELS.iter().position(|&v| v == char::from(symbol.as_bytes()[0])) {
					vowels.push((start..end, index));
				}
			}
			geminate = (symbol == "cl").then_some(start);
			start = end;
		}
		(start == samples && samples > 0).then_some(Self { spans, vowels, samples })
	}

	/// Guarantee one full contact for sub-frame consonants at a bounded cursor step.
	/// Centre the extension on the consonant; preserve longer spans and the WAV end.
	pub fn apply_frame(&self, sample: u64, acoustic: Mouth, step: u64) -> Mouth {
		if sample < self.samples && step > 0 {
			let first = self.spans.partition_point(|s| s.end <= sample.saturating_sub(step));
			for s in &self.spans[first..] {
				if s.start > sample.saturating_add(step) {
					break;
				}
				let len = s.end - s.start;
				if len < step {
					let start = s.start.saturating_sub((step - len) / 2).min(self.samples.saturating_sub(step));
					if sample >= start && sample - start < step {
						return Mouth {
							closure: 1.,
							vowels: [0.; 5],
						};
					}
				}
			}
		}
		self.apply_visemes(sample, acoustic)
	}

	/// Preserve acoustic intensity. Blend the vowel over a 40 ms window so adjacent
	/// vowels cross-fade and consonants without a cue retain the acoustic pose.
	pub fn apply_visemes(&self, sample: u64, acoustic: Mouth) -> Mouth {
		let mut pose = self.apply(sample, acoustic);
		let level = pose.vowels.iter().sum::<f32>();
		if level <= 0. {
			return pose;
		}
		const HALF: u64 = (SAMPLE_RATE / 50) as u64;
		let left = sample.saturating_sub(HALF);
		let right = sample.saturating_add(HALF);
		let first = self.vowels.partition_point(|(span, _)| span.end <= left);
		let mut mix = [0.; 5];
		for (span, i) in &self.vowels[first..] {
			if span.start >= right {
				break;
			}
			mix[*i] += (span.end.min(right) - span.start.max(left)) as f32 / (2 * HALF) as f32;
		}
		let remaining = (1. - mix.iter().sum::<f32>()).max(0.);
		pose.vowels = std::array::from_fn(|i| pose.vowels[i] * remaining + level * mix[i]);
		pose
	}

	/// Apply at the playback cursor, independent of the acoustic smoother.
	/// Fade into and out of contact over 20 ms; keep full contact during the
	/// consonant. A reliable track supersedes the ambiguous acoustic cue.
	pub fn apply(&self, sample: u64, acoustic: Mouth) -> Mouth {
		if sample >= self.samples {
			return Mouth::default();
		}
		const FADE: u64 = (SAMPLE_RATE / 50) as u64;
		let next = self.spans.partition_point(|s| s.end <= sample);
		let before = self.spans.get(next).map_or(FADE, |s| s.start.saturating_sub(sample));
		let after = next.checked_sub(1).map_or(FADE, |i| sample - self.spans[i].end + 1);
		let open = before.min(after).min(FADE) as f32 / FADE as f32;
		Mouth {
			vowels: acoustic.vowels.map(|v| v * open),
			closure: 1. - open,
		}
	}
}
