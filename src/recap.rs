//! 配信の振り返り。配信か録画のあいだに起きた事と、それにどう応えたかを、この PC にだけ残す。
//!
//! 1回の配信は、起きた順に1行ずつ足していくファイル1つ。途中で止まっても、そこまでが残る。
//! コメントの中身と、コメントした人の名前は残さない。数だけを1分ごとに残す。

mod summary;
pub(crate) mod watch;

pub(crate) use summary::{summarize, Summary};

use std::collections::{HashMap, VecDeque};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, MutexGuard};

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::control_events::{ControlEvent, TtsLifecyclePhase};

/// これより短い中断は、同じ配信の続きとみなす。
const SAME_STREAM: i64 = 10 * MINUTE;
pub(crate) const MINUTE: i64 = 60_000;
/// 残す配信の数。古いものから消す。
const KEEP: usize = 100;
/// 同じ出来事が、別の接続からもう一度届いた時に見分ける数。
const REMEMBER: usize = 512;
/// フォルダーの中にこの名前のファイルがある間は、残さない。
const OFF: &str = "off";

/// 配信か録画をしていると教えてくれる相手。
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum Source {
	Twitch,
	Obs,
	Record,
}

/// ファイルの1行。時刻は、1970年からのミリ秒。
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "k", rename_all = "snake_case")]
pub(crate) enum Line {
	/// 配信か録画が始まった時刻。
	On { at: i64, source: Source },
	Off {
		at: i64,
		source: Source,
		/// 録画したファイルの名前。
		#[serde(default, skip_serializing_if = "String::is_empty")]
		file: String,
	},
	/// 録画の一時停止と再開。
	Pause { at: i64, on: bool },
	Info { at: i64, title: String, category: String },
	Event {
		at: i64,
		kind: String,
		who: String,
		#[serde(default, skip_serializing_if = "String::is_empty")]
		what: String,
		#[serde(default, skip_serializing_if = "Option::is_none")]
		count: Option<u64>,
	},
	/// `event` 番目の出来事が引き起こした事。
	Did { at: i64, event: usize, what: String, ok: bool },
	/// `at` から1分のコメントと、声で応えた数。
	Minute { at: i64, chat: u32, spoke: u32 },
	Mark { at: i64 },
	End { at: i64 },
}

impl Line {
	pub fn at(&self) -> i64 {
		match self {
			Self::On { at, .. }
			| Self::Off { at, .. }
			| Self::Pause { at, .. }
			| Self::Info { at, .. }
			| Self::Event { at, .. }
			| Self::Did { at, .. }
			| Self::Minute { at, .. }
			| Self::Mark { at }
			| Self::End { at } => *at,
		}
	}
}

#[derive(Debug, Default)]
struct Tally {
	at: i64,
	/// 同じコメントが複数の受け口へ届くので、チャンネルと受け口ごとに数える。
	chat: HashMap<(String, String), u32>,
	spoke: u32,
}

impl Tally {
	fn line(&self) -> Line {
		let mut channels: HashMap<&str, u32> = HashMap::new();
		for ((channel, _), n) in &self.chat {
			let most = channels.entry(channel).or_default();
			*most = (*most).max(*n);
		}
		Line::Minute { at: self.at, chat: channels.values().sum(), spoke: self.spoke }
	}
}

/// いま書いている記録。
#[derive(Debug)]
struct Open {
	id: String,
	lines: Vec<Line>,
	events: usize,
	/// 原因の番号から、何番目の出来事か。
	causes: HashMap<u64, usize>,
	tally: Tally,
}

#[derive(Debug, Default)]
struct Inner {
	open: Option<Open>,
	/// Twitch・OBS の配信・録画が始まった時刻。止まっていれば `None`。
	on: [Option<i64>; 3],
	/// Twitch か OBS が、一度でも応えた。
	reached: bool,
	seen: VecDeque<(String, Option<usize>)>,
	tests: VecDeque<u64>,
}

