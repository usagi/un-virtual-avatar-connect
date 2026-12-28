//! 「できること」「つなぐ相手」「設定」— 左で選び、右で中身と次の一手を見る、共通の形。
//!
//! 見出しは画面の問いへの答え、左は状態つきの一覧、右は選んだ1つだけ。
//! 保存していない変更がある間は、右の下端に保存の帯を固定する。

mod home;
mod prep;
mod recap;
pub(super) use home::home;
pub(super) use prep::prepare;
pub(super) use recap::recap;

use super::{Painter, area, intersect, live};
use crate::i18n::Msg;
use crate::mic::MicStage;
use crate::recipes::{PROFILE_TEMPLATES, RECIPES, RecipeEntry, TrialMode, TwitchTrialKind};
use crate::score::Lane;
use crate::setup::{Importing, KeyChoice, SERVICES, OWN, OwnModels, PlanAct, PlanState};
use crate::stage::{ACCENTS, LINES_BACKS, LINES_PLACES, LINES_SIZES, Look, PLACES, SECONDS, STYLES, StageAct, VOLUMES, paint};
use crate::state::{Action, Can, Dot, FieldId, GESTURES, LogFilter, ON_CLOSE, Partner, Pref, ThemeOption};
use crate::theme::{AppKeyColor, ResolvedPalette, ThemeId, ThemePreference};
use unuit::Bounds;

const MARGIN: f32 = 32.0;
const ROW: f32 = 54.0;

struct Page {
	list: Bounds,
	detail: Bounds,
}

fn open(pt: &mut Painter<'_>, body: Bounds, title: &str, sub: &str) -> Page {
	live::draw_heading(pt, body, title, sub);
	let top = body.y + 108.0;
	let height = (body.bottom() - top - 16.0).max(120.0);
	let list_w = if body.w >= 1180.0 { 330.0 } else { 270.0 };
	let list = area(MARGIN, top, list_w, height);
	let x = list.right() + 34.0;
	pt.rect(area(list.right() + 16.0, top, 1.0, height), 0.0, pt.p.border, 0.55, 0.0);
	Page { list, detail: area(x, top, body.right() - MARGIN - x, height) }
}

enum Item<'a> {
	Head(&'a str),
	Row { action: Action, on: bool, dot: Option<Dot>, title: String, note: String },
}

fn list(pt: &mut Painter<'_>, b: Bounds, items: &[Item<'_>]) {
	pt.list_rect = Some(b);
	let start = b.y - pt.state.list_scroll();
	let mut y = start;
	pt.with_clip(b, |pt| {
		for item in items {
			match item {
				Item::Head(text) => {
					if y > start {
						y += 14.0;
					}
					pt.text(b.x + 14.0, y, b.w - 20.0, 26.0, 12.5, true, pt.p.text_muted, text);
					y += 30.0;
				}
				Item::Row { action, on, dot, title, note } => {
					let r = area(b.x, y, b.w - 6.0, ROW - 4.0);
					if *on {
						pt.rect(r, 12.0, pt.p.card_selected, 0.95, 0.0);
						pt.rect(area(r.x + 1.0, r.y + 13.0, 3.0, r.h - 26.0), 1.5, pt.p.text, 0.95, 0.0);
					} else if pt.state.hovered == Some(*action) {
						pt.rect(r, 12.0, pt.p.card_hover, 0.55, 0.0);
					}
					let mut x = r.x + 16.0;
					if let Some(dot) = dot {
						draw_dot(pt, x + 4.0, r.y + r.h * 0.5, *dot);
						x += 20.0;
					}
					let w = r.right() - x - 10.0;
					if note.is_empty() {
						pt.text(x, r.y, w, r.h, 14.0, *on, pt.p.text, title);
					} else {
						pt.text(x, r.y + 5.0, w, 21.0, 14.0, *on, pt.p.text, title);
						pt.text(x, r.y + 26.0, w, 18.0, 12.0, false, if *dot == Some(Dot::Need) { pt.p.warning } else { pt.p.text_muted }, note);
					}
					pt.hit(*action, r);
					y += ROW;
				}
			}
		}
	});
	pt.list_max = (y - start - b.h).max(0.0);
}

/// 色だけに頼らず、塗り・輪・三角でも見分けられるようにする。
fn draw_dot(pt: &mut Painter<'_>, x: f32, y: f32, dot: Dot) {
	match dot {
		Dot::Good => pt.circle(x, y, 4.2, pt.p.live, 1.0, 0.0),
		Dot::Off => pt.circle(x, y, 4.0, pt.p.text_muted, 1.0, 1.4),
		Dot::Need => {
			let c = pt.p.warning;
			pt.run_clipped(false, |k| k.polygon_alpha(&[[x, y - 5.4], [x + 5.6, y + 4.4], [x - 5.6, y + 4.4]], c, 1.0));
		}
	}
}

/// 右側を上から順に置いていく筆。
struct Pen<'p, 'a> {
	pt: &'p mut Painter<'a>,
	x: f32,
	y: f32,
	w: f32,
}

impl Pen<'_, '_> {
	fn gap(&mut self, h: f32) {
		self.y += h;
	}

	fn title(&mut self, text: &str) {
		self.pt.text(self.x, self.y, self.w, 32.0, 21.0, true, self.pt.p.text, text);
		self.y += 42.0;
	}

	fn head(&mut self, text: &str) {
		self.y += 18.0;
		self.pt.text(self.x, self.y, self.w, 24.0, 15.0, true, self.pt.p.text, text);
		self.y += 32.0;
	}

	fn para(&mut self, text: &str) {
		self.lines(text, 13.5, self.pt.p.text_secondary, 4);
		self.y += 8.0;
	}

	fn hint(&mut self, text: &str) {
		self.lines(text, 12.5, self.pt.p.text_muted, 3);
	}

	fn lines(&mut self, text: &str, size: f32, color: u32, max: usize) {
		let w = self.w.min(720.0);
		for line in self.pt.wrap(text, size, false, w, max) {
			self.pt.text(self.x, self.y, w, 22.0, size, false, color, &line);
			self.y += 22.0;
		}
		self.y += 6.0;
	}

	/// 状態つきの一文。
	fn state(&mut self, dot: Dot, text: &str) {
		draw_dot(self.pt, self.x + 5.0, self.y + 12.0, dot);
		let color = if dot == Dot::Need { self.pt.p.warning } else { self.pt.p.text };
		self.pt.text(self.x + 20.0, self.y, self.w - 20.0, 24.0, 14.0, false, color, text);
		self.y += 32.0;
	}

	/// いま効いている事を、見落とさない大きさで示す札。
	fn badge(&mut self, title: &str, note: &str) {
		let pt = &mut *self.pt;
		let b = area(self.x, self.y, (pt.text_w(title, 15.0, true).max(pt.text_w(note, 12.5, false)) + 74.0).min(self.w), 58.0);
		pt.rect(b, 12.0, pt.p.live_bg, 1.0, 0.0);
		pt.rect(b, 12.0, pt.p.live, 0.7, 1.2);
		let (cx, cy) = (b.x + 28.0, b.y + 29.0);
		pt.circle(cx, cy, 12.0, pt.p.live, 1.0, 0.0);
		let ink = pt.p.bg;
		pt.line(cx - 5.0, cy + 0.5, cx - 1.5, cy + 4.0, 2.2, ink, 1.0);
		pt.line(cx - 1.5, cy + 4.0, cx + 5.5, cy - 4.0, 2.2, ink, 1.0);
		let top = if note.is_empty() { 17.0 } else { 8.0 };
		pt.text(b.x + 52.0, b.y + top, b.w - 60.0, 24.0, 15.0, true, pt.p.text, title);
		pt.text(b.x + 52.0, b.y + 31.0, b.w - 60.0, 20.0, 12.5, false, pt.p.text_secondary, note);
		self.y += 72.0;
	}

	/// 横に並ぶボタン。先頭だけを金にできる。
	fn buttons(&mut self, items: &[(&str, Action, bool)]) {
		let mut x = self.x;
		for (label, action, gold) in items {
			let w = self.pt.text_w(label, if *gold { 14.0 } else { 13.0 }, true) + if *gold { 48.0 } else { 36.0 };
			if x + w > self.x + self.w && x > self.x {
				x = self.x;
				self.y += 54.0;
			}
			self.pt.key_button(area(x, self.y, w, 44.0), label, *action, *gold);
			x += w + 10.0;
		}
		self.y += 56.0;
	}

	/// 選ぶ部品。選択は印と太字で示し、金は使わない。
	fn choices(&mut self, items: &[(&str, Action, bool)]) {
		self.tinted(items, &[]);
	}

	/// 色を選ぶ部品。`tints` は、並びの同じ所に付ける色。
	fn tinted(&mut self, items: &[(&str, Action, bool)], tints: &[Option<u32>]) {
		let mut x = self.x;
		for (i, (label, action, on)) in items.iter().enumerate() {
			let w = self.pt.text_w(label, 13.0, *on) + 48.0;
			if x + w > self.x + self.w && x > self.x {
				x = self.x;
				self.y += 46.0;
			}
			let b = area(x, self.y, w, 38.0);
			let hot = self.pt.state.hovered == Some(*action);
			let fill = if *on { self.pt.p.card_selected } else { self.pt.p.card_elevated };
			self.pt.rect(b, 11.0, fill, if *on { 0.98 } else if hot { 0.8 } else { 0.35 }, 0.0);
			self.pt.rect(b, 11.0, if *on { self.pt.p.text_secondary } else { self.pt.p.border }, 0.9, 1.0);
			let (cx, cy) = (b.x + 17.0, b.y + 19.0);
			let ink = self.pt.p.text;
			if let Some(tint) = tints.get(i).copied().flatten() {
				self.pt.circle(cx, cy, if *on { 7.5 } else { 6.0 }, tint, 1.0, 0.0);
				self.pt.circle(cx, cy, if *on { 7.5 } else { 6.0 }, ink, if *on { 1.0 } else { 0.35 }, if *on { 1.8 } else { 1.0 });
			} else if *on {
				self.pt.line(cx - 4.0, cy, cx - 1.0, cy + 3.5, 1.7, ink, 1.0);
				self.pt.line(cx - 1.0, cy + 3.5, cx + 5.0, cy - 4.0, 1.7, ink, 1.0);
			} else {
				self.pt.circle(cx, cy, 4.2, self.pt.p.text_muted, 0.8, 1.2);
			}
			self.pt.text(b.x + 31.0, b.y, b.w - 34.0, 38.0, 13.0, *on, if *on { ink } else { self.pt.p.text_secondary }, label);
			self.pt.hit(*action, b);
			x += w + 8.0;
		}
		self.y += 50.0;
	}

