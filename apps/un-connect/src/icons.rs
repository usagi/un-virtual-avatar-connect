//! Vector icon renderer, embedded brand artwork cache, and Mint Teal cosmic horizon motif.

use crate::theme::ResolvedPalette;
use unuit::{Bounds, area};
use unuit_ui::software::{Canvas, mix_rgb};

const BRAND_PNG: &[u8] = include_bytes!("../../../assets/brand/vac/derived/vac-tray-default-512.png");

pub struct BrandArt {
	pub width: usize,
	pub height: usize,
	pub rgba: Vec<u8>,
}

impl BrandArt {
	pub fn load() -> Option<Self> {
		let decoder = png::Decoder::new(std::io::Cursor::new(BRAND_PNG));
		let mut reader = decoder.read_info().ok()?;
		let mut buf = vec![0; reader.output_buffer_size()?];
		let info = reader.next_frame(&mut buf).ok()?;
		let raw = &buf[..info.buffer_size()];
		let src_w = info.width as usize;
		let src_h = info.height as usize;

		let mut src_rgba = Vec::with_capacity(src_w * src_h * 4);
		match info.color_type {
			png::ColorType::Rgba => src_rgba.extend_from_slice(raw),
			png::ColorType::Rgb => {
				for px in raw.chunks_exact(3) {
					src_rgba.extend_from_slice(&[px[0], px[1], px[2], 255]);
				}
			}
			png::ColorType::GrayscaleAlpha => {
				for px in raw.chunks_exact(2) {
					src_rgba.extend_from_slice(&[px[0], px[0], px[0], px[1]]);
				}
			}
			png::ColorType::Grayscale => {
				for &g in raw {
					src_rgba.extend_from_slice(&[g, g, g, 255]);
				}
			}
			_ => return None,
		}

		let target = 128usize;
		let rgba = downsample_area(&src_rgba, src_w, src_h, target, target);
		Some(Self {
			width: target,
			height: target,
			rgba,
		})
	}
}

fn downsample_area(src: &[u8], sw: usize, sh: usize, dw: usize, dh: usize) -> Vec<u8> {
	let mut out = vec![0u8; dw * dh * 4];
	for y in 0..dh {
		let sy0 = y * sh / dh;
		let sy1 = ((y + 1) * sh / dh).max(sy0 + 1).min(sh);
		for x in 0..dw {
			let sx0 = x * sw / dw;
			let sx1 = ((x + 1) * sw / dw).max(sx0 + 1).min(sw);
			let mut r = 0f32;
			let mut g = 0f32;
			let mut b = 0f32;
			let mut a = 0f32;
			let mut n = 0f32;
			for sy in sy0..sy1 {
				for sx in sx0..sx1 {
					let i = (sy * sw + sx) * 4;
					let pa = src[i + 3] as f32 / 255.;
					r += src[i] as f32 * pa;
					g += src[i + 1] as f32 * pa;
					b += src[i + 2] as f32 * pa;
					a += pa;
					n += 1.;
				}
			}
			let di = (y * dw + x) * 4;
			if a > 1e-5 {
				out[di] = (r / a).round().clamp(0., 255.) as u8;
				out[di + 1] = (g / a).round().clamp(0., 255.) as u8;
				out[di + 2] = (b / a).round().clamp(0., 255.) as u8;
				out[di + 3] = ((a / n) * 255.).round().clamp(0., 255.) as u8;
			}
		}
	}
	out
}

#[allow(dead_code)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Icon {
	Home,
	Flow,
	Modes,
	Link,
	Terminal,
	Settings,
	Play,
	Square,
	Pause,
	Refresh,
	Save,
	Undo,
	Redo,
	Folder,
	Globe,
	Moon,
	Sun,
	Eclipse,
	Package,
	Sparkle,
	Book,
	Search,
	Pulse,
}

