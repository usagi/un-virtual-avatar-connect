//! 「配信」— 配信で起きたことを、原因から結果への線で時間順に描くホーム。
//!
//! 主役は譜面で、操作は静かに周りへ置く。金のボタンは、いま必要な次の一手がある時だけ1つ出す。

use super::{Painter, area};
use crate::i18n::Msg;
use crate::prep::{Home, PrepAct};
use crate::recap::{RecapAct, event_name};
use crate::score::{AiReply, Chain, Lane, Outcome};
use crate::state::{Action, AppState, FIRST_PURPOSES, FieldId, Remedy, Tab};
use unuit::Bounds;
use unuit_ui::software::{PolyPoint, mix_rgb};

/// 譜面の進む速さ。
pub const PX_PER_SEC: f32 = 13.4;
const MARGIN: f32 = 32.0;

struct Stage {
	x0: f32,
	now_x: f32,
	now: f64,
	lanes: Vec<(Lane, f32)>,
}

impl Stage {
	fn x(&self, t: f64) -> f32 {
		// The most recent eight seconds take 60% of the plot. Hits use the same mapping.
		let age = (self.now - t) as f32;
		let fraction = if age <= 8.0 {
			age * 0.075
		} else {
			0.60 + (age - 8.0) * (0.40 / 52.0)
		};
		self.now_x - (self.now_x - self.x0) * fraction
	}

	fn y(&self, lane: Lane) -> Option<f32> {
		self.lanes.iter().find(|(l, _)| *l == lane).map(|(_, y)| *y)
	}
}

/// 時刻を、譜面がちょうど画素の境目に来る所へそろえる。線のにじみ方が毎回同じになり、ちらつかない。
fn whole_pixel(now: f64, scale: f32) -> f64 {
	let rate = f64::from(PX_PER_SEC * scale);
	(now * rate).floor() / rate
}

pub fn lane_name(lane: Lane) -> Msg {
	match lane {
		Lane::Voice => Msg::LaneVoice,
		Lane::Chat => Msg::LaneChat,
		Lane::Reward => Msg::LaneReward,
		Lane::Game => Msg::LaneGame,
		Lane::Manual => Msg::LaneManual,
		Lane::Ai => Msg::LaneAi,
		Lane::Speech => Msg::LaneSpeech,
		Lane::Subtitle => Msg::LaneSubtitle,
		Lane::Avatar => Msg::LaneAvatar,
		Lane::Camera => Msg::LaneCamera,
		Lane::Obs => Msg::LaneObs,
		Lane::Reply => Msg::LaneReply,
	}
}

fn lane_color(lane: Lane, dark: bool) -> u32 {
	let (on_dark, on_light) = match lane {
		Lane::Voice => (0x7fd8ff, 0x08708a),
		Lane::Chat => (0xb9a2ff, 0x3a5bbf),
		Lane::Reward => (0xff9fc8, 0xb8306c),
		Lane::Game => (0x8fe3c0, 0x2b7550),
		Lane::Ai => (0xffc9a3, 0xa04f17),
		_ => (0xe8dcb6, 0x75591f),
	};
	if dark { on_dark } else { on_light }
}

fn outcome_text(lane: Lane, outcome: Outcome) -> Msg {
	match (outcome, lane) {
		(Outcome::Failed, Lane::Speech) => Msg::StepSpeechFailed,
		(Outcome::Failed, _) => Msg::StepFailed,
		(Outcome::Skipped, _) => Msg::StepSkipped,
		(Outcome::Running, _) => Msg::StepSpeaking,
		(_, Lane::Speech) => Msg::StepSpeech,
		(_, Lane::Subtitle) => Msg::StepSubtitle,
		(_, Lane::Avatar) => Msg::StepAvatar,
		(_, Lane::Camera) => Msg::StepCamera,
		(_, Lane::Obs) => Msg::StepObs,
		(_, Lane::Reply) => Msg::StepReply,
		_ => Msg::StepAi,
	}
}

fn card_width(body: Bounds) -> f32 {
	if body.w >= 1180.0 { 276.0 } else { 232.0 }
}

fn timeline_end(body: Bounds) -> f32 {
	body.right() - MARGIN - card_width(body) - 46.0
}

fn panel_bounds(body: Bounds) -> Bounds {
	area(body.x + 16., body.y + 103., timeline_end(body) - body.x + 7., body.h - 188.)
}

/// 時刻・配線・出演者に依存しない下地だけを背景に合成する。
pub(super) fn draw_panel(pt: &mut Painter<'_>, body: Bounds) {
	let panel = panel_bounds(body);
	pt.rect(panel, 12., pt.p.card_elevated, 0.54, 0.);
	pt.rect(panel, 12., pt.p.border, 0.62, 1.);
}