	fn field(&mut self, x: f32, w: f32, label: &str, id: FieldId) {
		let s = self.pt.state;
		self.pt.text(x, self.y, w, 20.0, 12.5, true, self.pt.p.text_secondary, label);
		let b = area(x, self.y + 23.0, w, 40.0);
		let editing = s.active_field.as_ref().filter(|(active, _)| *active == id).map(|(_, field)| field);
		self.pt.rect(b, 10.0, self.pt.p.input_bg, 1.0, 0.0);
		self.pt.rect(b, 10.0, self.pt.p.border, 1.0, 1.0);
		if editing.is_some() {
			self.pt.draw_focus_ring(b, 10.0);
		}
		let inner = area(b.x + 14.0, b.y, b.w - 28.0, b.h);
		match editing {
			Some(field) => self.pt.edit_text(inner, 14.0, field),
			None => {
				let clip = self.pt.clip.map_or(inner, |outer| intersect(outer, inner));
				let color = self.pt.p.text;
				self.pt.with_clip(clip, |pt| pt.text(inner.x, inner.y, inner.w, inner.h, 14.0, false, color, &s.field_text(id)));
			}
		}
		self.pt.hit(Action::FocusField(id), b);
	}

	/// 横に最大3つ並ぶ入力欄。
	fn fields(&mut self, items: &[(&str, FieldId)]) {
		let gap = 16.0;
		let w = ((self.w.min(720.0) - gap * (items.len() - 1) as f32) / items.len() as f32).min(340.0);
		for (i, (label, id)) in items.iter().enumerate() {
			self.field(self.x + i as f32 * (w + gap), w, label, *id);
		}
		self.y += 76.0;
	}

	fn switch(&mut self, label: &str, note: &str, on: bool, action: Action) {
		let b = area(self.x, self.y, self.w.min(720.0), 52.0);
		if self.pt.state.hovered == Some(action) {
			self.pt.rect(b, 12.0, self.pt.p.card_hover, 0.4, 0.0);
		}
		let track = area(b.x + 4.0, b.y + 14.0, 42.0, 24.0);
		let p = self.pt.p;
		self.pt.rect(track, 12.0, if on { p.live } else { p.input_bg }, 1.0, 0.0);
		self.pt.rect(track, 12.0, if on { p.live } else { p.text_muted }, 1.0, 1.2);
		let knob = if on { track.right() - 12.0 } else { track.x + 12.0 };
		self.pt.circle(knob, track.y + 12.0, 8.0, if on { p.bg } else { p.text_muted }, 1.0, 0.0);
		self.pt.text(b.x + 60.0, b.y + 4.0, b.w - 66.0, 22.0, 14.0, true, p.text, label);
		self.pt.text(b.x + 60.0, b.y + 26.0, b.w - 66.0, 20.0, 12.5, false, p.text_muted, note);
		self.pt.hit(action, b);
		self.y += 60.0;
	}

	/// 読むだけの値。必要なら写すボタンを添える。
	fn fact(&mut self, label: &str, value: &str, copy: Option<Action>) {
		self.pt.text(self.x, self.y, 150.0, 34.0, 13.0, false, self.pt.p.text_muted, label);
		let max = self.w.min(720.0) - 150.0 - if copy.is_some() { 90.0 } else { 0.0 };
		let w = self.pt.text_w(value, 13.5, false).min(max);
		self.pt.text(self.x + 150.0, self.y, max, 34.0, 13.5, false, self.pt.p.text, value);
		if let Some(action) = copy {
			let label = self.pt.state.tr(Msg::ActionCopy);
			let bw = self.pt.text_w(label, 13.0, true) + 28.0;
			self.pt.key_button(area(self.x + 150.0 + w + 14.0, self.y, bw, 34.0), label, action, false);
		}
		self.y += 42.0;
	}
}

/// 右側を描き、余った長さ(スクロールできる量)を返す。
fn detail(pt: &mut Painter<'_>, b: Bounds, draw: impl FnOnce(&mut Pen<'_, '_>)) -> f32 {
	pt.detail_rect = Some(b);
	let scroll = pt.state.current_scroll();
	// 輪郭の枠が切れないよう、少し内側から描く。
	pt.with_clip(area(b.x - 8.0, b.y - 4.0, b.w + 14.0, b.h + 4.0), |pt| {
		let mut pen = Pen { pt, x: b.x, y: b.y + 2.0 - scroll, w: b.w };
		draw(&mut pen);
		(pen.y + scroll - b.bottom()).max(0.0)
	})
}

/// 保存の帯。右側の下端に固定し、中身と重ならないよう残りの領域を返す。
fn save_bar(pt: &mut Painter<'_>, b: Bounds, note: &str, save: Option<(&str, Action)>, revert: Option<Action>) -> Bounds {
	let bar = area(b.x, b.bottom() - 60.0, b.w, 60.0);
	pt.rect(bar, 14.0, pt.p.card_elevated, 0.96, 0.0);
	pt.rect(bar, 14.0, pt.p.border, 0.9, 1.0);
	let mut x = bar.right() - 8.0;
	if let Some((label, action)) = save {
		let w = pt.text_w(label, 14.0, true) + 48.0;
		x -= w;
		pt.key_button(area(x, bar.y + 8.0, w, 44.0), label, action, true);
		x -= 10.0;
	}
	if let Some(action) = revert {
		let label = pt.state.tr(Msg::ActionRevert);
		let w = pt.text_w(label, 13.0, true) + 36.0;
		x -= w;
		pt.key_button(area(x, bar.y + 8.0, w, 44.0), label, action, false);
	}
	pt.text(bar.x + 18.0, bar.y, x - bar.x - 28.0, 60.0, 13.5, false, pt.p.text, note);
	area(b.x, b.y, b.w, b.h - 72.0)
}

// ───────── つなぐ相手 ─────────

pub(super) fn partners(pt: &mut Painter<'_>, body: Bounds) -> f32 {
	let s = pt.state;
	let (title, sub) = s.partners_answer();
	let page = open(pt, body, &title, &sub);
	let current = s.current_partner();
	let rows: Vec<Item<'_>> = s
		.partners()
		.into_iter()
		.map(|partner| {
			let (dot, note) = s.partner_state(partner);
			Item::Row { action: Action::SelectPartner(partner), on: partner == current, dot: Some(dot), title: s.partner_name(partner), note }
		})
		.collect();
	list(pt, page.list, &rows);
	if !s.api.online {
		return detail(pt, page.detail, |pen| {
			pen.title(&s.partner_name(current));
			offline(pen);
		});
	}
	let mut region = page.detail;
	if s.links.waiting_restart || s.links.twitch.as_ref().is_some_and(|t| t.restart_required) {
		region = save_bar(pt, region, s.tr(Msg::RestartNote), Some((s.tr(Msg::RestartNow), Action::RestartEngine)), None);
	}
	match current {
		Partner::Twitch => {
			if s.twitch_dirty() {
				let ready = s.twitch_problem().is_none();
				let note = s.tr(s.twitch_problem().unwrap_or(Msg::UnsavedNote));
				let save = ready.then_some((s.tr(Msg::ActionSaveIt), Action::SaveTwitch));
				region = save_bar(pt, page.detail, note, save, Some(Action::RevertTwitch));
			}
			detail(pt, region, twitch)
		}
		Partner::Ai => {
			let first = s.links.ai.as_ref().is_some_and(|ai| !ai.configured());
			if s.ai_dirty() || first {
				let problem = s.ai_problem();
				let save = problem.is_none().then_some((s.tr(Msg::ActionSaveIt), Action::SaveAi));
				region = save_bar(pt, page.detail, s.tr(problem.unwrap_or(if first { Msg::AiFirstNote } else { Msg::UnsavedNote })), save, (!first).then_some(Action::RevertAi));
			}
			detail(pt, region, ai)
		}
		_ => detail(pt, region, |pen| other_partner(pen, current)),
	}
}

fn failure(pen: &mut Pen<'_, '_>) {
	let s = pen.pt.state;
	if let Some(reason) = &s.links.error {
		let text = if reason.is_empty() || !s.i18n.is_japanese() { s.tr(Msg::SetupFailed).to_string() } else { reason.clone() };
		pen.state(Dot::Need, &text);
	}
}

fn twitch(pen: &mut Pen<'_, '_>) {
	let s = pen.pt.state;
	pen.title("Twitch");
	pen.para(s.tr(Msg::TwitchIntro));
	failure(pen);
	if s.links.twitch.is_none() {
		pen.hint(s.tr(Msg::PartnerLoading));
		return;
	}
	pen.head(s.tr(Msg::TwitchNames));
	pen.fields(&[(s.tr(Msg::TwitchBroadcaster), FieldId::Login(0)), (s.tr(Msg::TwitchModerator), FieldId::Login(1))]);
	pen.hint(s.tr(Msg::TwitchNamesHint));
	if s.field_text(FieldId::Login(0)) != s.field_text(FieldId::Login(1)) && !s.field_text(FieldId::Login(0)).is_empty() {
		pen.buttons(&[(s.tr(Msg::TwitchSame), Action::FillModerator, false)]);
	}

	pen.head(s.tr(Msg::TwitchAuth));
	let saved = s.links.twitch.as_ref().is_some_and(|t| !t.broadcaster.is_empty() && !t.restart_required) && !s.twitch_dirty();
	let named = s.links.twitch.as_ref().is_some_and(|t| !t.broadcaster.is_empty());
	if !named || s.links.twitch.as_ref().is_some_and(|t| t.restart_required) {
		pen.hint(s.tr(if named { Msg::AuthAfterRestart } else { Msg::AuthAfterSave }));
		return;
	}
	// 次の一手は1つだけ金にする。配信者が先、投稿用が後。
	let mut gold = saved;
	for (i, who) in [Msg::TwitchBroadcaster, Msg::TwitchModerator].into_iter().enumerate() {
		let name = s.tr(who);
		if s.links.authorized[i] == Some(true) {
			pen.state(Dot::Good, &s.tr(Msg::AuthDone).replace("{who}", name));
			continue;
		}
		if s.links.authorized[i].is_none() && s.links.sessions[i].is_none() {
			pen.state(Dot::Off, &format!("{name} · {}", s.tr(Msg::StateChecking)));
			gold = false;
			continue;
		}
		match &s.links.sessions[i] {
			Some(session) if session.pending => {
				pen.state(Dot::Off, &s.tr(Msg::AuthWaiting).replace("{who}", name));
				pen.pt.heading(area(pen.x + 20.0, pen.y, pen.w, 44.0), 30.0, pen.pt.p.text, &session.code);
				pen.gap(50.0);
				pen.hint(s.tr(Msg::AuthCodeHint));
				pen.buttons(&[(s.tr(Msg::AuthReopen), Action::Authorize(i), false)]);
				gold = false;
			}
			other => {
				let failed = other.as_ref().is_some_and(|session| session.error.is_some());
				let text = if failed { Msg::AuthFailed } else { Msg::AuthNeeded };
				if let (false, Some(other)) = (failed, &s.links.others[i]) {
					pen.state(Dot::Need, &s.tr(Msg::AuthOther).replace("{who}", name).replace("{other}", other));
					pen.hint(s.tr(Msg::AuthOtherHint));
				} else {
					pen.state(Dot::Need, &s.tr(text).replace("{who}", name));
				}
				if saved {
					pen.buttons(&[(s.tr(Msg::AuthStart), Action::Authorize(i), gold)]);
					gold = false;
				}
			}
		}
	}
	if !saved && !s.links.twitch_ready() {
		pen.hint(s.tr(Msg::AuthAfterSave));
	}
}