#[derive(Debug)]
pub(crate) struct Recorder {
	dir: Option<PathBuf>,
	inner: Mutex<Inner>,
}

pub(crate) fn now() -> i64 {
	jiff::Timestamp::now().as_millisecond()
}

fn valid(id: &str) -> bool {
	id.len() == 15 && id.bytes().enumerate().all(|(i, b)| if i == 8 { b == b'-' } else { b.is_ascii_digit() })
}

fn read(path: &Path) -> Result<Vec<Line>, String> {
	let text = std::fs::read_to_string(path).map_err(|_| "その記録は、もうありません。")?;
	// 書いている途中で止まった最後の行は、読めなくてよい。
	Ok(text.lines().filter_map(|line| serde_json::from_str(line).ok()).collect())
}

impl Recorder {
	pub fn new(conf: Option<&Path>) -> Self {
		Self { dir: conf.and_then(Path::parent).map(|p| p.join("recaps")), inner: Mutex::default() }
	}

	fn lock(&self) -> MutexGuard<'_, Inner> {
		self.inner.lock().unwrap_or_else(|e| e.into_inner())
	}

	fn path(&self, id: &str) -> Result<PathBuf, String> {
		let dir = self.dir.as_ref().filter(|_| valid(id)).ok_or("その記録は、もうありません。")?;
		Ok(dir.join(format!("{id}.jsonl")))
	}

	/// 配信のあいだ、記録を残す設定か。
	pub fn enabled(&self) -> bool {
		self.dir.as_ref().is_some_and(|dir| !dir.join(OFF).exists())
	}

	pub fn enable(&self, on: bool) -> Result<(), String> {
		let dir = self.dir.as_ref().ok_or("プロファイルを開いていません。")?;
		let mut inner = self.lock();
		let failed = |e: std::io::Error| format!("設定を保存できません: {e}");
		prepare(dir).map_err(failed)?;
		let flag = dir.join(OFF);
		if on {
			if flag.exists() {
				std::fs::remove_file(flag).map_err(failed)?;
			}
			self.resume(&mut inner, now());
		} else {
			std::fs::write(flag, "").map_err(failed)?;
			self.finish(&mut inner, now());
		}
		Ok(())
	}

	/// いま書いている記録の番号。
	pub fn current(&self) -> Option<String> {
		self.lock().open.as_ref().map(|open| open.id.clone())
	}

	/// 配信か録画の途中か。
	pub fn busy(&self) -> bool {
		self.lock().on.iter().any(Option::is_some)
	}

	/// 始まりと終わりを知る相手がいるか。
	pub fn can_tell(&self) -> bool {
		self.lock().reached || crate::preparation::ObsLink::find().is_ok()
	}

	fn reach(&self) {
		self.lock().reached = true;
	}

	pub fn is_on(&self, source: Source) -> bool {
		self.lock().on[source as usize].is_some()
	}

	/// 新しい順。
	pub fn ids(&self) -> Vec<String> {
		let entries = self.dir.as_ref().and_then(|dir| std::fs::read_dir(dir).ok());
		let names = entries.into_iter().flatten().flatten().filter_map(|e| e.file_name().into_string().ok());
		let mut ids: Vec<String> = names.filter_map(|n| n.strip_suffix(".jsonl").filter(|id| valid(id)).map(str::to_string)).collect();
		ids.sort_unstable_by(|a, b| b.cmp(a));
		ids
	}

	pub fn lines(&self, id: &str) -> Result<Vec<Line>, String> {
		if let Some(open) = self.lock().open.as_ref().filter(|open| open.id == id) {
			let mut lines = open.lines.clone();
			lines.push(open.tally.line());
			return Ok(lines);
		}
		read(&self.path(id)?)
	}

	pub fn remove(&self, id: &str) -> Result<(), String> {
		let path = self.path(id)?;
		if self.current().as_deref() == Some(id) {
			return Err("いま残している記録です。配信が終わってから消してください。".into());
		}
		std::fs::remove_file(path).map_err(|e| format!("消せませんでした: {e}"))
	}

	pub fn mark(&self) -> Result<(), String> {
		let mut inner = self.lock();
		if inner.open.is_none() {
			return Err("配信も録画も、まだ始まっていません。".into());
		}
		self.put(&mut inner, Line::Mark { at: now() });
		Ok(())
	}

	/// 配信か録画が始まった、または止まった。
	pub fn signal(&self, source: Source, start: Option<i64>, file: &str) {
		let mut inner = self.lock();
		let old = inner.on[source as usize];
		// OBS につなぎ直すたびに、始まりの計算が少しずれる。
		if old.zip(start).is_some_and(|(a, b)| (a - b).abs() < 5_000) {
			return;
		}
		inner.on[source as usize] = start;
		if !self.enabled() || old == start {
			return;
		}
		let time = now();
		if let Some(at) = start {
			if inner.open.is_none() {
				self.resume(&mut inner, time);
				return;
			}
			if old.is_some() {
				self.put(&mut inner, Line::Off { at, source, file: String::new() });
			}
			self.put(&mut inner, Line::On { at, source });
		} else {
			self.put(&mut inner, Line::Off { at: time, source, file: file.to_string() });
			if inner.on.iter().all(Option::is_none) {
				self.finish(&mut inner, time);
			}
		}
	}

	pub fn pause(&self, on: bool) {
		self.put(&mut self.lock(), Line::Pause { at: now(), on });
	}

	pub fn info(&self, title: &str, category: &str) {
		let mut inner = self.lock();
		let Some(open) = &inner.open else { return };
		let last = open.lines.iter().rev().find_map(|l| match l {
			Line::Info { title, category, .. } => Some((title.as_str(), category.as_str())),
			_ => None,
		});
		if last != Some((title, category)) {
			self.put(&mut inner, Line::Info { at: now(), title: title.into(), category: category.into() });
		}
	}

	/// Twitch の出来事。同じものが別の接続から届いたら、応えた事だけを最初の1つへ足す。
	pub fn event(&self, message: &str, event_type: &str, event: &Value, who: &str, cause: Option<u64>) {
		let Some(line) = event_line(now(), event_type, event, who) else { return };
		let mut inner = self.lock();
		let known = inner.seen.iter().find(|(id, _)| !message.is_empty() && id == message).map(|(_, index)| *index);
		let index = known.unwrap_or_else(|| {
			let index = inner.open.as_mut().map(|open| {
				open.events += 1;
				open.events - 1
			});
			self.put(&mut inner, line);
			remember(&mut inner.seen, (message.to_string(), index));
			index
		});
		if let (Some(open), Some(index), Some(cause)) = (&mut inner.open, index, cause) {
			open.causes.insert(cause, index);
		}
	}

	/// 本体の中で起きた事のうち、数えるものと、出来事への応えを拾う。
	pub fn observe(&self, event: &ControlEvent) {
		let mut inner = self.lock();
		match event {
			ControlEvent::TwitchChatReceived { node_id, channel_login, .. } => {
				if let Some(open) = &mut inner.open {
					*open.tally.chat.entry((channel_login.clone(), node_id.clone())).or_default() += 1;
				}
			}
			ControlEvent::FlowgraphTriggered { cause_id, .. } => remember(&mut inner.tests, *cause_id),
			ControlEvent::FlowgraphEffect { cause_id, feature, ok, .. } => {
				// 声は、受け付けた時ではなく、話し終えた時に数える。
				if feature != SPEAK || !ok {
					self.did(&mut inner, *cause_id, feature, *ok);
				}
			}
			ControlEvent::TtsLifecycle { cause_id, phase, .. } => {
				let ok = match phase {
					TtsLifecyclePhase::Completed => true,
					TtsLifecyclePhase::Failed => false,
					_ => return,
				};
				if ok && cause_id.is_none_or(|cause| !inner.tests.contains(&cause)) {
					if let Some(open) = &mut inner.open {
						open.tally.spoke += 1;
					}
				}
				if let Some(cause) = cause_id {
					self.did(&mut inner, *cause, SPEAK, ok);
				}
			}
			ControlEvent::AiTurnDecision { cause_id: Some(cause), speak, .. } if speak.as_deref().is_some_and(|s| !s.trim().is_empty()) => {
				self.did(&mut inner, *cause, "ai", true);
			}
			_ => {}
		}
	}

	fn did(&self, inner: &mut Inner, cause: u64, what: &str, ok: bool) {
		let Some(event) = inner.open.as_ref().and_then(|open| open.causes.get(&cause)).copied() else { return };
		self.put(inner, Line::Did { at: now(), event, what: what.into(), ok });
	}

	/// 1分ごとの数を書く。
	pub fn tick(&self) {
		let mut inner = self.lock();
		let time = now();
		if inner.open.as_ref().is_some_and(|open| time >= open.tally.at + MINUTE) {
			self.flush(&mut inner, time);
		}
	}

	/// 本体を終える。すぐに起動し直せば、同じ記録の続きになる。
	pub fn close(&self) {
		self.finish(&mut self.lock(), now());
	}

	fn flush(&self, inner: &mut Inner, time: i64) {
		if let Some(open) = &mut inner.open {
			let line = std::mem::replace(&mut open.tally, Tally { at: time, ..Tally::default() }).line();
			self.put(inner, line);
		}
	}

	fn finish(&self, inner: &mut Inner, time: i64) {
		self.flush(inner, time);
		self.put(inner, Line::End { at: time });
		inner.open = None;
	}

	/// 記録を始める。直前の記録の続きなら、同じファイルへ足す。
	fn resume(&self, inner: &mut Inner, time: i64) {
		let Some(start) = inner.on.iter().flatten().min().copied() else { return };
		if inner.open.is_some() {
			return;
		}
		let Some(dir) = &self.dir else { return };
		if let Err(error) = prepare(dir) {
			log::warn!("《振り返り》 記録を始められません: {error}");
			return;
		}
		let ids = self.ids();
		let last = ids.first().and_then(|id| Some((id.clone(), read(&self.path(id).ok()?).ok()?)));
		let last = last.filter(|(_, lines)| lines.iter().map(Line::at).max().is_some_and(|end| time - end < SAME_STREAM || start < end));
		let (id, lines) = last.unwrap_or_else(|| {
			let at = jiff::Timestamp::from_millisecond(time).unwrap_or_default().to_zoned(jiff::tz::TimeZone::system());
			(at.strftime("%Y%m%d-%H%M%S").to_string(), Vec::new())
		});
		for old in ids.iter().filter(|old| **old != id).skip(KEEP - 1) {
			let _ = self.path(old).map(std::fs::remove_file);
		}
		let stopped = lines.iter().map(Line::at).max().filter(|_| !matches!(lines.last(), Some(Line::End { .. })));
		let events = lines.iter().filter(|l| matches!(l, Line::Event { .. })).count();
		inner.seen.clear();
		inner.open = Some(Open { id, lines, events, causes: HashMap::new(), tally: Tally { at: time, ..Tally::default() } });
		if let Some(at) = stopped {
			self.put(inner, Line::End { at });
		}
		for (source, at) in [Source::Twitch, Source::Obs, Source::Record].into_iter().zip(inner.on) {
			if let Some(at) = at {
				self.put(inner, Line::On { at, source });
			}
		}
	}

	fn put(&self, inner: &mut Inner, line: Line) {
		let Some(open) = &mut inner.open else { return };
		let written = self.path(&open.id).and_then(|path| {
			let mut text = serde_json::to_string(&line).map_err(|e| e.to_string())?;
			text.push('\n');
			let file = std::fs::OpenOptions::new().create(true).append(true).open(path);
			file.and_then(|mut file| file.write_all(text.as_bytes())).map_err(|e| e.to_string())
		});
		if let Err(error) = written {
			log::warn!("《振り返り》 書き込めません: {error}");
		}
		open.lines.push(line);
	}
}

