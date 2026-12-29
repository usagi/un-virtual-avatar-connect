//! 配信の振り返り。いつ何が起きて、どう応えたかと、盛り上がった所の時刻を見る。

use crate::i18n::Msg;
use crate::score::Lane;
use crate::setup::{Api, SetupCmd};
use crate::state::{Action, AppState, ClipOp, Tab};
use reqwest::Method;
use serde::Deserialize;
use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::time::{Duration, Instant};

/// Twitch の返事を待つ分まで見込む。
const PATIENCE: Duration = Duration::from_secs(40);
/// 配信しながら見ている間に、読み直す間隔。
const REFRESH: Duration = Duration::from_secs(10);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RecapAct {
	Open(usize),
	/// 記録を残すかどうか。
	Switch,
	Mark,
	/// Twitch の動画とクリップを調べる。
	Find,
	PlayHighlight(usize),
	PlayMark(usize),
	PlayClip(usize),
	CopyTimes,
	Remove,
	RemoveYes,
	RemoveNo,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Deserialize)]
#[serde(default)]
pub struct Listed {
	pub id: String,
	pub start: i64,
	pub end: i64,
	pub title: String,
	pub streamed: bool,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Deserialize)]
#[serde(default)]
pub struct Shelf {
	pub on: bool,
	pub current: Option<String>,
	pub items: Vec<Listed>,
}

/// 配信と録画の中での時刻。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Deserialize)]
#[serde(default)]
pub struct Place {
	pub at: i64,
	pub stream: Option<i64>,
	pub record: Option<i64>,
	/// 何本目の録画か。0から。
	pub take: Option<usize>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Deserialize)]
#[serde(default)]
pub struct Highlight {
	#[serde(flatten)]
	pub place: Place,
	pub chat: u32,
	pub kinds: BTreeMap<String, u32>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Deserialize)]
#[serde(default)]
pub struct Happened {
	#[serde(flatten)]
	pub place: Place,
	pub kind: String,
	pub who: String,
	pub what: String,
	pub count: Option<u64>,
	pub did: BTreeMap<String, bool>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Deserialize)]
#[serde(default)]
pub struct Recap {
	pub id: String,
	pub start: i64,
	pub end: i64,
	pub streamed: bool,
	pub title: String,
	pub category: String,
	pub chat: u32,
	pub spoke: u32,
	pub kinds: BTreeMap<String, u32>,
	pub files: Vec<String>,
	pub minutes: Vec<u32>,
	pub highlights: Vec<Highlight>,
	pub marks: Vec<Place>,
	pub events: Vec<Happened>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Deserialize)]
#[serde(default)]
pub struct Clip {
	pub url: String,
	pub title: String,
	pub by: String,
	pub views: u64,
	pub offset: Option<i64>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Deserialize)]
#[serde(default)]
pub struct Found {
	pub video: Option<String>,
	pub clips: Vec<Clip>,
}

#[derive(Default)]
pub struct RecapView {
	/// まだ読んでいなければ `None`。
	pub shelf: Option<Shelf>,
	/// 選んだ記録の番号。選んでいなければ、いちばん新しいもの。
	pub pick: Option<String>,
	pub one: Option<Recap>,
	/// Twitch で調べた結果と、どの記録の分か。
	pub found: Option<(String, Result<Found, String>)>,
	pub finding: bool,
	/// 消してよいかを尋ねている。
	pub asking: bool,
	pub error: Option<String>,
	read_at: Option<Instant>,
}

#[derive(Clone, Debug)]
pub enum RecapCmd {
	Load,
	One(String),
	Switch(bool),
	Mark,
	Find(String),
	Open(String),
	Remove(String),
}

#[derive(Clone, Debug)]
pub enum RecapEvent {
	Shelf(Result<Shelf, String>),
	One(Result<Recap, String>),
	Marked(Result<(), String>),
	Found(String, Result<Found, String>),
	Opened(Result<(), String>),
}