fn ai(pen: &mut Pen<'_, '_>) {
	let s = pen.pt.state;
	pen.title(&s.partner_name(Partner::Ai));
	pen.para(s.tr(Msg::AiIntro));
	// 鍵が見つからない失敗は、ここで直せる形で言う。
	let no_key = s.links.error.is_some() && s.links.ai_draft.as_ref().is_some_and(|d| d.key == KeyChoice::Environment);
	if no_key {
		pen.state(Dot::Need, s.tr(Msg::AiKeyMissing));
	} else {
		failure(pen);
	}
	let (Some(saved), Some(draft)) = (&s.links.ai, &s.links.ai_draft) else {
		pen.hint(s.tr(Msg::PartnerLoading));
		return;
	};
	let over = s.ai_fault() == Some(Msg::AiFaultPlan);
	if let Some(fault) = s.ai_fault() {
		pen.state(Dot::Need, s.tr(fault));
		if over {
			pen.buttons(&[(s.tr(Msg::AiPlanUsage), Action::ChatGpt(PlanAct::Usage), !s.ai_dirty())]);
		}
	}
	pen.fields(&[(s.tr(Msg::AiName), FieldId::AiName)]);

	pen.head(s.tr(Msg::AiService));
	let service = draft.service();
	let name = |i: usize| if i == OWN { s.tr(Msg::AiOwn) } else { SERVICES[i].name };
	let services: Vec<_> = (0..SERVICES.len()).map(|i| (name(i), Action::SetService(i), i == service)).collect();
	pen.choices(&services);
	let known = s.links.models();
	// 鍵なしを断られたら、鍵を入れるのが先。
	let refused = service == OWN && draft.key == KeyChoice::NoKey && s.links.own_models == OwnModels::Failed("key".into());
	if service == OWN {
		pen.hint(s.tr(Msg::AiOwnHint));
		pen.fields(&[(s.tr(Msg::AiServer), FieldId::AiServer)]);
		if !s.field_text(FieldId::AiServer).trim().is_empty() {
			// モデルが決まるまでは、一覧を読むのが次の一手。
			let first = !refused && draft.model.is_empty() && !matches!(s.links.own_models, OwnModels::Asking | OwnModels::Ready(_));
			pen.buttons(&[(s.tr(Msg::AiAskModels), Action::AskModels, first)]);
		}
		match &s.links.own_models {
			OwnModels::Unasked => {}
			OwnModels::Asking => pen.state(Dot::Off, s.tr(Msg::AiAsking)),
			OwnModels::Ready(models) if models.is_empty() => pen.state(Dot::Need, s.tr(Msg::AiOwnEmpty)),
			OwnModels::Ready(_) => {
				if draft.model.is_empty() {
					pen.state(Dot::Good, s.tr(Msg::AiPickModel));
				}
			}
			OwnModels::Failed(reason) => pen.state(
				Dot::Need,
				s.tr(match reason.as_str() {
					"bad_address" => Msg::AiOwnBadAddress,
					"key" => Msg::AiOwnKey,
					"not_openai" => Msg::AiOwnNotOpenAi,
					_ => Msg::AiOwnNoAnswer,
				}),
			),
		}
	}
	// OpenAI のモデルは、API キーのほかに、ChatGPT のプランでも使える。
	let on_plan = service == 0 && draft.key == KeyChoice::ChatGpt;
	if service == 0 {
		let key = match saved.has_key() && !saved.on_plan() {
			_ if !on_plan => Action::KeepModel,
			true => Action::KeepKey,
			false => Action::UseEnvKey,
		};
		pen.choices(&[(s.tr(Msg::AiByPlan), Action::UsePlan, on_plan), (s.tr(Msg::AiByKey), key, !on_plan)]);
	}
	if on_plan {
		plan(pen, over);
	}
	let mut models: Vec<_> = known.iter().enumerate().map(|(i, (id, name))| (*name, Action::SetModel(i), *id == draft.model)).collect();
	let listed = known.iter().any(|(id, _)| *id == draft.model);
	if on_plan && !listed && !s.links.plan_models.is_empty() {
		pen.state(Dot::Need, s.tr(Msg::AiPlanOtherModel));
	}
	if !draft.model.is_empty() && !listed {
		models.insert(0, (draft.model.as_str(), Action::KeepModel, true));
	}
	if !models.is_empty() {
		pen.choices(&models);
	}

	if !on_plan {
		api_key(pen, service, refused);
	}

	pen.head(s.tr(Msg::AiListens));
	let names = [Msg::LaneVoice, Msg::LaneChat, Msg::AiTriggerPoints, Msg::AiTriggerApps];
	let triggers: Vec<_> = names.iter().enumerate().map(|(i, m)| (s.tr(*m), Action::ToggleTrigger(i), draft.triggers[i])).collect();
	pen.choices(&triggers);

	pen.head(s.tr(Msg::AiTalks));
	let policies = [Msg::AiWatch, Msg::AiConversation, Msg::AiActive];
	let policies: Vec<_> = policies.iter().enumerate().map(|(i, m)| (s.tr(*m), Action::SetPolicy(i), draft.policy == i)).collect();
	pen.choices(&policies);

	pen.head(s.tr(Msg::AiRole));
	let role = draft.role.replace('\n', " ");
	pen.lines(&role, 13.5, pen.pt.p.text, 4);
	pen.buttons(&[(s.tr(Msg::AiRoleEdit), Action::EditRole, false)]);
	if s.editing_role {
		pen.hint(s.tr(Msg::AiRoleHint));
	}

	pen.gap(8.0);
	pen.switch(s.tr(Msg::AiAvatar), s.tr(Msg::AiAvatarNote), draft.avatar, Action::ToggleAiAvatar);
}

/// ChatGPT のログインと、プランを使っている印。`over` は、枠を使い切って上に案内を出している時。
fn plan(pen: &mut Pen<'_, '_>, over: bool) {
	let s = pen.pt.state;
	let plan = &s.links.plan;
	let account = plan.account.as_deref();
	let login = Action::ChatGpt(PlanAct::Login(false));
	let another = (s.tr(Msg::AiPlanAnother), Action::ChatGpt(PlanAct::Login(true)), false);
	let leave = (s.tr(Msg::AiPlanLeave), Action::ChatGpt(PlanAct::Logout), false);
	// 保存できる時は、保存が次の一手。
	let next = s.ai_problem().is_some() || !s.ai_dirty();
	let mut buttons = Vec::new();
	match plan.state {
		PlanState::Unknown => return pen.state(Dot::Off, s.tr(Msg::StateChecking)),
		PlanState::Ready => {
			pen.badge(s.tr(Msg::AiPlanInUse), account.unwrap_or_default());
			if !over {
				buttons.push((s.tr(Msg::AiPlanUsage), Action::ChatGpt(PlanAct::Usage), false));
			}
			buttons.extend([another, leave]);
		}
		PlanState::Waiting => {
			pen.state(Dot::Off, s.tr(Msg::AiPlanWaiting));
			buttons.push((s.tr(Msg::AuthReopen), login, false));
		}
		PlanState::SignedOut | PlanState::NoPlan | PlanState::Expired => {
			match plan.state {
				PlanState::NoPlan => pen.state(Dot::Need, s.tr(Msg::AiPlanNotAllowed)),
				PlanState::Expired => pen.state(Dot::Need, s.tr(Msg::AiFaultLogin)),
				_ => pen.hint(s.tr(Msg::AiPlanHint)),
			}
			buttons.push((s.tr(Msg::AiPlanLogin), login, next));
			if account.is_some() {
				buttons.push(another);
			}
		}
	}
	let failed = plan.error.as_deref().and_then(|reason| {
		Some(match reason {
			"declined" => Msg::AiPlanDeclined,
			"other_account" => Msg::AiPlanOther,
			"timed_out" => Msg::AiPlanTimedOut,
			"network" => Msg::AiFaultAway,
			// 上の印で言っている。
			"no_plan" => return None,
			_ => Msg::AiPlanFailed,
		})
	});
	if let Some(failed) = failed {
		pen.state(Dot::Need, s.tr(failed));
	}
	pen.buttons(&buttons);
}

fn api_key(pen: &mut Pen<'_, '_>, service: usize, refused: bool) {
	let s = pen.pt.state;
	let (Some(saved), Some(draft)) = (&s.links.ai, &s.links.ai_draft) else { return };
	let env = SERVICES[service].env;
	let key = match &draft.key {
		KeyChoice::Keep if saved.keyless() => s.tr(Msg::AiKeyNone).to_string(),
		KeyChoice::NoKey => s.tr(Msg::AiKeyNone).to_string(),
		KeyChoice::Keep => match saved.key_env() {
			Some(env) => s.tr(Msg::AiKeyEnv).replace("{env}", env),
			None => s.tr(Msg::AiKeySaved).to_string(),
		},
		KeyChoice::Environment => s.tr(Msg::AiKeyEnv).replace("{env}", env),
		KeyChoice::Pasted(_) => s.tr(Msg::AiKeyPasted).to_string(),
		KeyChoice::ChatGpt => return,
	};
	// 環境変数は、保存して本体が見つけるまで「ある」とは言わない。
	let known = match &draft.key {
		KeyChoice::Keep => saved.has_key(),
		KeyChoice::Pasted(_) => true,
		KeyChoice::NoKey => !refused,
		KeyChoice::Environment | KeyChoice::ChatGpt => false,
	};
	pen.state(if known { Dot::Good } else { Dot::Off }, &key);
	let env_label = s.tr(Msg::AiKeyUseEnv);
	let mut buttons = vec![(s.tr(Msg::AiKeyPaste), Action::PasteKey, refused)];
	if draft.key != KeyChoice::Environment {
		buttons.push((env_label, Action::UseEnvKey, false));
	}
	let keyless = draft.key == KeyChoice::NoKey || draft.key == KeyChoice::Keep && saved.keyless();
	if service == OWN && !keyless {
		buttons.push((s.tr(Msg::AiKeyDrop), Action::NoAiKey, false));
	}
	pen.buttons(&buttons);
	pen.hint(s.tr(Msg::AiKeyHint));
}