const SPEAK: &str = "flowgraph.tts.speak";

fn remember<T>(list: &mut VecDeque<T>, item: T) {
	if list.len() >= REMEMBER {
		list.pop_front();
	}
	list.push_back(item);
}

/// 視聴者の名前が入るので、Git へ入らないようにもしておく。
fn prepare(dir: &Path) -> std::io::Result<()> {
	std::fs::create_dir_all(dir)?;
	let ignore = dir.join(".gitignore");
	if !ignore.exists() {
		std::fs::write(ignore, "*\n")?;
	}
	Ok(())
}

fn event_line(at: i64, event_type: &str, event: &Value, who: &str) -> Option<Line> {
	// サブギフトは、贈った側の1件だけを残す。
	if event_type == "channel.subscribe" && event["is_gift"] == true {
		return None;
	}
	let (kind, _) = crate::web_interface::stage::KINDS.iter().find(|(_, types)| types.contains(&event_type))?;
	let count = event[match event_type {
		"channel.raid" => "viewers",
		"channel.cheer" => "bits",
		"channel.subscription.gift" => "total",
		"channel.subscription.message" => "cumulative_months",
		_ => "",
	}]
	.as_u64();
	let anonymous = event["is_anonymous"] == true;
	let who = if anonymous { String::new() } else { who.to_string() };
	let what = event["reward"]["title"].as_str().unwrap_or_default().to_string();
	Some(Line::Event { at, kind: (*kind).into(), who, what, count })
}

