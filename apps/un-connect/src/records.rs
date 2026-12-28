//! できごとの記録。支度の切り替え、アプリ、つながらなくなった相手を、時刻つきで残す。
//!
//! 窓を閉じても残り、問い合わせに添えられる。会話や鍵は入れない。

use crate::i18n::Msg;
use crate::score::Lane;
use crate::state::{AppState, UiSettings};
use serde::{Deserialize, Serialize};
use std::io::Write;
use std::collections::BTreeMap;
use std::path::PathBuf;
use std::time::{Duration, Instant};

/// 残す数。古い物から消える。
const KEEP: usize = 500;
/// つなぎ始めや一瞬の途切れは書かない。これだけ続いたら、つながらなくなったと書く。
const SETTLE: Duration = Duration::from_secs(10);

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Record {
	pub at_ms: i64,
	/// うまくいかなかったこと。
	pub bad: bool,
	pub text: String,
}

impl Record {
	/// この PC の時刻で読む。
	pub fn when(&self, format: &str) -> String {
		let at = jiff::Timestamp::from_millisecond(self.at_ms).unwrap_or_default();
		at.to_zoned(jiff::tz::TimeZone::system()).strftime(format).to_string()
	}
}

/// 最後に見た様子。ここから変わった時だけ書く。
#[derive(Default)]
pub struct Seen {
	running: bool,
	live: bool,
	worker_stopped: bool,
	prep: Option<String>,
	/// 書いた失敗。
	faults: Vec<Lane>,
	/// 止まって見え始めた時刻。
	since: BTreeMap<Lane, Instant>,
	/// 失敗の手がかりを捨てた。消えた印は直った証拠ではないので、次の1回は書かずに覚え直す。
	pub renew: bool,
}

fn file() -> Option<PathBuf> {
	Some(UiSettings::config_path()?.with_file_name("un-connect-records.jsonl"))
}

pub fn load() -> Vec<Record> {
	let Some(path) = file() else { return Vec::new() };
	let raw = std::fs::read_to_string(&path).unwrap_or_default();
	let mut list: Vec<Record> = raw.lines().filter_map(|line| serde_json::from_str(line).ok()).collect();
	if list.len() > KEEP {
		list.drain(..list.len() - KEEP);
		let kept: String = list.iter().filter_map(line).collect();
		let _ = std::fs::write(&path, kept);
	}
	list
}

fn line(record: &Record) -> Option<String> {
	serde_json::to_string(record).ok().map(|text| text + "\n")
}

fn append(record: &Record) -> Option<()> {
	let path = file()?;
	std::fs::create_dir_all(path.parent()?).ok()?;
	let mut out = std::fs::OpenOptions::new().create(true).append(true).open(path).ok()?;
	out.write_all(line(record)?.as_bytes()).ok()
}

/// 個人のフォルダー名を伏せる。
fn without_home(text: &str, home: &str) -> String {
	if home.is_empty() { text.to_string() } else { text.replace(home, "~").replace(&home.replace('\\', "/"), "~") }
}

impl AppState {
	pub fn note(&mut self, bad: bool, text: &str) {
		let home = std::env::var(if cfg!(windows) { "USERPROFILE" } else { "HOME" }).unwrap_or_default();
		let text = without_home(text, &home).split_whitespace().collect::<Vec<_>>().join(" ");
		let record = Record { at_ms: jiff::Timestamp::now().as_millisecond(), bad, text };
		if !self.preview_mode {
			append(&record);
		}
		self.records.push(record);
		if self.records.len() > KEEP {
			self.records.remove(0);
		}
	}

	fn note_name(&mut self, bad: bool, msg: Msg, name: &str) {
		let text = self.tr(msg).replace("{name}", name);
		self.note(bad, &text);
	}

