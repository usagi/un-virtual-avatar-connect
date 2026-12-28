//! 記録を、見返すためのまとめにする。

use std::collections::BTreeMap;

use serde::Serialize;

use super::{Line, Source, MINUTE};

/// 盛り上がった所として出す数と、間を空ける長さ（分）。
const HIGHLIGHTS: usize = 5;
const APART: usize = 3;
/// 見返す時に、何が起きたかわかるよう、少し前から見せる。
const LEAD: i64 = 20_000;
/// 長すぎる記録でも、画面が重くならないようにする。Twitch の配信は48時間まで。
const MAX_MINUTES: usize = 48 * 60;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize)]
pub(crate) struct Place {
	pub at: i64,
	/// 配信が始まってからの秒。
	#[serde(skip_serializing_if = "Option::is_none")]
	pub stream: Option<i64>,
	/// 録画の中の秒。録画していなければ、ない。
	#[serde(skip_serializing_if = "Option::is_none")]
	pub record: Option<i64>,
	/// 何本目の録画か。
	#[serde(skip_serializing_if = "Option::is_none")]
	pub take: Option<usize>,
}

#[derive(Debug, Serialize)]
pub(crate) struct Highlight {
	#[serde(flatten)]
	pub place: Place,
	pub chat: u32,
	pub kinds: BTreeMap<String, u32>,
}

#[derive(Debug, Serialize)]
pub(crate) struct Happened {
	#[serde(flatten)]
	pub place: Place,
	pub kind: String,
	pub who: String,
	pub what: String,
	pub count: Option<u64>,
	/// 応えた事と、うまくいったか。
	pub did: BTreeMap<String, bool>,
}

#[derive(Debug, Default, Serialize)]
pub(crate) struct Summary {
	pub id: String,
	pub start: i64,
	pub end: i64,
	/// Twitch か OBS で配信した。`false` なら録画だけ。
	pub streamed: bool,
	pub title: String,
	pub category: String,
	pub chat: u32,
	pub spoke: u32,
	pub kinds: BTreeMap<String, u32>,
	/// 録画したファイルの名前。まだ録画していれば空。
	pub files: Vec<String>,
	/// 始まりから1分ごとのコメントの数。
	pub minutes: Vec<u32>,
	pub highlights: Vec<Highlight>,
	pub marks: Vec<Place>,
	pub events: Vec<Happened>,
}

/// 続いていた間。録画は、一時停止していた間も持つ。
struct Span {
	start: i64,
	end: i64,
	file: String,
	pauses: Vec<(i64, i64)>,
}

impl Span {
	fn offset(&self, at: i64) -> Option<i64> {
		if at < self.start || at > self.end {
			return None;
		}
		let paused: i64 = self.pauses.iter().map(|(from, to)| (at.min(*to) - from).max(0)).sum();
		Some((at - self.start - paused) / 1000)
	}
}

fn spans(lines: &[Line], source: Source) -> Vec<Span> {
	let mut spans: Vec<Span> = Vec::new();
	let mut open = false;
	for line in lines {
		match line {
			Line::On { at, source: s } if *s == source => {
				// 本体を起動し直しただけなら、同じものの続き。
				let same = spans.last().is_some_and(|last| *at <= last.end);
				if !same {
					spans.push(Span { start: *at, end: i64::MAX, file: String::new(), pauses: Vec::new() });
				} else if let Some(last) = spans.last_mut() {
					last.end = i64::MAX;
				}
				open = true;
			}
			Line::Off { at, source: s, file } if *s == source => {
				if let Some(last) = spans.last_mut().filter(|_| open) {
					last.end = *at;
					last.file.clone_from(file);
					if let Some(pause) = last.pauses.last_mut() {
						pause.1 = pause.1.min(*at);
					}
				}
				open = false;
			}
			Line::End { at } => {
				if let Some(last) = spans.last_mut().filter(|_| open) {
					last.end = *at;
				}
				open = false;
			}
			Line::Pause { at, on } if source == Source::Record && open => {
				if let Some(last) = spans.last_mut() {
					match (on, last.pauses.last_mut()) {
						(true, _) => last.pauses.push((*at, i64::MAX)),
						(false, Some(pause)) => pause.1 = *at,
						(false, None) => {}
					}
				}
			}
			_ => {}
		}
	}
	spans
}