pub(super) fn draw(pt: &mut Painter<'_>, body: Bounds) {
	if pt.state.needs_first_purpose() {
		draw_first(pt, body);
		return;
	}
	let (title, sub) = pt.state.live_answer();
	draw_heading(pt, body, &title, &sub);
	draw_tools(pt, body);

	let panel = panel_bounds(body);
	let card_w = card_width(body);
	let wide = body.w >= 1120.0;
	let now_x = timeline_end(body);
	let lanes = pt.state.score.lanes(&pt.state.configured_lanes);
	let stage = layout(
		lanes,
		body.y + 158.0,
		body.bottom() - 146.0,
		body.x + if wide { 212.0 } else { 142.0 },
		now_x,
		whole_pixel(pt.state.score_now(), pt.scale),
	);
	pt.text(
		MARGIN,
		body.y + 106.,
		170.,
		22.,
		11.,
		true,
		pt.p.text_secondary,
		"SIGNAL FLOW    /    60 s",
	);
	let split = stage.x(stage.now - 8.);
	pt.text(
		split + 8.,
		body.y + 106.,
		(now_x - split - 8.).max(1.),
		22.,
		11.,
		true,
		pt.p.text_secondary,
		pt.state.tr(Msg::LiveExpanded),
	);
	for age in [30., 8., 6., 4., 2.] {
		let x = stage.x(stage.now - age);
		pt.line(
			x,
			body.y + 130.,
			x,
			body.bottom() - 121.,
			1.,
			pt.p.text,
			if age == 8. { 0.22 } else { 0.065 },
		);
	}
	draw_lanes(pt, &stage, wide);

	let selected = pt.state.selected_chain().map(|c| c.cause);
	let score_area = area(stage.x0, body.y + 118.0, now_x - stage.x0 + 26.0, body.h - 230.0);
	let state = pt.state;
	pt.with_clip(score_area, |pt| {
		for chain in state.score.chains.iter().filter(|c| Some(c.cause) != selected) {
			draw_chain(pt, &stage, chain, false);
		}
		if let Some(chain) = state.selected_chain() {
			draw_chain(pt, &stage, chain, true);
		}
	});
	draw_axis(pt, &stage, body);

	if state.score.chains.is_empty() && state.api.online && !state.worker_stopped() {
		// 線の下に場所があればそこへ、なければ線の上に下地を敷いて置く。
		let last = stage.lanes.last().map_or(body.y + body.h * 0.36, |l| l.1);
		let w = now_x - stage.x0;
		let below = last + 64.0;
		let fits = below + 60.0 < body.bottom() - 90.0;
		let y = if fits {
			below
		} else {
			(stage.lanes.first().map_or(last, |l| l.1) + last) * 0.5 - 26.0
		};
		if !fits {
			let plate = 440.0_f32.min(w);
			pt.rect(area(stage.x0 + (w - plate) * 0.5, y - 12.0, plate, 76.0), 14.0, pt.p.bg, 0.94, 0.0);
		}
		pt.text_center(area(stage.x0, y, w, 28.0), 15.0, true, pt.p.text, state.tr(Msg::LiveEmptyTitle));
		pt.text_center(
			area(stage.x0, y + 27.0, w, 24.0),
			13.0,
			false,
			pt.p.text_secondary,
			state.tr(Msg::LiveEmptySub),
		);
	}
	let side = area(now_x + 46.0, body.y + 148.0, card_w, body.h - 260.0);
	let accent = state
		.selected_chain()
		.map_or(pt.p.text_secondary, |c| lane_color(c.source, pt.p.is_dark));
	pt.rect(
		area(side.x - 12., panel.y, side.w + 24., panel.h),
		12.,
		pt.p.card_elevated,
		0.66,
		0.,
	);
	pt.rect(area(side.x - 12., panel.y, side.w + 24., 38.), 8., accent, 0.18, 0.);
	let label = state.tr(if state.pinned_cause.is_some() {
		Msg::LiveSelected
	} else {
		Msg::LiveLatest
	});
	pt.text(side.x, panel.y + 6., side.w, 26., 12., true, pt.p.text, label);
	for i in 0..6 {
		let x = side.right() - 36. + i as f32 * 6.;
		pt.line(x, panel.y + 25., x + 4., panel.y + 13., 2., accent, 0.9);
	}
	let chain = state.selected_chain();
	let fixable = chain.is_some_and(|c| state.can_fix_reading(c));
	if let Some(chain) = chain.filter(|_| fixable && state.words.fixing) {
		draw_fix(pt, side, chain);
		draw_footer(pt, body);
		return;
	}
	let mut y = chain.map_or(side.y, |chain| draw_card(pt, side, chain));
	let mut x = side.x;
	if let Some(w) = draw_remedy(pt, area(side.x, y + 8.0, card_w, 46.0)) {
		x += w + 10.0;
	}
	let flow = chain.and_then(|c| state.flow_of_chain(c));
	let more = [
		(Msg::CardFixReading, fixable.then_some(Action::FixReading)),
		(Msg::CardWiring, flow.map(Action::OpenFlowInStudio)),
	];
	for (label, action) in more {
		let Some(action) = action else { continue };
		let label = state.tr(label);
		let w = pt.text_w(label, 13.0, true) + 34.0;
		// 横に入らない時は、下の段へ回す。
		if x + w > side.right() && x > side.x {
			(x, y) = (side.x, y + 54.0);
		}
		pt.key_button(area(x, y + 9.0, w, 44.0), label, action, false);
		x += w + 10.0;
	}
	let mut row = y + 68.;
	if row + 60. < panel.bottom() && state.score.chains.len() > 1 {
		pt.text(side.x, row, side.w, 24., 12., true, pt.p.text_secondary, state.tr(Msg::LiveRecent));
		row += 28.;
		for entry in state.score.chains.iter().rev().filter(|c| Some(c.cause) != selected).take(5) {
			if row + 36. > panel.bottom() {
				break;
			}
			let action = Action::SelectChain(entry.cause);
			let b = area(side.x, row, side.w, 34.);
			if state.hovered == Some(action) {
				pt.rect(b, 6., pt.p.card_hover, 0.95, 0.);
			}
			pt.circle(b.x + 8., row + 17., 3., lane_color(entry.source, pt.p.is_dark), 1., 0.);
			let text = if entry.title.is_empty() {
				state.tr(lane_name(entry.source))
			} else {
				event_name(&entry.title).map(|m| state.tr(m)).unwrap_or(&entry.title)
			};
			pt.text(b.x + 20., row, b.w - 20., 34., 13., false, pt.p.text, text);
			pt.hit(action, b);
			row += 36.;
		}
	}
	draw_footer(pt, body);
}

