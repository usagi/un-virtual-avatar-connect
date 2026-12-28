//! Polished UNArtDesign 1.2 native UI for U.N. Connect with embedded `unuit-flow` Studio.

use crate::i18n::Msg;
use crate::icons::{Icon, draw_brand_tile, draw_icon};
use crate::prep::{Home, PrepAct};
use crate::state::{Action, Ask, AppState, FieldId, Tab};
use crate::theme::{ResolvedPalette, Richness};
use unuit::{Bounds, area};
use unuit_ui::{Field, Mode};
use unuit_ui::software::{Canvas, Fonts, mix_rgb};
use unuit_ui::standard::{Prepared, Surface};
use unuit_flow::HudTool;

mod live;
mod pages;
mod wiring;
pub use live::{PX_PER_SEC, lane_name};

pub const HEADER_H: f32 = 64.0;

pub struct FontSet {
	pub regular: Fonts,
	pub bold: Fonts,
	/// 見出しの明朝。
	pub display: Fonts,
	pub backdrop: Backdrop,
	pub has_japanese: bool,
}

/// 光のにじむ背景。大きさか配色が変わった時だけ描き直し、ふだんは写すだけにする。
#[derive(Default)]
pub struct Backdrop {
	key: Option<(usize, usize, u32, ResolvedPalette, bool)>,
	pixels: Vec<u32>,
}

pub struct FrameOutput {
	pub hits: Vec<(Action, Bounds)>,
	pub stops: Vec<(Action, Bounds)>,
	pub list_rect: Option<Bounds>,
	pub detail_rect: Option<Bounds>,
	pub list_max: f32,
	pub max_scroll: f32,
	pub canvas_rect: Option<Bounds>,
	/// 文字を入れている所。変換の候補を、この近くに出してもらう。
	pub caret: Option<Bounds>,
}

struct Painter<'a> {
	pixels: &'a mut [u32],
	stride: usize,
	scale: f32,
	fonts: &'a mut FontSet,
	p: ResolvedPalette,
	state: &'a AppState,
	hits: Vec<(Action, Bounds)>,
	/// キーボードで止まる場所。画面の外へ送られた項目も、本来の位置で持つ。
	stops: Vec<(Action, Bounds)>,
	clip: Option<Bounds>,
	list_rect: Option<Bounds>,
	detail_rect: Option<Bounds>,
	list_max: f32,
	caret: Option<Bounds>,
}

impl<'a> Painter<'a> {
	/// 編集中の文字。入力位置が欄の外へ出る長さなら、見えるところまで送る。
	fn edit_text(&mut self, inner: Bounds, size: f32, field: &Field) {
		let shown = field.display();
		let caret = shown.selection.map(|s| s.caret).or_else(|| shown.composing.as_ref().map(|r| r.end)).unwrap_or(shown.text.len());
		let width = |pt: &mut Self, end: usize| pt.text_w(shown.text.get(..end).unwrap_or(&shown.text), size, false);
		let at = width(self, caret);
		let shift = (at - inner.w + 4.0).max(0.0);
		let x = inner.x - shift;
		let marked = shown.selection.filter(|s| s.anchor != s.caret).map(|s| s.range());
		let marked = marked.map(|r| (width(self, r.start), width(self, r.end)));
		let composing = shown.composing.as_ref().map(|r| (width(self, r.start), width(self, r.end)));
		let mid = inner.center().1;
		// 変換中は、読みの先頭に候補を合わせる。
		self.caret = Some(area(x + composing.map_or(at, |(from, _)| from), mid - 10.0, 1.5, 20.0));
		let clip = area(inner.x - 2.0, inner.y, inner.w + 4.0, inner.h);
		let clip = self.clip.map_or(clip, |outer| intersect(outer, clip));
		let p = self.p;
		self.with_clip(clip, |pt| {
			if let Some((from, to)) = marked {
				pt.rect(area(x + from, mid - 11.0, to - from, 22.0), 3.0, p.key_primary, 0.35, 0.0);
			}
			pt.text(x, inner.y, inner.w + shift + 8.0, inner.h, size, false, p.text, &shown.text);
			if let Some((from, to)) = composing {
				pt.rect(area(x + from, mid + 10.0, to - from, 1.5), 0.0, p.key_primary, 1.0, 0.0);
			}
			pt.rect(area(x + at, mid - 10.0, 1.5, 20.0), 0.0, p.text, 1.0, 0.0);
		});
	}

	/// 検索欄の中身。何も書いていない間は、書ける事の案内。
	fn search_text(&mut self, inner: Bounds, size: f32, field: Option<&Field>, hint: &str) {
		if field.is_none_or(|f| f.display().text.is_empty()) {
			self.text(inner.x, inner.y, inner.w, inner.h, size, false, self.p.text_muted, hint);
		}
		if let Some(field) = field {
			self.edit_text(inner, size, field);
		}
	}