#[cfg(test)]
mod tests {
	use super::*;
	use serde_json::json;

	struct Dir(PathBuf);

	impl Dir {
		fn new(name: &str) -> Self {
			let dir = std::env::temp_dir().join(format!("unc-recap-{name}-{}", std::process::id()));
			let _ = std::fs::remove_dir_all(&dir);
			std::fs::create_dir_all(&dir).unwrap();
			Self(dir)
		}

		fn recorder(&self) -> Recorder {
			Recorder::new(Some(&self.0.join("conf.toml")))
		}
	}

	impl Drop for Dir {
		fn drop(&mut self) {
			let _ = std::fs::remove_dir_all(&self.0);
		}
	}

	fn chat(node: &str) -> ControlEvent {
		ControlEvent::TwitchChatReceived {
			cause_id: Some(1),
			node_id: node.into(),
			channel_login: "usagi".into(),
			sender_login: "secret_viewer".into(),
			text_chars: 3,
			observed_at: String::new(),
		}
	}

	fn effect(cause_id: u64, feature: &str, ok: bool) -> ControlEvent {
		ControlEvent::FlowgraphEffect { cause_id, node_id: "n".into(), feature: feature.into(), ok }
	}

	#[test]
	fn nothing_is_kept_unless_streaming_or_recording() {
		let dir = Dir::new("idle");
		let r = dir.recorder();
		r.event("m", "channel.follow", &json!({}), "兎", None);
		r.observe(&chat("a"));
		assert!(r.mark().is_err());
		r.close();
		assert!(!dir.0.join("recaps").exists());
	}