fn cast_width(body: Bounds) -> f32 {
	if body.w >= 1200. {
		330.
	} else if body.w >= 1030. {
		250.
	} else {
		226.
	}
}

// UNAの順序はID順。TwitchやAIの役割とは対応しないので、両者を位置で結び付けない。
type Member<'a> = (&'a str, Option<&'a crate::portraits::Picture>);

fn cast_members(s: &AppState) -> [Option<Member<'_>>; 2] {
	if !s.settings.stage_symbols && !s.cast.is_empty() {
		return [0, 1].map(|i| s.cast.get(i).map(|actor| (actor.name.trim(), actor.image.as_deref())));
	}
	let host = s
		.links
		.twitch
		.as_ref()
		.map(|t| t.broadcaster.trim())
		.filter(|name| !name.is_empty());
	let partner = s.links.ai.as_ref().filter(|ai| ai.configured()).map(|ai| {
		let name = ai.display_name().trim();
		if name.is_empty() { s.tr(Msg::SceneAi) } else { name }
	});
	[host, partner].map(|name| name.map(|n| (n, None)))
}

fn draw_cast(pt: &mut Painter<'_>, body: Bounds) {
	let s = pt.state;
	let w = cast_width(body);
	let x = body.right() - 420. - w;
	let y = body.y;
	let symbols = s.settings.stage_symbols;
	let label = s.tr(if symbols { Msg::LivePortraits } else { Msg::LiveSymbols });
	let b = area(x + w - 89., y + 31., 86., 30.);
	pt.plate(b, Action::ToggleStage, false);
	pt.hit(Action::ToggleStage, b);
	pt.text_center(b, 12., true, pt.p.text, label);
	let members = cast_members(s);
	let count = members.iter().flatten().count();
	if count == 0 {
		pt.text_center(
			area(x, y + 31., w - 92., 30.),
			12.,
			false,
			pt.p.text_secondary,
			s.tr(Msg::LiveNoCast),
		);
		return;
	}
	if !symbols && members.iter().flatten().any(|(_, img)| img.is_none()) {
		pt.text_center(
			area(b.x - 5., b.bottom() + 2., b.w + 10., 20.),
			11.,
			false,
			pt.p.text_secondary,
			s.tr(Msg::LiveWaiting),
		);
	}

	let step = (w - 92.) / 2.;
	for (i, member) in members.into_iter().enumerate() {
		let Some((name, image)) = member else { continue };
		let cx = x + if count == 1 { step } else { step * (i as f32 + 0.5) };
		let tint = if i == 0 { 0xffb18e } else { 0xc5a1ff };
		let live = s.api.online && s.api.live;
		let power = if live { 0.12 } else { 0.22 };
		let edge = step * 0.41;
		pt.run_clipped(false, |c| {
			c.polygon_alpha(
				&[[cx - 10., y + 1.], [cx + 10., y + 1.], [cx + edge, y + 75.], [cx - edge, y + 75.]],
				tint,
				power * 0.28,
			);
			c.radial_gradient(cx, y + 52., step * 0.56, 50., tint, power, tint, 0.);
			c.radial_gradient(cx, y + 75., step * 0.56, 10., tint, power * 2., tint, 0.);
		});
		for sign in [-1., 1.] {
			let mut prev = (cx - edge, y + 75.);
			for n in 1..=20 {
				let t = n as f32 * 0.1 - 1.;
				let at = (cx + edge * t, y + 75. + sign * 4. * (1. - t * t).max(0.).sqrt());
				pt.line(prev.0, prev.1, at.0, at.1, 1., tint, 0.65);
				prev = at;
			}
		}
		if let Some(img) = image {
			let (iw, ih) = (img.size.0 as usize, img.size.1 as usize);
			let scale = (72. / ih as f32).min((step - 4.) / iw as f32);
			let (width, height) = (iw as f32 * scale, ih as f32 * scale);
			pt.run_clipped(false, |c| {
				let _ = c.blit_rgba(&img.rgba, iw, ih, area(cx - width * 0.5, y + 75. - height, width, height), 255);
			});
		} else {
			let cy = y + 52.;
			for sign in [-1., 1.] {
				if i == 0 {
					pt.rect(area(cx + sign * 8. - 5., cy - 38., 10., 28.), 5., tint, 1., 0.);
					pt.rect(area(cx + sign * 8. - 2., cy - 34., 4., 19.), 2., pt.p.bg, 0.55, 0.);
				} else {
					for k in 0..14 {
						let t = k as f32;
						pt.line(cx + sign * 16., cy - 24. + t, cx + sign * (16. - t), cy - 24. + t, 1.6, tint, 1.);
					}
				}
			}
			pt.circle(cx, cy, 20., tint, 1., 0.);
			for sign in [-1., 1.] {
				pt.circle(cx + sign * 7., cy, 2.1, 0x261e36, 1., 0.);
			}
			pt.circle(cx, cy + 4., 1.6, 0x56334b, 1., 0.);
		}
		pt.text_center(area(cx - step * 0.5, y + 78., step, 20.), 12., true, pt.p.text, name);
	}
}

pub(super) fn draw_heading(pt: &mut Painter<'_>, body: Bounds, title: &str, sub: &str) {
	let w = if pt.state.tab == Tab::Control && !pt.state.needs_first_purpose() {
		body.w - 420. - cast_width(body) - MARGIN
	} else {
		(body.w - 420.).max(320.)
	};
	let size = if w < 400.0 && !pt.state.i18n.is_japanese() { 21.0 } else { 29.0 };
	pt.heading(area(body.x + MARGIN, body.y + 14.0, w, 44.0), size, pt.p.text, title);
	pt.text(body.x + MARGIN + 1.0, body.y + 60.0, w, 24.0, 14.0, false, pt.p.text_secondary, sub);
}

