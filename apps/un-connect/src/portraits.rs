//! UNA stage/v1, same user only. Cache two stills, never save pixels to settings.
use std::{
	sync::{Arc, mpsc},
	time::{Duration, Instant},
};
use un_link_session::{
	Wait as _,
	local::{Place, Role, open_in},
};

#[derive(Clone, Debug)]
pub struct Actor {
	id: u64,
	version: u64,
	seen: Instant,
	pub name: String,
	pub image: Option<Arc<Picture>>,
	current: bool,
}
#[derive(Default)]
struct Cast(Vec<Actor>);
impl Cast {
	fn known(&self) -> Vec<u8> {
		self.0
			.iter()
			.flat_map(|a| {
				a.id.to_le_bytes()
					.into_iter()
					.chain((if a.current { a.version } else { 0 }).to_le_bytes())
			})
			.collect()
	}
	fn receive(&mut self, b: &[u8], now: Instant) -> Option<bool> {
		let id = u64::from_le_bytes(b.get(..8)?.try_into().ok()?);
		let version = u64::from_le_bytes(b.get(8..16)?.try_into().ok()?);
		let end = 17 + usize::from(*b.get(16)?);
		let name = std::str::from_utf8(b.get(17..end)?).ok()?;
		if name.chars().any(char::is_control) {
			return None;
		}
		let image = if b.len() == end {
			None
		} else {
			Some(Arc::new(Picture::decode(&b[end..])?))
		};
		if let Some(a) = self.0.iter_mut().find(|a| a.id == id) {
			if version < a.version {
				return None;
			}
			a.seen = now;
			let renamed = a.name != name;
			if renamed {
				name.clone_into(&mut a.name);
				a.image = None;
				a.current = false;
			}
			if version > a.version {
				a.version = version;
				a.current = image.is_some();
				if a.current {
					a.image = image;
				}
				return Some(renamed || a.current);
			}
			if a.current || image.is_none() {
				return Some(renamed);
			}
			a.image = image;
			a.current = true;
		} else {
			if self.0.len() >= 2 {
				return None;
			}
			self.0.push(Actor {
				id,
				version,
				seen: now,
				name: name.into(),
				current: image.is_some(),
				image,
			});
		}
		self.0.sort_by_key(|a| a.id);
		Some(true)
	}
}
pub fn listen(active: mpsc::Receiver<bool>, mut notify: impl FnMut(Vec<Actor>) -> bool) -> std::io::Result<()> {
	let place = Place::new(std::env::var("UN_STAGE_PLACE").unwrap_or_else(|_| "UN.stage.v1".into()), 4)?;
	let bus = open_in(&place, &[], Role::Sender, None)?.session;
	let input = bus.declare_subscriber("stage/v1/still").wait()?;
	let mut cast = Cast::default();
	let mut next = Instant::now();
	let mut enabled = false;
	loop {
		match if enabled {
			active.try_recv()
		} else {
			active.recv().map_err(|_| mpsc::TryRecvError::Disconnected)
		} {
			Ok(on) => {
				enabled = on;
				if !on {
					cast.0.clear();
					continue;
				}
				next = Instant::now();
			}
			Err(mpsc::TryRecvError::Disconnected) => return Ok(()),
			Err(mpsc::TryRecvError::Empty) => {}
		}
		let now = Instant::now();
		let mut changed = false;
		if now >= next {
			let count = cast.0.len();
			cast.0.retain(|a| now.duration_since(a.seen) < Duration::from_secs(4));
			changed = cast.0.len() != count;
			bus.put("stage/v1/request", cast.known()).wait()?;
			next = now + Duration::from_millis(850);
		}
		if let Some(s) = input.recv_timeout(Duration::from_millis(120))? {
			changed |= cast.receive(&s.payload().to_bytes(), Instant::now()).unwrap_or(false);
		}
		if changed && !notify(cast.0.clone()) {
			return Ok(());
		}
	}
}