fn other_partner(pen: &mut Pen<'_, '_>, partner: Partner) {
	let s = pen.pt.state;
	pen.title(&s.partner_name(partner));
	let (dot, note) = s.partner_state(partner);
	pen.state(dot, &note);
	match partner {
		Partner::Speech => {
			pen.para(s.tr(Msg::SpeechIntro));
			partner_apps(pen, partner, dot == Dot::Need);
			if s.has_speech_node() {
				pen.head(s.tr(Msg::SpeechTry));
				pen.fields(&[(s.tr(Msg::TrialTtsText), FieldId::TrialTtsText)]);
				// 直した後の確かめが次の一手。起動がまだなら、そちらが先。
				let gold = dot == Dot::Need && s.api.managed_apps.iter().filter(|app| s.speaks(app)).all(|app| app.running);
				pen.buttons(&[(s.tr(Msg::RemedyTestSpeech), Action::TrySpeech, gold)]);
				trial_result(pen);
				words(pen, !gold);
			} else {
				pen.hint(s.tr(Msg::SpeechNoFlow));
				pen.buttons(&[(s.tr(Msg::GoToCan), Action::SelectTab(crate::state::Tab::Features), false)]);
			}
		}
		Partner::Obs => {
			pen.para(s.tr(Msg::ObsIntro));
			partner_apps(pen, partner, false);
			pen.fact(s.tr(Msg::ObsUrl), &s.output_url(), Some(Action::CopyOutputUrl));
			pen.hint(s.tr(Msg::ObsUrlHint));
			if s.stage.default_size {
				pen.state(Dot::Need, s.tr(Msg::ObsSizeNote));
				pen.hint(s.tr(Msg::ObsSizeHint));
			}
			stage(pen);
		}
		Partner::Avatar | Partner::Motion | Partner::Vet => {
			let (intro, app, index) = match partner {
				Partner::Avatar => (Msg::AvatarIntro, &s.suite.avatar, 1),
				Partner::Motion => (Msg::MotionIntro, &s.suite.motion, 0),
				_ => (Msg::VetIntro, &s.suite.vet, 3),
			};
			pen.para(s.tr(intro));
			match s.api.local_motion {
				Some(true) => pen.hint(s.tr(Msg::SuiteLocal)),
				Some(false) => {
					pen.lines(s.tr(Msg::SuiteLegacy), 13.5, pen.pt.p.warning, 5);
					if s.profile_dir.is_some() {
						pen.buttons(&[(s.tr(Msg::ActionOpenFolder), Action::OpenProfileFolder, false)]);
					}
				}
				None => pen.hint(s.tr(Msg::SuiteUnknown)),
			}
			if !s.partner_apps(partner).is_empty() {
				partner_apps(pen, partner, false);
			} else if !app.running {
				if app.exe_path.is_some() {
					let label = s.tr(Msg::RemedyStartApp).replace("{name}", app.name);
					pen.buttons(&[(&label, Action::LaunchSuiteApp(index), false)]);
				} else {
					pen.hint(s.tr(Msg::AppNotFound));
				}
			}
			if partner != Partner::Vet && !(s.suite.motion.running && s.suite.avatar.running) {
				pen.buttons(&[(s.tr(Msg::ActionLaunchSuite), Action::LaunchSuite, false)]);
			}
		}
		Partner::App(_) => partner_apps(pen, partner, false),
		Partner::Mic => mic(pen),
		Partner::Twitch | Partner::Ai => {}
	}
}

/// 登録してあるアプリを、ここから開け閉めする。
fn partner_apps(pen: &mut Pen<'_, '_>, partner: Partner, gold: bool) {
	let s = pen.pt.state;
	for i in s.partner_apps(partner) {
		let Some(app) = s.api.managed_apps.get(i) else { continue };
		let say = |msg: Msg| s.tr(msg).replace("{name}", &app.label);
		if app.running {
			pen.state(Dot::Good, &say(Msg::AppRunning));
			pen.buttons(&[(&say(Msg::AppCloseName), Action::CloseApp(i, false), false), (s.tr(Msg::AppReopen), Action::CloseApp(i, true), false)]);
		} else {
			pen.state(Dot::Off, &say(Msg::AppStopped));
			pen.buttons(&[(&say(Msg::RemedyStartApp), Action::StartApp(i), gold)]);
		}
	}
}

/// 見出しを左に置いた、1行の選ぶ部品。
fn row(pen: &mut Pen<'_, '_>, label: Msg, items: &[(&str, Action, bool)]) {
	tinted_row(pen, label, items, &[]);
}

fn tinted_row(pen: &mut Pen<'_, '_>, label: Msg, items: &[(&str, Action, bool)], tints: &[Option<u32>]) {
	let s = pen.pt.state;
	pen.pt.text(pen.x, pen.y, 96.0, 38.0, 13.0, false, pen.pt.p.text_muted, s.tr(label));
	(pen.x, pen.w) = (pen.x + 96.0, pen.w - 96.0);
	pen.tinted(items, tints);
	(pen.x, pen.w) = (pen.x - 96.0, pen.w + 96.0);
}

/// 配信に重ねる画面の、見た目と試しと演出。
fn stage(pen: &mut Pen<'_, '_>) {
	let s = pen.pt.state;
	let act = Action::Stage;
	let Some(look) = &s.stage.look else { return };

	pen.head(s.tr(Msg::ObsTry));
	let notices = [Msg::StageFollow, Msg::StageSub, Msg::StageGift, Msg::StageCheer, Msg::StageRaid, Msg::StageReward];
	let notices: Vec<_> = notices.iter().enumerate().map(|(i, msg)| (s.tr(*msg), act(StageAct::Try(i)), false)).collect();
	pen.buttons(&notices);
	pen.hint(s.tr(Msg::StageTryHint));
	if let Some(recipe) = s.missing_notices() {
		pen.gap(4.0);
		pen.state(Dot::Off, s.tr(Msg::StageAddNotices));
		pen.buttons(&[(s.tr(Msg::StageAddButton), Action::SelectCan(Can::Recipe(recipe)), false)]);
	}

	pen.head(s.tr(Msg::StageLook));
	if !s.stage.own.page.is_empty() {
		pen.state(Dot::Good, &s.tr(Msg::OwnShown).replace("{page}", &s.stage.own.page));
		pen.gap(4.0);
	}
	style_cards(pen, &look.style);
	let colors: Vec<_> = COLORS.iter().enumerate().map(|(i, msg)| (s.tr(*msg), act(StageAct::Accent(i)), look.has_accent(i))).collect();
	tinted_row(pen, Msg::StageColor, &colors, &ACCENTS.map(Some));
	let places = [Msg::StageTop, Msg::StageCenter];
	let places: Vec<_> = places.iter().enumerate().map(|(i, msg)| (s.tr(*msg), act(StageAct::Place(i)), look.place == PLACES[i])).collect();
	row(pen, Msg::StagePlace, &places);
	let seconds = SECONDS.map(|n| s.tr(Msg::StageSeconds).replace("{n}", &n.to_string()));
	let seconds: Vec<_> = seconds.iter().enumerate().map(|(i, text)| (text.as_str(), act(StageAct::Seconds(i)), look.seconds == SECONDS[i])).collect();
	row(pen, Msg::StageTime, &seconds);
	let sounds = [Msg::StageSoundOff, Msg::StageSoundSoft, Msg::StageSoundFull];
	let sounds: Vec<_> = sounds.iter().enumerate().map(|(i, msg)| (s.tr(*msg), act(StageAct::Volume(i)), look.volume == VOLUMES[i])).collect();
	row(pen, Msg::StageSound, &sounds);
	pen.gap(6.0);
	pen.buttons(&[(s.tr(Msg::StageSample), act(StageAct::Sample), false), (s.tr(Msg::StageFolder), act(StageAct::Folder), false)]);
	pen.hint(s.tr(Msg::StageFolderHint));

	subtitles(pen, look);
	own_pages(pen);

	pen.head(s.tr(Msg::StageLive));
	pen.buttons(&[
		(s.tr(Msg::StageConfetti), act(StageAct::Effect(0)), false),
		(s.tr(Msg::StageFlash), act(StageAct::Effect(1)), false),
		(s.tr(Msg::StageFrame), act(StageAct::Effect(2)), false),
	]);
	pen.buttons(&[(s.tr(Msg::StageAgain), act(StageAct::Again), false), (s.tr(Msg::StageStop), act(StageAct::Stop), false)]);
	pen.hint(s.tr(Msg::StageLiveHint));
	pen.gap(8.0);
	pen.fields(&[(s.tr(Msg::TrialTtsText), FieldId::TrialTtsText)]);
	pen.buttons(&[(s.tr(Msg::ObsTryButton), Action::RunPreflightSubtitle, false)]);
	trial_result(pen);
}

const COLORS: [Msg; 5] = [Msg::StageGold, Msg::StagePink, Msg::StageBlue, Msg::StageLilac, Msg::StageGreen];

/// 字幕の場所と色。配信に出る姿を見ながら決める。
fn subtitles(pen: &mut Pen<'_, '_>, look: &Look) {
	let s = pen.pt.state;
	let act = Action::Stage;
	pen.head(s.tr(Msg::LinesHead));
	pen.switch(s.tr(Msg::StageSubtitles), s.tr(Msg::StageSubtitlesNote), look.subtitles, act(StageAct::Subtitles));
	pen.gap(4.0);
	scene(pen, look);
	if look.subtitles {
		let places = [Msg::LinesTopLeft, Msg::LinesTop, Msg::LinesTopRight, Msg::LinesBottomLeft, Msg::LinesBottom, Msg::LinesBottomRight];
		let places: Vec<_> = places.iter().enumerate().map(|(i, msg)| (s.tr(*msg), act(StageAct::LinesPlace(i)), look.lines_place == LINES_PLACES[i])).collect();
		row(pen, Msg::LinesPlace, &places);
		let sizes = [Msg::LinesSmall, Msg::LinesNormal, Msg::LinesLarge, Msg::LinesHuge];
		let sizes: Vec<_> = sizes.iter().enumerate().map(|(i, msg)| (s.tr(*msg), act(StageAct::LinesSize(i)), look.lines_size == LINES_SIZES[i])).collect();
		row(pen, Msg::LinesSize, &sizes);
		let backs = [Msg::LinesBackNone, Msg::LinesBackThin, Msg::LinesBackThick];
		let backs: Vec<_> = backs.iter().enumerate().map(|(i, msg)| (s.tr(*msg), act(StageAct::LinesBack(i)), look.lines_back == LINES_BACKS[i])).collect();
		row(pen, Msg::LinesBack, &backs);
		let tints: Vec<_> = [None, Some(paint(&look.accent))].into_iter().chain(ACCENTS.map(Some)).collect();
		for (who, label) in [Msg::LinesChat, Msg::LinesUser, Msg::LinesAi].into_iter().enumerate() {
			let chosen = look.voice_choice(who);
			let choices = [Msg::LinesHide, Msg::LinesSame].into_iter().chain(COLORS);
			let choices: Vec<_> = choices.enumerate().map(|(i, msg)| (s.tr(msg), act(StageAct::Voice(who, i)), chosen == Some(i))).collect();
			tinted_row(pen, label, &choices, &tints);
		}
		pen.switch(s.tr(Msg::LinesNames), s.tr(Msg::LinesNamesNote), look.names, act(StageAct::Names));
		pen.gap(6.0);
	}
	let fields = [Msg::StageColorAll, Msg::LinesChat, Msg::LinesUser, Msg::LinesAi];
	let fields: Vec<_> = fields.iter().enumerate().map(|(i, msg)| (s.tr(*msg), FieldId::StageColor(i))).collect();
	pen.fields(&fields[..if look.subtitles { 4 } else { 1 }]);
	pen.hint(s.tr(Msg::StageColorHint));
}