/// 配信中にすぐ触る切り替え。本体が実際に受け付けるものだけを置く。
pub(super) fn draw_tools(pt: &mut Painter<'_>, body: Bounds) {
	draw_cast(pt, body);
	let s = pt.state;
	let (y, h) = (body.y + 24.0, 44.0);
	let mut x = body.right() - MARGIN;
	let mut place = |pt: &mut Painter<'_>, label: &str, extra: f32| {
		let w = pt.text_w(label, 13.0, true) + extra;
		x -= w;
		let b = area(x, y, w, h);
		x -= 10.0;
		b
	};
	if !s.is_running() {
		let b = place(pt, s.tr(Msg::LiveStart), 62.0);
		// 選んだ支度があれば、勧めるのは「この支度ではじめる」。
		pt.key_button(b, s.tr(Msg::LiveStart), Action::StartEngine, s.prep.at().is_none());
		return;
	}
	let b = place(pt, s.tr(Msg::ActionStop), 38.0);
	pt.key_button(b, s.tr(Msg::ActionStop), Action::StopEngine, false);
	if !s.api.online {
		return;
	}
	let switches = [
		(s.api.has_ai, !s.api.paused, Msg::LiveAiOn, Msg::LiveAiOff, Action::TogglePause),
		(
			s.configured_lanes.contains(&Lane::Voice),
			!s.api.voice_muted,
			Msg::LiveMicOn,
			Msg::LiveMicOff,
			Action::ToggleVoiceMute,
		),
	];
	for (shown, on, label_on, label_off, action) in switches {
		if !shown {
			continue;
		}
		let label = s.tr(if on { label_on } else { label_off });
		let b = place(pt, label, 56.0);
		pt.plate(b, action, on);
		let (cx, cy) = (b.x + 21.0, b.y + h * 0.5);
		pt.circle(
			cx,
			cy,
			4.0,
			if on { pt.p.live } else { pt.p.text_muted },
			1.0,
			if on { 0.0 } else { 1.4 },
		);
		let color = if on { pt.p.text } else { pt.p.text_secondary };
		pt.text(b.x + 34.0, b.y, b.w - 38.0, h, 13.0, true, color, label);
		pt.hit(action, b);
	}
}

fn layout(lanes: Vec<Lane>, top: f32, bottom: f32, x0: f32, now_x: f32, now: f64) -> Stage {
	let breaks = lanes.windows(2).filter(|w| w[0].group() != w[1].group()).count() as f32;
	let units = lanes.len().saturating_sub(1) as f32 + breaks * 0.7;
	let step = if units > 0.0 {
		((bottom - top) / units).clamp(24.0, 72.0)
	} else {
		0.0
	};
	let mut y = top;
	let mut previous: Option<Lane> = None;
	let lanes = lanes
		.into_iter()
		.map(|lane| {
			if let Some(p) = previous {
				y += step * if p.group() == lane.group() { 1.0 } else { 1.7 };
			}
			previous = Some(lane);
			(lane, y)
		})
		.collect();
	Stage { x0, now_x, now, lanes }
}

fn draw_lanes(pt: &mut Painter<'_>, stage: &Stage, wide: bool) {
	let s = pt.state;
	let faulty = s.faulty_lanes();
	for &(lane, y) in &stage.lanes {
		let fault = faulty.contains(&lane);
		let absent = matches!(lane, Lane::Avatar | Lane::Camera) && s.api.online && !s.suite.avatar.running;
		let muted = (lane == Lane::Voice && s.api.voice_muted) || (lane == Lane::Ai && s.api.paused);
		let x = MARGIN + 6.0;
		if fault {
			pt.circle(x, y, 4.4, pt.p.danger, 1.0, 1.8);
		} else if !s.api.online || s.worker_stopped() || absent || muted {
			pt.circle(x, y, 4.0, pt.p.text_muted, 1.0, 1.4);
		} else {
			pt.circle(x, y, 4.0, pt.p.live, 1.0, 0.0);
		}
		let ink = if fault { pt.p.danger } else { pt.p.text };
		pt.text(x + 16.0, y - 11.0, 90.0, 22.0, 13.5, true, ink, s.tr(lane_name(lane)));
		if wide {
			let note = if fault {
				let note = match s.ai_fault().filter(|_| lane == Lane::Ai) {
					Some(Msg::AiFaultPlan) => Msg::LaneNoteLimit,
					Some(Msg::AiFaultQuota) => Msg::LaneNoteQuota,
					Some(Msg::AiFaultLogin) => Msg::LaneNoteLogin,
					_ if lane == Lane::Ai || s.score.faults.contains_key(&lane) => Msg::LaneNoteFault,
					_ => Msg::LaneNoteCut,
				};
				s.tr(note).to_string()
			} else if absent {
				s.tr(Msg::LaneNoteAbsent).to_string()
			} else if muted {
				s.tr(Msg::LaneNoteMuted).to_string()
			} else {
				lane_note(pt, lane)
			};
			let color = if fault { pt.p.danger } else { pt.p.text_muted };
			pt.text(x + 92.0, y - 10.0, stage.x0 - x - 98.0, 20.0, 12.0, false, color, &note);
		}
		let (color, alpha) = if fault { (pt.p.danger, 0.55) } else { (pt.p.text_muted, 0.26) };
		if fault {
			let mut dash = stage.x0;
			while dash < stage.now_x {
				pt.rect(area(dash, y - 0.5, 5.0_f32.min(stage.now_x - dash), 1.0), 0.0, color, alpha, 0.0);
				dash += 11.0;
			}
		} else {
			pt.rect(area(stage.x0, y - 0.5, stage.now_x - stage.x0, 1.0), 0.0, color, alpha, 0.0);
		}
	}
}

