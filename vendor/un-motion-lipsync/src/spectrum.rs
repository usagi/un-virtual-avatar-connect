//! Fixed 30 ms Hann window and 512 point FFT. No allocation in the audio loop.
use super::WINDOW;
use std::f32::consts::TAU;
const N: usize = 512;
const EDGES: [usize; 16] = [2, 12, 18, 25, 33, 42, 53, 65, 77, 90, 104, 119, 138, 161, 192, 233];
pub type Bands = [f32; 15];

pub struct Spectrum {
	window: [f32; WINDOW],
	roots: [(f32, f32); N / 2],
}
impl Spectrum {
	pub fn new() -> Self {
		Self {
			window: std::array::from_fn(|i| 0.5 - 0.5 * (TAU * i as f32 / (WINDOW - 1) as f32).cos()),
			roots: std::array::from_fn(|i| (-TAU * i as f32 / N as f32).sin_cos()),
		}
	}

	pub fn power(&self, signal: &[f32; WINDOW]) -> Bands {
		let mut bins = [(0f32, 0f32); N];
		for (i, &sample) in signal.iter().enumerate() {
			bins[i.reverse_bits() >> (usize::BITS - N.ilog2())].0 = sample * self.window[i];
		}
		let mut width = 2;
		while width <= N {
			for block in bins.chunks_exact_mut(width) {
				let (left, right) = block.split_at_mut(width / 2);
				for (i, (a, b)) in left.iter_mut().zip(right).enumerate() {
					let (sin, cos) = self.roots[i * (N / width)];
					let re = cos * b.0 - sin * b.1;
					let im = cos * b.1 + sin * b.0;
					*b = (a.0 - re, a.1 - im);
					*a = (a.0 + re, a.1 + im);
				}
			}
			width *= 2;
		}
		std::array::from_fn(|i| {
			let range = &bins[EDGES[i]..EDGES[i + 1]];
			range.iter().map(|(re, im)| re * re + im * im).sum::<f32>() / range.len() as f32
		})
	}
	pub fn relative(power: Bands) -> Bands {
		let db = power.map(|x| 10. * x.max(1e-12).log10());
		let peak = db.iter().copied().fold(f32::NEG_INFINITY, f32::max);
		db.map(|x| (x - peak).max(-50.))
	}
}

#[test]
fn band_peaks_match_bin_centres() {
	let fft = Spectrum::new();
	for (i, pair) in EDGES.windows(2).enumerate() {
		let bin = (pair[0] + pair[1]) / 2;
		let waveform = std::array::from_fn(|j| (TAU * (bin * j) as f32 / N as f32).sin());
		let db = Spectrum::relative(fft.power(&waveform));
		assert_eq!(db[i], 0.);
		assert!(db.iter().enumerate().all(|(j, &x)| i == j || x < -10.));
	}
}