	#[test]
	fn events_arriving_twice_are_one_and_reactions_find_their_cause() {
		let dir = Dir::new("events");
		let r = dir.recorder();
		r.signal(Source::Obs, Some(now()), "");
		let raid = json!({"viewers": 12});
		r.event("m1", "channel.raid", &raid, "友だち", Some(7));
		r.event("m1", "channel.raid", &raid, "友だち", Some(8));
		r.event("m2", "channel.subscribe", &json!({"is_gift": true}), "もらった人", Some(9));
		r.event("m3", "channel.ban", &json!({}), "だれか", Some(10));
		r.event("m4", "channel.cheer", &json!({"is_anonymous": true, "bits": 100}), "ignored", None);
		r.observe(&effect(7, "flowgraph.bos.output", true));
		r.observe(&effect(8, "flowgraph.avatar.gesture", false));
		r.observe(&effect(7, SPEAK, true));
		r.observe(&effect(99, "flowgraph.bos.output", true));
		for node in ["a", "a", "b"] {
			r.observe(&chat(node));
		}
		let id = r.current().unwrap();
		let lines = r.lines(&id).unwrap();
		let events: Vec<_> = lines.iter().filter(|l| matches!(l, Line::Event { .. })).collect();
		assert!(matches!(events[..], [Line::Event { count: Some(12), .. }, Line::Event { who, count: Some(100), .. }] if who.is_empty()));
		let did: Vec<_> = lines.iter().filter_map(|l| if let Line::Did { event, what, ok, .. } = l { Some((*event, what.as_str(), *ok)) } else { None }).collect();
		assert_eq!(did, [(0, "flowgraph.bos.output", true), (0, "flowgraph.avatar.gesture", false)]);
		assert!(matches!(lines.last(), Some(Line::Minute { chat: 2, .. })));
		r.close();
		let text = std::fs::read_to_string(dir.0.join("recaps").join(format!("{id}.jsonl"))).unwrap();
		assert!(!text.contains("secret_viewer") && text.contains("友だち"));
		assert_eq!(std::fs::read_to_string(dir.0.join("recaps/.gitignore")).unwrap(), "*\n");
	}