fn lane_note(pt: &Painter<'_>, lane: Lane) -> String {
	let s = pt.state;
	match lane {
		Lane::Voice => s.tr(Msg::LaneNoteMic).to_string(),
		Lane::Chat | Lane::Reward | Lane::Reply => "Twitch".into(),
		Lane::Avatar | Lane::Camera => "U.N. Avatar".into(),
		Lane::Subtitle | Lane::Obs => "OBS".into(),
		Lane::Ai => s
			.score
			.chains
			.iter()
			.rev()
			.find(|c| !c.persona.is_empty())
			.map(|c| c.persona.clone())
			.unwrap_or_default(),
		_ => String::new(),
	}
}

fn draw_axis(pt: &mut Painter<'_>, stage: &Stage, body: Bounds) {
	let (Some(first), Some(last)) = (stage.lanes.first(), stage.lanes.last()) else {
		return;
	};
	let bottom = last.1 + 18.0;
	pt.rect(
		area(stage.now_x, first.1 - 18.0, 1.0, bottom - first.1 + 18.0),
		0.0,
		pt.p.text,
		0.62,
		0.0,
	);
	let y = bottom.min(body.bottom() - 110.0);
	pt.text_center(
		area(stage.now_x - 40.0, y, 80.0, 20.0),
		12.5,
		true,
		pt.p.text,
		pt.state.tr(Msg::LiveNow),
	);
	let past = stage.x(stage.now - 30.);
	for age in [60, 8, 6, 4, 2] {
		let x = stage.x(stage.now - age as f64);
		if stage.now_x - stage.x0 > 450. || age == 8 {
			pt.text_center(area(x - 24., y, 48., 20.), 12., false, pt.p.text_muted, &format!("{age}s"));
		}
	}
	if past > stage.x0 + 20.0 {
		pt.text_center(
			area(past - 50.0, y, 100.0, 20.0),
			12.5,
			false,
			pt.p.text_muted,
			pt.state.tr(Msg::LiveHalfMinute),
		);
	}
}

fn wire(pt: &mut Painter<'_>, a: (f32, f32), b: (f32, f32), color: u32, width: f32, alpha: f32) {
	if alpha <= 0. {
		return;
	}
	let reach = ((b.0 - a.0) * 0.6).max(3.0);
	let mut points = [PolyPoint {
		x: 0.0,
		y: 0.0,
		color,
		alpha,
	}; 17];
	for (i, p) in points.iter_mut().enumerate() {
		let t = i as f32 / 16.0;
		let u = 1.0 - t;
		let (c0, c1, c2, c3) = (u * u * u, 3.0 * u * u * t, 3.0 * u * t * t, t * t * t);
		p.x = c0 * a.0 + c1 * (a.0 + reach) + c2 * (b.0 - reach) + c3 * b.0;
		p.y = (c0 + c1) * a.1 + (c2 + c3) * b.1;
	}
	let dark = pt.p.is_dark;
	let scale = pt.scale;
	let reach = width * 3.2 + 2.0;
	let Some(outer) = pt.clip else { return };
	let snap = |y: f32| (y * scale).round() / scale;
	let (top, bottom) = (a.1.min(b.1) - reach, a.1.max(b.1) + reach);
	// 曲線は縦に単調なので、横の帯に分ければ各画素は近い区間だけを調べればよい。
	// 帯は画素の境目で接し、重ならないため、継ぎ目は濃くならない。
	const STEP: usize = 2;
	for i in (0..16).step_by(STEP) {
		let (p, q) = (points[i].y, points[i + STEP].y);
		let mut from = p.min(q);
		let mut to = p.max(q);
		if from <= top + reach {
			from = top;
		}
		if to >= bottom - reach {
			to = bottom;
		}
		let (from, to) = (snap(from).max(outer.y), snap(to).min(outer.bottom()));
		if to <= from {
			continue;
		}
		let near = &points[i.saturating_sub(1)..=(i + STEP + 1).min(16)];
		pt.with_clip(area(outer.x, from, outer.w, to - from), |pt| {
			pt.run_clipped(false, |c| {
				if dark {
					c.polyline_additive(near, width * 3.2, 0.34, false);
				}
				c.polyline_alpha(near, width, false);
			});
		});
	}
}

fn star(pt: &mut Painter<'_>, x: f32, y: f32, r: f32, color: u32, alpha: f32) {
	let dark = pt.p.is_dark;
	let core = if dark { mix_rgb(color, 0xffffff, 0.78) } else { color };
	pt.run_clipped(false, |c| {
		c.radial_gradient(x, y, r * 4.2, r * 4.2, color, alpha * if dark { 0.55 } else { 0.22 }, color, 0.0)
	});
	pt.draw_star4(x, y, r * 1.7, core, alpha);
}

