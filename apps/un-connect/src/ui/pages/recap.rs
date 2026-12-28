//! 「振り返り」— 左で配信を選び、右でその1回を1枚で見る。

use super::{Dot, Item, Painter, Pen, area, detail, draw_dot, list, open};
use crate::i18n::Msg;
use crate::recap::{Place, Recap, RecapAct, clock};
use crate::state::Action;
use unuit::Bounds;

const fn act(act: RecapAct) -> Action {
	Action::Recap(act)
}

pub(in crate::ui) fn recap(pt: &mut Painter<'_>, body: Bounds) -> f32 {
	let s = pt.state;
	let page = open(pt, body, s.tr(Msg::RecapTitle), s.tr(Msg::RecapSub));
	let Some(shelf) = s.recap.shelf.as_ref().filter(|_| s.api.online) else {
		return detail(pt, page.detail, |pen| {
			pen.title(s.tr(Msg::NavRecap));
			if s.api.online || s.is_running() {
				pen.para(s.tr(if s.api.online { Msg::RecapReading } else { Msg::LiveStartingSub }));
				failure(pen);
			} else {
				pen.para(s.tr(Msg::RecapOffline));
				pen.buttons(&[(s.tr(Msg::LiveStart), Action::StartEngine, true)]);
			}
		});
	};
	let at = s.recap.at();
	let mut rows = vec![Item::Head(s.tr(Msg::RecapList))];
	for (i, item) in shelf.items.iter().enumerate() {
		let current = s.recap.is_current(&item.id);
		let note = if current { s.tr(Msg::RecapNow).to_string() } else { format!("{} · {}", s.recap_date(item.start), s.recap_length(item.start, item.end)) };
		rows.push(Item::Row { action: act(RecapAct::Open(i)), on: at == Some(i), dot: current.then_some(Dot::Good), title: s.recap_name(&item.title, item.streamed), note });
	}
	if !shelf.items.is_empty() {
		list(pt, page.list, &rows);
	}
	detail(pt, page.detail, |pen| {
		match (s.recap.shown(), at) {
			(Some(recap), _) => whole(pen, recap),
			(None, Some(_)) => {
				pen.para(s.tr(Msg::RecapReading));
				failure(pen);
			}
			(None, None) => {
				pen.title(s.tr(Msg::RecapEmptyTitle));
				pen.para(s.tr(Msg::RecapEmptySub));
				failure(pen);
			}
		}
		pen.head(s.tr(Msg::RecapKeep));
		pen.switch(s.tr(Msg::RecapAuto), s.tr(Msg::RecapAutoNote), shelf.on, act(RecapAct::Switch));
		if let (Some(recap), false) = (s.recap.shown(), s.recap.asking) {
			if !s.recap.is_current(&recap.id) {
				pen.buttons(&[(s.tr(Msg::RecapRemove), act(RecapAct::Remove), false)]);
			}
		} else if s.recap.asking {
			pen.state(Dot::Need, s.tr(Msg::RecapRemoveAsk));
			pen.buttons(&[(s.tr(Msg::RecapRemoveNo), act(RecapAct::RemoveNo), false), (s.tr(Msg::RecapRemoveYes), act(RecapAct::RemoveYes), false)]);
		}
	})
}

fn failure(pen: &mut Pen<'_, '_>) {
	let s = pen.pt.state;
	if let Some(reason) = &s.recap.error {
		pen.state(Dot::Need, &s.reason(reason));
	}
}

fn whole(pen: &mut Pen<'_, '_>, recap: &Recap) {
	let s = pen.pt.state;
	pen.title(&s.recap_name(&recap.title, recap.streamed));
	failure(pen);
	let length = s.recap_length(recap.start, recap.end);
	let about = [s.recap_date(recap.start), length, recap.category.clone()];
	pen.hint(&about.into_iter().filter(|p| !p.is_empty()).collect::<Vec<_>>().join(" · "));
	let mut sums = vec![s.tr(Msg::RecapChat).replace("{n}", &recap.chat.to_string()), s.tr(Msg::RecapSpoke).replace("{n}", &recap.spoke.to_string())];
	sums.extend(s.recap_kinds(&recap.kinds));
	pen.para(&sums.join(" · "));
	graph(pen, recap);

	let video = s.recap.video().is_some();
	pen.head(s.tr(Msg::RecapHighlights));
	if recap.highlights.is_empty() {
		pen.hint(s.tr(Msg::RecapNoHighlights));
	}
	for (i, h) in recap.highlights.iter().enumerate() {
		moment(pen, &(i + 1).to_string(), &h.place, &s.recap_why(h), recap, video.then_some(RecapAct::PlayHighlight(i)));
	}
	if !recap.marks.is_empty() {
		pen.head(s.tr(Msg::RecapMarks));
		for (i, mark) in recap.marks.iter().enumerate() {
			moment(pen, "", mark, s.tr(Msg::RecapMark), recap, video.then_some(RecapAct::PlayMark(i)));
		}
	}
	pen.gap(8.0);
	twitch(pen, recap);
	happened(pen, recap);
	files(pen, recap);
}