	#[test]
	fn a_restart_in_the_middle_continues_the_same_record() {
		let dir = Dir::new("restart");
		let start = now() - 60 * MINUTE;
		let first = dir.recorder();
		first.signal(Source::Obs, Some(start), "");
		first.event("m1", "channel.follow", &json!({}), "一", None);
		let id = first.current().unwrap();
		drop(first); // 終わりを書けずに止まった。
		let second = dir.recorder();
		second.signal(Source::Obs, Some(start), "");
		assert_eq!(second.current().as_deref(), Some(id.as_str()));
		second.event("m2", "channel.follow", &json!({}), "二", Some(5));
		second.observe(&effect(5, "flowgraph.bos.output", true));
		let lines = second.lines(&id).unwrap();
		assert!(lines.iter().any(|l| matches!(l, Line::End { .. })));
		assert!(lines.iter().any(|l| matches!(l, Line::Did { event: 1, .. })));
	}

	#[test]
	fn a_later_stream_gets_its_own_record_and_old_ones_go() {
		let dir = Dir::new("later");
		let recaps = dir.0.join("recaps");
		std::fs::create_dir_all(&recaps).unwrap();
		for i in 0..KEEP + 5 {
			std::fs::write(recaps.join(format!("20200101-{i:06}.jsonl")), "{\"k\":\"mark\",\"at\":5}\n").unwrap();
		}
		let r = dir.recorder();
		r.signal(Source::Record, Some(now()), "");
		r.signal(Source::Record, None, "a.mkv");
		assert_eq!(r.current(), None);
		let ids = r.ids();
		assert_eq!(ids.len(), KEEP);
		assert!(ids[0].as_str() > "2026" && !ids.contains(&"20200101-000000".to_string()));
		assert!(r.lines(&ids[0]).unwrap().iter().any(|l| matches!(l, Line::Off { file, .. } if file == "a.mkv")));
		r.remove(&ids[0]).unwrap();
		assert!(r.lines(&ids[0]).is_err());
		assert!(r.remove("../conf").is_err());
	}

	#[test]
	fn switching_off_stops_and_switching_on_picks_up_a_running_stream() {
		let dir = Dir::new("switch");
		let r = dir.recorder();
		r.enable(false).unwrap();
		r.signal(Source::Twitch, Some(now()), "");
		assert_eq!((r.enabled(), r.current()), (false, None));
		r.enable(true).unwrap();
		assert!(r.current().is_some());
		let id = r.current().unwrap();
		assert!(r.remove(&id).is_err());
		r.enable(false).unwrap();
		assert_eq!(r.current(), None);
	}
}