fn draw_chain(pt: &mut Painter<'_>, stage: &Stage, chain: &Chain, selected: bool) {
	let Some(root_y) = stage.y(chain.source) else { return };
	let color = lane_color(chain.source, pt.p.is_dark);
	let root_x = stage.x(chain.at);
	if stage.x(chain.latest(stage.now)) < stage.x0 {
		return;
	}
	let action = Action::SelectChain(chain.cause);
	let hovered = pt.state.hovered == Some(action);
	let base = if selected {
		1.0
	} else if hovered {
		0.85
	} else {
		0.46
	};
	// 左端へ近づくほど薄くなり、画面の外へ静かに出ていく。
	let fade = |x: f32| ((x - stage.x0) / 150.0).clamp(0.0, 1.0) * base;
	let width = if selected { 2.2 } else { 1.4 };

	for step in chain.steps.iter().filter(|s| s.lane != chain.source) {
		let Some(y) = stage.y(step.lane) else { continue };
		let (from, from_lane) = chain.origin_of(step);
		let Some(from_y) = stage.y(from_lane) else { continue };
		let ink = if step.outcome == Outcome::Failed { pt.p.danger } else { color };
		let (fx, x) = (stage.x(from), stage.x(step.start));
		wire(pt, (fx, from_y), (x.max(fx + 3.0), y), ink, width, fade(x));
	}
	for step in chain.steps.iter().filter(|s| s.lane != chain.source) {
		let Some(y) = stage.y(step.lane) else { continue };
		let x = stage.x(step.start);
		let end = stage.x(step.shown_end(stage.now)).min(stage.now_x);
		let a = fade(end);
		match step.outcome {
			Outcome::Failed => {
				let d = pt.p.danger;
				pt.line(x - 5.0, y - 5.0, x + 5.0, y + 5.0, 2.0, d, a.max(0.55 * base));
				pt.line(x - 5.0, y + 5.0, x + 5.0, y - 5.0, 2.0, d, a.max(0.55 * base));
			}
			Outcome::Skipped => pt.circle(x, y, 4.0, color, a, 1.4),
			_ if step.lane == Lane::Ai => star(pt, x, y, if selected { 6.0 } else { 4.2 }, color, a),
			_ if end - x < 8.0 => pt.circle(x, y, if selected { 4.4 } else { 3.4 }, color, a, 0.0),
			_ => {
				let bar = if selected { 6.0 } else { 4.0 };
				pt.rect(area(x, y - 7.5, end - x, 15.0), 7.5, color, a * 0.22, 0.0);
				pt.rect(area(x, y - bar * 0.5, end - x, bar), bar * 0.5, color, a, 0.0);
				if step.outcome == Outcome::Running {
					star(pt, end, y, 5.0, color, a);
				}
			}
		}
		let hit = area(x.max(stage.x0) - 10.0, y - 13.0, (end - x.max(stage.x0)).max(0.0) + 20.0, 26.0);
		if end > stage.x0 {
			pt.hit(action, hit);
		}
	}
	star(pt, root_x, root_y, if selected { 6.0 } else { 4.2 }, color, fade(root_x));
	if root_x > stage.x0 {
		pt.hit(action, area(root_x - 14.0, root_y - 14.0, 28.0, 28.0));
	}
}

/// 選んだ出来事のいきさつ。描き終えた下端を返す。
fn draw_card(pt: &mut Painter<'_>, b: Bounds, chain: &Chain) -> f32 {
	let s = pt.state;
	let color = lane_color(chain.source, pt.p.is_dark);
	let title = if chain.title.is_empty() {
		s.tr(if chain.simulated {
			Msg::CardTrial
		} else if chain.source == Lane::Ai {
			Msg::CardAiOwn
		} else {
			lane_name(chain.source)
		})
		.to_string()
	} else if let Some(name) = event_name(&chain.title) {
		s.tr(name).to_string()
	} else if matches!(chain.source, Lane::Voice | Lane::Reward) && s.i18n.is_japanese() {
		format!("「{}」", chain.title)
	} else {
		chain.title.clone()
	};
	let mut y = b.y;
	for line in pt.wrap(&title, 16.0, true, b.w, 2) {
		pt.text(b.x, y, b.w, 25.0, 16.0, true, pt.p.text, &line);
		y += 25.0;
	}
	let mut from = s.tr(Msg::CardFrom).replace("{source}", s.tr(lane_name(chain.source)));
	if chain.simulated && !chain.title.is_empty() {
		from = format!("{from} · {}", s.tr(Msg::CardTrial));
	}
	pt.text(b.x, y, b.w, 22.0, 12.5, false, pt.p.text_secondary, &from);
	y += 34.0;

	let mut rows: Vec<(f64, &str, bool)> = Vec::new();
	if chain.source != Lane::Ai {
		rows.push((0.0, s.tr(Msg::StepArrived), false));
	}
	for step in &chain.steps {
		let text = if step.lane == Lane::Ai {
			if chain.ai_reply == Some(AiReply::Silent) {
				Msg::StepAiSilent
			} else {
				Msg::StepAi
			}
		} else {
			outcome_text(step.lane, step.outcome)
		};
		rows.push((step.start - chain.at, s.tr(text), step.outcome == Outcome::Failed));
	}
	rows.sort_by(|a, b| a.0.total_cmp(&b.0));
	let fit = (((b.bottom() - 112.0 - y) / 31.0).floor().max(1.0) as usize).min(rows.len());
	for (i, (after, text, bad)) in rows.iter().take(fit).enumerate() {
		let cy = y + 11.0;
		if i + 1 < fit {
			pt.rect(area(b.x + 62.0, cy, 1.0, 31.0), 0.0, color, 0.5, 0.0);
		}
		let ink = if *bad { pt.p.danger } else { color };
		pt.circle(b.x + 62.5, cy, 3.6, ink, 1.0, 0.0);
		let time = s.tr(Msg::CardAfter).replace("{secs}", &format!("{:.1}", after.max(0.0)));
		let time = if *after < 0.05 { s.tr(Msg::CardZero) } else { &time };
		pt.text(b.x, y, 56.0, 22.0, 12.5, false, pt.p.text_muted, time);
		pt.text(
			b.x + 80.0,
			y,
			b.w - 80.0,
			22.0,
			13.5,
			false,
			if *bad { pt.p.danger } else { pt.p.text },
			text,
		);
		y += 31.0;
	}
	y
}