/// 1分ごとのコメントの数と、起きた事・盛り上がった所の位置。
fn graph(pen: &mut Pen<'_, '_>, recap: &Recap) {
	const TALL: f32 = 96.0;
	let s = pen.pt.state;
	pen.hint(s.tr(Msg::RecapGraph));
	let b = area(pen.x, pen.y + 24.0, pen.w.min(900.0), TALL);
	let pt = &mut *pen.pt;
	pt.rect(area(b.x, b.bottom(), b.w, 1.0), 0.0, pt.p.border, 1.0, 0.0);
	let count = recap.minutes.len().max(1);
	// 1本が細くなりすぎない所まで、分をまとめる。
	let group = count.div_ceil((b.w / 5.0) as usize).max(1);
	let sums: Vec<f32> = recap.minutes.chunks(group).map(|c| c.iter().sum::<u32>() as f32 / c.len() as f32).collect();
	let most = sums.iter().copied().fold(1.0, f32::max);
	let step = (b.w / sums.len() as f32).min(28.0);
	for (i, n) in sums.iter().enumerate().filter(|(_, n)| **n > 0.0) {
		let h = (n / most * (TALL - 6.0)).max(2.0);
		pt.rect(area(b.x + i as f32 * step, b.bottom() - h, (step - 1.5).max(1.0), h), 1.5, pt.p.text_secondary, 0.55, 0.0);
	}
	let wide = step * count as f32 / group as f32;
	let x = |at: i64| b.x + ((at - recap.start) as f32 / 60_000.0 / count as f32 * wide).clamp(0.0, wide);
	for event in &recap.events {
		let cx = x(event.place.at);
		pt.circle(cx, b.bottom() + 9.0, 3.0, pt.p.text, if event.kind == "raid" || event.kind == "gift" { 1.0 } else { 0.6 }, 0.0);
	}
	for (i, h) in recap.highlights.iter().enumerate() {
		let cx = x(h.place.at);
		pt.rect(area(cx - 0.5, b.y, 1.0, TALL), 0.0, pt.p.text, 0.75, 0.0);
		pt.text_center(area(cx - 14.0, b.y - 22.0, 28.0, 20.0), 12.5, true, pt.p.text, &(i + 1).to_string());
	}
	// 目盛りは5つまでに収まる、切りのよい間隔。
	let every = [5, 10, 15, 30, 60, 120, 240, 480].into_iter().find(|m| count / m <= 5).unwrap_or(720);
	for minute in (0..count).step_by(every) {
		let cx = b.x + minute as f32 / count as f32 * wide;
		pt.text(cx, b.bottom() + 16.0, 60.0, 18.0, 11.5, false, pt.p.text_muted, &format!("{}:{:02}", minute / 60, minute % 60));
	}
	pen.gap(24.0 + TALL + 40.0);
}

fn button_w(pen: &mut Pen<'_, '_>, label: &str) -> f32 {
	pen.pt.text_w(label, 13.0, true) + 32.0
}

/// 1つの時刻。配信の中の時刻を大きく、録画の中の時刻を下に。
fn moment(pen: &mut Pen<'_, '_>, number: &str, place: &Place, why: &str, recap: &Recap, play: Option<RecapAct>) {
	let s = pen.pt.state;
	let b = area(pen.x, pen.y, pen.w.min(720.0), 50.0);
	let file = if place.stream.is_some() { s.recap_in_file(place, recap.files.len()) } else { String::new() };
	pen.pt.text(b.x, b.y + 4.0, 22.0, 22.0, 14.0, true, pen.pt.p.text_muted, number);
	pen.pt.text(b.x + 24.0, b.y + 4.0, 84.0, 22.0, 15.0, true, pen.pt.p.text, &s.recap_clock(place));
	let label = s.tr(Msg::RecapPlay);
	let button = if play.is_some() { button_w(pen, label) } else { 0.0 };
	pen.pt.text(b.x + 112.0, b.y + 4.0, b.w - 124.0 - button, 22.0, 14.0, false, pen.pt.p.text, why);
	pen.pt.text(b.x + 112.0, b.y + 25.0, b.w - 124.0 - button, 20.0, 12.5, false, pen.pt.p.text_muted, &file);
	if let Some(play) = play {
		pen.pt.key_button(area(b.right() - button, b.y + 5.0, button, 40.0), label, act(play), false);
	}
	pen.gap(if file.is_empty() && play.is_none() { 34.0 } else { 54.0 });
}

