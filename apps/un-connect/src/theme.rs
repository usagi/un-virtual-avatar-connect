//! UNArtDesign 1.2 + Decision 012 richness tiers + U.N. Connect Mint Teal palette system.
//!
//! Tri-polar theme separation across all three base themes:
//! - `金環蝕` (Annular Eclipse): Observatory Dark (cool deep navy + sharp annular gold)
//! - `月蝕` (Lunar Eclipse): Signature / Sapporo Night soul (cyan starlight + rose nebula + moonlight)
//! - `白夜` (Midnight Sun): Pure Subarctic Sunlight (warm ivory + apricot + sky blue, zero purple cast)

use un_artdesign_theme::Theme as ArtTheme;
pub use un_artdesign_theme::{Atmosphere, DialogCraft, GoldKey, Richness, SurfaceCraft};
use unuit_ui::software::mix_rgb;

/// User-selectable appearance preference persisted in `un-connect-ui.toml`.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum ThemePreference {
	#[default]
	System,
	AnnularEclipse,
	MidnightSun,
	LunarEclipse,
	Unknown(String),
}

impl ThemePreference {
	pub fn from_stored(raw: Option<&str>) -> Self {
		match raw.map(str::trim) {
			None | Some("") | Some("system") => Self::System,
			Some("annular-eclipse") | Some("dark") => Self::AnnularEclipse,
			Some("midnight-sun") | Some("light") => Self::MidnightSun,
			Some("lunar-eclipse") => Self::LunarEclipse,
			Some(other) => Self::Unknown(other.to_string()),
		}
	}

	pub fn as_key(&self) -> &str {
		match self {
			Self::System => "system",
			Self::AnnularEclipse => "annular-eclipse",
			Self::MidnightSun => "midnight-sun",
			Self::LunarEclipse => "lunar-eclipse",
			Self::Unknown(raw) => raw.as_str(),
		}
	}