/// 選んだ出来事で読まれた文から、読み方を直す。
fn draw_fix(pt: &mut Painter<'_>, b: Bounds, chain: &Chain) {
	let s = pt.state;
	let mut y = b.y;
	pt.text(b.x, y, b.w, 25.0, 16.0, true, pt.p.text, s.tr(Msg::CardFixReading));
	y += 30.0;
	for line in pt.wrap(chain.spoken(), 13.5, false, b.w, 3).iter().filter(|l| !l.is_empty()) {
		pt.text(b.x, y, b.w, 21.0, 13.5, false, pt.p.text, line);
		y += 21.0;
	}
	y += 8.0;
	for line in pt.wrap(
		s.tr(if chain.spoken().is_empty() { Msg::FixType } else { Msg::FixPick }),
		12.5,
		false,
		b.w,
		3,
	) {
		pt.text(b.x, y, b.w, 19.0, 12.5, false, pt.p.text_secondary, &line);
		y += 19.0;
	}
	y += 8.0;
	let [surface, reading] = s.typed_word();
	// 下の欄とボタンの場所を残し、入るだけ並べる。
	let (mut x, limit) = (b.x, b.bottom() - 214.0);
	for (i, word) in crate::words::candidates(chain.spoken()).iter().enumerate() {
		let on = *word == surface;
		let w = (pt.text_w(word, 13.0, on) + 24.0).min(b.w);
		if x + w > b.right() && x > b.x {
			(x, y) = (b.x, y + 38.0);
		}
		if y > limit {
			break;
		}
		let chip = area(x, y, w, 32.0);
		let hot = s.hovered == Some(Action::FixWord(i));
		pt.rect(
			chip,
			10.0,
			if on { pt.p.card_selected } else { pt.p.card_elevated },
			if on || hot { 0.95 } else { 0.4 },
			0.0,
		);
		pt.rect(chip, 10.0, if on { pt.p.text_secondary } else { pt.p.border }, 0.9, 1.0);
		pt.text_center(chip, 13.0, on, pt.p.text, word);
		pt.hit(Action::FixWord(i), chip);
		x += w + 8.0;
	}
	y = if x > b.x { y + 44.0 } else { y };
	for (label, id) in [(Msg::WordSurface, FieldId::WordSurface), (Msg::WordReading, FieldId::WordReading)] {
		pt.text(b.x, y, b.w, 18.0, 12.5, true, pt.p.text_secondary, s.tr(label));
		let field = area(b.x, y + 20.0, b.w, 38.0);
		pt.rect(field, 10.0, pt.p.input_bg, 1.0, 0.0);
		pt.rect(field, 10.0, pt.p.border, 1.0, 1.0);
		let inner = area(field.x + 12.0, field.y, field.w - 24.0, field.h);
		match s.active_field.as_ref().filter(|(active, _)| *active == id) {
			Some((_, open)) => {
				pt.draw_focus_ring(field, 10.0);
				pt.edit_text(inner, 14.0, open);
			}
			None => pt.text(inner.x, inner.y, inner.w, inner.h, 14.0, false, pt.p.text, &s.field_text(id)),
		}
		pt.hit(Action::FocusField(id), field);
		y += 66.0;
	}
	if let Some(reason) = &s.words.error {
		pt.text(b.x, y, b.w, 20.0, 12.5, false, pt.p.danger, &s.reason(reason));
		y += 24.0;
	}
	let mut x = b.x;
	let ready = !surface.is_empty() && !reading.is_empty() && !s.words.saving;
	for (label, action, gold) in [(Msg::WordAdd, Action::SaveWord, true), (Msg::ActionBack, Action::StopFixing, false)] {
		if gold && !ready {
			continue;
		}
		let w = pt.text_w(s.tr(label), 14.0, true) + 40.0;
		pt.key_button(area(x, y + 2.0, w, 44.0), s.tr(label), action, gold);
		x += w + 10.0;
	}
}

/// 止まっている所を直す一手の呼び名。
pub(super) fn remedy_label(s: &AppState) -> Option<String> {
	Some(match &s.remedy()? {
		Remedy::StartApp(_, name) => s.tr(Msg::RemedyStartApp).replace("{name}", name),
		Remedy::TestSpeech => s.tr(Msg::RemedyTestSpeech).to_string(),
		Remedy::OpenWiring => s.tr(Msg::RemedyOpenWiring).to_string(),
		Remedy::Reload => s.tr(Msg::RemedyReload).to_string(),
		Remedy::CheckLinks => s.tr(Msg::RemedyCheckLinks).to_string(),
	})
}

/// 止まっている所を直す、唯一の金のボタン。
fn draw_remedy(pt: &mut Painter<'_>, b: Bounds) -> Option<f32> {
	let label = remedy_label(pt.state)?;
	let w = (pt.text_w(&label, 14.0, true) + 36.0).min(b.w);
	pt.key_button(area(b.x, b.y, w, b.h), &label, Action::ApplyRemedy, true);
	Some(w)
}

fn draw_footer(pt: &mut Painter<'_>, body: Bounds) {
	let s = pt.state;
	if !s.api.online {
		return;
	}
	let (y, h) = (body.bottom() - 66.0, 44.0);
	let trials = [
		(Lane::Reward, Msg::LaneReward, Action::TryReward),
		(Lane::Speech, Msg::LaneSpeech, Action::TrySpeech),
	];
	let mut x = body.x + MARGIN;
	if s.api.recording {
		let label = s.tr(Msg::RecapMarkNow);
		let w = pt.text_w(label, 13.0, true) + 38.0;
		pt.key_button(area(x, y, w, h), label, Action::Recap(RecapAct::Mark), false);
		x += w + 26.0;
	}
	if trials.iter().any(|t| s.entry_nodes.contains_key(&t.0)) {
		let lead = s.tr(Msg::LiveTry);
		let w = pt.text_w(lead, 13.0, false);
		pt.text(x, y, w + 4.0, h, 13.0, false, pt.p.text_secondary, lead);
		x += w + 16.0;
		for (lane, label, action) in trials {
			if s.entry_nodes.contains_key(&lane) {
				let w = pt.text_w(s.tr(label), 13.0, true) + 38.0;
				pt.key_button(area(x, y, w, h), s.tr(label), action, false);
				x += w + 10.0;
			}
		}
	}
	let label = s.tr(Msg::HomePick);
	let w = pt.text_w(label, 13.0, true) + 38.0;
	let b = area(body.right() - MARGIN - w, y, w, h);
	if b.x > x + 10.0 {
		pt.key_button(b, label, Action::Prep(PrepAct::Home(Home::Plan)), false);
	}
}