	fn canvas(&mut self, bold: bool) -> Canvas<'_> {
		let f = if bold { &mut self.fonts.bold } else { &mut self.fonts.regular };
		Canvas::new(self.pixels, self.stride, self.scale, f).expect("valid frame buffer")
	}

	fn with_clip<R>(&mut self, b: Bounds, draw: impl FnOnce(&mut Self) -> R) -> R {
		let prev = self.clip;
		self.clip = Some(b);
		let out = draw(self);
		self.clip = prev;
		out
	}

	fn run_clipped<R>(&mut self, bold: bool, f: impl FnOnce(&mut Canvas<'_>) -> R) -> R {
		let clip = self.clip;
		let mut c = self.canvas(bold);
		if let Some(cb) = clip {
			c.clipped(cb, f).expect("valid clip")
		} else {
			f(&mut c)
		}
	}

	fn fill_bg(&mut self, color: u32) {
		self.run_clipped(false, |c| c.fill_bg(color));
	}

	fn rect(&mut self, b: Bounds, r: f32, color: u32, alpha: f32, stroke: f32) {
		self.run_clipped(false, |c| c.rect_alpha(b, r, color, alpha, stroke));
	}

	fn grad(&mut self, b: Bounds, r: f32, start: u32, end: u32, angle: f32, alpha: f32) {
		self.run_clipped(false, |c| c.rect_gradient(b, r, start, end, angle, alpha));
	}

	fn glow(&mut self, b: Bounds, r: f32, spread: f32, color: u32, alpha: f32) {
		self.run_clipped(false, |c| c.glow(b, r, spread, color, alpha));
	}

	fn circle(&mut self, cx: f32, cy: f32, r: f32, color: u32, alpha: f32, stroke: f32) {
		self.run_clipped(false, |c| c.circle(cx, cy, r, color, alpha, stroke));
	}

	fn icon(&mut self, icon: Icon, b: Bounds, color: u32, alpha: f32) {
		self.run_clipped(false, |c| draw_icon(c, icon, b, color, alpha));
	}

	fn text_w(&mut self, text: &str, size: f32, bold: bool) -> f32 {
		let mut c = self.canvas(bold);
		c.text_size(text, size, 0.0).map(|(w, _)| w).unwrap_or(0.0)
	}

	fn text(&mut self, x: f32, y: f32, w: f32, h: f32, size: f32, bold: bool, color: u32, label: &str) {
		if w <= 1.0 || h <= 1.0 || label.is_empty() {
			return;
		}
		let b = area(x, y, w, h);
		self.run_clipped(bold, |c| {
			if let Ok(run) = c.prepare(label, size, h, Mode::End(w)) {
				c.text(b, &run, color, 0.0);
			}
		});
	}

	fn text_center(&mut self, b: Bounds, size: f32, bold: bool, color: u32, label: &str) {
		if b.w <= 1.0 || label.is_empty() {
			return;
		}
		self.run_clipped(bold, |c| {
			if let Ok(run) = c.prepare(label, size, b.h, Mode::End(b.w)) {
				let tw = run.plan().lines().next().map_or(0.0, |l| l.width());
				let aligned = area(b.x + (b.w - tw) * 0.5, b.y, b.w, b.h);
				c.text(aligned, &run, color, 0.0);
			}
		});
	}

	/// 押せる場所。見えている部分だけがマウスに応える。
	fn hit(&mut self, action: Action, b: Bounds) {
		self.stops.push((action, b));
		let seen = match self.clip {
			Some(clip) => {
				let (x, y) = (b.x.max(clip.x), b.y.max(clip.y));
				area(x, y, b.right().min(clip.right()) - x, b.bottom().min(clip.bottom()) - y)
			}
			None => b,
		};
		if seen.w > 0.0 && seen.h > 0.0 {
			self.hits.push((action, seen));
		}
	}

	fn heading(&mut self, b: Bounds, size: f32, color: u32, label: &str) {
		let clip = self.clip.unwrap_or(b);
		let mut c = Canvas::new(self.pixels, self.stride, self.scale, &mut self.fonts.display).expect("valid frame buffer");
		c.clipped(clip, |c| {
			if let Ok(run) = c.prepare(label, size, b.h, Mode::End(b.w)) {
				c.text(b, &run, color, 0.0);
			}
		})
		.expect("valid clip");
	}

	/// 幅で折り返す。入り切らない最後の行は、描く側が末尾を省く。
	fn wrap(&mut self, text: &str, size: f32, bold: bool, width: f32, max_lines: usize) -> Vec<String> {
		let mut lines = vec![String::new()];
		// 欧文は語で、和文は字で切る。
		let mut units: Vec<String> = Vec::new();
		for ch in text.chars().map(|c| if c == '\n' { ' ' } else { c }) {
			match units.last_mut() {
				Some(last) if ch.is_ascii() && ch != ' ' && last.ends_with(|c: char| c.is_ascii() && c != ' ') => last.push(ch),
				Some(last) if "、。」』）！？ー…".contains(ch) => last.push(ch),
				_ => units.push(ch.to_string()),
			}
		}
		for unit in units {
			let line = lines.last().expect("one line exists");
			let next = format!("{line}{unit}");
			if !line.is_empty() && lines.len() < max_lines && self.text_w(&next, size, bold) > width {
				lines.push(unit.trim_start().to_string());
			} else {
				*lines.last_mut().expect("one line exists") = next;
			}
		}
		lines
	}

	/// 静かな板。配信画面の操作の土台。
	fn plate(&mut self, b: Bounds, action: Action, solid: bool) {
		let hot = self.state.hovered == Some(action);
		let fill = if self.state.pressed == Some(action) {
			self.p.card_selected
		} else if hot {
			self.p.card_hover
		} else {
			self.p.card_elevated
		};
		self.rect(b, 12.0, fill, if solid || hot { 0.86 } else { 0.30 }, 0.0);
		self.rect(b, 12.0, if hot { self.p.text_secondary } else { self.p.border }, 0.9, 1.0);
	}

	fn key_button(&mut self, b: Bounds, label: &str, action: Action, gold: bool) {
		if gold {
			let gk = self.p.gold_key;
			let hot = self.state.hovered == Some(action);
			let down = if self.state.pressed == Some(action) { 1.0 } else { 0.0 };
			let face = area(b.x, b.y + down, b.w, b.h - 1.0);
			if self.p.is_dark {
				self.glow(b, 13.0, 12.0, gk.face_bottom, 0.20);
			}
			self.grad(face, 13.0, if hot { mix_rgb(gk.face_top, 0xffffff, 0.2) } else { gk.face_top }, gk.face_bottom, 90.0, 1.0);
			self.text_center(face, 14.0, true, gk.ink, label);
		} else {
			self.plate(b, action, true);
			self.text_center(b, 13.0, true, self.p.text, label);
		}
		self.hit(action, b);
	}

	fn line(&mut self, x0: f32, y0: f32, x1: f32, y1: f32, thickness: f32, color: u32, alpha: f32) {
		self.run_clipped(false, |c| c.line(x0, y0, x1, y1, thickness, color, alpha));
	}

	fn draw_star4(&mut self, cx: f32, cy: f32, radius: f32, color: u32, alpha: f32) {
		let inner = (radius * 0.24).max(0.6);
		let pts = [
			[cx, cy - radius],
			[cx + inner, cy - inner],
			[cx + radius, cy],
			[cx + inner, cy + inner],
			[cx, cy + radius],
			[cx - inner, cy + inner],
			[cx - radius, cy],
			[cx - inner, cy - inner],
		];
		self.run_clipped(false, |c| {
			c.polygon_alpha(&pts, color, alpha);
			c.circle(cx, cy, (radius * 0.20).max(0.8), color, (alpha * 1.1).min(1.0), 0.0);
		});
	}

	fn radial_scatter(&mut self, cx: f32, cy: f32, radius: f32, color: u32, peak_alpha: f32) {
		if radius <= 1.0 || peak_alpha <= 0.001 {
			return;
		}
		// True 1-call elliptical radial gradient via UNUIT 2.0 `expressive`.
		let a = peak_alpha.clamp(0.0, 0.45);
		self.run_clipped(false, |c| {
			c.radial_gradient(cx, cy, radius, (radius * 0.92).max(1.0), color, a, color, 0.0);
		});
	}

	fn draw_atmosphere(&mut self, body: Bounds) {
		match self.p.richness {
			Richness::UnuitDefault | Richness::UnSimple => {}
			Richness::UnMiddle => {
				let is_dark = self.p.is_dark;
				let ga = self.p.atmo.glow_a;
				let gb = self.p.atmo.glow_b;
				self.with_clip(body, |pt| {
					pt.radial_scatter(
						body.x + body.w * 0.22,
						body.y + 18.0,
						body.w * 0.42,
						ga,
						if is_dark { 0.28 } else { 0.26 },
					);
					pt.radial_scatter(
						body.right() - body.w * 0.14,
						body.y + 56.0,
						body.w * 0.36,
						gb,
						if is_dark { 0.20 } else { 0.22 },
					);
				});
			}
			Richness::UnRich => {
				let s = (self.p.atmo.glow_strength as f32 / 100.0).clamp(0.25, 0.95);
				let is_dark = self.p.is_dark;
				let ga = self.p.atmo.glow_a;
				let gb = self.p.atmo.glow_b;
				let gc = self.p.atmo.glow_c;
				self.with_clip(body, |pt| {
					// Top-left primary scatter (Observatory blue / Sapporo cyan / Sunlight apricot)
					pt.radial_scatter(
						body.x + body.w * 0.12,
						body.y + 24.0,
						body.w * 0.44,
						ga,
						if is_dark { s * 0.46 } else { s * 0.42 },
					);
					// Upper-right secondary scatter (Deep cobalt / Sapporo rose / Morning sky blue)
					pt.radial_scatter(
						body.right() - body.w * 0.10,
						body.y + 68.0,
						body.w * 0.42,
						gb,
						if is_dark { s * 0.42 } else { s * 0.44 },
					);
					// Lower-center ambient pool (Solar amber / Moonlight warmth / Champagne light)
					pt.radial_scatter(
						body.x + body.w * 0.48,
						body.bottom() - 36.0,
						body.w * 0.46,
						gc,
						if is_dark { s * 0.28 } else { s * 0.36 },
					);
				});
			}
		}
	}

	fn button(&mut self, b: Bounds, label: &str, action: Action, primary: bool, icon: Option<Icon>) {
		let hovered = self.state.hovered == Some(action);
		let pressed = self.state.pressed == Some(action);
		let fg = if primary {
			if matches!(self.p.richness, Richness::UnMiddle | Richness::UnRich) {
				self.p.gold_key.ink
			} else {
				self.p.on_key
			}
		} else {
			self.p.text
		};
		let pill_r = match self.p.richness {
			Richness::UnRich => b.h * 0.5,
			Richness::UnMiddle => (b.h * 0.42).min(12.0),
			_ => 9.0,
		};
		if primary {
			let gk = self.p.gold_key;
			match self.p.richness {
				Richness::UnuitDefault | Richness::UnSimple => {
					let bg = if pressed {
						mix_rgb(self.p.key_bright, 0x000000, 0.14)
					} else if hovered {
						mix_rgb(self.p.key_primary, self.p.key_bright, 0.45)
					} else {
						self.p.key_primary
					};
					self.rect(b, pill_r, bg, 1.0, 0.0);
				}
				Richness::UnMiddle => {
					let socket = area(b.x, b.y + 1.5, b.w, (b.h - 1.0).max(4.0));
					self.rect(socket, pill_r, gk.socket, 0.78, 0.0);
					let cap_y = if pressed { b.y + 1.0 } else { b.y };
					let cap = area(b.x, cap_y, b.w, (b.h - 1.5).max(4.0));
					let top = if hovered { mix_rgb(gk.face_top, 0xffffff, 0.14) } else { gk.face_top };
					let bot = if pressed { mix_rgb(gk.face_bottom, gk.bevel, 0.24) } else { gk.face_bottom };
					self.grad(cap, pill_r, top, bot, 180.0, 1.0);
					self.rect(cap, pill_r, gk.bevel, 0.84, 1.0);
					if cap.w > 24.0 {
						self.rect(area(cap.x + pill_r, cap.y + 1.0, (cap.w - pill_r * 2.0).max(6.0), 1.0), 0.0, gk.specular, 0.86, 0.0);
					}
				}
				Richness::UnRich => {
					// 1-B Complete Pill + Warm Gold Key (socket + gradient cap + specular + ambient glow)
					let glow_col = if self.p.is_dark { gk.face_bottom } else { gk.bevel };
					self.glow(b, pill_r, 8.0, glow_col, if self.p.is_dark { 0.26 } else { 0.14 });
					let socket = area(b.x, b.y + 2.0, b.w, (b.h - 1.0).max(4.0));
					self.rect(socket, pill_r, gk.socket, 0.96, 0.0);
					let cap_y = if pressed { b.y + 1.5 } else { b.y };
					let cap = area(b.x, cap_y, b.w, (b.h - 2.0).max(4.0));
					let top = if hovered { mix_rgb(gk.face_top, 0xffffff, 0.18) } else { gk.face_top };
					let bot = if pressed { mix_rgb(gk.face_bottom, gk.bevel, 0.28) } else { gk.face_bottom };
					self.grad(cap, pill_r, top, bot, 180.0, 1.0);
					self.rect(cap, pill_r, gk.bevel, if self.p.is_dark { 0.88 } else { 0.96 }, 1.15);
					if cap.w > pill_r * 2.0 + 8.0 {
						self.rect(area(cap.x + pill_r, cap.y + 1.0, cap.w - pill_r * 2.0, 1.0), 0.0, gk.specular, 0.94, 0.0);
					}
				}
			}
		} else {
			let bg = if pressed {
				self.p.card_selected
			} else if hovered {
				self.p.card_hover
			} else {
				self.p.card_elevated
			};
			let alpha = match self.p.richness {
				Richness::UnRich => 0.82,
				Richness::UnMiddle => 0.92,
				_ => 1.0,
			};
			self.rect(b, pill_r, bg, alpha, 0.0);
			self.rect(
				b,
				pill_r,
				if hovered { self.p.border_focus } else { self.p.border },
				if self.p.richness == Richness::UnRich { 0.72 } else { 0.78 },
				1.0,
			);
			if matches!(self.p.richness, Richness::UnMiddle | Richness::UnRich) && b.w > pill_r * 2.0 + 8.0 {
				self.rect(
					area(b.x + pill_r, b.y + 1.0, b.w - pill_r * 2.0, 1.0),
					0.0,
					self.p.craft.edge_highlight,
					if self.p.is_dark { 0.22 } else { 0.68 },
					0.0,
				);
			}
		}
		let text_b = if primary && self.p.richness == Richness::UnRich && !pressed {
			area(b.x, b.y - 1.0, b.w, b.h)
		} else if primary && self.p.richness == Richness::UnRich && pressed {
			area(b.x, b.y + 0.5, b.w, b.h)
		} else {
			b
		};
		if let Some(ic) = icon {
			let tw = self.text_w(label, 12.0, primary);
			let group_w = 13.0 + 7.0 + tw;
			let start_x = text_b.x + (text_b.w - group_w).max(10.0) * 0.5;
			self.icon(ic, area(start_x, text_b.y + (text_b.h - 13.0) * 0.5, 13.0, 13.0), fg, 1.0);
			self.text(start_x + 19.0, text_b.y, text_b.w - (start_x + 19.0 - text_b.x) - 6.0, text_b.h, 12.0, primary, fg, label);
		} else {
			self.text_center(text_b, 12.0, primary, fg, label);
		}
		self.hit(action, b);
	}

	/// Decision 013 #8 / Decision 012 unified independent focus ring (outer 2px, offset 3px).
	fn draw_focus_ring(&mut self, b: Bounds, r: f32) {
		let ring = area(b.x - 3.0, b.y - 3.0, b.w + 6.0, b.h + 6.0);
		self.rect(ring, r + 3.0, self.p.border_focus, 0.96, 2.0);
	}

	fn pill(&mut self, x: f32, y: f32, label: &str, fg: u32, bg: u32) -> f32 {
		let w = self.text_w(label, 11.0, true) + 20.0;
		let b = area(x, y, w, 22.0);
		self.rect(b, 11.0, bg, 1.0, 0.0);
		self.rect(b, 11.0, fg, 0.35, 1.0);
		self.text_center(b, 11.0, true, fg, label);
		w
	}
}