	/// 前に見た時から変わったことを書く。支度は、合図やほかの画面から変わった分も拾う。
	pub fn note_changes(&mut self) {
		let now = self.prep.current().map(|p| (p.id.clone(), p.name.clone()));
		if let Some((id, name)) = now
			&& self.seen.prep.as_ref() != Some(&id)
			&& self.seen.prep.replace(id).is_some()
		{
			self.note_name(false, Msg::RecPrep, &name);
		}
		if self.seen.running && !self.is_running() {
			self.seen = Seen { prep: self.seen.prep.take(), ..Seen::default() };
			self.note_name(false, Msg::RecStopped, "");
		}
		if !self.api.online {
			return;
		}
		if !std::mem::replace(&mut self.seen.running, true) {
			self.seen.live = self.api.live;
			self.note_name(false, Msg::RecStarted, "");
		}
		if std::mem::replace(&mut self.seen.live, self.api.live) != self.api.live {
			self.note_name(false, if self.api.live { Msg::RecLive } else { Msg::RecEnded }, "");
		}
		let stopped = self.worker_stopped();
		if stopped && !self.seen.worker_stopped {
			self.note_name(true, Msg::RecWorker, "");
		}
		self.seen.worker_stopped = stopped;
		let mut faults = self.faulty_lanes();
		self.seen.since.retain(|lane, _| faults.contains(lane));
		faults.retain(|lane| {
			let since = *self.seen.since.entry(*lane).or_insert_with(Instant::now);
			// 実際にやってみて失敗した物は、待たずに書く。
			self.score.faults.contains_key(lane) || self.seen.faults.contains(lane) || since.elapsed() >= SETTLE
		});
		let before = std::mem::replace(&mut self.seen.faults, faults.clone());
		if std::mem::take(&mut self.seen.renew) {
			return;
		}
		let only = |a: &[Lane], b: &[Lane]| a.iter().filter(|l| !b.contains(l)).copied().collect::<Vec<_>>();
		for (lanes, bad, msg) in [(only(&faults, &before), true, Msg::RecFault), (only(&before, &faults), false, Msg::RecFixed)] {
			for lane in lanes {
				let name = self.tr(crate::ui::lane_name(lane)).to_string();
				self.note_name(bad, msg, &name);
				if let Some(reason) = self.ai_fault().filter(|_| bad && lane == Lane::Ai) {
					let reason = self.tr(reason).to_string();
					self.note(true, &reason);
				}
			}
		}
	}

	/// ファイルに残す時の文章。
	pub fn records_text(&self) -> String {
		let head = format!("U.N. Connect {} ({})\n\n", self.version, std::env::consts::OS);
		let lines = self.records.iter().map(|r| format!("{}  {}{}\n", r.when("%Y-%m-%d %H:%M:%S"), if r.bad { "! " } else { "  " }, r.text));
		std::iter::once(head).chain(lines).collect()
	}
}

#[cfg(test)]
mod tests {
	use super::*;
	use crate::state::Tab;
	use crate::theme::ThemePreference;

	#[test]
	fn only_changes_are_written_down() {
		let mut s = AppState::preview_sample(Tab::Control, ThemePreference::LunarEclipse, "ja-JP");
		s.records.clear();
		s.seen = Seen::default();
		s.note_changes();
		s.note_changes();
		assert_eq!(s.records.len(), 1, "{:?}", s.records);
		s.api.live = true;
		s.note_changes();
		let failed = serde_json::json!({"at": "2026-12-27T00:00:00Z", "event": {"kind": "tts_lifecycle", "cause_id": 900, "phase": "failed", "node_id": "t", "utterance_id": "u", "engine": "e"}});
		s.score.ingest(&[failed]);
		s.note_changes();
		s.note_changes();
		assert_eq!(s.records.iter().map(|r| r.bad).collect::<Vec<_>>(), [false, false, true]);
		// 手がかりを捨てただけでは、直ったと書かない。
		s.score.clear();
		s.seen.renew = true;
		s.note_changes();
		assert_eq!(s.records.len(), 3);
		(s.api.online, s.engine_running) = (false, false);
		s.note_changes();
		assert_eq!(s.records.len(), 4);
	}

	#[test]
	fn a_connection_that_is_only_starting_is_not_a_failure() {
		let mut s = AppState::preview_sample(Tab::Control, ThemePreference::LunarEclipse, "ja-JP");
		s.records.clear();
		s.api.issues = vec![crate::backend::EngineIssue { component: "twitch_eventsub".into(), code: String::new(), impact: String::new() }];
		s.note_changes();
		assert!(s.records.iter().all(|r| !r.bad), "{:?}", s.records);
		*s.seen.since.get_mut(&Lane::Reward).unwrap() -= SETTLE;
		s.note_changes();
		assert_eq!(s.records.iter().filter(|r| r.bad).count(), 1);
	}

	#[test]
	fn personal_folders_are_hidden() {
		assert_eq!(without_home(r"C:\Users\someone\a: C:/Users/someone/b", r"C:\Users\someone"), r"~\a: ~/b");
	}
}