fn draw_first(pt: &mut Painter<'_>, body: Bounds) {
	let s = pt.state;
	draw_heading(pt, body, s.tr(Msg::FirstTitle), s.tr(Msg::FirstSub));
	let gap = 18.0;
	let w = ((body.w - MARGIN * 2.0 - gap * 2.0) / 3.0).min(330.0);
	let x0 = body.x + (body.w - w * 3.0 - gap * 2.0) * 0.5;
	let y = body.y + (body.h * 0.24).max(120.0);
	let texts = [
		(Msg::FirstChat, Msg::FirstChatSub),
		(Msg::FirstAi, Msg::FirstAiSub),
		(Msg::FirstReward, Msg::FirstRewardSub),
	];
	for (i, (title, sub)) in texts.into_iter().enumerate().take(FIRST_PURPOSES.len()) {
		let b = area(x0 + i as f32 * (w + gap), y, w, 164.0);
		let on = s.first_choice == i;
		let action = Action::ChooseFirst(i);
		let fill = if on || s.hovered == Some(action) {
			pt.p.card_selected
		} else {
			pt.p.card
		};
		pt.rect(b, 18.0, fill, 0.92, 0.0);
		pt.rect(
			b,
			18.0,
			if on { pt.p.text } else { pt.p.border },
			if on { 0.95 } else { 0.8 },
			if on { 2.0 } else { 1.0 },
		);
		pt.text(b.x + 24.0, b.y + 26.0, w - 48.0, 28.0, 17.0, true, pt.p.text, s.tr(title));
		let mut ty = b.y + 64.0;
		for line in pt.wrap(s.tr(sub), 13.5, false, w - 48.0, 3) {
			pt.text(b.x + 24.0, ty, w - 48.0, 22.0, 13.5, false, pt.p.text_secondary, &line);
			ty += 23.0;
		}
		pt.hit(action, b);
	}
	let label = s.tr(Msg::FirstStart);
	let bw = pt.text_w(label, 14.0, true) + 60.0;
	pt.key_button(
		area(body.x + (body.w - bw) * 0.5, y + 198.0, bw, 48.0),
		label,
		Action::StartFirst,
		true,
	);
	let more = s.tr(Msg::FirstMore);
	let mw = pt.text_w(more, 13.0, false) + 32.0;
	let mb = area(body.x + (body.w - mw) * 0.5, y + 260.0, mw, 40.0);
	pt.text_center(mb, 13.0, false, pt.p.text_secondary, more);
	pt.hit(Action::SelectTab(Tab::Features), mb);
	let old = s.tr(Msg::FirstOld);
	let ow = pt.text_w(old, 13.0, false) + 32.0;
	let ob = area(body.x + (body.w - ow) * 0.5, y + 302.0, ow, 40.0);
	pt.text_center(ob, 13.0, false, pt.p.text_secondary, old);
	pt.hit(Action::UseEarlier, ob);
}

#[cfg(test)]
mod tests {
	use super::*;
	use crate::{
		AppEvent,
		portraits::waiting_actor,
		setup::{AiSetup, TwitchSetup},
	};
	#[test]
	fn screenshot_cast_uses_roles_in_both_languages() {
		for (locale, host, guest) in [("ja-JP", "配信者", "AI共演者"), ("en-US", "Broadcaster", "AI co-host")] {
			let mut s = AppState::preview_sample(Tab::Control, crate::ThemePreference::AnnularEclipse, locale);
			s.settings.stage_symbols = true;
			assert_eq!(cast_members(&s), [Some((host, None)), Some((guest, None))]);
		}
	}

	#[test]
	fn cast_uses_real_names_without_inventing_a_second_person() {
		for (locale, role) in [("ja-JP", "AI共演者"), ("en-US", "AI co-host")] {
			let mut s = AppState::new(true);
			s.i18n.set_preference(locale, true);
			s.settings.stage_symbols = false;
			s.tab = Tab::Control;
			assert_eq!(cast_members(&s), [None, None]);
			s.links.twitch = Some(TwitchSetup {
				broadcaster: " host ".into(),
				..Default::default()
			});
			s.links.ai = Some(AiSetup {
				raw: serde_json::json!({"configured":true,"enabled":false,"display_name":"Guest"}),
			});
			assert_eq!(cast_members(&s), [Some(("host", None)), None]);
			s.links.ai.as_mut().unwrap().raw["enabled"] = true.into();
			assert_eq!(cast_members(&s), [Some(("host", None)), Some(("Guest", None))]);
			s.handle_backend_event(AppEvent::Cast(vec![waiting_actor("Solo")]));
			assert_eq!(cast_members(&s), [Some(("Solo", None)), None]);
			s.handle_backend_event(AppEvent::Cast(vec![]));
			assert_eq!(cast_members(&s)[1], Some(("Guest", None)));
			s.handle_backend_event(AppEvent::Cast(vec![waiting_actor("  ")]));
			assert_eq!(cast_members(&s), [Some(("", None)), None]);
			s.settings.stage_symbols = true;
			s.links.twitch = None;
			s.links.ai.as_mut().unwrap().raw["display_name"] = " ".into();
			assert_eq!(cast_members(&s), [None, Some((role, None))]);
			s.links.ai = None;
			assert_eq!(cast_members(&s), [None, None]);
		}
	}
}