fn intersect(a: Bounds, b: Bounds) -> Bounds {
	let (x, y) = (a.x.max(b.x), a.y.max(b.y));
	area(x, y, (a.right().min(b.right()) - x).max(0.0), (a.bottom().min(b.bottom()) - y).max(0.0))
}

pub fn render(
	pixels: &mut [u32],
	width: usize,
	height: usize,
	scale: f32,
	fonts: &mut FontSet,
	state: &AppState,
) -> FrameOutput {
	let p = state.palette();
	let mut pt = Painter {
		pixels,
		stride: width,
		scale,
		fonts,
		p,
		state,
		hits: Vec::new(),
		stops: Vec::new(),
		clip: None,
		list_rect: None,
		detail_rect: None,
		list_max: 0.0,
		caret: None,
	};

	let fw = width as f32 / scale;
	let fh = height as f32 / scale;
	let control = state.guard_blocked.is_none() && state.tab == Tab::Control;
	let first = control && state.needs_first_purpose();
	let timeline = control && !first && state.home() == Home::Line;
	let key = Some((width, height, scale.to_bits(), p, timeline));
	let body = area(0.0, HEADER_H, fw.max(1.0), (fh - HEADER_H).max(1.0));
	if pt.fonts.backdrop.key == key {
		pt.pixels.copy_from_slice(&pt.fonts.backdrop.pixels);
	} else {
		pt.fill_bg(p.bg);
		pt.draw_atmosphere(area(0.0, 0.0, fw, fh));
		if timeline {
			live::draw_panel(&mut pt, body);
		}
		pt.fonts.backdrop.pixels.clear();
		pt.fonts.backdrop.pixels.extend_from_slice(pt.pixels);
		pt.fonts.backdrop.key = key;
	}
	draw_header(&mut pt, fw);
	let mut max_scroll = 0.0;
	let mut canvas_rect = None;

	if let Some(reason) = &state.guard_blocked {
		draw_guard_blocked(&mut pt, body, reason);
	} else {
		match state.tab {
			Tab::Control if first || timeline => live::draw(&mut pt, body),
			Tab::Control => max_scroll = pages::home(&mut pt, body),
			Tab::Prepare => max_scroll = pages::prepare(&mut pt, body),
			Tab::Recap => max_scroll = pages::recap(&mut pt, body),
			Tab::Features => max_scroll = pages::abilities(&mut pt, body),
			Tab::Flowgraph => {
				let (canvas, overflow) = draw_studio(&mut pt, body);
				canvas_rect = Some(canvas);
				max_scroll = overflow;
			}
			Tab::Connect => max_scroll = pages::partners(&mut pt, body),
			Tab::System => max_scroll = pages::preferences(&mut pt, body),
		}
	}

	if state.toast.is_some() {
		draw_toast(&mut pt, fw, fh);
	}

	if state.cmd_palette_open {
		draw_cmd_palette(&mut pt, fw, fh);
	}

	draw_ask(&mut pt, fw, fh);

	if let Some(focused) = state.focused
		&& let Some((_, b)) = pt.stops.iter().rev().find(|(action, _)| *action == focused).copied()
	{
		// 送られて見えない項目の輪郭が、見出しの上にはみ出さないようにする。
		let region = [pt.list_rect, pt.detail_rect].into_iter().flatten().find(|r| b.center().0 >= r.x && b.center().0 <= r.right());
		let page = area(0.0, 0.0, fw, fh);
		let clip = region.filter(|r| b.y >= r.y - 400.0 && b.y > HEADER_H).map_or(page, |r| area(r.x - 8.0, r.y - 6.0, r.w + 16.0, r.h + 12.0));
		pt.with_clip(clip, |pt| pt.draw_focus_ring(b, 11.0));
	}

	FrameOutput {
		caret: pt.caret,
		hits: pt.hits,
		stops: pt.stops,
		list_rect: pt.list_rect,
		detail_rect: pt.detail_rect,
		list_max: pt.list_max,
		max_scroll,
		canvas_rect,
	}
}