fn weight(kind: &str) -> f64 {
	match kind {
		"raid" => 10.0,
		"gift" => 6.0,
		"sub" => 5.0,
		"cheer" => 4.0,
		"follow" => 3.0,
		_ => 2.0,
	}
}

/// 盛り上がった分を、強い順に間を空けて選ぶ。返すのは時刻の順。
fn peaks(chat: &[u32], events: &[Vec<&str>]) -> Vec<usize> {
	// 静かな配信でも騒がしい配信でも選べるよう、その配信のふだんの分と比べる。
	let busy: Vec<u32> = chat.iter().copied().filter(|n| *n > 0).collect();
	let usual = f64::from(busy.iter().sum::<u32>()) / busy.len().max(1) as f64;
	let score = |i: usize| {
		let n = f64::from(chat[i]);
		let talk = if n >= 5.0 && n >= usual * 1.5 { n - usual } else { 0.0 };
		talk + events[i].iter().map(|kind| weight(kind)).sum::<f64>()
	};
	let mut order: Vec<(usize, f64)> = (0..chat.len()).map(|i| (i, score(i))).filter(|(_, s)| *s >= 4.0).collect();
	order.sort_by(|a, b| b.1.total_cmp(&a.1).then(a.0.cmp(&b.0)));
	let mut found: Vec<usize> = Vec::new();
	for (i, _) in order {
		if found.len() < HIGHLIGHTS && found.iter().all(|j| i.abs_diff(*j) >= APART) {
			found.push(i);
		}
	}
	found.sort_unstable();
	found
}

pub(crate) fn summarize(id: &str, lines: &[Line], now: Option<i64>) -> Summary {
	let (twitch, obs, record) = (spans(lines, Source::Twitch), spans(lines, Source::Obs), spans(lines, Source::Record));
	// 見返す時に使うのは Twitch の動画なので、Twitch の始まりを先に見る。
	let stream = if twitch.is_empty() { &obs } else { &twitch };
	let first = lines.iter().map(Line::at).min().unwrap_or_default();
	let start = stream.first().or(record.first()).map_or(first, |s| s.start).min(first);
	let last = lines.iter().map(Line::at).max().unwrap_or_default();
	let end = now.unwrap_or(last).max(start);

	let place = |at: i64| {
		let take = record.iter().position(|span| span.offset(at).is_some());
		Place {
			at,
			stream: stream.iter().rev().find(|s| s.start <= at).map(|s| (at - s.start) / 1000),
			record: take.and_then(|i| record[i].offset(at)),
			take,
		}
	};
	let mut summary = Summary {
		id: id.into(),
		start,
		end,
		streamed: !stream.is_empty(),
		files: record.iter().map(|s| s.file.clone()).collect(),
		..Summary::default()
	};
	let minute = |at: i64| (((at - start) / MINUTE).max(0) as usize).min(MAX_MINUTES - 1);
	let count = minute(end) + 1;
	summary.minutes = vec![0; count];
	for line in lines {
		match line {
			Line::Info { title, category, .. } => (summary.title, summary.category) = (title.clone(), category.clone()),
			Line::Event { at, kind, who, what, count } => {
				*summary.kinds.entry(kind.clone()).or_default() += 1;
				summary.events.push(Happened {
					place: place(*at),
					kind: kind.clone(),
					who: who.clone(),
					what: what.clone(),
					count: *count,
					did: BTreeMap::new(),
				});
			}
			Line::Did { event, what, ok, .. } => {
				if let Some(event) = summary.events.get_mut(*event) {
					*event.did.entry(what.clone()).or_default() |= ok;
				}
			}
			Line::Minute { at, chat, spoke } => {
				summary.chat += chat;
				summary.spoke += spoke;
				// 数えた1分のまん中が入る所へ足す。
				summary.minutes[minute(*at + MINUTE / 2).min(count - 1)] += chat;
			}
			Line::Mark { at } => summary.marks.push(place(*at)),
			_ => {}
		}
	}
	let mut events: Vec<Vec<&str>> = vec![Vec::new(); count];
	for event in &summary.events {
		events[minute(event.place.at).min(count - 1)].push(&event.kind);
	}
	let highlights = peaks(&summary.minutes, &events).into_iter().map(|i| {
		let inside = summary.events.iter().filter(|e| minute(e.place.at) == i);
		let at = inside.filter(|e| weight(&e.kind) >= 3.0).map(|e| e.place.at).min().unwrap_or(start + i as i64 * MINUTE);
		let mut kinds: BTreeMap<String, u32> = BTreeMap::new();
		for kind in &events[i] {
			*kinds.entry((*kind).into()).or_default() += 1;
		}
		Highlight { place: place((at - LEAD).max(start)), chat: summary.minutes[i], kinds }
	});
	summary.highlights = highlights.collect();
	summary
}