/// 舞台に立つ1人の絵。周りの何もない所は切り落としてある。
#[derive(Clone, Debug, PartialEq)]
pub struct Picture {
	pub canvas: (u32, u32),
	pub origin: (u32, u32),
	pub size: (u32, u32),
	/// 透過と色を分けた RGBA。
	pub rgba: Vec<u8>,
}

const MAGIC: &[u8; 4] = b"UNP1";
const HEAD: usize = 28;

impl Picture {
	/// `un-avatar-renderer` の `preview` を読む。長さや大きさが合わなければ使わない。
	pub fn decode(bytes: &[u8]) -> Option<Self> {
		if bytes.len() < HEAD || &bytes[..4] != MAGIC {
			return None;
		}
		let value = |i: usize| u32::from_le_bytes(bytes[4 + i * 4..8 + i * 4].try_into().expect("four bytes"));
		let (canvas, origin, size) = ((value(0), value(1)), (value(2), value(3)), (value(4), value(5)));
		let inside = |at: u32, len: u32, all: u32| at.checked_add(len).is_some_and(|end| end <= all);
		if canvas.0 > 160 || canvas.1 > 160 || size.0 == 0 || size.1 == 0 {
			return None;
		}
		if !inside(origin.0, size.0, canvas.0) || !inside(origin.1, size.1, canvas.1) {
			return None;
		}
		if bytes.len() != HEAD + size.0 as usize * size.1 as usize * 4 {
			return None;
		}
		let mut picture = Self {
			canvas,
			origin,
			size,
			rgba: bytes[HEAD..].to_vec(),
		};
		picture.separate_alpha();
		picture.soften_cut();
		Some(picture)
	}

	/// 輪郭の画素は、黒い背景と混ざった色で届く。混ざる前の色へ戻す。
	fn separate_alpha(&mut self) {
		for px in self.rgba.chunks_exact_mut(4) {
			let alpha = px[3];
			if alpha == 0 || alpha == 255 {
				continue;
			}
			// 混ざるのは光の量なので、明るさの曲線を外してから割る。
			let gain = (255.0 / f32::from(alpha)).powf(1.0 / 2.2);
			for c in &mut px[..3] {
				*c = (f32::from(*c) * gain).min(255.0) as u8;
			}
		}
	}

	/// 映す範囲の下で体が切れている時は、切り口をぼかして床になじませる。
	fn soften_cut(&mut self) {
		if self.origin.1 + self.size.1 < self.canvas.1 {
			return;
		}
		let (w, h) = (self.size.0 as usize, self.size.1 as usize);
		let fade = (h / 6).max(1);
		for y in h - fade..h {
			let keep = (h - y) as f32 / fade as f32;
			for px in self.rgba[y * w * 4..(y + 1) * w * 4].chunks_exact_mut(4) {
				px[3] = (f32::from(px[3]) * keep) as u8;
			}
		}
	}
}
#[cfg(test)]
pub fn waiting_actor(name: &str) -> Actor {
	Actor {
		id: 1,
		version: 1,
		seen: Instant::now(),
		name: name.into(),
		image: None,
		current: false,
	}
}