/// 全画面で共通の上部。いまいる場所には下線を引く。
fn draw_header(pt: &mut Painter<'_>, fw: f32) {
	let s = pt.state;
	let p = pt.p;
	pt.run_clipped(false, |c| draw_brand_tile(c, area(32.0, 17.0, 30.0, 30.0), &p, s.brand.as_ref()));
	pt.text(74.0, 17.0, 120.0, 30.0, 15.0, true, p.text, s.tr(Msg::AppName));
	let tab = |pt: &mut Painter<'_>, x: f32, tab: Tab, msg: Msg| -> f32 {
		let label = s.tr(msg);
		let active = s.tab == tab;
		let action = Action::SelectTab(tab);
		let w = pt.text_w(label, 14.0, active) + 30.0;
		let color = if active || s.hovered == Some(action) { p.text } else { p.text_secondary };
		pt.text(x + 15.0, 12.0, w - 12.0, 40.0, 14.0, active, color, label);
		if active {
			pt.rect(area(x + 15.0, 47.0, w - 30.0, 2.0), 1.0, p.text, 0.95, 0.0);
		}
		pt.hit(action, area(x, 12.0, w, 40.0));
		w
	};
	let mut x = 206.0;
	for (t, msg) in [
		(Tab::Control, Msg::NavControl),
		(Tab::Prepare, Msg::NavPrepare),
		(Tab::Features, Msg::NavFeatures),
		(Tab::Flowgraph, Msg::NavFlowgraph),
		(Tab::Connect, Msg::NavConnect),
		(Tab::Recap, Msg::NavRecap),
	] {
		x += tab(pt, x, t, msg);
	}
	let settings_w = pt.text_w(s.tr(Msg::NavSystem), 14.0, s.tab == Tab::System) + 30.0;
	let settings_x = fw - 32.0 - settings_w + 15.0;
	tab(pt, settings_x, Tab::System, Msg::NavSystem);
	let now = s.prep_now().filter(|_| s.api.online);
	let now_w = now.as_ref().map_or(0.0, |now| (pt.text_w(now, 13.0, true) + 46.0).min(260.0));
	// 狭い窓では、検索は呼び出しのキーだけにして、いまの支度に場所をゆずる。
	let find = s.tr(Msg::SearchPlaceholder);
	let find = if x + now_w + pt.text_w(find, 13.0, false) + 60.0 > settings_x { "Ctrl+K" } else { find };
	let find_w = pt.text_w(find, 13.0, false) + 30.0;
	let find_b = area(settings_x - find_w - 4.0, 12.0, find_w, 40.0);
	let color = if s.hovered == Some(Action::OpenCmdPalette) { p.text } else { p.text_secondary };
	pt.text(find_b.x + 15.0, find_b.y, find_w - 12.0, 40.0, 13.0, false, color, find);
	pt.hit(Action::OpenCmdPalette, find_b);
	// いまの支度は、どの画面でも同じ所に出す。
	if let Some(now) = now {
		let ink = if s.prep.strayed() { p.warning } else { p.text };
		let w = now_w.min(find_b.x - x - 12.0);
		let b = area(find_b.x - w - 4.0, 14.0, w, 36.0);
		let action = Action::Prep(PrepAct::Now);
		pt.rect(b, 11.0, if s.hovered == Some(action) { p.card_hover } else { p.card_elevated }, 0.6, 0.0);
		pt.rect(b, 11.0, p.border, 0.8, 1.0);
		pt.circle(b.x + 17.0, b.y + 18.0, 4.0, if s.prep.strayed() { p.warning } else { p.live }, 1.0, 0.0);
		pt.text(b.x + 30.0, b.y, w - 38.0, 36.0, 13.0, true, ink, &now);
		pt.hit(action, b);
	}
}

fn draw_guard_blocked(pt: &mut Painter<'_>, body: Bounds, reason: &str) {
	let card = area(body.x + 36.0, body.y + 36.0, (body.w - 72.0).min(640.0), 170.0);
	pt.rect(card, 14.0, pt.p.danger_bg, 1.0, 0.0);
	pt.rect(card, 14.0, pt.p.danger, 0.7, 1.2);
	pt.text(card.x + 24.0, card.y + 24.0, card.w - 48.0, 28.0, 17.0, true, pt.p.danger, pt.state.tr(Msg::GuardBlockedTitle));
	pt.text(card.x + 24.0, card.y + 62.0, card.w - 48.0, 44.0, 13.0, false, pt.p.text, pt.state.tr(Msg::GuardBlockedBody));
	pt.text(card.x + 24.0, card.y + 114.0, card.w - 48.0, 28.0, 11.5, false, pt.p.text_muted, reason);
}

