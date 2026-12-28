//! Causal audio-only estimator. One instance per speaker, mono 16 kHz normalized
//! PCM. Weights are model-independent. The caller owns clocking and avatar bindings.
#![forbid(unsafe_code)]
mod coexist;
mod spectrum;
pub use coexist::{MixedMouth, MouthMixer};
mod timing;
use spectrum::{Bands, Spectrum};
pub use timing::LipTrack;
pub const SAMPLE_RATE: usize = 16_000;
pub const HOP: usize = 160;
const WINDOW: usize = HOP * 3;
/// Vowel positions in the output vector.
pub const VOWELS: [char; 5] = ['a', 'i', 'u', 'e', 'o'];

#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Mouth {
	/// Sum <= 1. A zero vector releases the speech layer.
	pub vowels: [f32; 5],
	/// Blend weight, not a probability. Full closure requires articulation timing.
	pub closure: f32,
}

/// Live microphone analysis with a per-stream background estimate.
/// Recreate on input discontinuity. The ordinary playback estimator is unchanged.
#[derive(Default)]
pub struct MicrophoneEstimator {
	voice: Estimator,
	floor: NoiseFloor,
}

impl MicrophoneEstimator {
	/// Feed one 10 ms hop. Set background only outside voiced sound and its tail.
	/// Returns neutral until the first full 30 ms analysis window is available.
	pub fn push(&mut self, input: &[f32; HOP], background: bool) -> Mouth {
		self.floor.background = background;
		self.voice.consume(input, Some(&mut self.floor), |_, _| {});
		self.voice.last
	}
}

#[derive(Default)]
struct NoiseFloor {
	background: bool,
	noise: Option<Bands>,
	ambient_ticks: u8,
	ambient_rms: f32,
}
impl NoiseFloor {
	fn filter(&mut self, rms: f32, power: &mut Bands) -> f32 {
		let background = self.background;
		// Require 7 consecutive inactive windows of similar level. Release
		// falling noise faster than rising noise to avoid learning an attack.
		if background && rms > 0.001 {
			if !(0.65 * self.ambient_rms..=1.5 * self.ambient_rms).contains(&rms) {
				self.ambient_ticks = 0;
				self.ambient_rms = rms;
			}
			self.ambient_ticks = self.ambient_ticks.saturating_add(1);
		} else {
			self.ambient_ticks = 0;
		}
		if background && rms < 0.0002 {
			self.noise = None;
		}
		if self.ambient_ticks >= 7 {
			let floor = self.noise.get_or_insert(*power);
			for (f, p) in floor.iter_mut().zip(*power) {
				*f += (p - *f) * if p < *f { 0.3 } else { 0.08 };
			}
		}
		if let Some(floor) = self.noise {
			let total = power.iter().sum::<f32>();
			for (p, n) in power.iter_mut().zip(floor) {
				// Attenuate bands near the floor. Leave power above 4x intact.
				let ratio = *p / n.max(1e-12);
				*p *= ((ratio - 1.) / 3.).clamp(0.001, 1.);
			}
			return rms * (power.iter().sum::<f32>() / total.max(1e-12)).sqrt();
		}

		rms
	}
}

pub struct Estimator {
	fft: Spectrum,
	pcm: [f32; WINDOW],
	filled: usize,
	samples: u64,
	peak: f32,
	last: Mouth,
	nasal_ticks: u8,
	hold: u8,
	mid_history: [f32; 4],
	active_ticks: u8,
}

// Rounded relative band powers (dB), two vocal ranges, ordered as VOWELS.
// Reference units and limitations are documented in README.md.
const REFERENCES: [[i8; 15]; 10] = [
	[0, -3, -1, -6, -13, -15, -18, -34, -36, -29, -34, -39, -45, -46, -50],
	[0, -15, -30, -37, -46, -50, -50, -50, -39, -31, -35, -40, -50, -50, -50],
	[0, -3, -20, -28, -31, -28, -28, -47, -43, -39, -50, -47, -50, -50, -50],
	[-3, 0, -9, -27, -34, -37, -38, -29, -22, -28, -38, -43, -49, -49, -50],
	[-1, 0, -3, -6, -16, -40, -50, -50, -50, -50, -44, -41, -50, -50, -50],
	[-1, -5, -1, -6, -11, -11, -29, -32, -20, -31, -36, -31, -47, -44, -41],
	[0, -9, -32, -42, -47, -47, -42, -24, -32, -25, -30, -38, -48, -43, -49],
	[0, -4, -22, -30, -27, -30, -43, -36, -40, -50, -43, -50, -50, -47, -50],
	[0, -1, -16, -29, -33, -28, -15, -20, -21, -33, -31, -41, -49, -45, -46],
	[-2, 0, -7, -14, -37, -48, -50, -50, -34, -42, -42, -50, -50, -49, -50],
];