#[cfg(test)]
mod tests {
	use super::*;
	#[test]
	fn same_id_rename_drops_the_previous_portrait_until_refresh() {
		let mut cast = Cast::default();
		let t = Instant::now();
		let mut frame = vec![0; 17];
		frame[8] = 1;
		frame[16] = 3;
		frame.extend(b"one");
		assert_eq!(cast.receive(&frame, t), Some(true));
		cast.0[0].current = true;
		cast.0[0].image = Some(Arc::new(Picture {
			canvas: (1, 1),
			origin: (0, 0),
			size: (1, 1),
			rgba: vec![255; 4],
		}));
		frame[17..].copy_from_slice(b"two");
		assert_eq!(cast.receive(&frame, t), Some(true));
		assert_eq!(cast.0[0].name, "two");
		assert!(cast.0[0].image.is_none());
		assert_eq!(cast.known(), [0; 16]);
		assert_eq!(cast.receive(&frame, t), Some(false));
	}
	#[test]
	fn invalid_frames_and_late_outfits_are_rejected() {
		let mut cast = Cast::default();
		let t = Instant::now();
		let mut b = vec![0; 17];
		b[8] = 2;
		assert_eq!(cast.receive(&b, t), Some(true));
		b[8] = 1;
		assert_eq!(cast.receive(&b, t), None);
		b[8] = 3;
		b.extend(b"UNP1");
		assert_eq!(cast.receive(&b, t), None);
		assert_eq!(cast.0[0].version, 2);
		assert_eq!(cast.known(), [0; 16]);
	}
	#[test]
	#[ignore = "Requires two isolated UNA renderers and UN_STAGE_TEST"]
	fn wardrobe() {
		use crate::{Action, AppState, Tab, ThemePreference, prep::Home, ui};
		let root = std::path::PathBuf::from(std::env::var("UN_STAGE_TEST").unwrap());
		assert_eq!(std::env::var("APPDATA").unwrap(), root.to_str().unwrap());
		assert!(std::env::var("UN_STAGE_PLACE").unwrap().starts_with("test-"));
		let mut state = AppState::preview_sample(Tab::Control, ThemePreference::LunarEclipse, "ja-JP");
		let mut fonts = crate::load_font_set().unwrap();
		let (tx, rx) = mpsc::channel();
		let (send, events) = mpsc::channel();
		std::thread::spawn(move || listen(rx, |v| send.send(v).is_ok()).unwrap());
		let mut buf = vec![0; 1360 * 820];
		let mut draw = |state: &AppState, name: &str| {
			let start = Instant::now();
			let f = ui::render(&mut buf, 1360, 820, 1., &mut fonts, state);
			println!(
				"{name} {:?} {:?}",
				start.elapsed(),
				state
					.cast
					.iter()
					.map(|a| (&a.name, a.version, a.image.is_some()))
					.collect::<Vec<_>>()
			);
			let (_, rect) = f.hits.iter().find(|h| h.0 == Action::ToggleStage).unwrap();
			assert!(!f.hits.iter().any(|(action, b)| *action != Action::ToggleStage
				&& b.x < rect.right()
				&& b.right() > rect.x
				&& b.y < rect.bottom()
				&& b.bottom() > rect.y));
			crate::save_rgb_png(&root.join(format!("{name}.png")), &buf, 1360, 820).unwrap();
		};
		let receive = |state: &mut AppState| {
			let until = Instant::now() + Duration::from_secs(24);
			loop {
				state.handle_backend_event(crate::AppEvent::Cast(
					events.recv_timeout(until.saturating_duration_since(Instant::now())).unwrap(),
				));
				println!(
					"update {:?}",
					state
						.cast
						.iter()
						.map(|a| (&a.name, a.version, a.image.is_some()))
						.collect::<Vec<_>>()
				);
				if state.cast.len() == 2 && state.cast.iter().all(|a| a.image.is_some()) {
					break;
				}
			}
		};
		state.prep.home = Some(Home::Plan);
		tx.send(true).unwrap();
		receive(&mut state);
		draw(&state, "welcome");
		state.api.live = true;
		state.prep.home = Some(Home::Line);
		draw(&state, "live");
		let old = state.cast.clone();
		for (w, h, locale, theme) in [
			(980, 640, "en-US", ThemePreference::MidnightSun),
			(1120, 720, "ja-JP", ThemePreference::AnnularEclipse),
		] {
			let mut small = AppState::preview_sample(Tab::Control, theme, locale);
			small.cast = old.clone();
			small.api.live = true;
			small.prep.home = Some(Home::Line);
			small.configured_lanes.push(crate::score::Lane::Voice);
			let mut pixels = vec![0; w * h];
			let mut fonts = crate::load_font_set().unwrap();
			let result = ui::render(&mut pixels, w, h, 1., &mut fonts, &small);
			let (_, b) = result.hits.iter().find(|h| h.0 == Action::ToggleStage).unwrap();
			assert!(result.stops.iter().any(|h| h.0 == Action::ToggleStage));
			assert!(!result.hits.iter().any(|(k, a)| *k != Action::ToggleStage
				&& a.x < b.right()
				&& a.right() > b.x
				&& a.y < b.bottom()
				&& a.bottom() > b.y));
			crate::save_rgb_png(&root.join(format!("live-{w}.png")), &pixels, w, h).unwrap();
		}
		std::fs::write(root.join("change"), "").unwrap();
		receive(&mut state);
		assert!(old.iter().any(|a| {
			state
				.cast
				.iter()
				.any(|b| b.id == a.id && b.version > a.version && b.image != a.image)
		}));
		let changed = state.cast.clone();
		draw(&state, "changed");
		state.apply(Action::ToggleStage);
		tx.send(false).unwrap();
		state.cast.clear();
		draw(&state, "symbols");
		std::thread::sleep(Duration::from_secs(2));
		state.apply(Action::ToggleStage);
		tx.send(true).unwrap();
		receive(&mut state);
		draw(&state, "back");
		state.api.live = false;
		state.prep.home = Some(Home::After);
		draw(&state, "after");
		if let Ok(bin) = std::env::var("MOVIE_BIN") {
			use std::{
				io::Write,
				process::{Command, Stdio},
			};
			let mut encoder = Command::new(bin)
				.args([
					"-loglevel",
					"error",
					"-y",
					"-f",
					"rawvideo",
					"-pixel_format",
					"bgr0",
					"-video_size",
					"1360x820",
					"-framerate",
					"12",
					"-i",
					"-",
					"-c:v",
					"libx264",
					"-threads",
					"2",
					"-preset",
					"veryfast",
					"-crf",
					"15",
					"-pix_fmt",
					"yuv420p",
					"-movflags",
					"+faststart",
				])
				.arg(root.join("native.mp4"))
				.stdin(Stdio::piped())
				.spawn()
				.unwrap();
			let mut pipe = encoder.stdin.take().unwrap();
			let back = state.cast.clone();
			let mut samples = [Vec::new(), Vec::new()];
			state.prep.home = Some(Home::Line);
			state.api.live = true;
			for index in (0..64).map(|i| (i / 2 + i) % 2) {
				state.settings.stage_symbols = index == 1;
				let start = Instant::now();
				ui::render(&mut buf, 1360, 820, 1., &mut fonts, &state);
				samples[index].push(start.elapsed());
			}
			let mut raw = Vec::with_capacity(buf.len() * 4);
			for frame in 0..168 {
				state.api.live = (24..144).contains(&frame);
				state.prep.home = Some(if frame < 24 {
					Home::Plan
				} else if frame < 144 {
					Home::Line
				} else {
					Home::After
				});
				state.settings.stage_symbols = (84..114).contains(&frame);
				state.cast = if frame < 54 {
					old.clone()
				} else if frame < 114 {
					changed.clone()
				} else {
					back.clone()
				};
				state.hovered = if (78..84).contains(&frame) || (108..114).contains(&frame) {
					Some(Action::ToggleStage)
				} else {
					None
				};
				if state.api.live {
					for chain in &mut state.score.chains {
						chain.at -= 1. / 12.;
						for step in &mut chain.steps {
							step.start -= 1. / 12.;
							step.end -= 1. / 12.;
						}
					}
				}
				ui::render(&mut buf, 1360, 820, 1., &mut fonts, &state);
				raw.clear();
				for px in &buf {
					raw.extend_from_slice(&px.to_le_bytes());
				}
				pipe.write_all(&raw).unwrap();
			}
			for (i, mut group) in samples.into_iter().enumerate() {
				group.sort();
				println!(
					"mode={i} n={} median={:?} p95={:?}",
					group.len(),
					group[group.len() / 2],
					group[group.len() * 95 / 100]
				);
			}
			drop(pipe);
			assert!(encoder.wait().unwrap().success());
		}
	}
}