	pub fn resolve(&self, os_dark: Option<bool>) -> ThemeId {
		match self {
			Self::AnnularEclipse => ThemeId::AnnularEclipse,
			Self::MidnightSun => ThemeId::MidnightSun,
			Self::LunarEclipse => ThemeId::LunarEclipse,
			Self::System | Self::Unknown(_) => match os_dark {
				Some(false) => ThemeId::MidnightSun,
				Some(true) | None => ThemeId::AnnularEclipse,
			},
		}
	}
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ThemeId {
	AnnularEclipse,
	MidnightSun,
	LunarEclipse,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct AppKeyColor {
	pub primary: u32,
	pub bright: u32,
	pub cute: u32,
}

impl AppKeyColor {
	/// U.N. Connect: Mint Teal paired with pink sparkle accent.
	pub const UN_CONNECT: Self = Self {
		primary: 0x8dd9cd,
		bright: 0x2fd4bf,
		cute: 0xff75b7,
	};
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ResolvedPalette {
	pub id: ThemeId,
	pub is_dark: bool,
	pub richness: Richness,
	pub atmo: Atmosphere,
	pub gold_key: GoldKey,
	pub craft: SurfaceCraft,
	pub dialog: DialogCraft,
	pub status_bg: u32,

	pub bg: u32,
	pub bg_top_glow: u32,
	pub sidebar: u32,
	pub sidebar_border: u32,
	pub card: u32,
	pub card_elevated: u32,
	pub card_hover: u32,
	pub card_selected: u32,
	pub input_bg: u32,
	pub divider: u32,
	pub border: u32,
	pub border_focus: u32,

	pub text: u32,
	pub text_secondary: u32,
	pub text_muted: u32,

	pub key_primary: u32,
	pub key_bright: u32,
	pub key_soft: u32,
	pub key_cool: u32,
	pub on_key: u32,
	pub gold: u32,
	pub lilac: u32,
	pub cute_sparkle: u32,

	pub hero_start: u32,
	pub hero_end: u32,
	pub sky_top: u32,
	pub sky_bottom: u32,
	pub ridge_far: u32,
	pub ridge_near: u32,
	pub orb_color: u32,

	pub live: u32,
	pub live_bg: u32,
	pub warning: u32,
	pub warning_bg: u32,
	pub danger: u32,
	pub danger_bg: u32,
}

impl ResolvedPalette {
	pub fn build(id: ThemeId, key: AppKeyColor, richness: Richness) -> Self {
		let is_rich = richness == Richness::UnRich;
		match id {
			ThemeId::AnnularEclipse => {
				let art = ArtTheme::AnnularEclipse;
				let s = art.base();
				let gold = art.gold();
				let atmo = art.atmosphere();
				let gold_key = art.gold_key();
				let craft = art.craft();
				let dialog = art.dialog();
				let bg = if is_rich { atmo.base } else { s.surface };
				let sidebar = mix_rgb(bg, 0x000000, 0.24);
				let card = if is_rich { craft.panel } else { mix_rgb(bg, s.boundary, 0.12) };
				let card_elevated = if is_rich { craft.panel_raised } else { mix_rgb(bg, s.boundary, 0.19) };
				let key_primary = mix_rgb(key.primary, 0x6ce5d6, 0.22);
				let key_bright = key.bright;
				Self {
					id,
					is_dark: true,
					richness,
					atmo,
					gold_key,
					craft,
					dialog,
					status_bg: mix_rgb(card, s.text, 0.08),
					bg,
					bg_top_glow: mix_rgb(bg, atmo.glow_a, 0.42),
					sidebar,
					sidebar_border: if is_rich { craft.edge } else { mix_rgb(bg, s.boundary, 0.27) },
					card,
					card_elevated,
					card_hover: mix_rgb(card_elevated, atmo.glow_a, 0.22),
					card_selected: if is_rich { craft.selection_fill } else { mix_rgb(card_elevated, key_primary, 0.22) },
					input_bg: mix_rgb(bg, 0x000000, 0.20),
					divider: if is_rich { mix_rgb(craft.edge, atmo.header_hairline, 0.22) } else { mix_rgb(bg, s.boundary, 0.25) },
					border: if is_rich { craft.edge } else { mix_rgb(bg, s.boundary, 0.32) },
					border_focus: gold,
					text: s.text,
					text_secondary: s.secondary,
					text_muted: s.boundary,
					key_primary,
					key_bright,
					key_soft: mix_rgb(bg, key_primary, 0.18),
					key_cool: mix_rgb(atmo.glow_a, key_primary, 0.42),
					on_key: mix_rgb(bg, 0x000000, 0.30),
					gold,
					lilac: s.focus,
					cute_sparkle: mix_rgb(key.cute, 0xffb3d6, 0.22),
					hero_start: mix_rgb(card_elevated, atmo.glow_a, 0.32),
					hero_end: mix_rgb(card, atmo.glow_c, 0.20),
					sky_top: sidebar,
					sky_bottom: mix_rgb(card, atmo.glow_a, 0.24),
					ridge_far: mix_rgb(card_elevated, atmo.glow_b, 0.25),
					ridge_near: mix_rgb(bg, 0x000000, 0.34),
					orb_color: gold,
					live: 0x86bc96,
					live_bg: mix_rgb(bg, 0x86bc96, 0.14),
					warning: 0xffc66d,
					warning_bg: mix_rgb(bg, 0xffc66d, 0.18),
					danger: 0xff7582,
					danger_bg: mix_rgb(bg, 0xff7582, 0.18),
				}
			}
			ThemeId::MidnightSun => {
				let art = ArtTheme::MidnightSun;
				let s = art.base();
				let atmo = art.atmosphere();
				let gold_key = art.gold_key();
				let craft = art.craft();
				let dialog = art.dialog();
				let accent_warm = craft.selection_bar;
				let bg = if is_rich { atmo.base } else { s.surface };
				// Keep Midnight Sun pure sunlit ivory / sky / apricot with zero purple cast.
				let sidebar = mix_rgb(bg, craft.edge, 0.22);
				let card = if is_rich { craft.panel } else { mix_rgb(bg, 0xffffff, 0.85) };
				let card_elevated = if is_rich { craft.panel_raised } else { mix_rgb(bg, 0xffffff, 0.52) };
				let key_primary = 0x17675d;
				let key_bright = 0x0f766e;
				Self {
					id,
					is_dark: false,
					richness,
					atmo,
					gold_key,
					craft,
					dialog,
					status_bg: mix_rgb(card, s.text, 0.05),
					bg,
					bg_top_glow: mix_rgb(bg, atmo.glow_a, 0.30),
					sidebar,
					sidebar_border: craft.edge,
					card,
					card_elevated,
					card_hover: mix_rgb(bg, atmo.glow_a, 0.22),
					card_selected: if is_rich { craft.selection_fill } else { mix_rgb(card, atmo.glow_a, 0.28) },
					input_bg: mix_rgb(bg, 0xffffff, 0.72),
					divider: craft.edge,
					border: craft.edge,
					border_focus: accent_warm,
					text: s.text,
					text_secondary: mix_rgb(s.secondary, s.text, 0.16),
					text_muted: mix_rgb(s.text, craft.edge, 0.52),
					key_primary,
					key_bright,
					key_soft: mix_rgb(bg, atmo.glow_b, 0.28),
					key_cool: 0x2b5f8a,
					on_key: 0xffffff,
					gold: accent_warm,
					lilac: accent_warm, // Warm bronze-amber (zero purple cast in Midnight Sun)
					cute_sparkle: 0xc2543a, // Warm coral-apricot sparkle
					hero_start: mix_rgb(card, atmo.glow_a, 0.34),
					hero_end: mix_rgb(card, atmo.glow_b, 0.32),
					sky_top: mix_rgb(sidebar, atmo.glow_b, 0.22),
					sky_bottom: mix_rgb(bg, atmo.glow_a, 0.28),
					ridge_far: mix_rgb(bg, atmo.glow_b, 0.36),
					ridge_near: mix_rgb(bg, craft.edge, 0.50),
					orb_color: gold_key.face_bottom,
					live: 0x3d7a4c,
					live_bg: mix_rgb(bg, 0x3d7a4c, 0.12),
					warning: 0x9b5a00,
					warning_bg: mix_rgb(bg, atmo.glow_a, 0.46),
					danger: 0xbe2b41,
					danger_bg: mix_rgb(bg, 0xff7582, 0.22),
				}
			}
			ThemeId::LunarEclipse => {
				let art = ArtTheme::LunarEclipse;
				let s = art.base();
				let detail = art.detail();
				let gold = art.gold();
				let atmo = art.atmosphere();
				let gold_key = art.gold_key();
				let craft = art.craft();
				let dialog = art.dialog();
				let bg = if is_rich { atmo.base } else { s.surface };
				let sidebar = mix_rgb(bg, 0x000000, 0.24);
				let card = if is_rich { craft.panel } else { mix_rgb(bg, s.boundary, 0.14) };
				let card_elevated = if is_rich { craft.panel_raised } else { mix_rgb(bg, s.boundary, 0.22) };
				let key_primary = mix_rgb(key.primary, 0xb6e8df, 0.20);
				let key_bright = 0x5eead4;
				Self {
					id,
					is_dark: true,
					richness,
					atmo,
					gold_key,
					craft,
					dialog,
					status_bg: mix_rgb(card, detail.surface, 0.08),
					bg,
					bg_top_glow: mix_rgb(bg, atmo.glow_a, 0.36),
					sidebar,
					sidebar_border: if is_rich { craft.edge } else { mix_rgb(bg, s.boundary, 0.25) },
					card,
					card_elevated,
					card_hover: mix_rgb(card_elevated, atmo.glow_b, 0.20),
					card_selected: if is_rich { craft.selection_fill } else { mix_rgb(card_elevated, key_primary, 0.22) },
					input_bg: mix_rgb(bg, 0x000000, 0.18),
					divider: if is_rich { mix_rgb(craft.edge, atmo.header_hairline, 0.24) } else { mix_rgb(bg, s.boundary, 0.26) },
					border: if is_rich { craft.edge } else { mix_rgb(bg, s.boundary, 0.36) },
					border_focus: gold,
					text: detail.surface,
					text_secondary: s.secondary,
					text_muted: s.boundary,
					key_primary,
					key_bright,
					key_soft: mix_rgb(bg, key_primary, 0.20),
					key_cool: s.focus,
					on_key: mix_rgb(bg, 0x000000, 0.32),
					gold,
					lilac: s.focus,
					cute_sparkle: mix_rgb(atmo.glow_b, key.cute, 0.52),
					hero_start: mix_rgb(card_elevated, atmo.glow_a, 0.30),
					hero_end: mix_rgb(card, atmo.glow_b, 0.28),
					sky_top: sidebar,
					sky_bottom: mix_rgb(bg, atmo.glow_a, 0.22),
					ridge_far: mix_rgb(card_elevated, atmo.glow_b, 0.22),
					ridge_near: mix_rgb(bg, 0x000000, 0.36),
					orb_color: mix_rgb(gold, detail.surface, 0.35),
					live: 0x8ec497,
					live_bg: mix_rgb(bg, 0x8ec497, 0.14),
					warning: 0xffcf70,
					warning_bg: mix_rgb(bg, 0xffcf70, 0.18),
					danger: 0xff8598,
					danger_bg: mix_rgb(bg, 0xff8598, 0.18),
				}
			}
		}
	}
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn builds_all_three_themes() {
		let a = ResolvedPalette::build(ThemeId::AnnularEclipse, AppKeyColor::UN_CONNECT, Richness::UnRich);
		let m = ResolvedPalette::build(ThemeId::MidnightSun, AppKeyColor::UN_CONNECT, Richness::UnRich);
		let l = ResolvedPalette::build(ThemeId::LunarEclipse, AppKeyColor::UN_CONNECT, Richness::UnRich);
		assert!(a.is_dark && !m.is_dark && l.is_dark);
		if ArtTheme::AnnularEclipse.base().surface != ArtTheme::LunarEclipse.base().surface {
			assert_ne!(a.bg, l.bg);
			assert_ne!(a.atmo.glow_a, l.atmo.glow_a);
		}
		assert_ne!(a.bg, m.bg);
		assert_eq!(a.bg, a.atmo.base);
		assert_eq!(m.bg, m.atmo.base);
		assert_eq!(l.bg, l.atmo.base);
	}
}