fn read<T: serde::de::DeserializeOwned>(value: Result<Value, String>) -> Result<T, String> {
	serde_json::from_value(value?).map_err(|_| String::new())
}

pub fn run(api: &Api, cmd: RecapCmd, send: &impl Fn(RecapEvent)) {
	send(match cmd {
		RecapCmd::Load => RecapEvent::Shelf(read(api.call(Method::GET, "recaps", None))),
		RecapCmd::One(id) => RecapEvent::One(read(api.call(Method::GET, &format!("recaps/{id}"), None))),
		RecapCmd::Switch(on) => RecapEvent::Shelf(read(api.call(Method::PUT, "recaps", Some(&json!({"on": on}))))),
		RecapCmd::Mark => RecapEvent::Marked(api.call(Method::POST, "recaps/mark", None).map(|_| ())),
		RecapCmd::Find(id) => {
			let found = read(api.patient(Method::GET, &format!("recaps/{id}/twitch"), None, PATIENCE));
			RecapEvent::Found(id, found)
		}
		RecapCmd::Open(url) => RecapEvent::Opened(api.call(Method::POST, "recaps/open", Some(&json!({"url": url}))).map(|_| ())),
		RecapCmd::Remove(id) => RecapEvent::Shelf(read(api.call(Method::DELETE, &format!("recaps/{id}"), None))),
	});
}

/// 1:02:03 の形。
pub fn clock(secs: i64) -> String {
	format!("{}:{:02}:{:02}", secs / 3600, secs / 60 % 60, secs % 60)
}

fn video_url(video: &str, secs: i64) -> String {
	format!("https://www.twitch.tv/videos/{video}?t={}h{}m{}s", secs / 3600, secs / 60 % 60, secs % 60)
}

/// 出来事の種類を、並べる順に。
pub const KINDS: [(&str, Msg); 6] = [
	("raid", Msg::KindRaid),
	("gift", Msg::KindGift),
	("sub", Msg::KindSub),
	("cheer", Msg::KindCheer),
	("follow", Msg::KindFollow),
	("reward", Msg::KindReward),
];

/// Twitch の出来事の番号の、画面での呼び方。
pub fn event_name(event_type: &str) -> Option<Msg> {
	Some(match event_type.strip_prefix("channel.")? {
		"raid" => Msg::KindRaid,
		"subscription.gift" => Msg::KindGift,
		"subscribe" | "subscription.message" => Msg::KindSub,
		"cheer" => Msg::KindCheer,
		"follow" => Msg::KindFollow,
		_ => return None,
	})
}

impl RecapView {
	pub fn at(&self) -> Option<usize> {
		let items = &self.shelf.as_ref()?.items;
		let picked = self.pick.as_ref().and_then(|id| items.iter().position(|i| i.id == *id));
		picked.or((!items.is_empty()).then_some(0))
	}

	pub fn listed(&self) -> Option<&Listed> {
		self.shelf.as_ref()?.items.get(self.at()?)
	}

	pub fn is_current(&self, id: &str) -> bool {
		self.shelf.as_ref().is_some_and(|s| s.current.as_deref() == Some(id))
	}

	/// 選んでいる記録の中身。読み終わっていなければ `None`。
	pub fn shown(&self) -> Option<&Recap> {
		self.one.as_ref().filter(|one| self.listed().is_some_and(|l| l.id == one.id))
	}

	pub fn found(&self) -> Option<&Result<Found, String>> {
		let id = &self.listed()?.id;
		self.found.as_ref().filter(|(of, _)| of == id).map(|(_, found)| found)
	}

	pub fn video(&self) -> Option<&str> {
		self.found()?.as_ref().ok()?.video.as_deref()
	}
}

impl AppState {
	fn recap_cmd(&mut self, cmd: RecapCmd) {
		if !self.preview_mode {
			self.pending_setup.push(SetupCmd::Recap(cmd));
		}
	}

