//! Public input/layout tests only. No official palette or artwork.
use unuit::theme::{Surface, builtin};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Richness {
 UnuitDefault,
 UnSimple,
 UnMiddle,
 #[default]
 UnRich,
}

impl Richness {
 pub fn from_key(key: &str) -> Option<Self> {
  Some(match key {
   "unuit-default" => Self::UnuitDefault,
   "un-simple" => Self::UnSimple,
   "un-middle" => Self::UnMiddle,
   "un-rich" => Self::UnRich,
   _ => return None,
  })
 }

 pub const fn key(self) -> &'static str {
  match self {
   Self::UnuitDefault => "unuit-default",
   Self::UnSimple => "un-simple",
   Self::UnMiddle => "un-middle",
   Self::UnRich => "un-rich",
  }
 }

 pub const fn next_first_party(self) -> Self {
  match self {
   Self::UnuitDefault => Self::UnSimple,
   Self::UnSimple => Self::UnMiddle,
   Self::UnMiddle => Self::UnRich,
   Self::UnRich => Self::UnSimple,
  }
 }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Atmosphere {
 pub base: u32,
 pub glow_a: u32,
 pub glow_b: u32,
 pub glow_c: u32,
 pub glow_strength: u8,
 pub header_hairline: u32,
 pub hatch: u32,
 pub star: u32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct GoldKey {
 pub socket: u32,
 pub face_top: u32,
 pub face_bottom: u32,
 pub specular: u32,
 pub bevel: u32,
 pub tick: u32,
 pub ink: u32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SurfaceCraft {
 pub panel: u32,
 pub panel_raised: u32,
 pub panel_alpha: u8,
 pub edge: u32,
 pub edge_highlight: u32,
 pub selection_bar: u32,
 pub selection_fill: u32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DialogCraft {
 pub panel: u32,
 pub border: u32,
 pub backdrop: u32,
 pub backdrop_alpha: u8,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Theme {
 #[default]
 LunarEclipse,
 AnnularEclipse,
 MidnightSun,
}

impl Theme {
 pub const fn base(self) -> Surface {
  match self {
   Self::MidnightSun => builtin::LIGHT,
   _ => builtin::DARK,
  }
 }

 pub const fn detail(self) -> Surface {
  self.base()
 }

 pub const fn gold(self) -> u32 {
  self.base().primary
 }

 pub const fn atmosphere(self) -> Atmosphere {
  let s = self.base();
  Atmosphere {
   base: s.surface,
   glow_a: s.focus,
   glow_b: s.primary,
   glow_c: s.boundary,
   glow_strength: 24,
   header_hairline: s.boundary,
   hatch: s.boundary,
   star: s.primary,
  }
 }

 pub const fn gold_key(self) -> GoldKey {
  let s = self.base();
  GoldKey {
   socket: s.boundary,
   face_top: s.primary,
   face_bottom: s.primary,
   specular: s.on_primary,
   bevel: s.boundary,
   tick: s.on_primary,
   ink: s.on_primary,
  }
 }

 pub const fn craft(self) -> SurfaceCraft {
  let s = self.base();
  SurfaceCraft {
   panel: s.surface,
   panel_raised: s.surface,
   panel_alpha: 255,
   edge: s.boundary,
   edge_highlight: s.boundary,
   selection_bar: s.primary,
   selection_fill: s.surface,
  }
 }

 pub const fn dialog(self) -> DialogCraft {
  let s = self.base();
  DialogCraft {
   panel: s.surface,
   border: s.boundary,
   backdrop: s.text,
   backdrop_alpha: 120,
  }
 }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Scheme {
 Light,
 Dark,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Preference {
 Explicit(Theme),
 System,
}

impl Preference {
 pub fn from_daily_key(value: Option<&str>) -> Option<Self> {
  [
   Self::System,
   Self::Explicit(Theme::LunarEclipse),
   Self::Explicit(Theme::AnnularEclipse),
   Self::Explicit(Theme::MidnightSun),
  ]
  .into_iter()
  .find(|p| p.key() == value.unwrap_or("system"))
 }

 pub const fn key(self) -> &'static str {
  match self {
   Self::System => "system",
   Self::Explicit(Theme::LunarEclipse) => "lunar-eclipse",
   Self::Explicit(Theme::AnnularEclipse) => "annular-eclipse",
   Self::Explicit(Theme::MidnightSun) => "midnight-sun",
  }
 }

 pub fn resolve_daily(self, os: Option<Scheme>, previous: Option<Theme>) -> Theme {
  match (self, os, previous) {
   (Self::Explicit(t), _, _) => t,
   (_, Some(Scheme::Light), _) | (_, None, Some(Theme::MidnightSun)) => Theme::MidnightSun,
   _ => Theme::AnnularEclipse,
  }
 }
}