fn draw_studio(pt: &mut Painter<'_>, body: Bounds) -> (Bounds, f32) {
	let toolbar_h = 54.0;
	let insp_w = 276.0;
	let tb = area(body.x, body.y, body.w, toolbar_h);
	pt.rect(tb, 0.0, pt.p.card, 1.0, 0.0);
	pt.rect(area(tb.x, tb.bottom() - 1.0, tb.w, 1.0), 0.0, pt.p.divider, 1.0, 0.0);

	// 開いている配線の名前。押すと一覧から選べる。
	let s = pt.state;
	let title = if s.active_doc.is_some() || s.unreadable.is_some() { s.open_title() } else { s.tr(Msg::StudioNone).to_string() };
	let name_w = (pt.text_w(&title, 14.0, true) + 56.0).min(tb.w * 0.42);
	let name_b = area(tb.x + 20.0, tb.y + 7.0, name_w, 40.0);
	pt.plate(name_b, Action::ToggleFlowList, true);
	pt.text(name_b.x + 16.0, name_b.y, name_b.w - 46.0, name_b.h, 14.0, true, pt.p.text, &title);
	let (cx, cy) = (name_b.right() - 19.0, name_b.y + 19.0);
	pt.line(cx - 4.5, cy - 1.5, cx, cy + 3.0, 1.6, pt.p.text_secondary, 1.0);
	pt.line(cx, cy + 3.0, cx + 4.5, cy - 1.5, 1.6, pt.p.text_secondary, 1.0);
	pt.hit(Action::ToggleFlowList, name_b);

	let dirty = s.active_doc.as_ref().is_some_and(|d| d.is_dirty());
	let mut x = name_b.right() + 12.0;
	if let Some(doc) = &s.active_doc {
		let add = s.tr(Msg::ActionAdd);
		let w = pt.text_w(add, 13.0, true) + 34.0;
		pt.key_button(area(x, tb.y + 7.0, w, 40.0), add, Action::OpenQuickAdd, false);
		x += w + 10.0;
		for (icon, on, action) in [(Icon::Undo, doc.can_undo(), Action::UndoGraph), (Icon::Redo, doc.can_redo(), Action::RedoGraph)] {
			let b = area(x, tb.y + 7.0, 40.0, 40.0);
			if on {
				pt.plate(b, action, true);
				pt.hit(action, b);
			}
			pt.icon(icon, area(b.x + 12.0, b.y + 12.0, 16.0, 16.0), if on { pt.p.text } else { pt.p.text_muted }, if on { 1.0 } else { 0.55 });
			x += 46.0;
		}
		let mut right = tb.right() - 20.0;
		if s.saving_flow {
			let text = s.tr(Msg::StudioSaving);
			let w = pt.text_w(text, 13.0, false) + 12.0;
			right -= w;
			pt.text(right, tb.y + 7.0, w, 40.0, 13.0, false, pt.p.text_secondary, text);
		} else if dirty {
			let save = s.tr(Msg::ActionSave);
			let w = pt.text_w(save, 14.0, true) + 48.0;
			right -= w;
			pt.key_button(area(right, tb.y + 7.0, w, 40.0), save, Action::SaveGraph, true);
			right -= 10.0;
		}
		if !s.flow_ctrl.selected_nodes().is_empty() {
			let focus = s.tr(Msg::ActionFocus);
			let w = pt.text_w(focus, 13.0, true) + 32.0;
			if right - w > x {
				pt.key_button(area(right - w, tb.y + 7.0, w, 40.0), focus, Action::FocusSelection, false);
			}
		}
	}

	let canvas = area(body.x, tb.bottom(), (body.w - insp_w).max(120.0), (body.h - toolbar_h).max(120.0));
	let insp = area(canvas.right(), tb.bottom(), insp_w, canvas.h);

	wiring::draw(pt, canvas);

	if pt.state.active_doc.is_some() && pt.state.flow_scene.nodes.is_empty() {
		let (cx, cy) = canvas.center();
		pt.text_center(area(cx - 220.0, cy - 30.0, 440.0, 28.0), 15.0, true, pt.p.text, pt.state.tr(Msg::StudioEmptyTitle));
		pt.text_center(area(cx - 220.0, cy, 440.0, 24.0), 13.0, false, pt.p.text_secondary, pt.state.tr(Msg::StudioEmptySub));
	}
	draw_canvas_tools(pt, canvas);
	let overflow = draw_node_panel(pt, insp);

	// Floating Quick-Add Node Search Palette modal (11: Lifted single panel, no hatch / no loud gold border)
	if pt.state.quick_add_open {
		let bd_a = pt.p.dialog.backdrop_alpha as f32 / 255.0;
		pt.rect(canvas, 0.0, pt.p.dialog.backdrop, bd_a, 0.0);
		pt.hit(Action::CloseQuickAdd, canvas);

		let mw = (canvas.w - 48.0).min(600.0).max(280.0);
		let mh = (canvas.h - 48.0).min(520.0).max(260.0);
		let modal = area(canvas.x + (canvas.w - mw) * 0.5, canvas.y + (canvas.h - mh) * 0.5 - 12.0, mw, mh);
		pt.rect(modal, 18.0, pt.p.dialog.panel, 1.0, 0.0);
		pt.rect(modal, 18.0, pt.p.dialog.border, 0.90, 1.0);

		let header_txt = if let Some(ctx) = &pt.state.quick_add_pin_ctx {
			format!("{}  {}:{}", pt.state.tr(Msg::StudioQuickAddPinTitle), ctx.from_node, ctx.from_port)
		} else {
			pt.state.tr(Msg::StudioQuickAddTitle).to_string()
		};
		pt.text(modal.x + 18.0, modal.y + 14.0, modal.w - 36.0, 22.0, 14.0, true, pt.p.text, &header_txt);
		let search_b = area(modal.x + 16.0, modal.y + 42.0, modal.w - 32.0, 36.0);
		pt.rect(search_b, 9.0, pt.p.input_bg, 1.0, 0.0);
		pt.rect(search_b, 9.0, pt.p.key_primary, 0.9, 1.2);
		let inner = area(search_b.x + 12.0, search_b.y, search_b.w - 24.0, search_b.h);
		pt.search_text(inner, 14.0, pt.state.quick_add_field.as_ref(), pt.state.tr(Msg::StudioSearch));

		let items = pt.state.filtered_quick_add();
		let mut ry = search_b.bottom() + 10.0;
		let list_bottom = modal.bottom() - 34.0;
		if items.is_empty() {
			pt.text_center(area(modal.x + 16.0, ry + 20.0, modal.w - 32.0, 28.0), 12.0, false, pt.p.text_muted, pt.state.tr(Msg::StudioQuickAddEmpty));
		} else {
			let row_h = 48.0;
			let shown = (((list_bottom - ry) / row_h) as usize).max(1);
			// 選んでいる行が必ず見えるように送る。
			let first = pt.state.quick_add_selected.saturating_sub(shown - 1);
			let japanese = pt.state.i18n.is_japanese();
			for (i, item) in items.iter().enumerate().skip(first).take(shown) {
				let row = area(modal.x + 12.0, ry, modal.w - 24.0, row_h - 2.0);
				if i == pt.state.quick_add_selected {
					pt.rect(row, 8.0, pt.p.card_selected, 1.0, 0.0);
					pt.rect(row, 8.0, item.color, 0.85, 1.1);
				}
				pt.rect(area(row.x + 8.0, row.y + 9.0, 4.0, row.h - 18.0), 2.0, item.color, 1.0, 0.0);
				let group = if japanese { item.group.2 } else { item.group.1 };
				let gw = pt.text_w(group, 12.0, false) + 16.0;
				pt.text(row.x + 22.0, row.y + 3.0, row.w - gw - 34.0, 22.0, 14.0, true, pt.p.text, &item.title);
				let note = if item.note.is_empty() { &item.feature } else { &item.note };
				pt.text(row.x + 22.0, row.y + 24.0, row.w - gw - 34.0, 19.0, 12.0, false, pt.p.text_muted, note);
				pt.text(row.right() - gw, row.y, gw, row.h, 12.0, false, pt.p.text_secondary, group);
				pt.hit(Action::QuickAddInsert(i), row);
				ry += row_h;
			}
		}

		pt.text_center(
			area(modal.x + 12.0, modal.bottom() - 28.0, modal.w - 24.0, 20.0),
			12.0,
			false,
			pt.p.text_muted,
			pt.state.tr(Msg::StudioQuickAddHint),
		);
	}

	if pt.state.flow_list_open {
		draw_flow_list(pt, area(name_b.x, tb.bottom() + 4.0, 460.0, body.bottom() - tb.bottom() - 24.0));
	}
	(canvas, overflow)
}

/// 図の左下の道具。押す判定は部品のまま。畳んだ物を出す札だけは、こちらで足す。
fn draw_canvas_tools(pt: &mut Painter<'_>, canvas: Bounds) {
	let ctrl = &pt.state.flow_ctrl;
	let mut x = canvas.x + 14.0;
	for tool in ctrl.hud_buttons(canvas) {
		let (b, on) = (tool.bounds, tool.on);
		x = b.right() + 8.0;
		let msg = match tool.tool {
			HudTool::Fit => Msg::HudFit,
			HudTool::AutoLayout => Msg::HudLayout,
			HudTool::Snap => Msg::HudSnap,
			HudTool::Route => Msg::HudRoute,
			HudTool::Minimap => Msg::HudMap,
			HudTool::ZoomOut | HudTool::ZoomIn => {
				pt.rect(b, 7.0, pt.p.card, 1.0, 0.0);
				pt.rect(b, 7.0, pt.p.border, 1.0, 1.0);
				let (cx, cy) = b.center();
				pt.line(cx - 4.5, cy, cx + 4.5, cy, 1.5, pt.p.text_secondary, 1.0);
				if tool.tool == HudTool::ZoomIn {
					pt.line(cx, cy - 4.5, cx, cy + 4.5, 1.5, pt.p.text_secondary, 1.0);
				}
				continue;
			}
			_ => continue,
		};
		pt.rect(b, 7.0, if on { pt.p.card_selected } else { pt.p.card }, 1.0, 0.0);
		pt.rect(b, 7.0, if on { pt.p.key_primary } else { pt.p.border }, 1.0, 1.0);
		pt.text_center(b, 12.0, on, if on { pt.p.text } else { pt.p.text_secondary }, pt.state.tr(msg));
	}
	if pt.state.active_doc.is_some() {
		let (label, on) = (pt.state.tr(Msg::HudDetail), pt.state.flow_look.detail);
		let b = area(x, canvas.bottom() - 42.0, pt.text_w(label, 12.0, true) + 26.0, 28.0);
		pt.rect(b, 7.0, if on { pt.p.card_selected } else { pt.p.card }, 1.0, 0.0);
		pt.rect(b, 7.0, if on { pt.p.key_primary } else { pt.p.border }, 1.0, 1.0);
		pt.text_center(b, 12.0, on, if on { pt.p.text } else { pt.p.text_secondary }, label);
		pt.hit(Action::ToggleFlowDetail, b);
	}
}