	/// いちばん新しい、終わった配信。
	pub fn last_stream(&self) -> Option<&Listed> {
		let shelf = self.recap.shelf.as_ref()?;
		shelf.items.iter().find(|item| shelf.current.as_ref() != Some(&item.id))
	}

	/// 最初の画面に、前回の配信を出す。
	pub fn load_recaps(&mut self) {
		self.recap.pick = None;
		self.enter_recap();
	}

	pub fn enter_recap(&mut self) {
		if self.api.online {
			self.recap.asking = false;
			self.recap.read_at = Some(Instant::now());
			self.recap_cmd(RecapCmd::Load);
		}
	}

	/// 配信しながら見ている間は、新しくし続ける。
	pub fn refresh_recap(&mut self) {
		let old = self.recap.read_at.is_none_or(|at| at.elapsed() >= REFRESH);
		let running = self.api.recording || self.recap.shelf.as_ref().is_some_and(|s| s.current.is_some());
		if self.tab == Tab::Recap && old && (running || self.recap.shelf.is_none()) {
			self.recap.read_at = Some(Instant::now());
			self.recap_cmd(RecapCmd::Load);
		}
	}

	pub fn recap_event(&mut self, event: RecapEvent) {
		match event {
			RecapEvent::Shelf(Ok(shelf)) => {
				self.recap.error = None;
				self.recap.shelf = Some(shelf);
				if let Some(id) = self.recap.listed().map(|l| l.id.clone()) {
					self.recap_cmd(RecapCmd::One(id));
				}
			}
			RecapEvent::One(Ok(one)) => self.recap.one = Some(one),
			RecapEvent::Shelf(Err(reason)) | RecapEvent::One(Err(reason)) => self.recap.error = Some(reason),
			RecapEvent::Marked(Ok(())) => {
				self.toast = Some(self.tr(Msg::RecapMarked).to_string());
				self.recap.read_at = None;
			}
			RecapEvent::Marked(Err(reason)) | RecapEvent::Opened(Err(reason)) => self.toast = Some(self.reason(&reason)),
			RecapEvent::Opened(Ok(())) => {}
			RecapEvent::Found(id, found) => (self.recap.finding, self.recap.found) = (false, Some((id, found))),
		}
	}

	pub fn recap_action(&mut self, action: Action) -> bool {
		let Action::Recap(act) = action else { return false };
		let asked = std::mem::take(&mut self.recap.asking);
		match act {
			RecapAct::Open(i) => {
				let id = self.recap.shelf.as_ref().and_then(|s| s.items.get(i)).map(|l| l.id.clone());
				if let Some(id) = id {
					self.recap.pick = Some(id.clone());
					self.tab_scroll[Self::tab_index(Tab::Recap)] = 0.0;
					self.recap_cmd(RecapCmd::One(id));
				}
			}
			RecapAct::Switch => {
				let on = self.recap.shelf.as_ref().is_some_and(|s| s.on);
				self.recap_cmd(RecapCmd::Switch(!on));
			}
			RecapAct::Mark => self.recap_cmd(RecapCmd::Mark),
			RecapAct::Find => {
				if let Some(id) = self.recap.listed().map(|l| l.id.clone()).filter(|_| !self.recap.finding) {
					self.recap.finding = true;
					self.recap_cmd(RecapCmd::Find(id));
				}
			}
			RecapAct::PlayHighlight(i) => self.play(self.recap.shown().and_then(|r| r.highlights.get(i)).map(|h| h.place)),
			RecapAct::PlayMark(i) => self.play(self.recap.shown().and_then(|r| r.marks.get(i)).copied()),
			RecapAct::PlayClip(i) => {
				let clip = self.recap.found().and_then(|f| f.as_ref().ok()).and_then(|f| f.clips.get(i));
				if let Some(url) = clip.map(|c| c.url.clone()) {
					self.recap_cmd(RecapCmd::Open(url));
				}
			}
			RecapAct::CopyTimes => {
				if let Some(text) = self.recap_times() {
					self.pending_clip = Some(ClipOp::Copy(text));
				}
			}
			RecapAct::Remove => self.recap.asking = true,
			RecapAct::RemoveYes => {
				if let Some(id) = self.recap.listed().map(|l| l.id.clone()).filter(|_| asked) {
					self.recap.pick = None;
					self.recap_cmd(RecapCmd::Remove(id));
				}
			}
			RecapAct::RemoveNo => {}
		}
		true
	}