fn twitch(pen: &mut Pen<'_, '_>, recap: &Recap) {
	let s = pen.pt.state;
	let mut buttons = Vec::new();
	if !recap.highlights.is_empty() || !recap.marks.is_empty() {
		buttons.push((s.tr(Msg::RecapCopy), act(RecapAct::CopyTimes), true));
	}
	if recap.streamed && !s.recap.finding {
		buttons.push((s.tr(if s.recap.found().is_some() { Msg::RecapFindAgain } else { Msg::RecapFind }), act(RecapAct::Find), false));
	}
	if !buttons.is_empty() {
		pen.buttons(&buttons);
	}
	if s.recap.finding {
		pen.hint(s.tr(Msg::RecapFinding));
	}
	let clips = match s.recap.found() {
		Some(Ok(found)) => {
			if found.video.is_none() {
				pen.hint(s.tr(Msg::RecapNoVideo));
			}
			&found.clips
		}
		Some(Err(reason)) => return pen.state(Dot::Need, &s.reason(reason)),
		None => return,
	};
	pen.head(s.tr(Msg::RecapClips));
	if clips.is_empty() {
		pen.hint(s.tr(Msg::RecapNoClips));
	}
	let label = s.tr(Msg::RecapPlay);
	let button = button_w(pen, label);
	for (i, clip) in clips.iter().enumerate() {
		let b = area(pen.x, pen.y, pen.w.min(720.0), 50.0);
		let time = clip.offset.map(clock).unwrap_or_default();
		pen.pt.text(b.x + 24.0, b.y + 4.0, 84.0, 22.0, 15.0, true, pen.pt.p.text, &time);
		pen.pt.text(b.x + 112.0, b.y + 4.0, b.w - 124.0 - button, 22.0, 14.0, false, pen.pt.p.text, &clip.title);
		let note = s.tr(Msg::RecapClipNote).replace("{name}", &clip.by).replace("{n}", &clip.views.to_string());
		pen.pt.text(b.x + 112.0, b.y + 25.0, b.w - 124.0 - button, 20.0, 12.5, false, pen.pt.p.text_muted, &note);
		pen.pt.key_button(area(b.right() - button, b.y + 5.0, button, 40.0), label, act(RecapAct::PlayClip(i)), false);
		pen.gap(54.0);
	}
}

fn happened(pen: &mut Pen<'_, '_>, recap: &Recap) {
	const ROW: f32 = 48.0;
	let s = pen.pt.state;
	pen.head(s.tr(Msg::RecapEvents));
	if recap.events.is_empty() {
		pen.hint(s.tr(Msg::RecapNoEvents));
	}
	// 多い配信では数千件になる。見えている行だけを描く。
	let (top, bottom) = pen.pt.clip.map_or((f32::MIN, f32::MAX), |c| (c.y - ROW, c.bottom()));
	for event in &recap.events {
		let y = pen.y;
		pen.gap(ROW);
		if y < top || y > bottom {
			continue;
		}
		let w = pen.w.min(720.0) - 112.0;
		let p = pen.pt.p;
		pen.pt.text(pen.x + 24.0, y, 84.0, 22.0, 14.0, false, p.text_secondary, &s.recap_clock(&event.place));
		pen.pt.text(pen.x + 112.0, y, w, 22.0, 14.0, true, p.text, &s.recap_what(event));
		let (done, failed) = s.recap_did(event);
		let mut x = pen.x + 112.0;
		if done.is_empty() && failed.is_empty() {
			pen.pt.text(x, y + 21.0, w, 20.0, 12.5, false, p.text_muted, s.tr(Msg::RecapNoReply));
		}
		if !done.is_empty() {
			let text = s.tr(Msg::RecapReplied).replace("{what}", &done);
			pen.pt.text(x, y + 21.0, w, 20.0, 12.5, false, p.text_muted, &text);
			x += pen.pt.text_w(&text, 12.5, false) + 18.0;
		}
		if !failed.is_empty() {
			draw_dot(pen.pt, x + 5.0, y + 31.0, Dot::Need);
			let text = s.tr(Msg::RecapFailed).replace("{what}", &failed);
			pen.pt.text(x + 16.0, y + 21.0, w, 20.0, 12.5, false, p.warning, &text);
		}
	}
}

fn files(pen: &mut Pen<'_, '_>, recap: &Recap) {
	let s = pen.pt.state;
	if recap.files.is_empty() {
		return;
	}
	pen.head(s.tr(Msg::RecapFiles));
	for (i, file) in recap.files.iter().enumerate() {
		let label = if recap.files.len() > 1 { s.tr(Msg::RecapTake).replace("{n}", &(i + 1).to_string()) } else { s.tr(Msg::RecapFile).to_string() };
		pen.fact(&label, if file.is_empty() { s.tr(Msg::RecapFileOpen) } else { file }, None);
	}
}