/// 進む前に、一つだけたずねる。
fn draw_ask(pt: &mut Painter<'_>, fw: f32, fh: f32) {
	let s = pt.state;
	let Some(ask) = s.ask else { return };
	let (title, body, choices) = match ask {
		Ask::Leave(_) => (Msg::AskLeaveTitle, Msg::AskLeaveBody, [Msg::AskLeaveSave, Msg::AskLeaveDrop, Msg::AskCancel]),
		Ask::Close => (
			Msg::AskCloseTitle,
			if s.api.live { Msg::AskCloseLive } else { Msg::AskCloseBody },
			[Msg::AskCloseStop, Msg::AskCloseHide, Msg::AskCancel],
		),
		Ask::Update => (Msg::AskUpdateTitle, Msg::AskUpdateBody, [Msg::AskUpdateDo, Msg::AskUpdateLater, Msg::AskCancel]),
		Ask::Remove => (Msg::AskRemoveTitle, Msg::AskRemoveBody, [Msg::AskRemoveDo, Msg::AskCancel, Msg::AskCancel]),
		Ask::Changed => (Msg::AskChangedTitle, Msg::AskChangedBody, [Msg::AskChangedOpen, Msg::AskChangedOver, Msg::AskCancel]),
	};
	let full = area(0.0, 0.0, fw, fh);
	pt.rect(full, 0.0, pt.p.dialog.backdrop, pt.p.dialog.backdrop_alpha as f32 / 255.0, 0.0);
	// 外側を押しても、答えたことにはしない。後ろの画面にも届かせない。
	pt.hits.clear();
	pt.stops.clear();
	let w = 520.0f32.min(fw - 48.0);
	let text = s.tr(body).replace("{name}", &s.open_title());
	let lines = pt.wrap(&text, 14.0, false, w - 56.0, 4);
	let more = if ask == Ask::Close { 44.0 } else { 0.0 };
	let h = 142.0 + lines.len() as f32 * 24.0 + more;
	let b = area((fw - w) * 0.5, (fh - h) * 0.42, w, h);
	pt.glow(b, 18.0, 24.0, 0x000000, 0.4);
	pt.rect(b, 18.0, pt.p.dialog.panel, 1.0, 0.0);
	pt.rect(b, 18.0, pt.p.dialog.border, 0.9, 1.0);
	pt.heading(area(b.x + 28.0, b.y + 20.0, w - 56.0, 32.0), 22.0, pt.p.text, s.tr(title));
	let mut y = b.y + 62.0;
	for line in &lines {
		pt.text(b.x + 28.0, y, w - 56.0, 24.0, 14.0, false, pt.p.text_secondary, line);
		y += 24.0;
	}
	if ask == Ask::Close {
		let label = s.tr(Msg::AskCloseRemember);
		let row = area(b.x + 20.0, y + 6.0, pt.text_w(label, 13.5, false) + 48.0, 36.0);
		if s.hovered == Some(Action::Answer(3)) {
			pt.rect(row, 10.0, pt.p.card_hover, 0.5, 0.0);
		}
		let tick = area(row.x + 8.0, row.y + 9.0, 18.0, 18.0);
		pt.rect(tick, 5.0, pt.p.input_bg, 1.0, 0.0);
		pt.rect(tick, 5.0, if s.remember_close { pt.p.text } else { pt.p.text_muted }, 1.0, 1.3);
		if s.remember_close {
			let (cx, cy) = tick.center();
			pt.line(cx - 4.0, cy, cx - 1.0, cy + 3.5, 1.8, pt.p.text, 1.0);
			pt.line(cx - 1.0, cy + 3.5, cx + 5.0, cy - 4.0, 1.8, pt.p.text, 1.0);
		}
		pt.text(row.x + 36.0, row.y, row.w - 38.0, 36.0, 13.5, false, pt.p.text, label);
		pt.hit(Action::Answer(3), row);
	}
	let mut right = b.right() - 28.0;
	let count = if matches!(ask, Ask::Remove | Ask::Update) { 2 } else { 3 };
	for (i, msg) in choices.into_iter().take(count).enumerate() {
		let label = s.tr(msg);
		let bw = pt.text_w(label, 14.0, true) + 40.0;
		right -= bw;
		pt.key_button(area(right, b.bottom() - 60.0, bw, 40.0), label, Action::Answer(i), i == 0 && matches!(ask, Ask::Leave(_)));
		right -= 10.0;
	}
}