/// 配信の画面の略図。字幕の大きさと場所は、本物と同じ割合で描く。
fn scene(pen: &mut Pen<'_, '_>, look: &Look) {
	let s = pen.pt.state;
	let w = pen.w.min(480.0);
	let b = area(pen.x, pen.y, w, w * 9.0 / 16.0);
	let clip = pen.pt.clip.map_or(b, |outer| intersect(outer, b));
	let top = look.lines_place.starts_with("top");
	pen.pt.rect(b, 10.0, SCENE, 1.0, 0.0);
	pen.pt.with_clip(clip, |pt| {
		let style = STYLES.iter().position(|style| *style == look.style).unwrap_or_default();
		let size = f32::from(look.lines_size) / 100.0;
		let under = if top && look.subtitles { 0.22 * size } else { 0.0 };
		let middle = if look.place == "center" { 0.42 } else { 0.21 + under };
		let h = b.h * 0.42;
		alert_sketch(pt, area(b.x, b.y + b.h * middle - h / 2.0, b.w, h), style, paint(&look.accent), 1.5);
		if !look.subtitles {
			return;
		}
		// 自分の声の色を選んでいる間は、自分の声を見せる。
		let mine = look.user.show && (!look.ai.show || matches!(s.hovered, Some(Action::Stage(StageAct::Voice(1, _)))));
		let talk = if mine { (2, "", Msg::SceneUserText) } else { (3, s.tr(Msg::SceneAi), Msg::SceneAiText) };
		let lines = [
			(look.chat.show, 0.029, (1, s.tr(Msg::SceneChat), Msg::SceneChatText)),
			(look.user.show || look.ai.show, 0.044, talk),
		];
		let lines: Vec<_> = lines.into_iter().filter(|line| line.0).map(|(_, vh, line)| (vh * b.h * size, line)).collect();
		let gap = b.h * 0.012;
		let height = |em: f32| em * 2.14;
		let total: f32 = lines.iter().map(|(em, _)| height(*em) + gap).sum::<f32>() - gap;
		let mut y = if top { b.y + b.h * 0.05 } else { b.bottom() - b.h * 0.05 - total };
		for (em, (who, name, text)) in lines {
			let name = if look.names { name } else { "" };
			let color = paint(look.color(who));
			// 色を付ける名前が無ければ、言葉に付く。
			let own = !look.voices()[who - 1].color.is_empty();
			let ink = if name.is_empty() && (own || !look.names) { color } else { INK };
			let name_w = if name.is_empty() { 0.0 } else { pt.text_w(name, em, true) + em * 0.6 };
			let line = area(0.0, y, name_w + pt.text_w(s.tr(text), em, true) + em * 1.6, height(em));
			let x = match look.lines_place.split(' ').nth(1) {
				Some("left") => b.x + b.w * 0.03,
				Some(_) => b.right() - b.w * 0.03 - line.w,
				None => b.x + (b.w - line.w) / 2.0,
			};
			pt.rect(area(x, y, line.w, line.h), em * 0.5, 0x0d0a1c, f32::from(look.lines_back) / 100.0, 0.0);
			if !name.is_empty() {
				pt.text(x + em * 0.8, y, name_w, line.h, em, true, color, name);
			}
			pt.text(x + em * 0.8 + name_w, y, line.w, line.h, em, true, ink, s.tr(text));
			y += line.h + gap;
		}
	});
	pen.y += b.h + 14.0;
}

/// 使う人が HTML/CSS/JS で作るページ。
fn own_pages(pen: &mut Pen<'_, '_>) {
	let s = pen.pt.state;
	let act = Action::Stage;
	pen.head(s.tr(Msg::OwnHead));
	pen.para(s.tr(Msg::OwnIntro));
	for (i, page) in s.stage.pages.iter().enumerate() {
		let (dot, note) = match page {
			page if page.problem.is_some() => (Dot::Need, page.problem.clone().filter(|_| s.i18n.is_japanese()).unwrap_or_else(|| s.tr(Msg::OwnProblem).into())),
			page if page.changed => (Dot::Off, s.tr(Msg::OwnChanged).into()),
			page if page.live => (Dot::Good, s.tr(Msg::OwnLive).into()),
			_ => (Dot::Off, s.tr(Msg::OwnDraft).into()),
		};
		pen.state(dot, &format!("{} · {note}", page.name));
		let mut buttons = vec![(s.tr(Msg::OwnEdit), act(StageAct::PageFolder(i)), false)];
		if page.problem.is_none() {
			buttons.push((s.tr(Msg::OwnSample), act(StageAct::PageSample(i)), false));
			if !page.live || page.changed {
				buttons.push((s.tr(Msg::OwnPublish), act(StageAct::Publish(i)), false));
			}
		}
		pen.buttons(&buttons);
		pen.gap(6.0);
	}
	if !s.stage.own.page.is_empty() {
		let parts = [Msg::OwnAlerts, Msg::OwnEffects, Msg::OwnSubtitles];
		let parts: Vec<_> = parts.iter().zip(s.stage.own.parts()).enumerate().map(|(i, (msg, on))| (s.tr(*msg), act(StageAct::Part(i)), on)).collect();
		row(pen, Msg::OwnParts, &parts);
		pen.hint(s.tr(Msg::OwnPartsHint));
		pen.buttons(&[(s.tr(Msg::OwnLeave), act(StageAct::Leave), false)]);
		pen.gap(6.0);
	}
	pen.buttons(&[(s.tr(Msg::OwnFromLook), act(StageAct::NewPage(true)), false), (s.tr(Msg::OwnBlank), act(StageAct::NewPage(false)), false)]);
	pen.hint(s.tr(Msg::OwnHint));
}

/// 4つの見た目を、小さな絵で並べる。
fn style_cards(pen: &mut Pen<'_, '_>, chosen: &str) {
	const W: f32 = 158.0;
	const H: f32 = 122.0;
	const GAP: f32 = 12.0;
	let s = pen.pt.state;
	let accent = s.stage.look.as_ref().map_or(ACCENTS[0], |look| paint(&look.accent));
	let mut x = pen.x;
	for (i, name) in [Msg::StageBeam, Msg::StageParty, Msg::StageMoon, Msg::StagePlain].into_iter().enumerate() {
		if x + W > pen.x + pen.w && x > pen.x {
			x = pen.x;
			pen.y += H + GAP;
		}
		let action = Action::Stage(StageAct::Style(i));
		let on = STYLES[i] == chosen;
		let b = area(x, pen.y, W, H);
		let pt = &mut *pen.pt;
		let hot = pt.state.hovered == Some(action);
		pt.rect(b, 13.0, if on { pt.p.card_selected } else { pt.p.card_elevated }, if on { 0.98 } else if hot { 0.8 } else { 0.35 }, 0.0);
		pt.rect(b, 13.0, if on { pt.p.text_secondary } else { pt.p.border }, 0.9, if on { 1.8 } else { 1.0 });
		let screen = area(b.x + 8.0, b.y + 8.0, W - 16.0, 76.0);
		pt.rect(screen, 8.0, SCENE, 1.0, 0.0);
		alert_sketch(pt, screen, i, accent, 1.0);
		pt.text(b.x + 14.0, b.y + 88.0, W - 44.0, 28.0, 13.0, on, if on { pt.p.text } else { pt.p.text_secondary }, s.tr(name));
		if on {
			let (cx, cy, ink) = (b.right() - 20.0, b.y + 102.0, pt.p.text);
			pt.line(cx - 4.0, cy, cx - 1.0, cy + 3.5, 1.7, ink, 1.0);
			pt.line(cx - 1.0, cy + 3.5, cx + 5.0, cy - 4.0, 1.7, ink, 1.0);
		}
		pt.hit(action, b);
		x += W + GAP;
	}
	pen.y += H + 16.0;
}

/// 配信の画面に見立てた色と、そこに出る色。
const SCENE: u32 = 0x6d7f8c;
const INK: u32 = 0xfffdf6;

/// お知らせの略図。色は配信に出る色のまま。`k` は大きさの倍率。
fn alert_sketch(pt: &mut Painter<'_>, b: Bounds, style: usize, accent: u32, k: f32) {
	const DARK: u32 = 0x1a1528;
	let (cx, cy) = (b.x + b.w / 2.0, b.y + b.h / 2.0);
	let words = |pt: &mut Painter<'_>, y: f32, ink: u32, mark: u32| {
		pt.rect(area(cx - 11.0 * k, y, 22.0 * k, 3.0 * k), 1.5 * k, mark, 1.0, 0.0);
		pt.rect(area(cx - 32.0 * k, y + 8.0 * k, 64.0 * k, 5.0 * k), 2.5 * k, ink, 1.0, 0.0);
	};
	match style {
		0 => {
			let half = 19.0 * k;
			pt.rect(area(b.x, cy - half, b.w, half * 2.0), 0.0, DARK, 0.85, 0.0);
			pt.line(b.x, cy - half, b.right(), cy - half, 1.4, accent, 1.0);
			pt.line(b.x, cy + half, b.right(), cy + half, 1.4, accent, 1.0);
			words(pt, cy - 7.0 * k, INK, accent);
		}
		1 => {
			for (i, color) in [accent, 0xff8fab, 0x7bdff2, INK, 0xb8a1ff, accent, 0x7bdff2, 0xff8fab, INK, accent].into_iter().enumerate() {
				let (dx, dy) = ((i * 47 % 131) as f32 / 131.0, (i * 29 % 71) as f32 / 71.0);
				pt.rect(area(b.x + 5.0 + dx * (b.w - 14.0), b.y + 4.0 + dy * (b.h - 14.0), 4.0 * k, 6.0 * k), 1.0, color, 1.0, 0.0);
			}
			let card = area(cx - 44.0 * k, cy - 18.0 * k, 88.0 * k, 36.0 * k);
			pt.rect(card, 10.0 * k, INK, 1.0, 0.0);
			pt.rect(card, 10.0 * k, accent, 1.0, 2.4);
			words(pt, cy - 7.0 * k, 0x2a2140, accent);
		}
		2 => {
			pt.circle(cx, cy - 11.0 * k, 19.0 * k, DARK, 0.85, 0.0);
			pt.circle(cx, cy - 11.0 * k, 19.0 * k, accent, 1.0, 1.8);
			pt.draw_star4(cx, cy - 11.0 * k, 7.0 * k, accent, 1.0);
			words(pt, cy + 15.0 * k, INK, accent);
		}
		_ => words(pt, cy - 7.0 * k, INK, accent),
	}
}