	/// 動画を、その時刻から開く。
	fn play(&mut self, place: Option<Place>) {
		let secs = place.and_then(|p| p.stream);
		if let Some(url) = self.recap.video().zip(secs).map(|(video, secs)| video_url(video, secs)) {
			self.recap_cmd(RecapCmd::Open(url));
		}
	}

	pub fn recap_date(&self, ms: i64) -> String {
		let at = jiff::Timestamp::from_millisecond(ms).unwrap_or_default();
		at.to_zoned(jiff::tz::TimeZone::system()).strftime("%Y/%m/%d %H:%M").to_string()
	}

	pub fn recap_length(&self, start: i64, end: i64) -> String {
		let minutes = (end - start).max(0) / 60_000;
		let msg = if minutes < 60 { Msg::RecapMinutes } else { Msg::RecapHours };
		self.tr(msg).replace("{h}", &(minutes / 60).to_string()).replace("{m}", &(minutes % 60).to_string())
	}

	pub fn recap_name(&self, title: &str, streamed: bool) -> String {
		match title {
			"" => self.tr(if streamed { Msg::RecapStream } else { Msg::RecapRecording }).to_string(),
			title => title.to_string(),
		}
	}

	/// 「レイド 1 · フォロー 3」。
	pub fn recap_kinds(&self, kinds: &BTreeMap<String, u32>) -> Vec<String> {
		KINDS.iter().filter_map(|(kind, msg)| Some(format!("{} {}", self.tr(*msg), kinds.get(*kind)?))).collect()
	}

	/// 盛り上がった所のわけ。
	pub fn recap_why(&self, h: &Highlight) -> String {
		let mut why = self.recap_kinds(&h.kinds);
		if h.chat > 0 {
			why.push(self.tr(Msg::RecapChat).replace("{n}", &h.chat.to_string()));
		}
		why.join(" · ")
	}

	/// 配信の中の時刻。録画だけなら、録画の中の時刻。
	pub fn recap_clock(&self, place: &Place) -> String {
		place.stream.or(place.record).map(clock).unwrap_or_default()
	}

	/// 録画の中の時刻。配信の時刻と並べて出す。
	pub fn recap_in_file(&self, place: &Place, takes: usize) -> String {
		let Some(secs) = place.record else { return String::new() };
		let msg = if takes > 1 { Msg::RecapInTake } else { Msg::RecapInFile };
		self.tr(msg).replace("{time}", &clock(secs)).replace("{n}", &(place.take.unwrap_or(0) + 1).to_string())
	}

	/// 起きた事の1行目。だれが、何を、いくつ。
	pub fn recap_what(&self, e: &Happened) -> String {
		let kind = KINDS.iter().find(|(k, _)| *k == e.kind).map_or(e.kind.as_str(), |(_, msg)| self.tr(*msg));
		let count = e.count.and_then(|n| {
			let msg = match e.kind.as_str() {
				"raid" => Msg::CountPeople,
				"cheer" => Msg::CountBits,
				"gift" => Msg::CountGifts,
				"sub" => Msg::CountMonths,
				_ => return None,
			};
			Some(self.tr(msg).replace("{n}", &n.to_string()))
		});
		let who = if e.who.is_empty() { self.tr(Msg::RecapAnonymous) } else { e.who.as_str() };
		let parts = [kind, who, e.what.as_str(), count.as_deref().unwrap_or_default()];
		parts.into_iter().filter(|p| !p.is_empty()).collect::<Vec<_>>().join("  ")
	}