#[cfg(test)]
mod tests {
	use super::*;

	const T: i64 = 1_700_000_000_000;

	fn event(at: i64, kind: &str) -> Line {
		Line::Event { at, kind: kind.into(), who: "兎".into(), what: String::new(), count: None }
	}

	fn minute(i: i64, chat: u32) -> Line {
		Line::Minute { at: T + i * MINUTE, chat, spoke: 1 }
	}

	#[test]
	fn times_follow_the_twitch_video_and_leave_out_recording_pauses() {
		let lines = [
			Line::On { at: T + 5_000, source: Source::Obs },
			Line::On { at: T, source: Source::Twitch },
			Line::On { at: T + 60_000, source: Source::Record },
			Line::Pause { at: T + 120_000, on: true },
			Line::Pause { at: T + 150_000, on: false },
			Line::Mark { at: T + 180_000 },
			Line::Off { at: T + 200_000, source: Source::Record, file: "a.mkv".into() },
			Line::Mark { at: T + 210_000 },
			Line::On { at: T + 220_000, source: Source::Record },
			Line::Mark { at: T + 230_000 },
			Line::End { at: T + 240_000 },
		];
		let s = summarize("x", &lines, None);
		let marks: Vec<_> = s.marks.iter().map(|m| (m.stream, m.record, m.take)).collect();
		assert_eq!(marks, [(Some(180), Some(90), Some(0)), (Some(210), None, None), (Some(230), Some(10), Some(1))]);
		assert_eq!((s.start, s.end, s.files), (T, T + 240_000, vec!["a.mkv".to_string(), String::new()]));
	}

	#[test]
	fn a_restarted_engine_keeps_the_recording_time() {
		let lines = [
			Line::On { at: T, source: Source::Record },
			Line::End { at: T + 100_000 },
			Line::On { at: T + 400, source: Source::Record },
			Line::Mark { at: T + 200_000 },
		];
		let s = summarize("x", &lines, Some(T + 300_000));
		assert_eq!((s.marks[0].record, s.files.len(), s.streamed), (Some(200), 1, false));
	}

	#[test]
	fn busy_minutes_and_big_events_stand_out_with_a_little_before_them() {
		let mut lines = vec![Line::On { at: T, source: Source::Twitch }];
		lines.extend((0..30).map(|i| minute(i, if i == 10 { 40 } else if i == 11 { 30 } else { 6 })));
		lines.push(event(T + 20 * MINUTE + 30_000, "raid"));
		lines.push(event(T + 25 * MINUTE, "follow"));
		let s = summarize("x", &lines, Some(T + 30 * MINUTE));
		let found: Vec<_> = s.highlights.iter().map(|h| (h.place.stream.unwrap(), h.chat, h.kinds.len())).collect();
		assert_eq!(found, [(10 * 60 - 20, 40, 0), (20 * 60 + 10, 6, 1)]);
		assert_eq!((s.chat, s.spoke), (28 * 6 + 70, 30));
	}

	#[test]
	fn an_empty_or_broken_record_does_not_stop_the_page() {
		let s = summarize("x", &[], None);
		assert_eq!((s.minutes.len(), s.highlights.len()), (1, 0));
		let s = summarize("x", &[Line::Did { at: 5, event: 9, what: "ai".into(), ok: true }], None);
		assert!(s.events.is_empty());
	}
}