fn mic(pen: &mut Pen<'_, '_>) {
	let s = pen.pt.state;
	pen.para(s.tr(Msg::MicIntro));
	if !s.configured_lanes.contains(&Lane::Voice) {
		pen.hint(s.tr(Msg::MicFirst));
		pen.gap(4.0);
		pen.buttons(&[(s.tr(Msg::MicStart), Action::SetupMic, true)]);
		return;
	}
	if let Some(reason) = &s.mic_error {
		pen.state(Dot::Need, if reason.is_empty() || !s.i18n.is_japanese() { s.tr(Msg::SetupFailed) } else { reason });
	}
	let Some(setup) = &s.mic else { return };
	match &setup.stage {
		MicStage::Failed(reason) => {
			pen.hint(if reason.is_empty() || !s.i18n.is_japanese() { s.tr(Msg::MicFailedHint) } else { reason });
			pen.buttons(&[(s.tr(Msg::MicRetry), Action::RetryMic, true)]);
		}
		MicStage::Downloading(..) => pen.hint(s.tr(Msg::MicFirst)),
		_ => {}
	}
	pen.head(s.tr(Msg::MicPick));
	let mut devices = vec![(s.tr(Msg::MicDefault), Action::UseMic(0), setup.source.is_empty())];
	devices.extend(setup.devices.iter().enumerate().map(|(i, name)| (name.as_str(), Action::UseMic(i + 1), *name == setup.source)));
	if !devices.iter().any(|(_, _, on)| *on) {
		devices.push((&setup.source, Action::KeepModel, true));
	}
	pen.choices(&devices);
	if setup.stage == MicStage::Listening {
		pen.head(s.tr(Msg::MicCheck));
		if s.score.heard.is_empty() {
			pen.hint(s.tr(Msg::MicHeardNone));
		} else {
			pen.state(Dot::Good, &s.tr(Msg::MicHeard).replace("{text}", &s.score.heard));
		}
	}
	pen.gap(8.0);
	pen.switch(s.tr(Msg::MicOn), s.tr(Msg::MicOnNote), !s.api.voice_muted, Action::ToggleVoiceMute);
	pen.hint(s.tr(Msg::MicEcho));
}

/// 読み方の辞書。書く欄がそのまま、覚えた言葉を探す欄にもなる。
fn words(pen: &mut Pen<'_, '_>, gold: bool) {
	let s = pen.pt.state;
	let Some(book) = &s.words.book else { return };
	pen.head(s.tr(Msg::WordsHead));
	pen.hint(s.tr(if book.key.is_none() { Msg::WordsFirst } else { Msg::WordsIntro }));
	pen.gap(4.0);
	pen.fields(&[(s.tr(Msg::WordSurface), FieldId::WordSurface), (s.tr(Msg::WordReading), FieldId::WordReading)]);
	let [surface, reading] = s.typed_word();
	let known = book.words.iter().any(|w| w.surface == surface && !w.locked && !w.pattern);
	let mut buttons = Vec::new();
	if !surface.is_empty() && !reading.is_empty() && !s.words.saving {
		buttons.push((s.tr(if known { Msg::WordChange } else { Msg::WordAdd }), Action::SaveWord, gold));
	}
	if !surface.is_empty() || !reading.is_empty() {
		buttons.push((s.tr(Msg::ActionClear), Action::ClearWord, false));
	}
	// 前の読みがあれば、選んだ言葉の所でだけ戻せる。
	let back = book.words.iter().position(|w| w.surface == surface && w.before.is_some() && !w.locked && !w.pattern && !s.words.saving);
	let back = back.and_then(|i| Some((i, s.tr(Msg::WordBack).replace("{reading}", book.words[i].before.as_ref()?))));
	if let Some((i, label)) = &back {
		buttons.insert(buttons.len() - 1, (label, Action::BackWord(*i), false));
	}
	if !buttons.is_empty() {
		pen.buttons(&buttons);
	}
	if let Some(reason) = &s.words.error {
		let text = if reason.is_empty() || !s.i18n.is_japanese() { s.tr(Msg::SetupFailed) } else { reason };
		pen.state(Dot::Need, text);
	}
	if book.key.is_some() && book.unconnected > 0 {
		pen.state(Dot::Need, s.tr(Msg::WordsLoose));
		pen.buttons(&[(s.tr(Msg::WordsConnect), Action::ConnectWords, false)]);
	}
	let shown = s.shown_words();
	if shown.is_empty() && !book.words.is_empty() {
		pen.hint(s.tr(Msg::WordsNoMatch));
	}
	let seen = pen.pt.clip.unwrap_or(area(pen.x, 0.0, pen.w, f32::MAX));
	let w = pen.w.min(720.0);
	for (i, word) in shown {
		let row = area(pen.x, pen.y, w, 40.0);
		pen.gap(42.0);
		// 言葉が何千あっても、見えている行だけを描く。
		if row.bottom() < seen.y || row.y > seen.bottom() {
			continue;
		}
		let fixed = word.locked || word.pattern;
		if s.hovered == Some(Action::PickWord(i)) || s.hovered == Some(Action::RemoveWord(i)) {
			pen.pt.rect(row, 10.0, pen.pt.p.card_hover, 0.5, 0.0);
		}
		let col = (w - 130.0) * 0.5;
		pen.pt.text(row.x + 14.0, row.y, col - 20.0, 40.0, 14.0, true, pen.pt.p.text, &word.surface);
		pen.pt.text(row.x + 14.0 + col, row.y, col - 20.0, 40.0, 14.0, false, pen.pt.p.text_secondary, &word.reading);
		if let Some(before) = &word.before {
			let used = pen.pt.text_w(&word.reading, 14.0, false) + 14.0;
			let note = s.tr(Msg::WordBefore).replace("{reading}", before);
			pen.pt.text(row.x + 14.0 + col + used, row.y, (col - 20.0 - used).max(0.0), 40.0, 12.0, false, pen.pt.p.text_muted, &note);
		}
		let end = area(row.right() - 104.0, row.y + 3.0, 100.0, 34.0);
		if fixed {
			pen.pt.text(end.x, end.y, end.w, end.h, 12.0, false, pen.pt.p.text_muted, s.tr(Msg::WordLocked));
		} else {
			pen.pt.hit(Action::PickWord(i), row);
			let label = s.tr(Msg::WordRemove);
			let bw = pen.pt.text_w(label, 13.0, true) + 28.0;
			pen.pt.key_button(area(end.right() - bw, end.y, bw, end.h), label, Action::RemoveWord(i), false);
		}
	}
}

/// 直前の試し打ちがどうなったか。送れた事と、結果が出た事は分けて言う。
fn trial_result(pen: &mut Pen<'_, '_>) {
	let s = pen.pt.state;
	let Some(last) = s.trial_history.first() else { return };
	match last.mode {
		TrialMode::LiveApi => {
			pen.state(Dot::Good, &s.tr(Msg::TryDelivered).replace("{what}", &last.title));
			pen.buttons(&[(s.tr(Msg::TrySeeLive), Action::SelectTab(crate::state::Tab::Control), false)]);
		}
		TrialMode::OfflinePreview => pen.state(Dot::Off, s.tr(Msg::TryOffline)),
		TrialMode::Error => pen.state(Dot::Need, &last.summary),
	}
}

// ───────── できること ─────────

pub(super) fn abilities(pt: &mut Painter<'_>, body: Bounds) -> f32 {
	let s = pt.state;
	let flows = s.own_flows();
	let title = if flows.is_empty() { s.tr(Msg::CanEmpty).to_string() } else { s.tr(Msg::CanTitle).replace("{count}", &flows.len().to_string()) };
	let page = open(pt, body, &title, s.tr(Msg::CanSub));
	let current = s.current_can();
	let mut rows = Vec::new();
	if !flows.is_empty() {
		rows.push(Item::Head(s.tr(Msg::CanInstalled)));
		for i in flows {
			rows.push(Item::Row {
				action: Action::SelectCan(Can::Flow(i)),
				on: current == Some(Can::Flow(i)),
				dot: None,
				title: s.flow_title(i),
				note: if s.prep.rests(&s.flow_files[i].fq) { s.tr(Msg::FlowRests).into() } else { s.flow_path_text(i) },
			});
		}
	}
	let recipes = s.addable_recipes();
	if !recipes.is_empty() {
		rows.push(Item::Head(s.tr(Msg::CanAdd)));
		for i in recipes {
			let r = &RECIPES[i];
			rows.push(Item::Row {
				action: Action::SelectCan(Can::Recipe(i)),
				on: current == Some(Can::Recipe(i)),
				dot: None,
				title: if s.i18n.is_japanese() { r.title_ja } else { r.title_en }.to_string(),
				note: s.requires_text(r),
			});
		}
	}
	list(pt, page.list, &rows);
	match current {
		Some(Can::Flow(i)) => detail(pt, page.detail, |pen| flow(pen, i)),
		Some(Can::Recipe(i)) => detail(pt, page.detail, |pen| recipe(pen, &RECIPES[i])),
		None => 0.0,
	}
}

fn flow(pen: &mut Pen<'_, '_>, index: usize) {
	let s = pen.pt.state;
	pen.title(&s.flow_title(index));
	let Some(info) = s.flow_infos.get(index) else { return };
	if !info.description.is_empty() {
		pen.para(&info.description);
	}
	if s.prep.rests(&s.flow_files[index].fq) {
		pen.state(Dot::Off, &s.tr(Msg::FlowRestsWhy).replace("{name}", &s.prep_now().unwrap_or_default()));
		pen.buttons(&[(s.tr(Msg::FlowRestsOpen), Action::SelectTab(crate::state::Tab::Prepare), false)]);
	}
	// 何をきっかけに、何が起きるか。「配信」の段と同じ名前で書く。
	for (group, label) in [Msg::FlowFrom, Msg::FlowThrough, Msg::FlowTo].into_iter().enumerate() {
		let names: Vec<&str> = info.lanes.iter().filter(|l| l.group() == group).map(|l| s.tr(live::lane_name(*l))).collect();
		if !names.is_empty() {
			pen.fact(s.tr(label), &names.join(s.tr(Msg::ListAnd)), None);
		}
	}
	pen.gap(6.0);
	pen.buttons(&[(s.tr(Msg::CardWiring), Action::OpenFlowInStudio(index), false)]);

	pen.head(s.tr(Msg::FlowTry));
	if info.reward_node.is_none() {
		pen.hint(s.tr(Msg::FlowTryReal));
		return;
	}
	if !s.api.online {
		pen.hint(s.tr(Msg::TryOffline));
		return;
	}
	let ja = s.i18n.is_japanese();
	let kinds = [TwitchTrialKind::ChannelPoints, TwitchTrialKind::Follow, TwitchTrialKind::Raid];
	let kinds = kinds.map(|k| (if ja { k.label_ja() } else { k.label_en() }, Action::SelectTrialKind(k), s.trial.kind == k));
	pen.choices(&kinds);
	let who = (s.tr(Msg::TrialActorName), FieldId::TrialName);
	match s.trial.kind {
		TwitchTrialKind::ChannelPoints => {
			reward_choices(pen, false);
			pen.fields(&[(s.tr(Msg::TrialRewardTitle), FieldId::TrialRewardTitle), who, (s.tr(Msg::TrialMessage), FieldId::TrialMessage)]);
		}
		TwitchTrialKind::Raid => pen.fields(&[who, (s.tr(Msg::TrialViewers), FieldId::TrialViewers)]),
		TwitchTrialKind::Follow => pen.fields(&[who]),
	}
	pen.buttons(&[(s.tr(Msg::TrialFireBtn), Action::RunFlowTrial(index), false)]);
	pen.hint(s.tr(Msg::TrialSafetyBanner));
	trial_result(pen);
}