	/// 応えた事と、うまくいかなかった事。
	pub fn recap_did(&self, e: &Happened) -> (String, String) {
		let names = |ok: bool| {
			let mut lanes: Vec<Lane> = e.did.iter().filter(|(_, done)| **done == ok).filter_map(|(what, _)| if what == "ai" { Some(Lane::Ai) } else { Lane::of_output(what) }).collect();
			lanes.sort();
			lanes.dedup();
			lanes.into_iter().map(|lane| self.tr(crate::ui::lane_name(lane))).collect::<Vec<_>>().join(" · ")
		};
		(names(true), names(false))
	}

	/// 写して、編集の手元に置く時刻の一覧。
	pub fn recap_times(&self) -> Option<String> {
		let recap = self.recap.shown()?;
		let mut lines = vec![format!("{}  {}", self.recap_name(&recap.title, recap.streamed), self.recap_date(recap.start))];
		let mut rows: Vec<(Place, String)> = recap.highlights.iter().map(|h| (h.place, self.recap_why(h))).collect();
		rows.extend(recap.marks.iter().map(|m| (*m, self.tr(Msg::RecapMark).to_string())));
		rows.sort_by_key(|(place, _)| place.at);
		for (place, why) in rows {
			let file = if place.stream.is_some() { self.recap_in_file(&place, recap.files.len()) } else { String::new() };
			let link = self.recap.video().zip(place.stream).map(|(video, secs)| video_url(video, secs)).unwrap_or_default();
			let parts = [self.recap_clock(&place), why, file, link];
			lines.push(parts.into_iter().filter(|p| !p.is_empty()).collect::<Vec<_>>().join("  "));
		}
		Some(lines.join("\n"))
	}

	pub fn sample_recap(&mut self) {
		const START: i64 = 1_798_290_000_000;
		let place = |secs: i64| Place { at: START + secs * 1000, stream: Some(secs), record: (secs >= 90).then_some(secs - 90), take: Some(0) };
		let kinds = |list: &[(&str, u32)]| list.iter().map(|(k, n)| (k.to_string(), *n)).collect::<BTreeMap<_, _>>();
		let event = |secs, kind: &str, who: &str, what: &str, count, did: &[(&str, bool)]| Happened {
			place: place(secs),
			kind: kind.into(),
			who: who.into(),
			what: what.into(),
			count,
			did: did.iter().map(|(what, ok)| (format!("flowgraph.{what}"), *ok)).collect(),
		};
		let minutes: Vec<u32> = (0..131u32).map(|i| 4 + i * 7 % 5 + i * 3 % 4 + [(41, 38), (42, 22), (43, 9), (77, 27), (78, 14), (112, 31), (113, 12)].iter().find(|(at, _)| *at == i).map_or(0, |(_, n)| *n)).collect();
		let highlight = |secs, chat, list: &[(&str, u32)]| Highlight { place: place(secs), chat, kinds: kinds(list) };
		let items = vec![
			Listed { id: "3".into(), start: START, end: START + 131 * 60_000, title: "はじめての洞窟、ひとりで潜る".into(), streamed: true },
			Listed { id: "2".into(), start: START - 86_400_000, end: START - 86_400_000 + 95 * 60_000, title: "ゆるっと雑談".into(), streamed: true },
			Listed { id: "1".into(), start: START - 3 * 86_400_000, end: START - 3 * 86_400_000 + 48 * 60_000, title: String::new(), streamed: false },
		];
		self.recap.shelf = Some(Shelf { on: true, current: None, items });
		self.recap.one = Some(Recap {
			id: "3".into(),
			start: START,
			end: START + 131 * 60_000,
			streamed: true,
			title: "はじめての洞窟、ひとりで潜る".into(),
			category: "Minecraft".into(),
			chat: minutes.iter().sum(),
			spoke: 96,
			kinds: kinds(&[("raid", 1), ("gift", 1), ("cheer", 1), ("follow", 2), ("reward", 2)]),
			files: vec!["2026-12-26 21-01-30.mkv".into()],
			minutes,
			highlights: vec![highlight(2464, 48, &[("raid", 1)]), highlight(4624, 34, &[("cheer", 1), ("reward", 1)]), highlight(6700, 38, &[("gift", 1)])],
			marks: vec![place(3127)],
			events: vec![
				event(412, "follow", "みずたま", "", None, &[("bos.output", true), ("tts.speak", true)]),
				event(1505, "reward", "つきみ", "AIに質問", None, &[("bos.output", true), ("tts.speak", true), ("avatar.gesture", true)]),
				event(2484, "raid", "ほしぞら", "", Some(24), &[("bos.output", true), ("tts.speak", true), ("avatar.gesture", true)]),
				event(2530, "follow", "そらまめ", "", None, &[("bos.output", true), ("tts.speak", true)]),
				event(4644, "cheer", "つきみ", "", Some(500), &[("bos.output", true), ("tts.speak", false)]),
				event(4671, "reward", "みずたま", "ズーム", None, &[("unavatar.camera_effect", true)]),
				event(6720, "gift", "ほしぞら", "", Some(5), &[("bos.output", true), ("tts.speak", true)]),
			],
		});
		let clip = |title: &str, by: &str, views, offset| Clip { url: "https://clips.twitch.tv/x".into(), title: title.into(), by: by.into(), views, offset: Some(offset) };
		self.recap.found = Some(("3".into(), Ok(Found { video: Some("1".into()), clips: vec![clip("溶岩に落ちる直前", "みずたま", 41, 2478), clip("AIの名言", "そらまめ", 17, 4660)] })));
	}
}

