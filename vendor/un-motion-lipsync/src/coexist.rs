use super::Mouth;
use std::time::Duration;

const HOLD: Duration = Duration::from_millis(100);
const FADE: Duration = Duration::from_millis(100);

/// Only the tracked articulation channels belong here. Route eyes, brows,
/// smile and other expressions independently, once per avatar.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct MixedMouth<const N: usize> {
	pub tracked: [f32; N],
	pub speech: Mouth,
	pub tracked_weight: f32,
}
impl<const N: usize> MixedMouth<N> {
	/// If JawOpen aliases the A viseme, route both to the same physical
	/// shape once. Do not leave an independent JawOpen contribution active.
	pub fn merged_a(&self, jaw: usize) -> Option<f32> {
		self.tracked.get(jaw).map(|j| (j + self.speech.vowels[0]).min(1.))
	}
}

#[derive(Default)]
struct Gate {
	last: Option<Duration>,
	start: Duration,
	from: f32,
	reversing: bool,
}

// If a new packet reverses a fade, carry the remaining pose as well as
// its gain. Otherwise a new jaw value could jump at nearly full weight.
fn interpolate<const N: usize>(prior: [f32; N], current: [f32; N], gate: &Gate, now: Duration) -> [f32; N] {
	let elapsed = now.saturating_sub(gate.start);
	if !gate.reversing || elapsed >= FADE {
		return current;
	}
	// Normalize by the rising gate. Multiplying two independent ramps
	// would briefly reopen a jaw returning from open to closed.
	let progress = elapsed.as_secs_f32() / FADE.as_secs_f32();
	let t = progress / (gate.from * (1. - progress) + progress);
	std::array::from_fn(|i| prior[i] + (current[i] - prior[i]) * t)
}
impl Gate {
	fn weight(&self, now: Duration, hold: Duration) -> f32 {
		let Some(last) = self.last else { return 0. };
		let age = now.saturating_sub(last);
		let ramp = now.min(last.saturating_add(hold)).saturating_sub(self.start).as_secs_f32() / FADE.as_secs_f32();
		let peak = self.from + (1. - self.from) * ramp.min(1.);
		(peak - age.saturating_sub(hold).as_secs_f32() / FADE.as_secs_f32()).max(0.)
	}
	fn accept(&mut self, now: Duration, stamp: Duration, hold: Duration, immediate: bool) -> bool {
		if stamp > now || now - stamp >= hold || self.last.is_some_and(|t| stamp <= t) {
			return false;
		}
		if self.last.is_none_or(|t| now.saturating_sub(t) > hold) {
			self.from = if self.last.is_none() && immediate {
				1.
			} else {
				self.weight(now, hold)
			};
			self.start = now;
			self.reversing = self.last.is_some() && self.from > 0.;
		}
		self.last = Some(stamp);
		true
	}
}
const AUDIO_HOLD: Duration = Duration::from_millis(60);
/// One mixer per avatar. Zero is a valid tracked pose. Only submit complete
/// articulation observations, never refresh on eye-only packets. Timestamps
/// are capture times in the same monotonic clock as output time.
pub struct MouthMixer<const N: usize> {
	face: [f32; N],
	prior_face: [f32; N],
	speech: Mouth,
	prior_speech: Mouth,
	tracking: Gate,
	audio: Gate,
	stopped_at: Option<Duration>,
}
impl<const N: usize> Default for MouthMixer<N> {
	fn default() -> Self {
		Self {
			face: [0.; N],
			prior_face: [0.; N],
			speech: Mouth::default(),
			prior_speech: Mouth::default(),
			tracking: Gate::default(),
			audio: Gate::default(),
			stopped_at: None,
		}
	}
}
impl<const N: usize> MouthMixer<N> {
	fn current_speech(&self, now: Duration) -> Mouth {
		Mouth {
			vowels: interpolate(self.prior_speech.vowels, self.speech.vowels, &self.audio, now),
			closure: interpolate([self.prior_speech.closure], [self.speech.closure], &self.audio, now)[0],
		}
	}
	/// Old, duplicate, invalid or already stale packets never renew the hold.
	pub fn observe(&mut self, now: Duration, stamp: Duration, pose: [f32; N]) -> bool {
		let prior = self
			.tracking
			.last
			.filter(|&t| now.saturating_sub(t) > HOLD)
			.map(|_| interpolate(self.prior_face, self.face, &self.tracking, now));
		if N == 0
			|| !pose.iter().all(|x| x.is_finite())
			|| !self
				.tracking
				.accept(now, stamp, HOLD, self.audio.last.is_none() || self.audio.start == now)
		{
			return false;
		}
		self.face = pose.map(|v| v.clamp(0., 1.));
		if let Some(old) = prior {
			self.prior_face = old;
		}
		true
	}
	/// Accept a current, locally resampled tracking pose. On a partial
	/// reversal, do not dip below the last displayed gain on the very frame
	/// that has fresh tracking again. Never bridge an entire fade or a long
	/// render stall. Remote observations still use `observe` with capture time.
	pub fn observe_tracking_frame(&mut self, now: Duration, previous: Option<Duration>, pose: [f32; N]) -> bool {
		let displayed = self.tracking.last.and_then(|last| {
			let age = now.saturating_sub(last);
			if age <= HOLD || age >= HOLD + FADE {
				return None;
			}
			previous
				.filter(|&t| last <= t && t < now && now - t < FADE)
				.map(|t| self.tracking.weight(t, HOLD))
		});
		if !self.observe(now, now, pose) {
			return false;
		}
		if let Some(gain) = displayed {
			self.tracking.from = self.tracking.from.max(gain);
		}
		true
	}