/// Twitch に登録済みの報酬。読めない時は理由を出し、手入力や全部の報酬を選べるままにする。
fn reward_choices(pen: &mut Pen<'_, '_>, any: bool) {
	let s = pen.pt.state;
	let mut items = Vec::new();
	if any {
		items.push((s.tr(Msg::RewardAny), Action::ChooseAnyReward, s.trial.reward_id.is_empty()));
	}
	if let Some(Ok(rewards)) = &s.links.rewards {
		items.extend(rewards.iter().enumerate().map(|(i, r)| (r.title.as_str(), Action::ChooseReward(i), s.trial.reward_id == r.id)));
	}
	if !items.is_empty() {
		pen.choices(&items);
	}
	match &s.links.rewards {
		Some(Ok(rewards)) if !rewards.is_empty() => {}
		Some(Ok(_)) => pen.hint(s.tr(Msg::RewardsNone)),
		Some(Err(_)) => {
			pen.hint(s.tr(Msg::RewardsFailed));
			pen.buttons(&[(s.tr(Msg::RewardsLoad), Action::LoadRewards, false)]);
		}
		None => pen.buttons(&[(s.tr(Msg::RewardsLoad), Action::LoadRewards, false)]),
	}
}

fn recipe(pen: &mut Pen<'_, '_>, r: &RecipeEntry) {
	let s = pen.pt.state;
	let ja = s.i18n.is_japanese();
	pen.title(if ja { r.title_ja } else { r.title_en });
	pen.para(if ja { r.desc_ja } else { r.desc_en });
	let partners: Vec<Partner> = r.requires.iter().filter_map(|name| Partner::of_requirement(name)).collect();
	if !partners.is_empty() {
		pen.head(s.tr(Msg::RecipeNeeds));
		for partner in partners {
			let (dot, note) = s.partner_state(partner);
			let b = area(pen.x, pen.y, pen.w.min(560.0), 40.0);
			let action = Action::SelectPartner(partner);
			if s.hovered == Some(action) {
				pen.pt.rect(b, 11.0, pen.pt.p.card_hover, 0.5, 0.0);
			}
			draw_dot(pen.pt, b.x + 12.0, b.y + 20.0, dot);
			pen.pt.text(b.x + 28.0, b.y, 170.0, 40.0, 14.0, true, pen.pt.p.text, &s.partner_name(partner));
			let color = if dot == Dot::Need { pen.pt.p.warning } else { pen.pt.p.text_muted };
			pen.pt.text(b.x + 200.0, b.y, b.w - 210.0, 40.0, 13.0, false, color, &note);
			pen.pt.hit(action, b);
			pen.gap(44.0);
		}
	}
	if r.id == "channel-point-avatar" {
		pen.head(s.tr(Msg::RewardPick));
		reward_choices(pen, true);
		pen.head(s.tr(Msg::GesturePick));
		let items: Vec<_> = GESTURES.iter().enumerate().map(|(i, g)| (s.tr(g.label), Action::ChooseGesture(i), s.gesture == i)).collect();
		pen.choices(&items);
	}
	pen.gap(12.0);
	pen.buttons(&[(s.tr(Msg::RecipeAdd), Action::AddRecipe, true)]);
	pen.hint(s.tr(Msg::RecipesSafeNote));
}

// ───────── 設定 ─────────

pub(super) fn preferences(pt: &mut Painter<'_>, body: Bounds) -> f32 {
	let s = pt.state;
	let day_ago = (s.score_now() * 1000.0) as i64 - 86_400_000;
	let errors = s.records.iter().filter(|r| r.bad && r.at_ms > day_ago).count();
	let page = open(pt, body, s.tr(Msg::NavSystem), &s.tr(Msg::PrefSub).replace("{profile}", &s.profile_label()));
	let rows: Vec<Item<'_>> = [
		(Pref::Look, Msg::PrefLook, s.tr(s.theme_label()).to_string()),
		(Pref::Start, Msg::PrefStart, String::new()),
		(Pref::Profiles, Msg::PrefProfiles, s.profile_label()),
		(Pref::History, Msg::PrefHistory, String::new()),
		(Pref::Records, Msg::PrefRecords, if errors > 0 { s.tr(Msg::PrefErrors).replace("{count}", &errors.to_string()) } else { String::new() }),
		(Pref::About, Msg::PrefAbout, format!("U.N. Connect {}", s.version)),
	]
	.into_iter()
	.map(|(pref, title, note)| Item::Row { action: Action::SelectPref(pref), on: s.pref == pref, dot: None, title: s.tr(title).to_string(), note })
	.collect();
	list(pt, page.list, &rows);
	match s.pref {
		Pref::Look => detail(pt, page.detail, look),
		Pref::Start => detail(pt, page.detail, start),
		Pref::Profiles | Pref::History => {
			let mut region = page.detail;
			if s.links.waiting_restart && s.is_running() {
				region = save_bar(pt, region, s.tr(Msg::RestartNote), Some((s.tr(Msg::RestartNow), Action::RestartEngine)), None);
			}
			detail(pt, region, if s.pref == Pref::History { history } else { profiles })
		}
		Pref::Records => records(pt, page.detail),
		Pref::About => detail(pt, page.detail, about),
	}
}

fn look(pen: &mut Pen<'_, '_>) {
	let s = pen.pt.state;
	pen.title(s.tr(Msg::PrefLook));
	pen.head(s.tr(Msg::SettingsTheme));
	let themes = [
		(ThemeOption::System, ThemePreference::System, Msg::SettingsThemeSystem, Msg::SettingsThemeSystemSub, None),
		(ThemeOption::AnnularEclipse, ThemePreference::AnnularEclipse, Msg::SettingsThemeAnnular, Msg::SettingsThemeAnnularSub, Some(ThemeId::AnnularEclipse)),
		(ThemeOption::MidnightSun, ThemePreference::MidnightSun, Msg::SettingsThemeMidnight, Msg::SettingsThemeMidnightSub, Some(ThemeId::MidnightSun)),
		(ThemeOption::LunarEclipse, ThemePreference::LunarEclipse, Msg::SettingsThemeLunar, Msg::SettingsThemeLunarSub, Some(ThemeId::LunarEclipse)),
	];
	let gap = 12.0;
	let columns = if pen.w >= 860.0 { 4 } else { 2 };
	let w = ((pen.w - gap * (columns - 1) as f32) / columns as f32).min(230.0);
	for (i, (option, preference, title, sub, id)) in themes.into_iter().enumerate() {
		let b = area(pen.x + (i % columns) as f32 * (w + gap), pen.y + (i / columns) as f32 * 132.0, w, 120.0);
		let on = s.theme_pref == preference;
		let action = Action::SetTheme(option);
		let p = pen.pt.p;
		pen.pt.rect(b, 14.0, if on { p.card_selected } else { p.card }, 0.95, 0.0);
		// 見本は、そのテーマの本物の色で描く。
		let ids: &[ThemeId] = match &id {
			Some(id) => std::slice::from_ref(id),
			None => &[ThemeId::MidnightSun, ThemeId::AnnularEclipse],
		};
		let sample = area(b.x + 10.0, b.y + 10.0, b.w - 20.0, 44.0);
		let part = sample.w / ids.len() as f32;
		for (k, id) in ids.iter().enumerate() {
			let q = ResolvedPalette::build(*id, AppKeyColor::UN_CONNECT, p.richness);
			let r = area(sample.x + part * k as f32, sample.y, part, sample.h);
			pen.pt.rect(r, 8.0, q.bg, 1.0, 0.0);
			pen.pt.rect(area(r.x + 12.0, r.y + 13.0, part * 0.42, 4.0), 2.0, q.text, 0.95, 0.0);
			pen.pt.rect(area(r.x + 12.0, r.y + 25.0, part * 0.30, 4.0), 2.0, q.text_muted, 0.95, 0.0);
			pen.pt.rect(area(r.right() - 42.0, r.y + 15.0, 30.0, 14.0), 7.0, q.gold_key.face_bottom, 1.0, 0.0);
		}
		pen.pt.rect(b, 14.0, if on { p.text } else { p.border }, 0.95, if on { 2.0 } else { 1.0 });
		pen.pt.text(b.x + 14.0, b.y + 62.0, b.w - 28.0, 24.0, 14.0, true, p.text, s.tr(title));
		pen.pt.text(b.x + 14.0, b.y + 86.0, b.w - 28.0, 22.0, 12.0, false, p.text_secondary, s.tr(sub));
		pen.pt.hit(action, b);
	}
	pen.gap((4 / columns) as f32 * 132.0);
	pen.head(s.tr(Msg::SettingsLang));
	let now = s.i18n.preference();
	pen.choices(&[
		(s.tr(Msg::SettingsThemeSystem), Action::SetLocale(0), now == "system"),
		("日本語", Action::SetLocale(1), now == "ja-JP"),
		("English", Action::SetLocale(2), now == "en-US"),
	]);
}

fn start(pen: &mut Pen<'_, '_>) {
	let s = pen.pt.state;
	pen.title(s.tr(Msg::PrefStart));
	pen.gap(8.0);
	pen.switch(s.tr(Msg::SettingsAutoStart), s.tr(Msg::SettingsAutoStartNote), s.settings.auto_start_engine, Action::ToggleAutoStart);
	pen.switch(s.tr(Msg::SettingsTray), s.tr(Msg::SettingsTrayNote), s.settings.system_tray_enabled, Action::ToggleTray);
	pen.head(s.tr(Msg::SettingsClose));
	pen.hint(s.tr(Msg::SettingsCloseNote));
	let names = [Msg::CloseAsk, Msg::AskCloseStop, Msg::AskCloseHide];
	let items: Vec<_> = ON_CLOSE.iter().zip(names).enumerate().map(|(i, (key, msg))| (s.tr(msg), Action::SetOnClose(i), s.settings.on_close == *key)).collect();
	pen.choices(&items);
	pen.head(s.tr(Msg::SettingsUnpm));
	if let Some((text, bad)) = &s.unpm_status {
		pen.state(if *bad { Dot::Need } else { Dot::Good }, text);
	}
	pen.buttons(&[(s.tr(Msg::ActionCheckUpdate), Action::CheckUpdates, false)]);
}