#[cfg(test)]
mod tests {
	use super::*;
	use crate::theme::ThemePreference;

	fn sample() -> AppState {
		let mut s = AppState::preview_sample(Tab::Recap, ThemePreference::AnnularEclipse, "ja-JP");
		s.sample_recap();
		s
	}

	#[test]
	fn copied_times_hold_marks_in_order_with_links() {
		let text = sample().recap_times().unwrap();
		let lines: Vec<&str> = text.lines().collect();
		assert_eq!(lines.len(), 5);
		assert!(lines[1].starts_with("0:41:04  レイド 1") && lines[1].contains("0:39:34") && lines[1].ends_with("/videos/1?t=0h41m4s"), "{text}");
		assert!(lines[2].starts_with("0:52:07"));
	}

	#[test]
	fn deleting_needs_a_second_press_in_a_row() {
		let mut s = sample();
		s.preview_mode = false;
		let press = |s: &mut AppState, act| s.recap_action(Action::Recap(act));
		press(&mut s, RecapAct::RemoveYes);
		press(&mut s, RecapAct::Remove);
		press(&mut s, RecapAct::CopyTimes);
		press(&mut s, RecapAct::RemoveYes);
		assert!(!s.pending_setup.iter().any(|c| matches!(c, SetupCmd::Recap(RecapCmd::Remove(_)))));
		press(&mut s, RecapAct::Remove);
		press(&mut s, RecapAct::RemoveYes);
		assert!(s.pending_setup.iter().any(|c| matches!(c, SetupCmd::Recap(RecapCmd::Remove(id)) if id == "3")));
	}

	#[test]
	fn a_reply_for_another_record_is_not_shown_here() {
		let mut s = sample();
		s.recap_action(Action::Recap(RecapAct::Open(1)));
		assert!(s.recap.shown().is_none() && s.recap.found().is_none() && s.recap_times().is_none());
	}

	#[test]
	fn failures_are_named_apart_from_what_worked() {
		let s = sample();
		let recap = s.recap.shown().unwrap();
		assert_eq!(s.recap_did(&recap.events[4]), ("字幕".into(), "読み上げ".into()));
		assert_eq!(s.recap_what(&recap.events[2]), "レイド  ほしぞら  24人");
	}
}