/// 選んだノードの中身。選んでいなければ、この配線全体の説明。
fn draw_node_panel(pt: &mut Painter<'_>, b: Bounds) -> f32 {
	pt.rect(b, 0.0, pt.p.card, 1.0, 0.0);
	pt.rect(area(b.x, b.y, 1.0, b.h), 0.0, pt.p.divider, 1.0, 0.0);
	let s = pt.state;
	let (x, w) = (b.x + 18.0, b.w - 36.0);
	let Some(doc) = &s.active_doc else {
		let Some(problem) = &s.unreadable else { return 0.0 };
		pt.text(x, b.y + 18.0, w, 22.0, 13.5, true, pt.p.danger, s.tr(Msg::StudioUnreadable));
		for (i, line) in pt.wrap(&problem.text, 12.5, false, w, 14).iter().enumerate() {
			pt.text(x, b.y + 46.0 + i as f32 * 20.0, w, 20.0, 12.5, false, pt.p.text_secondary, line);
		}
		return 0.0;
	};
	let inner = area(b.x + 1.0, b.y, b.w - 1.0, b.h);
	pt.detail_rect = Some(inner);
	let scroll = s.current_scroll();
	pt.with_clip(inner, |pt| {
		let mut y = b.y + 18.0 - scroll;
		let selected = s.flow_ctrl.selected_nodes().first();
		let node = selected.and_then(|id| s.flow_full.node(id));
		let japanese = s.i18n.is_japanese();
		// 動かせない理由は、何を選んでいても先に見せる。
		let problems = s.flow_problems();
		if !problems.is_empty() {
			pt.text(x, y, w, 22.0, 13.5, true, pt.p.danger, s.tr(Msg::StudioProblems));
			y += 26.0;
			for (i, problem) in problems.iter().enumerate().take(4) {
				let place = match s.flow_files.iter().position(|f| f.fq == problem.fq) {
					Some(at) if at != s.selected_graph => s.flow_title(at),
					None if !problem.fq.is_empty() => crate::flowgraph::prettify_slug(&problem.fq),
					_ if problem.node.is_empty() => s.open_title(),
					_ => problem.node.clone(),
				};
				let lines = pt.wrap(&problem.text, 12.5, false, w - 24.0, 4);
				let h = 32.0 + lines.len() as f32 * 19.0;
				let b = area(x, y, w, h);
				pt.rect(b, 9.0, pt.p.danger_bg, 1.0, 0.0);
				pt.rect(b, 9.0, pt.p.danger, 0.6, 1.0);
				pt.text(b.x + 12.0, b.y + 5.0, w - 24.0, 20.0, 12.5, true, pt.p.text, &place);
				for (k, line) in lines.iter().enumerate() {
					pt.text(b.x + 12.0, b.y + 25.0 + k as f32 * 19.0, w - 24.0, 19.0, 12.5, false, pt.p.text_secondary, line);
				}
				pt.hit(Action::ShowProblem(i), b);
				y += h + 8.0;
			}
			y += 10.0;
		}
		let feature = selected.and_then(|id| doc.node_feature(id)).or_else(|| node.filter(|n| n.kind == unuit_flow::NodeKind::Portal).map(|_| String::new()));
		let (Some(node), Some(feature)) = (node, feature) else {
			pt.text(x, y, w, 18.0, 12.5, false, pt.p.text_secondary, s.tr(Msg::StudioName));
			let field = area(x, y + 20.0, w, 36.0);
			pt.rect(field, 9.0, pt.p.input_bg, 1.0, 0.0);
			pt.rect(field, 9.0, pt.p.border, 1.0, 1.0);
			let inner = area(field.x + 12.0, field.y, field.w - 24.0, field.h);
			match s.active_field.as_ref().filter(|(id, _)| *id == FieldId::FlowTitle) {
				Some((_, open)) => {
					pt.draw_focus_ring(field, 9.0);
					pt.edit_text(inner, 13.0, open);
				}
				None => pt.text(inner.x, inner.y, inner.w, inner.h, 13.0, true, pt.p.text, &s.open_title()),
			}
			pt.hit(Action::FocusField(FieldId::FlowTitle), field);
			y += 70.0;
			if doc.is_draft() {
				let note = if s.flow_scene.nodes.is_empty() { Msg::StudioDraftEmpty } else { Msg::StudioDraft };
				for line in pt.wrap(s.tr(note), 13.0, false, w, 8) {
					pt.text(x, y, w, 21.0, 13.0, false, pt.p.text, &line);
					y += 21.0;
				}
				y += 10.0;
			}
			if let Some(info) = s.flow_infos.get(s.selected_graph).filter(|i| !i.description.is_empty()) {
				for line in pt.wrap(&info.description, 13.0, false, w, 6) {
					pt.text(x, y, w, 21.0, 13.0, false, pt.p.text_secondary, &line);
					y += 21.0;
				}
			}
			y += 14.0;
			for line in pt.wrap(s.tr(Msg::StudioNoSelection), 13.0, false, w, 4) {
				pt.text(x, y, w, 21.0, 13.0, false, pt.p.text_muted, &line);
				y += 21.0;
			}
			return (y + scroll - b.bottom() + 16.0).max(0.0);
		};
		for line in pt.wrap(&node.title, 16.0, true, w, 2) {
			pt.text(x, y, w, 24.0, 16.0, true, pt.p.text, &line);
			y += 24.0;
		}
		if node.kind == unuit_flow::NodeKind::Portal {
			let place = node.chips.first().map_or("", |c| c.0.as_str());
			let text = match &node.warning {
				Some(gone) => gone.clone(),
				None => s.tr(Msg::StudioOutside).replace("{name}", place),
			};
			for line in pt.wrap(&text, 13.0, false, w, 6) {
				pt.text(x, y, w, 21.0, 13.0, false, pt.p.text_secondary, &line);
				y += 21.0;
			}
			if let Some(at) = doc.opens(&node.id, &s.flow_map).and_then(|fq| s.flow_files.iter().position(|f| f.fq == fq)) {
				pt.key_button(area(x, y + 10.0, w, 40.0), s.tr(Msg::StudioOpenOther), Action::SelectGraph(at), false);
				y += 50.0;
			}
			return (y + scroll - b.bottom() + 16.0).max(0.0);
		}
		pt.text(x, y, w, 20.0, 12.5, false, pt.p.text_secondary, &node.id);
		y += 20.0;
		pt.text(x, y, w, 20.0, 12.0, false, pt.p.text_muted, &feature);
		y += 26.0;
		let entry = s.catalog.get(&feature);
		if let Some(entry) = entry.filter(|e| !e.description.is_empty()) {
			for line in pt.wrap(&entry.description, 12.5, false, w, 5) {
				pt.text(x, y, w, 20.0, 12.5, false, pt.p.text_secondary, &line);
				y += 20.0;
			}
		}
		y += 10.0;
		if node.can_trigger {
			pt.key_button(area(x, y, w, 40.0), s.tr(Msg::ActionTriggerNode), Action::TriggerSelectedNode, false);
			y += 46.0;
			if doc.is_dirty() {
				pt.text(x, y, w, 19.0, 12.0, false, pt.p.text_muted, s.tr(Msg::StudioRunSaved));
				y += 21.0;
			}
			y += 10.0;
		}

		let props = s.selected_props();
		if !props.is_empty() {
			pt.text(x, y, w, 22.0, 13.5, true, pt.p.text, s.tr(Msg::StudioProps));
			y += 28.0;
			for (index, row) in props.iter().enumerate() {
				let label = crate::node_names::port_ja(&row.label).filter(|_| japanese).unwrap_or(&row.label);
				pt.text(x, y, w, 18.0, 12.5, false, pt.p.text_secondary, label);
				let field = area(x, y + 20.0, w, 36.0);
				let field_open = s.active_field.as_ref().filter(|(id, _)| *id == FieldId::NodeProp(index)).map(|(_, f)| f);
				let editing = field_open.is_some();
				pt.rect(field, 9.0, pt.p.input_bg, 1.0, 0.0);
				pt.rect(field, 9.0, pt.p.border, 1.0, 1.0);
				if editing {
					pt.draw_focus_ring(field, 9.0);
				}
				let pick = row.ty == "bool" || !row.choices.is_empty();
				let shown = match row.text.as_str() {
					"true" if japanese && row.ty == "bool" => "はい".into(),
					"false" if japanese && row.ty == "bool" => "いいえ".into(),
					text => text.replace('\n', " ↵ "),
				};
				// 既定の値は薄く見せる。書いた値と見分けられる。
				let color = if row.is_set { pt.p.text } else { pt.p.text_muted };
				let inner = area(field.x + 12.0, field.y, field.w - 24.0, field.h);
				match field_open {
					Some(open) => pt.edit_text(inner, 13.0, open),
					None => pt.text(inner.x, inner.y, inner.w, inner.h, 13.0, false, color, &shown),
				}
				pt.hit(if pick { Action::NextPropValue(index) } else { Action::EditProp(index) }, field);
				y += 60.0;
				for line in pt.wrap(&row.note, 12.0, false, w, 3).iter().filter(|l| !l.is_empty()) {
					pt.text(x, y, w, 18.0, 12.0, false, pt.p.text_muted, line);
					y += 18.0;
				}
				y += 8.0;
			}
			y += 6.0;
		}
		let connected = s.flow_full.connected_ports();
		for (label, ports, side) in [
			(Msg::StudioPinsIn, &node.inputs, unuit_flow::PortSide::Input),
			(Msg::StudioPinsOut, &node.outputs, unuit_flow::PortSide::Output),
		] {
			if ports.is_empty() {
				continue;
			}
			pt.text(x, y, w, 22.0, 13.5, true, pt.p.text, s.tr(label));
			y += 26.0;
			for port in ports {
				let exec = port.kind == unuit_flow::PortKind::Exec;
				let color = if exec { pt.p.text } else { port.color.unwrap_or(pt.p.key_primary) };
				let on = connected.contains(&(node.id.clone(), port.name.clone(), side));
				pt.circle(x + 6.0, y + 10.0, 4.0, color, 1.0, if on { 0.0 } else { 1.4 });
				let name = match &port.type_label {
					Some(_) if exec => port.label.clone(),
					Some(kind) => format!("{}  {}", port.label, if japanese { crate::node_names::type_ja(kind) } else { kind }),
					None => port.label.clone(),
				};
				pt.text(x + 20.0, y, w - 20.0, 20.0, 12.5, false, pt.p.text_secondary, &name);
				y += 23.0;
			}
			y += 12.0;
		}
		for line in pt.wrap(s.tr(Msg::StudioEditHint), 12.0, false, w, 5) {
			pt.text(x, y, w, 19.0, 12.0, false, pt.p.text_muted, &line);
			y += 19.0;
		}
		if node.deletable {
			pt.key_button(area(x, y + 12.0, w, 40.0), s.tr(Msg::StudioRemoveNode), Action::RemoveSelectedNode, false);
			y += 62.0;
		}
		(y + scroll - b.bottom() + 16.0).max(0.0)
	})
}

/// 配線の一覧。名前と「きっかけ → 結果」で選ぶ。
fn draw_flow_list(pt: &mut Painter<'_>, room: Bounds) {
	let s = pt.state;
	let (row, tool) = (48.0, 40.0);
	let mut tools = vec![(Msg::FlowNew, Action::NewGraph)];
	if s.active_doc.as_ref().is_some_and(|d| !d.is_draft()) {
		tools.push((Msg::FlowCopy, Action::CopyGraph));
	}
	if s.can_remove_graph() {
		tools.push((Msg::FlowRemove, Action::RemoveGraph));
	}
	let foot = tools.len() as f32 * tool + 9.0;
	let count = s.flow_files.len().min(((room.h - 16.0 - foot) / row) as usize);
	let b = area(room.x, room.y, room.w, count as f32 * row + 16.0 + foot);
	pt.glow(b, 14.0, 18.0, 0x000000, 0.35);
	pt.rect(b, 14.0, pt.p.dialog.panel, 1.0, 0.0);
	pt.rect(b, 14.0, pt.p.dialog.border, 0.9, 1.0);
	// 開いている配線が必ず見えるように、並びを送る。
	let open = if s.selected_graph < s.flow_files.len() { s.selected_graph } else { 0 };
	let first = open.saturating_sub(count.saturating_sub(1));
	for (k, i) in (first..s.flow_files.len()).take(count).enumerate() {
		let r = area(b.x + 8.0, b.y + 8.0 + k as f32 * row, b.w - 16.0, row - 2.0);
		let on = i == s.selected_graph;
		let action = Action::SelectGraph(i);
		if on || s.hovered == Some(action) {
			pt.rect(r, 10.0, if on { pt.p.card_selected } else { pt.p.card_hover }, 0.95, 0.0);
		}
		pt.text(r.x + 14.0, r.y + 4.0, r.w - 28.0, 21.0, 13.5, on, pt.p.text, &s.flow_title(i));
		pt.text(r.x + 14.0, r.y + 25.0, r.w - 28.0, 17.0, 12.0, false, pt.p.text_muted, &s.flow_path_text(i));
		pt.hit(action, r);
	}
	let mut y = b.y + 8.0 + count as f32 * row;
	pt.rect(area(b.x + 16.0, y + 4.0, b.w - 32.0, 1.0), 0.0, pt.p.divider, 1.0, 0.0);
	y += 9.0;
	for (label, action) in tools {
		let r = area(b.x + 8.0, y, b.w - 16.0, tool - 2.0);
		if s.hovered == Some(action) {
			pt.rect(r, 10.0, pt.p.card_hover, 0.95, 0.0);
		}
		let text = s.tr(label).replace("{name}", &s.open_title());
		pt.text(r.x + 14.0, r.y, r.w - 28.0, r.h, 13.5, true, pt.p.text_secondary, &text);
		pt.hit(action, r);
		y += tool;
	}
}