fn vowel_mix(db: &Bands) -> [f32; 5] {
	let mut distances = [f32::MAX; 5];
	for (i, reference) in REFERENCES.iter().enumerate() {
		let mse = db.iter().zip(reference).map(|(b, &r)| (b - f32::from(r)).powi(2)).sum::<f32>() / db.len() as f32;
		distances[i % 5] = distances[i % 5].min(mse);
	}
	// Front vowels can shift above the reference bands. Compare the second
	// resonance with the intervening valley rather than absolute brightness.
	let contrast = db[8].max(db[9]).max(db[10]) - db[5].max(db[6]);
	let front = ((contrast - 2.) / 8.).clamp(0., 1.);
	let high = ((-db[2] - 5.) / 12.).clamp(0., 1.);
	distances[1] -= 82. * front * high;
	distances[3] -= 82. * front * (1. - high);
	let best = distances.iter().copied().fold(f32::MAX, f32::min);
	let scores = distances.map(|d| ((best - d) / 13.).exp());
	let total = scores.iter().sum::<f32>();
	scores.map(|s| s / total)
}

impl Default for Estimator {
	fn default() -> Self {
		Self {
			fft: Spectrum::new(),
			pcm: [0.; WINDOW],
			filled: 0,
			samples: 0,
			peak: 0.,
			last: Mouth::default(),
			nasal_ticks: 0,
			hold: 0,
			mid_history: [-50.; 4],
			active_ticks: 0,
		}
	}
}
impl Estimator {
	// A short gap can be /k/ as easily as /p/. Narrow the preceding shape
	// smoothly without asserting lip contact. Do not feed a hard zero into
	// the smoother, even on avatars without a dedicated closure shape.
	fn narrow(&self) -> Mouth {
		let sum = self.last.vowels.iter().sum::<f32>();
		let scale = if sum > 0. { (0.18 / sum).clamp(0.56, 1.) } else { 0. };
		Mouth {
			vowels: self.last.vowels.map(|v| v * scale),
			closure: (self.last.closure + 0.12).min(0.36),
		}
	}
	/// Emit every 10 ms after the first 30 ms. Timestamp is the window centre
	/// in input samples, available 15 ms later. Chunk size does not affect output.
	pub fn push(&mut self, input: &[f32], emit: impl FnMut(u64, Mouth)) {
		self.consume(input, None, emit)
	}
	fn consume(&mut self, mut input: &[f32], mut mic: Option<&mut NoiseFloor>, mut emit: impl FnMut(u64, Mouth)) {
		while !input.is_empty() {
			let n = input.len().min(WINDOW - self.filled);
			for (dest, &v) in self.pcm[self.filled..].iter_mut().zip(&input[..n]) {
				*dest = if v.is_finite() { v.clamp(-1., 1.) } else { 0. };
			}
			self.filled += n;
			self.samples += n as u64;
			input = &input[n..];
			if self.filled == WINDOW {
				self.last = self.estimate(mic.as_deref_mut());
				emit(self.samples - (WINDOW / 2) as u64, self.last);
				self.pcm.copy_within(HOP.., 0);
				self.filled -= HOP;
			}
		}
	}
	/// Discard any tail and release speech at EOF, on cancellation or on a seek.
	pub fn reset(&mut self) -> Mouth {
		self.filled = 0;
		self.samples = 0;
		self.peak = 0.;
		self.active_ticks = 0;
		self.nasal_ticks = 0;
		self.hold = 0;

		self.mid_history.fill(-50.);
		self.last = Mouth::default();
		self.last
	}
	fn estimate(&mut self, background: Option<&mut NoiseFloor>) -> Mouth {
		let rms = (self.pcm.iter().map(|x| x * x).sum::<f32>() / WINDOW as f32).sqrt();
		let mic = background.is_some();
		let (rms, filtered) = if let Some(floor) = background {
			let mut power = self.fft.power(&self.pcm);
			let level = floor.filter(rms, &mut power);
			(level, Some(power))
		} else {
			(rms, None)
		};
		self.peak = rms.max(self.peak * 0.987);
		let relative = rms / self.peak.max(0.025);
		self.active_ticks = self.active_ticks.saturating_sub(1);
		self.hold = self.hold.saturating_sub(1);
		if rms < 0.002 || relative < 0.09 {
			self.nasal_ticks = 0;
			self.mid_history.fill(-50.);
			self.hold = 0;
			return if self.active_ticks > 0 { self.narrow() } else { Mouth::default() };
		}
		let db = Spectrum::relative(filtered.unwrap_or_else(|| self.fft.power(&self.pcm)));
		let mid = db[2..7].iter().sum::<f32>() / 5.;
		let fall = self.mid_history[0] - mid;
		self.mid_history.rotate_left(1);
		self.mid_history[3] = mid;
		// A low nasal murmur can still have high RMS. Require simultaneous
		// suppression of the lower mids and upper harmonics for two hops.
		let low_murmur = db[0] > -2.
			&& db[1] < -5.
			&& db[6] < -25.
			&& ((db[2] < -17. && db[3] < -23.) || (db[1] < -14. && db[3] < -18.))
			&& db[10..13].iter().all(|&v| v < -38.)
			&& db[9] < -29.;
		// Higher-pitched nasal resonances may peak in the second band.
		// Still require both high-band attenuation and the temporal fall below.
		let nasal_transition =
			mic && db[0].max(db[1]) > -2. && db[2] < -12. && db[3] < -18. && db[6] < -30. && db[7..].iter().all(|v| *v < -38.);
		self.nasal_ticks = if low_murmur || nasal_transition {
			self.nasal_ticks.saturating_add(1)
		} else {
			0
		};
		// A sustained /i/ or /u/ can have the same spectrum. Only trigger a
		// short closure on a transition, never suppress a sustained vowel.
		if self.active_ticks > 0 && self.nasal_ticks == 2 && fall > 7. {
			self.hold = 4;
		}

		if self.hold > 0 {
			return self.narrow();
		}
		let mix = vowel_mix(&db);
		let voiced = db[..6].iter().any(|&v| v > -12.);
		if voiced && relative > 0.22 {
			self.active_ticks = 6;
		}
		let level = if voiced { relative.sqrt() * 0.75 } else { 0.04 };
		let vowels = std::array::from_fn(|i| self.last.vowels[i] * 0.57 + mix[i] * level * 0.43);
		Mouth { vowels, closure: 0. }
	}
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn microphone_learns_only_stable_background_and_preserves_strong_bands() {
		let mut floor = NoiseFloor {
			background: true,
			..Default::default()
		};
		for _ in 0..6 {
			assert_eq!(floor.filter(0.01, &mut [1.; 15]), 0.01);
		}
		assert!(floor.noise.is_none());
		assert!(floor.filter(0.01, &mut [1.; 15]) < 0.001);
		floor.background = false;
		let mut speech = [1.; 15];
		speech[3] = 5.;
		floor.filter(0.05, &mut speech);
		assert_eq!(speech[3], 5.);
		assert!(speech[4] < 0.01);
		assert_eq!(floor.noise, Some([1.; 15]));
		floor.background = true;
		floor.filter(0., &mut [0.; 15]);
		assert_eq!(floor.noise, None);
	}

	#[test]
	fn second_band_nasal_transition_is_transient_and_mic_only() {
		let mut mic = MicrophoneEstimator::default();
		let mut original = Estimator::default();
		let mut closed = false;
		for k in 0..30 {
			let hop = std::array::from_fn(|i| {
				let t = std::f32::consts::TAU * (k * HOP + i) as f32 / SAMPLE_RATE as f32;
				0.05 * (450. * t).sin()
					+ if k < 10 {
						0.04 * (950. * t).sin() + 0.03 * (1250. * t).sin()
					} else {
						0.
					}
			});
			original.push(&hop, |_, m| assert_eq!(m.closure, 0.));
			let y = mic.push(&hop, false);
			if k >= 20 {
				assert_eq!(y.closure, 0.);
			}
			closed |= y.closure > 0.2;
		}
		assert!(closed);
	}

	#[test]
	fn reference_order_matches_public_weights() {
		for (index, reference) in REFERENCES.iter().enumerate() {
			let mix = vowel_mix(&reference.map(f32::from));
			assert!((mix.iter().sum::<f32>() - 1.).abs() < 1e-5);
			assert!(mix[index % VOWELS.len()] > 0.5, "{index}: {mix:?}");
		}
	}
}