	/// Keep consuming live speech even when tracking owns the mouth.
	pub fn observe_audio(&mut self, now: Duration, stamp: Duration, pose: Mouth) -> bool {
		self.accept_audio(now, stamp, pose, AUDIO_HOLD)
	}

	/// Locally resampled, current playback pose. At 10–15 fps successive render
	/// ticks can be further apart than the input timeout. Never widen the
	/// freshness window for remote packets or prolong silence after a loss.
	pub fn observe_playback_frame(&mut self, now: Duration, pose: Mouth) -> bool {
		let hold = self
			.audio
			.last
			.map(|t| now.saturating_sub(t))
			.filter(|&dt| dt <= Duration::from_millis(101))
			.unwrap_or_default()
			.max(AUDIO_HOLD);
		self.accept_audio(now, now, pose, hold)
	}

	fn accept_audio(&mut self, now: Duration, stamp: Duration, pose: Mouth, hold: Duration) -> bool {
		let prior = self
			.audio
			.last
			.filter(|&t| now.saturating_sub(t) > hold)
			.map(|_| self.current_speech(now));
		if self.stopped_at.is_some_and(|end| stamp <= end)
			|| !pose.vowels.iter().chain([&pose.closure]).all(|v| (0.0..=1.).contains(v))
			|| pose.vowels.iter().sum::<f32>() + pose.closure > 1.00001
			|| !self.audio.accept(now, stamp, hold, true)
		{
			return false;
		}
		self.speech = pose;
		if let Some(old) = prior {
			self.prior_speech = old;
		}
		true
	}
	/// Sample at output time, even when neither input delivers a packet.
	pub fn sample(&self, now: Duration) -> MixedMouth<N> {
		let weight = self.tracking.weight(now, HOLD);
		let gain = (1. - weight) * self.audio.weight(now, AUDIO_HOLD);
		let speech = self.current_speech(now);
		MixedMouth {
			tracked: interpolate(self.prior_face, self.face, &self.tracking, now).map(|v| v * weight),
			speech: Mouth {
				vowels: speech.vowels.map(|v| v * gain),
				closure: speech.closure * gain,
			},
			tracked_weight: weight,
		}
	}
	/// Release only speech on explicit playback cancellation or EOF.
	pub fn stop_audio(&mut self, now: Duration) {
		if self.audio.last.max(self.stopped_at).is_some_and(|t| t > now) {
			return;
		}
		self.stopped_at = Some(now);
		self.speech = Mouth::default();
		self.audio = Gate::default();
	}
	pub fn reset(&mut self) {
		*self = Self::default();
	}
}