/// 本体が動いていない間の案内。行き止まりにせず、ここから始められる。
fn offline(pen: &mut Pen<'_, '_>) {
	let s = pen.pt.state;
	pen.para(s.tr(if s.is_running() { Msg::LiveStartingSub } else { Msg::PartnerOffline }));
	if !s.is_running() {
		pen.buttons(&[(s.tr(Msg::LiveStart), Action::StartEngine, true)]);
	}
}

fn profiles(pen: &mut Pen<'_, '_>) {
	let s = pen.pt.state;
	pen.title(s.tr(Msg::PrefProfiles));
	pen.para(s.tr(Msg::ProfilesIntro));
	failure(pen);
	if !s.api.online {
		return offline(pen);
	}
	for (i, profile) in s.links.profiles.iter().enumerate() {
		let b = area(pen.x, pen.y, pen.w.min(720.0), 52.0);
		draw_dot(pen.pt, b.x + 10.0, b.y + 26.0, if profile.active { Dot::Good } else { Dot::Off });
		pen.pt.text(b.x + 28.0, b.y + 5.0, b.w - 240.0, 22.0, 14.0, profile.active, pen.pt.p.text, &profile.label);
		pen.pt.text(b.x + 28.0, b.y + 27.0, b.w - 240.0, 20.0, 12.0, false, pen.pt.p.text_muted, &profile.id);
		if profile.active {
			pen.pt.text(b.right() - 150.0, b.y, 150.0, 52.0, 13.0, false, pen.pt.p.text_secondary, s.tr(Msg::ProfileNow));
		} else {
			let label = s.tr(Msg::ProfileUse);
			let w = pen.pt.text_w(label, 13.0, true) + 32.0;
			// 取り込んだばかりの物へ移るのが、次の一手。手直しが要る物は勧めない。
			let next = matches!(&s.links.importing, Importing::Done(done) if done.id == profile.id && done.converted.is_none_or(|(_, todo)| todo == 0));
			pen.pt.key_button(area(b.right() - w, b.y + 6.0, w, 40.0), label, Action::ActivateProfile(i), next);
		}
		pen.gap(58.0);
	}
	pen.head(s.tr(Msg::ImportTitle));
	pen.hint(s.tr(Msg::ImportHint));
	let busy = s.links.importing == Importing::Busy;
	pen.buttons(&[(s.tr(if busy { Msg::ImportBusy } else { Msg::ImportPick }), Action::ImportProfile, false)]);
	match &s.links.importing {
		Importing::No | Importing::Busy => {}
		Importing::Failed(reason) => {
			let reason = if s.i18n.is_japanese() { reason.as_str() } else { "" };
			pen.state(Dot::Need, format!("{} {reason}", s.tr(Msg::ImportFailed)).trim());
		}
		Importing::Done(done) => {
			pen.state(Dot::Good, &s.tr(Msg::ImportDone).replace("{name}", &done.label));
			if let Some((good, todo)) = done.converted {
				pen.para(&s.tr(if todo == 0 { Msg::ImportOldAll } else { Msg::ImportOld }).replace("{done}", &good.to_string()).replace("{todo}", &todo.to_string()));
			}
			if done.keys_left {
				pen.para(s.tr(Msg::ImportKeys));
			}
			if !done.left_out.is_empty() {
				let some: Vec<&str> = done.left_out.iter().take(6).map(String::as_str).collect();
				let more = if done.left_out.len() > some.len() { " …" } else { "" };
				pen.para(&format!("{}{}{more}", s.tr(Msg::ImportLeft), some.join(s.tr(Msg::ListAnd))));
			}
		}
	}
	pen.head(s.tr(Msg::ProfileNew));
	let ja = s.i18n.is_japanese();
	let templates: Vec<_> = PROFILE_TEMPLATES
		.iter()
		.enumerate()
		.map(|(i, t)| (if ja { t.label_ja } else { t.label_en }, Action::SelectProfileTemplate(i), s.selected_template == i))
		.collect();
	pen.choices(&templates);
	if let Some(t) = PROFILE_TEMPLATES.get(s.selected_template) {
		pen.hint(if ja { t.desc_ja } else { t.desc_en });
	}
	pen.fields(&[(s.tr(Msg::TemplatesLabelPlaceholder), FieldId::NewProfileLabel)]);
	pen.buttons(&[(s.tr(Msg::TemplatesCreateBtn), Action::CreateProfileFromTemplate, false)]);
	pen.hint(s.tr(Msg::TemplatesSafeNote));
}

/// 保存のたびに残る控え。
fn history(pen: &mut Pen<'_, '_>) {
	let s = pen.pt.state;
	pen.title(s.tr(Msg::PrefHistory));
	pen.para(s.tr(Msg::PastIntro));
	if !s.api.online {
		return offline(pen);
	}
	if let Some(reason) = &s.past.error {
		let text = if reason.is_empty() || !s.i18n.is_japanese() { s.tr(Msg::SetupFailed) } else { reason };
		pen.state(Dot::Need, text);
	}
	let Some(list) = &s.past.list else { return };
	if list.is_empty() {
		pen.hint(s.tr(Msg::PastNone));
	}
	let label = s.tr(Msg::PastRestore);
	let button = pen.pt.text_w(label, 13.0, true) + 32.0;
	for (i, past) in list.iter().enumerate() {
		let b = area(pen.x, pen.y, pen.w.min(720.0), 52.0);
		let w = b.w - button - 24.0;
		pen.pt.text(b.x, b.y + 5.0, w, 22.0, 14.0, true, pen.pt.p.text, &s.past_title(past));
		pen.pt.text(b.x, b.y + 27.0, w, 20.0, 12.5, false, pen.pt.p.text_muted, &s.past_note(past));
		if !s.past.working {
			pen.pt.key_button(area(b.right() - button, b.y + 6.0, button, 40.0), label, Action::RestorePast(i), false);
		}
		pen.gap(58.0);
	}
}

fn records(pt: &mut Painter<'_>, b: Bounds) -> f32 {
	let s = pt.state;
	let mut pen = Pen { pt, x: b.x, y: b.y + 2.0, w: b.w };
	pen.title(s.tr(Msg::PrefRecords));
	let on = |f| s.log_filter == f;
	pen.choices(&[
		(s.tr(Msg::LogNotable), Action::SetLogFilter(LogFilter::Notable), on(LogFilter::Notable)),
		(s.tr(Msg::LogAll), Action::SetLogFilter(LogFilter::All), on(LogFilter::All)),
		(s.tr(Msg::LogWarn), Action::SetLogFilter(LogFilter::Warn), on(LogFilter::Warn)),
		(s.tr(Msg::LogError), Action::SetLogFilter(LogFilter::Error), on(LogFilter::Error)),
	]);
	let notable = s.log_filter == LogFilter::Notable;
	pen.hint(s.tr(if notable { Msg::LogNotableHint } else { Msg::LogEngineHint }));
	pen.fields(&[(s.tr(Msg::LogFind), FieldId::LogSearch)]);
	let top = pen.y;
	let mut x = b.right();
	// できごとは古い順に自分で減る。消すのは、この窓だけの細かい記録。
	let tools = [(Msg::ActionExportLogs, Action::ExportLogs), (Msg::ActionClearLogs, Action::ClearLogs)];
	for (label, action) in tools.into_iter().take(if notable { 1 } else { 2 }) {
		let w = pen.pt.text_w(s.tr(label), 13.0, true) + 34.0;
		x -= w;
		pen.pt.key_button(area(x, b.y, w, 40.0), s.tr(label), action, false);
		x -= 10.0;
	}
	let pt = pen.pt;
	let frame = area(b.x, top, b.w, b.bottom() - top);
	pt.detail_rect = Some(frame);
	pt.rect(frame, 12.0, pt.p.input_bg, 0.9, 0.0);
	pt.rect(frame, 12.0, pt.p.border, 0.7, 1.0);
	use crate::backend::LogLevel::{Error, Info, Warn};
	let lines: Vec<_> = if notable {
		s.records.iter().filter(|r| s.log_matches(&r.text)).map(|r| (if r.bad { Warn } else { Info }, r.when("%m/%d %H:%M"), r.text.as_str())).collect()
	} else {
		s.logs.iter().filter(|l| s.log_filter.shows(l.level) && s.log_matches(&l.text)).map(|l| (l.level, String::new(), l.text.as_str())).collect()
	};
	let inner = area(frame.x + 14.0, frame.y + 8.0, frame.w - 28.0, frame.h - 16.0);
	pt.with_clip(inner, |pt| {
		if lines.is_empty() {
			pt.text_center(inner, 13.5, false, pt.p.text_muted, s.tr(if s.log_matches("") { Msg::LogNone } else { Msg::FindNone }));
		}
		// 新しいものを上に。開いてすぐ、いま起きたことが読める。
		let mut y = inner.y - s.current_scroll();
		for (level, when, text) in lines.iter().rev() {
			if y > inner.y - 24.0 && y < inner.bottom() {
				let (dot, color) = match level {
					Info => (None, if notable { pt.p.text } else { pt.p.text_secondary }),
					Warn => (Some(Dot::Need), pt.p.text),
					Error => (Some(Dot::Need), pt.p.danger),
				};
				if let Some(dot) = dot {
					draw_dot(pt, inner.x + 6.0, y + 12.0, dot);
				}
				let (x, size) = if notable { (inner.x + 118.0, 13.5) } else { (inner.x + 20.0, 12.5) };
				pt.text(inner.x + 20.0, y, 94.0, 24.0, 12.5, false, pt.p.text_muted, when);
				pt.text(x, y, inner.right() - x, 24.0, size, false, color, text);
			}
			y += 24.0;
		}
	});
	(lines.len() as f32 * 24.0 - inner.h).max(0.0)
}

fn about(pen: &mut Pen<'_, '_>) {
	let s = pen.pt.state;
	pen.title(s.tr(Msg::PrefAbout));
	pen.gap(6.0);
	pen.fact(s.tr(Msg::AboutVersion), s.version, None);
	pen.fact(s.tr(Msg::PrefProfiles), &s.profile_label(), None);
	if let Some(dir) = &s.profile_dir {
		pen.fact(s.tr(Msg::AboutFolder), &dir.display().to_string(), None);
		pen.buttons(&[(s.tr(Msg::ActionOpenFolder), Action::OpenProfileFolder, false)]);
	}
	pen.head(s.tr(Msg::AboutApi));
	pen.fact("Control API", &s.api_url(), Some(Action::CopyApiUrl));
	pen.hint(s.tr(Msg::AboutApiHint));
}