pub fn draw_icon(c: &mut Canvas<'_>, icon: Icon, b: Bounds, color: u32, alpha: f32) {
	let (cx, cy) = b.center();
	let s = b.w.min(b.h) * 0.5;
	let t = (s * 0.21).clamp(1.2, 2.0);
	match icon {
		Icon::Home => {
			c.line(cx - s * 0.85, cy + s * 0.02, cx, cy - s * 0.78, t, color, alpha);
			c.line(cx, cy - s * 0.78, cx + s * 0.85, cy + s * 0.02, t, color, alpha);
			c.line(cx - s * 0.56, cy - s * 0.05, cx - s * 0.56, cy + s * 0.75, t, color, alpha);
			c.line(cx + s * 0.56, cy - s * 0.05, cx + s * 0.56, cy + s * 0.75, t, color, alpha);
			c.line(cx - s * 0.56, cy + s * 0.75, cx + s * 0.56, cy + s * 0.75, t, color, alpha);
		}
		Icon::Flow => {
			c.rect_alpha(area(cx - s * 0.88, cy - s * 0.62, s * 0.64, s * 0.52), 2.0, color, alpha, t);
			c.rect_alpha(area(cx + s * 0.24, cy + s * 0.10, s * 0.64, s * 0.52), 2.0, color, alpha, t);
			c.line(cx - s * 0.24, cy - s * 0.36, cx + s * 0.04, cy - s * 0.36, t, color, alpha);
			c.line(cx + s * 0.04, cy - s * 0.36, cx + s * 0.04, cy + s * 0.36, t, color, alpha);
			c.line(cx + s * 0.04, cy + s * 0.36, cx + s * 0.24, cy + s * 0.36, t, color, alpha);
			c.circle(cx - s * 0.24, cy - s * 0.36, s * 0.12, color, alpha, 0.);
			c.circle(cx + s * 0.24, cy + s * 0.36, s * 0.12, color, alpha, 0.);
		}
		Icon::Modes => {
			for (dx, dy, r) in [(-0.42, -0.42, 0.32), (0.42, -0.42, 0.32), (-0.42, 0.42, 0.32), (0.42, 0.42, 0.32)] {
				c.circle(cx + s * dx, cy + s * dy, s * r, color, alpha, t);
			}
			c.circle(cx - s * 0.42, cy - s * 0.42, s * 0.14, color, alpha, 0.);
		}
		Icon::Link => {
			c.circle(cx - s * 0.32, cy + s * 0.24, s * 0.42, color, alpha, t);
			c.circle(cx + s * 0.32, cy - s * 0.24, s * 0.42, color, alpha, t);
			c.line(cx - s * 0.16, cy + s * 0.12, cx + s * 0.16, cy - s * 0.12, t, color, alpha);
		}
		Icon::Terminal => {
			c.rect_alpha(area(cx - s * 0.88, cy - s * 0.7, s * 1.76, s * 1.4), 3., color, alpha, t);
			c.line(cx - s * 0.48, cy - s * 0.25, cx - s * 0.14, cy, t, color, alpha);
			c.line(cx - s * 0.14, cy, cx - s * 0.48, cy + s * 0.25, t, color, alpha);
			c.line(cx + s * 0.06, cy + s * 0.26, cx + s * 0.48, cy + s * 0.26, t, color, alpha);
		}
		Icon::Settings => {
			c.circle(cx, cy, s * 0.56, color, alpha, t);
			c.circle(cx, cy, s * 0.22, color, alpha, 0.);
			for i in 0..8 {
				let ang = (i as f32) * std::f32::consts::FRAC_PI_4;
				c.line(
					cx + ang.cos() * s * 0.66,
					cy + ang.sin() * s * 0.66,
					cx + ang.cos() * s * 0.88,
					cy + ang.sin() * s * 0.88,
					t * 1.05,
					color,
					alpha,
				);
			}
		}
		Icon::Play => {
			let x0 = cx - s * 0.46;
			let x1 = cx + s * 0.66;
			for i in 0..10 {
				let u = i as f32 / 9.0;
				let px = x0 + (x1 - x0) * u;
				let h = s * 0.68 * (1. - u);
				c.line(px, cy - h, px, cy + h, 1.8, color, alpha);
			}
		}
		Icon::Square => {
			c.rect_alpha(area(cx - s * 0.5, cy - s * 0.5, s, s), 2.5, color, alpha, 0.);
		}
		Icon::Pause => {
			c.rect_alpha(area(cx - s * 0.48, cy - s * 0.62, s * 0.32, s * 1.24), 1.5, color, alpha, 0.);
			c.rect_alpha(area(cx + s * 0.16, cy - s * 0.62, s * 0.32, s * 1.24), 1.5, color, alpha, 0.);
		}
		Icon::Refresh => {
			c.circle(cx, cy, s * 0.64, color, alpha, t);
			c.line(cx + s * 0.42, cy - s * 0.58, cx + s * 0.66, cy - s * 0.16, t, color, alpha);
			c.line(cx + s * 0.66, cy - s * 0.16, cx + s * 0.22, cy - s * 0.14, t, color, alpha);
		}
		Icon::Save => {
			c.rect_alpha(area(cx - s * 0.72, cy - s * 0.72, s * 1.44, s * 1.44), 2.2, color, alpha, t);
			c.rect_alpha(area(cx - s * 0.38, cy - s * 0.72, s * 0.76, s * 0.48), 1.0, color, alpha, t);
			c.rect_alpha(area(cx - s * 0.42, cy + s * 0.12, s * 0.84, s * 0.58), 1.0, color, alpha, t);
		}
		Icon::Undo => {
			c.line(cx - s * 0.68, cy - s * 0.08, cx + s * 0.34, cy - s * 0.08, t, color, alpha);
			c.line(cx + s * 0.34, cy - s * 0.08, cx + s * 0.64, cy + s * 0.22, t, color, alpha);
			c.line(cx + s * 0.64, cy + s * 0.22, cx + s * 0.34, cy + s * 0.52, t, color, alpha);
			c.line(cx - s * 0.68, cy - s * 0.08, cx - s * 0.32, cy - s * 0.44, t, color, alpha);
			c.line(cx - s * 0.68, cy - s * 0.08, cx - s * 0.32, cy + s * 0.28, t, color, alpha);
		}
		Icon::Redo => {
			c.line(cx + s * 0.68, cy - s * 0.08, cx - s * 0.34, cy - s * 0.08, t, color, alpha);
			c.line(cx - s * 0.34, cy - s * 0.08, cx - s * 0.64, cy + s * 0.22, t, color, alpha);
			c.line(cx - s * 0.64, cy + s * 0.22, cx - s * 0.34, cy + s * 0.52, t, color, alpha);
			c.line(cx + s * 0.68, cy - s * 0.08, cx + s * 0.32, cy - s * 0.44, t, color, alpha);
			c.line(cx + s * 0.68, cy - s * 0.08, cx + s * 0.32, cy + s * 0.28, t, color, alpha);
		}
		Icon::Folder => {
			c.rect_alpha(area(cx - s * 0.84, cy - s * 0.44, s * 1.68, s * 1.12), 2.5, color, alpha, t);
			c.line(cx - s * 0.84, cy - s * 0.44, cx - s * 0.16, cy - s * 0.44, t, color, alpha);
			c.line(cx - s * 0.16, cy - s * 0.44, cx + s * 0.04, cy - s * 0.66, t, color, alpha);
			c.line(cx - s * 0.84, cy - s * 0.66, cx + s * 0.04, cy - s * 0.66, t, color, alpha);
		}
		Icon::Globe => {
			c.circle(cx, cy, s * 0.74, color, alpha, t);
			c.line(cx - s * 0.74, cy, cx + s * 0.74, cy, t * 0.85, color, alpha);
			c.line(cx, cy - s * 0.74, cx, cy + s * 0.74, t * 0.85, color, alpha);
		}
		Icon::Moon => {
			c.circle(cx, cy, s * 0.68, color, alpha, t * 1.1);
			c.circle(cx + s * 0.28, cy - s * 0.22, s * 0.52, color, alpha * 0.18, 0.);
			c.circle(cx - s * 0.18, cy + s * 0.12, s * 0.14, color, alpha, 0.);
		}
		Icon::Sun => {
			c.circle(cx, cy, s * 0.44, color, alpha, t);
			for i in 0..8 {
				let ang = (i as f32) * std::f32::consts::FRAC_PI_4;
				c.line(
					cx + ang.cos() * s * 0.66,
					cy + ang.sin() * s * 0.66,
					cx + ang.cos() * s * 0.90,
					cy + ang.sin() * s * 0.90,
					t,
					color,
					alpha,
				);
			}
		}
		Icon::Eclipse => {
			c.circle(cx, cy, s * 0.68, color, alpha, t * 1.15);
			c.circle(cx + s * 0.20, cy - s * 0.10, s * 0.46, color, alpha * 0.25, 0.);
		}
		Icon::Package => {
			c.rect_alpha(area(cx - s * 0.72, cy - s * 0.66, s * 1.44, s * 1.32), 2.8, color, alpha, t);
			c.line(cx - s * 0.72, cy - s * 0.16, cx + s * 0.72, cy - s * 0.16, t * 0.9, color, alpha);
			c.line(cx, cy - s * 0.66, cx, cy - s * 0.16, t * 0.9, color, alpha);
		}
		Icon::Sparkle => {
			c.line(cx, cy - s * 0.78, cx, cy + s * 0.78, t, color, alpha);
			c.line(cx - s * 0.78, cy, cx + s * 0.78, cy, t, color, alpha);
			c.circle(cx, cy, s * 0.20, color, alpha, 0.);
		}
		Icon::Book => {
			c.rect_alpha(area(cx - s * 0.72, cy - s * 0.72, s * 1.44, s * 1.44), 2.5, color, alpha, t);
			c.line(cx - s * 0.35, cy - s * 0.32, cx + s * 0.38, cy - s * 0.32, t * 0.9, color, alpha);
			c.line(cx - s * 0.35, cy, cx + s * 0.38, cy, t * 0.9, color, alpha);
			c.line(cx - s * 0.35, cy + s * 0.32, cx + s * 0.16, cy + s * 0.32, t * 0.9, color, alpha);
		}
		Icon::Search => {
			c.circle(cx - s * 0.14, cy - s * 0.14, s * 0.52, color, alpha, t);
			c.line(cx + s * 0.24, cy + s * 0.24, cx + s * 0.78, cy + s * 0.78, t * 1.15, color, alpha);
		}
		Icon::Pulse => {
			c.line(cx - s * 0.85, cy, cx - s * 0.42, cy, t, color, alpha);
			c.line(cx - s * 0.42, cy, cx - s * 0.18, cy - s * 0.65, t, color, alpha);
			c.line(cx - s * 0.18, cy - s * 0.65, cx + s * 0.18, cy + s * 0.65, t, color, alpha);
			c.line(cx + s * 0.18, cy + s * 0.65, cx + s * 0.42, cy, t, color, alpha);
			c.line(cx + s * 0.42, cy, cx + s * 0.85, cy, t, color, alpha);
		}
	}
}

/// Draw the U.N. Connect brand artwork inside a rounded dark contrasting tile so Mint Teal
/// stays crisp and unmistakable on both dark and light (`白夜`) themes.
pub fn draw_brand_tile(c: &mut Canvas<'_>, rect: Bounds, pal: &ResolvedPalette, brand: Option<&BrandArt>) {
	let backing = if pal.is_dark {
		mix_rgb(pal.sidebar, 0x000000, 0.35)
	} else {
		mix_rgb(pal.text, pal.key_primary, 0.16)
	};
	c.rect_alpha(rect, rect.w * 0.24, backing, 1.0, 0.0);
	c.rect_alpha(rect, rect.w * 0.24, pal.key_primary, 0.45, 1.2);
	if let Some(art) = brand {
		let pad = (rect.w * 0.12).max(2.0);
		let _ = c.blit_rgba(
			&art.rgba,
			art.width,
			art.height,
			area(rect.x + pad, rect.y + pad, rect.w - pad * 2., rect.h - pad * 2.),
			255,
		);
	} else {
		draw_icon(c, Icon::Flow, area(rect.x + 6., rect.y + 6., rect.w - 12., rect.h - 12.), pal.key_primary, 1.0);
	}
}