fn draw_toast(pt: &mut Painter<'_>, fw: f32, fh: f32) {
	let Some(msg) = &pt.state.toast else { return };
	let tw = 460.0f32.min(fw - 60.0);
	// 下端には保存の帯やモードの切り替えがあるので、その上に出す。
	let tb = area(fw - tw - 32.0, fh - 146.0, tw, 52.0);
	pt.glow(tb, 11.0, 14.0, pt.p.key_primary, 0.14);
	pt.rect(tb, 11.0, pt.p.card_elevated, 1.0, 0.0);
	pt.rect(tb, 11.0, pt.p.key_primary, 0.85, 1.1);
	let action_space = if pt.state.toast_action.is_some() { 134.0 } else { 42.0 };
	pt.text(tb.x + 14.0, tb.y, tb.w - action_space - 16.0, tb.h, 13.0, true, pt.p.text, msg);
	if let Some((lbl, act)) = &pt.state.toast_action {
		pt.button(area(tb.right() - 128.0, tb.y + 9.0, 86.0, 28.0), lbl, *act, true, None);
	}
	pt.button(area(tb.right() - 36.0, tb.y + 11.0, 24.0, 24.0), "×", Action::DismissToast, false, None);
}

fn draw_cmd_palette(pt: &mut Painter<'_>, fw: f32, fh: f32) {
	let here = pt.state.cmd_palette_here;
	// Lifted single-panel modal (11): brighter panel, calm 1px border, no hatch / no loud gold border
	let bd_a = pt.p.dialog.backdrop_alpha as f32 / 255.0;
	pt.rect(area(0.0, 0.0, fw, fh), 0.0, pt.p.dialog.backdrop, bd_a, 0.0);
	let pw = 580.0f32.min(fw - 80.0);
	let ph = 420.0f32.min(fh - 100.0);
	let box_b = area((fw - pw) * 0.5, (fh - ph) * 0.34, pw, ph);
	pt.rect(box_b, 18.0, pt.p.dialog.panel, 1.0, 0.0);
	pt.rect(box_b, 18.0, pt.p.dialog.border, 0.90, 1.0);

	pt.text(box_b.x + 20.0, box_b.y + 14.0, pw - 90.0, 20.0, 12.0, true, pt.p.text_muted, pt.state.tr(if here { Msg::FindHereTitle } else { Msg::CmdPaletteTitle }));
	pt.button(area(box_b.right() - 56.0, box_b.y + 12.0, 38.0, 24.0), "×", Action::CloseCmdPalette, false, None);

	let input_b = area(box_b.x + 18.0, box_b.y + 42.0, pw - 36.0, 38.0);
	pt.rect(input_b, 10.0, pt.p.input_bg, 1.0, 0.0);
	pt.rect(input_b, 10.0, pt.p.key_primary, 1.0, 1.4);
	pt.icon(Icon::Search, area(input_b.x + 12.0, input_b.y + 12.0, 15.0, 15.0), pt.p.key_primary, 1.0);
	let inner = area(input_b.x + 36.0, input_b.y, input_b.w - 48.0, input_b.h);
	pt.search_text(inner, 13.0, pt.state.cmd_palette_field.as_ref(), pt.state.tr(if here { Msg::FindHerePlaceholder } else { Msg::SearchPlaceholder }));

	let matches = pt.state.cmd_palette_items();
	let mut ry = input_b.bottom() + 12.0;
	let list_bottom = box_b.bottom() - 34.0;
	if matches.is_empty() {
		pt.text_center(area(box_b.x + 20.0, ry + 36.0, pw - 40.0, 28.0), 12.5, false, pt.p.text_muted, pt.state.tr(if here { Msg::FindNone } else { Msg::CmdPaletteEmpty }));
	} else {
		// 選んだ行が、いつも見えるようにする。
		let first = pt.state.cmd_palette_selected.saturating_sub(6);
		for (i, (area_lbl, lbl, is_graph)) in matches.iter().enumerate().skip(first).take(7) {
			if ry + 38.0 > list_bottom {
				break;
			}
			let sel = i == pt.state.cmd_palette_selected;
			let rb = area(box_b.x + 18.0, ry, pw - 36.0, 38.0);
			if sel {
				pt.rect(rb, 9.0, pt.p.key_soft, 1.0, 0.0);
				pt.rect(rb, 9.0, pt.p.key_primary, 0.75, 1.0);
			} else if pt.state.hovered == Some(Action::CmdPaletteSelect(i)) {
				pt.rect(rb, 9.0, pt.p.card_hover, 0.7, 0.0);
			}
			let badge_fg = if sel { pt.p.key_primary } else if *is_graph { pt.p.lilac } else { pt.p.text_muted };
			let aw = pt.pill(rb.x + 10.0, rb.y + 8.0, area_lbl, badge_fg, if sel { pt.p.card } else { pt.p.card_elevated });
			pt.text(rb.x + aw + 20.0, rb.y, rb.w - aw - 32.0, rb.h, 12.5, sel, pt.p.text, lbl);
			pt.hit(Action::CmdPaletteSelect(i), rb);
			ry += 42.0;
		}
	}
	pt.text(box_b.x + 20.0, box_b.bottom() - 26.0, pw - 40.0, 18.0, 10.5, false, pt.p.text_muted, pt.state.tr(if here { Msg::FindHereHint } else { Msg::CmdPaletteHint }));
}

#[cfg(test)]
mod tests {
	use super::*;
	use crate::theme::ThemePreference;

	#[test]
	fn timeline_backdrop_follows_live_and_preparation() {
		let mut fonts = crate::load_font_set().unwrap();
		let mut pixels = vec![0; 1360 * 820];
		for case in [None, Some(19), None, Some(3), None] {
			let mut state = AppState::preview_sample(Tab::Control, ThemePreference::AnnularEclipse, "ja-JP");
			if let Some(case) = case {
				state.show_sample_case(case);
			}
			let out = render(&mut pixels, 1360, 820, 1., &mut fonts, &state);
			assert_eq!(fonts.backdrop.key.unwrap().4, case.is_none());
			let warm = pixels.clone();
			fonts.backdrop = Backdrop::default();
			let fresh = render(&mut pixels, 1360, 820, 1., &mut fonts, &state);
			assert!(warm == pixels);
			assert_eq!(out.hits, fresh.hits);
		}
	}

	/// どの入力欄でも、変換中の文字が見え、その場所が OS に伝わる。
	#[test]
	fn text_being_composed_is_drawn_and_located() {
		let mut fonts: FontSet = crate::load_font_set().unwrap();
		let mut draw = |state: &AppState| {
			let mut pixels = vec![0u32; 1360 * 820];
			let out = render(&mut pixels, 1360, 820, 1.0, &mut fonts, state);
			(pixels, out)
		};
		let mut palette = AppState::preview_sample(Tab::Control, ThemePreference::AnnularEclipse, "ja-JP");
		assert!(draw(&palette).1.caret.is_none());
		palette.open_cmd_palette();
		let mut add = AppState::preview_sample(Tab::Flowgraph, ThemePreference::AnnularEclipse, "ja-JP");
		add.open_quick_add();
		let mut twitch = AppState::preview_sample(Tab::Connect, ThemePreference::AnnularEclipse, "ja-JP");
		twitch.partner = Some(crate::state::Partner::Twitch);
		twitch.apply(Action::FocusField(FieldId::Login(0)));
		for mut state in [palette, add, twitch] {
			let (before, out) = draw(&state);
			let start = out.caret.expect("caret");
			let rows = state.filtered_quick_add().len();
			state.text_field().unwrap().preedit("にほんご", None).unwrap();
			let (after, out) = draw(&state);
			assert_eq!(out.caret.expect("caret").x, start.x, "candidates stay at the head of the reading");
			let ink = |x: usize| (0..20).any(|y| before[(start.y as usize + y) * 1360 + x] != after[(start.y as usize + y) * 1360 + x]);
			assert!((start.x as usize + 4..start.x as usize + 44).filter(|x| ink(*x)).count() > 10);
			assert_eq!(state.filtered_quick_add().len(), rows, "a reading is not searched yet");
		}
	}
}
