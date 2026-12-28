//! 「配信の譜面」— 本体の Control Event を、原因と結果のつながりへ組み立てる。
//!
//! つながりは本体が付ける `cause_id` だけで決める。時刻の近さからは推測しない。
//! 番号のない古い本体では、線で結べない出来事を表示しない。

use serde_json::Value;
use std::collections::{BTreeMap, HashMap, VecDeque};

/// これより古い出来事は画面の外なので捨てる。
pub const KEEP_SECS: f64 = 90.0;
/// 完了の通知を取りこぼした再生を、いつまでも続いて見せないための上限。
const MAX_RUNNING_SECS: f64 = 60.0;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Lane {
	Voice,
	Chat,
	Reward,
	Game,
	Manual,
	Ai,
	Speech,
	Subtitle,
	Avatar,
	Camera,
	Obs,
	Reply,
}

impl Lane {
	/// 0 = 入口、1 = AI、2 = 出口。
	pub fn group(self) -> usize {
		match self {
			Lane::Voice | Lane::Chat | Lane::Reward | Lane::Game | Lane::Manual => 0,
			Lane::Ai => 1,
			_ => 2,
		}
	}

	pub fn of_output(feature: &str) -> Option<Self> {
		Some(match feature.strip_prefix("flowgraph.")? {
			"tts.speak" => Lane::Speech,
			"bos.output" => Lane::Subtitle,
			"unavatar.camera_effect" => Lane::Camera,
			"twitch.chat_send" => Lane::Reply,
			f if f.starts_with("avatar.") || f == "unmfz.publish" => Lane::Avatar,
			f if f.starts_with("obs.set_") || f == "obs.request" => Lane::Obs,
			_ => return None,
		})
	}

	fn of_ingress(feature: &str) -> Option<Self> {
		Some(match feature.strip_prefix("flowgraph.ingress.")? {
			"voice" => Lane::Voice,
			"twitch" => Lane::Chat,
			"twitch_eventsub" => Lane::Reward,
			_ => return None,
		})
	}
}

/// 本体の問題がどの段を止めているか。画面に段のない問題は `None`。
pub fn lane_of_component(component: &str) -> Option<Lane> {
	Some(match component {
		"voice" => Lane::Voice,
		"twitch_irc" => Lane::Chat,
		"twitch_eventsub" => Lane::Reward,
		"stream_perception" => Lane::Game,
		"ai_reaction" => Lane::Ai,
		_ => return None,
	})
}

/// 構成ファイルが実際に使っている段。使っていない機能の段は出さない。
pub fn lanes_in_flow(raw: &str) -> Vec<Lane> {
	let mut lanes: Vec<Lane> = raw
		.split('"')
		.filter(|part| part.starts_with("flowgraph."))
		.flat_map(|feature| {
			let ai = (feature == "flowgraph.ai.observe" || feature.starts_with("flowgraph.ingress.ai_")).then_some(Lane::Ai);
			[Lane::of_ingress(feature), Lane::of_output(feature), ai]
		})
		.flatten()
		.collect();
	lanes.sort();
	lanes.dedup();
	lanes
}

/// 画面から試し打ちできる段と、そのノード ID。本体が外からの発火を許す入口だけを返す。
pub fn entry_nodes(raw: &str) -> Vec<(Lane, String)> {
	let Ok(doc) = raw.parse::<toml::Table>() else { return Vec::new() };
	doc.get("nodes")
		.and_then(toml::Value::as_array)
		.into_iter()
		.flatten()
		.filter_map(|node| {
			let lane = match node.get("feature")?.as_str()? {
				"flowgraph.ingress.twitch_eventsub" => Lane::Reward,
				"flowgraph.tts.speak" => Lane::Speech,
				_ => return None,
			};
			Some((lane, node.get("id")?.as_str()?.to_string()))
		})
		.collect()
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Outcome {
	Running,
	Done,
	Failed,
	/// 古くなった等の理由で、本体が意図して出さなかった。
	Skipped,
}

#[derive(Clone, Debug)]
pub struct Step {
	pub lane: Lane,
	pub start: f64,
	pub end: f64,
	pub outcome: Outcome,
	key: String,
	node: String,
}

impl Step {
	/// この結果を出したノードの完全名。AI の判断など、ノードのない段では空。
	pub fn node(&self) -> &str {
		&self.node
	}

	pub fn shown_end(&self, now: f64) -> f64 {
		if self.outcome == Outcome::Running {
			now.min(self.start + MAX_RUNNING_SECS)
		} else {
			self.end
		}
	}
}

/// AI が今回の出来事にどう応じたか。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AiReply {
	Spoke,
	Silent,
}

#[derive(Clone, Debug)]
pub struct Chain {
	pub cause: u64,
	pub source: Lane,
	pub at: f64,
	/// 発話・コメント本文、報酬名など。分からなければ空。
	pub title: String,
	/// AI が話した言葉。
	pub said: String,
	pub persona: String,
	pub ai_reply: Option<AiReply>,
	pub simulated: bool,
	pub steps: Vec<Step>,
}

impl Chain {
	/// 線の出どころ。直前の AI の判断、なければ出来事そのもの。
	pub fn origin_of(&self, step: &Step) -> (f64, Lane) {
		self.steps
			.iter()
			.filter(|s| s.lane == Lane::Ai && step.lane != Lane::Ai && s.start <= step.start)
			.map(|s| (s.start, Lane::Ai))
			.next_back()
			.unwrap_or((self.at, self.source))
	}

	/// 読み上げられた文。AI が話したならその言葉、コメントと声なら届いた文。
	/// 報酬や通知の文は配線が作り、本体も本文を知らせないので、分からない（空）。
	pub fn spoken(&self) -> &str {
		match self.source {
			_ if !self.said.is_empty() => &self.said,
			Lane::Chat | Lane::Voice => &self.title,
			_ => "",
		}
	}

	pub fn latest(&self, now: f64) -> f64 {
		self.steps.iter().map(|s| s.shown_end(now)).fold(self.at, f64::max)
	}
}

#[derive(Clone, Debug)]
pub struct LaneFault {
	pub node_id: String,
	/// 読み上げエンジン名。ほかの段では空。
	pub engine: String,
}

#[derive(Default)]
pub struct Score {
	pub chains: VecDeque<Chain>,
	/// 最後の実行が失敗した段。次の成功で消える。
	pub faults: BTreeMap<Lane, LaneFault>,
	/// マイクから最後に聞き取れた言葉。
	pub heard: String,
	/// この起動のあいだに、最後まで話せたことがある。
	pub spoke: bool,
	seen: Vec<Lane>,
	engines: HashMap<String, String>,
}

impl Score {
	pub fn clear(&mut self) {
		*self = Self::default();
	}

	pub fn chain(&self, cause: u64) -> Option<&Chain> {
		self.chains.iter().rev().find(|c| c.cause == cause)
	}

	/// 構成にある段と、実際に出来事が通った段。
	pub fn lanes(&self, configured: &[Lane]) -> Vec<Lane> {
		let mut lanes = configured.to_vec();
		lanes.extend(&self.seen);
		lanes.sort();
		lanes.dedup();
		lanes
	}

	/// 古い出来事を消す。`keep` だけは残す。
	pub fn prune(&mut self, now: f64, keep: Option<u64>) {
		self.chains.retain(|c| Some(c.cause) == keep || now - c.latest(now) < KEEP_SECS);
	}

	/// `/events/history` の行を古い順に取り込む。画面が変わる内容があれば `true`。
	pub fn ingest(&mut self, rows: &[Value]) -> bool {
		let mut changed = false;
		for row in rows {
			let (Some(at), Some(event)) = (row.get("at").and_then(Value::as_str).and_then(parse_time), row.get("event")) else {
				continue;
			};
			changed |= self.apply(at, event);
		}
		changed
	}

	fn apply(&mut self, at: f64, e: &Value) -> bool {
		let text = |key: &str| e.get(key).and_then(Value::as_str).unwrap_or("");
		let Some(cause) = e.get("cause_id").and_then(Value::as_u64) else { return false };
		match text("kind") {
			"voice_recognition" if text("phase") == "final" => {
				self.heard = text("text").trim().to_string();
				self.root(cause, Lane::Voice, at).title = self.heard.clone();
			}
			"twitch_chat_received" => {
				self.root(cause, Lane::Chat, at);
			}
			"twitch_event_sub_received" => {
				let title = match text("reward_title") {
					"" => text("event_type").to_string(),
					title => title.to_string(),
				};
				self.root(cause, Lane::Reward, at).title = title;
			}
			"flowgraph_triggered" => {
				let source = Lane::of_ingress(text("feature")).unwrap_or(Lane::Manual);
				self.root(cause, source, at).simulated = true;
			}
			"channel_datum" => {
				// コメント本文は受信の通知に含まれないため、同じ番号で最初に流れた文字を使う。
				let Some(chain) = self.chains.iter_mut().rev().find(|c| c.cause == cause && c.source == Lane::Chat && c.title.is_empty()) else {
					return false;
				};
				chain.title = text("content").trim().to_string();
			}
			"ai_turn_decision" => {
				let channel = text("observation_channel");
				let source = if channel.starts_with("obs:") { Lane::Game } else { Lane::Ai };
				let said = text("speak").trim().to_string();
				let spoke = !said.is_empty();
				let persona = text("persona_id").to_string();
				let chain = self.root(cause, source, at);
				(chain.persona, chain.said) = (persona, said);
				chain.ai_reply = Some(if spoke { AiReply::Spoke } else { AiReply::Silent });
				self.step(cause, Lane::Ai, ("", ""), at, Outcome::Done);
			}
			"tts_lifecycle" => {
				let node = text("node_id").to_string();
				self.engines.insert(node.clone(), text("engine").to_string());
				let key = text("utterance_id");
				match text("phase") {
					"playback_started" => self.step(cause, Lane::Speech, (key, &node), at, Outcome::Running),
					"completed" => self.step(cause, Lane::Speech, (key, &node), at, Outcome::Done),
					"dropped" => self.step(cause, Lane::Speech, (key, &node), at, Outcome::Skipped),
					"failed" => self.step(cause, Lane::Speech, (key, &node), at, Outcome::Failed),
					_ => return false,
				}
				match text("phase") {
					"failed" => self.fault(Lane::Speech, &node),
					"completed" => {
						self.spoke = true;
						self.faults.remove(&Lane::Speech);
					}
					_ => {}
				}
			}
			"flowgraph_effect" => {
				let Some(lane) = Lane::of_output(text("feature")) else { return false };
				let ok = e.get("ok").and_then(Value::as_bool).unwrap_or(false);
				// 読み上げは再生そのものの通知で描く。受付の成否で「話した」とは言わない。
				if lane == Lane::Speech && ok {
					return false;
				}
				// 読み上げの失敗は、再生側の通知でも届く。同じノードの失敗を二度数えない。
				let node = text("node_id");
				let told = self.chain(cause).is_some_and(|c| c.steps.iter().any(|s| s.lane == lane && s.node == node && s.outcome == Outcome::Failed));
				if lane == Lane::Speech && told {
					return false;
				}
				self.step(cause, lane, (text("node_id"), text("node_id")), at, if ok { Outcome::Done } else { Outcome::Failed });
				if ok {
					self.faults.remove(&lane);
				} else {
					self.fault(lane, text("node_id"));
				}
			}
			_ => return false,
		}
		true
	}

	fn fault(&mut self, lane: Lane, node: &str) {
		let engine = self.engines.get(node).cloned().unwrap_or_default();
		self.faults.insert(lane, LaneFault { node_id: node.to_string(), engine });
	}

	fn see(&mut self, lane: Lane) {
		if !self.seen.contains(&lane) {
			self.seen.push(lane);
		}
	}

	fn root(&mut self, cause: u64, source: Lane, at: f64) -> &mut Chain {
		// 同じ原因の後続イベントは新しい列に集中する。遅着時は先頭まで探す。
		let index = match self.chains.iter().rposition(|c| c.cause == cause) {
			Some(index) => index,
			None => {
				self.see(source);
				self.chains.push_back(Chain {
					cause,
					source,
					at,
					title: String::new(),
					said: String::new(),
					persona: String::new(),
					ai_reply: None,
					simulated: false,
					steps: Vec::new(),
				});
				self.chains.len() - 1
			}
		};
		&mut self.chains[index]
	}

	fn step(&mut self, cause: u64, lane: Lane, (key, node): (&str, &str), at: f64, outcome: Outcome) {
		self.see(lane);
		let chain = self.root(cause, Lane::Manual, at);
		if let Some(step) = chain.steps.iter_mut().rev().find(|s| s.lane == lane && s.key == key) {
			// 同じ発話の次の文、同じ字幕の更新。始まりは保ち、終わりを伸ばす。
			step.end = step.end.max(at);
			if !(step.outcome == Outcome::Failed && outcome == Outcome::Skipped) {
				step.outcome = outcome;
			}
			return;
		}
		chain.steps.push(Step {
			lane,
			start: at,
			end: at,
			outcome,
			key: key.to_string(),
			node: node.to_string(),
		});
	}
}

fn parse_time(raw: &str) -> Option<f64> {
	raw.parse::<jiff::Timestamp>().ok().map(|t| t.as_nanosecond() as f64 / 1e9)
}

pub fn unix_now() -> f64 {
	std::time::SystemTime::now()
		.duration_since(std::time::UNIX_EPOCH)
		.map_or(0.0, |elapsed| elapsed.as_secs_f64())
}

/// 画面見本。本物と同じ取り込みを通すため、本体が出す形の行を作る。
pub fn sample_rows(now: f64, speech_fails: bool) -> Vec<Value> {
	use serde_json::json;
	let mut rows: Vec<(f64, Value)> = Vec::new();
	let mut cause = 0u64;
	let mut chat = |ago: f64, text: &str, secs: f64| {
		cause += 1;
		let t = now - ago;
		let c = cause;
		rows.push((t, json!({"kind":"twitch_chat_received","cause_id":c})));
		rows.push((t + 0.02, json!({"kind":"channel_datum","cause_id":c,"content":text})));
		rows.push((t + 0.03, json!({"kind":"flowgraph_effect","cause_id":c,"node_id":"chat::bos","feature":"flowgraph.bos.output","ok":true})));
		speech(&mut rows, c, "chat::speak", t + 0.7, secs, speech_fails && ago < 30.0);
	};
	chat(51.0, "すず: 待機してた", 2.6);
	chat(46.5, "ねこまる: こんばんは", 2.4);
	chat(34.0, "みお: その装備いいね", 2.8);
	chat(21.5, "はる: ナイス", 1.6);
	chat(11.8, "ゆき: 初見です!", 2.6);
	for (ago, kind, title, reply, secs) in [
		(58.0, "voice", "このステージ、二回目", 1.6, 4.0),
		(41.0, "game", "", 2.2, 3.8),
		(29.5, "reward", "アドバイスをもらう", 1.9, 6.0),
		(18.5, "voice", "この敵、どう倒すの?", 1.6, 5.2),
		(7.4, "reward", "モチに質問", 1.9, 9.0),
	] {
		cause += 1;
		let (t, c) = (now - ago, cause);
		match kind {
			"voice" => rows.push((t, json!({"kind":"voice_recognition","phase":"final","cause_id":c,"text":title}))),
			"reward" => {
				rows.push((t, json!({"kind":"twitch_event_sub_received","cause_id":c,"event_type":"reward","reward_title":title})));
				rows.push((t + 0.4, json!({"kind":"flowgraph_effect","cause_id":c,"node_id":"cp::zoom","feature":"flowgraph.unavatar.camera_effect","ok":true})));
			}
			_ => {}
		}
		let decided = if kind == "game" { t } else { t + reply };
		let channel = if kind == "game" { "obs:game_frame" } else { "user" };
		rows.push((decided, json!({"kind":"ai_turn_decision","cause_id":c,"persona_id":"mochi","observation_channel":channel,"speak":"いい質問ですね。まずは右の柱に隠れて、UN-01の攻撃を待ちましょう。"})));
		rows.push((decided + 0.3, json!({"kind":"flowgraph_effect","cause_id":c,"node_id":"avatar::play","feature":"flowgraph.avatar.intent_play_unmfz","ok":true})));
		rows.push((decided + 0.7, json!({"kind":"flowgraph_effect","cause_id":c,"node_id":"ai::bos","feature":"flowgraph.bos.output","ok":true})));
		speech(&mut rows, c, "ai::speak", decided + 0.7, secs, speech_fails && ago < 30.0);
	}
	rows.retain(|(t, _)| *t <= now);
	rows.sort_by(|a, b| a.0.total_cmp(&b.0));
	rows.into_iter()
		.map(|(t, event)| {
			let at = jiff::Timestamp::from_nanosecond((t * 1e9) as i128).map(|t| t.to_string()).unwrap_or_default();
			json!({"at": at, "event": event})
		})
		.collect()
}

fn speech(rows: &mut Vec<(f64, Value)>, cause: u64, node: &str, at: f64, secs: f64, fails: bool) {
	let mut push = |t: f64, phase: &str| {
		rows.push((
			t,
			serde_json::json!({"kind":"tts_lifecycle","cause_id":cause,"phase":phase,"node_id":node,"utterance_id":cause.to_string(),"engine":"coeiroink"}),
		));
	};
	if fails {
		push(at, "failed");
	} else {
		push(at, "playback_started");
		push(at + secs, "completed");
	}
}

#[cfg(test)]
mod tests {
	use super::*;
	use serde_json::json;

	fn row(sec: u32, event: Value) -> Value {
		json!({"at": format!("2026-12-25T00:00:{sec:02}Z"), "event": event})
	}

	#[test]
	fn links_a_reward_to_its_results_only_by_cause() {
		let mut s = Score::default();
		assert!(s.ingest(&[
			row(1, json!({"kind":"twitch_event_sub_received","cause_id":7,"event_type":"x","reward_title":"ズーム"})),
			row(1, json!({"kind":"twitch_chat_received","cause_id":8})),
			row(2, json!({"kind":"channel_datum","cause_id":8,"content":"a: hi"})),
			row(2, json!({"kind":"flowgraph_effect","cause_id":7,"node_id":"n","feature":"flowgraph.unavatar.camera_effect","ok":true})),
			row(3, json!({"kind":"tts_lifecycle","cause_id":8,"phase":"playback_started","node_id":"t","utterance_id":"u","engine":"e"})),
			row(5, json!({"kind":"tts_lifecycle","cause_id":8,"phase":"completed","node_id":"t","utterance_id":"u","engine":"e"})),
			// 同じ時刻でも、番号のない出来事は結ばない。
			row(5, json!({"kind":"tts_lifecycle","phase":"failed","node_id":"t","utterance_id":"z","engine":"e"})),
		]));
		let reward = s.chain(7).unwrap();
		assert_eq!((reward.title.as_str(), reward.steps.len(), reward.steps[0].lane), ("ズーム", 1, Lane::Camera));
		let chat = s.chain(8).unwrap();
		assert_eq!(chat.title, "a: hi");
		assert_eq!((chat.steps.len(), chat.steps[0].outcome), (1, Outcome::Done));
		assert_eq!(chat.steps[0].end - chat.steps[0].start, 2.0);
		assert!(s.faults.is_empty());
	}

	#[test]
	fn fault_lasts_until_the_lane_succeeds() {
		let mut s = Score::default();
		let tts = |phase: &str, id: u32| json!({"kind":"tts_lifecycle","cause_id":id,"phase":phase,"node_id":"t","utterance_id":id.to_string(),"engine":"coeiroink"});
		s.ingest(&[row(1, tts("failed", 1))]);
		assert_eq!(s.faults[&Lane::Speech].engine, "coeiroink");
		s.ingest(&[row(1, json!({"kind":"flowgraph_effect","cause_id":1,"node_id":"t","feature":"flowgraph.tts.speak","ok":false}))]);
		assert_eq!(s.chain(1).unwrap().steps.len(), 1, "one failure is told once");
		s.ingest(&[row(2, json!({"kind":"flowgraph_effect","cause_id":2,"node_id":"t","feature":"flowgraph.tts.speak","ok":true}))]);
		assert!(!s.faults.is_empty(), "accepted is not played");
		s.ingest(&[row(3, tts("completed", 2))]);
		assert!(s.faults.is_empty());
	}

	#[test]
	fn results_start_from_the_ai_when_it_decided() {
		let mut s = Score::default();
		s.ingest(&sample_rows(1_798_000_000.0, false));
		let chain = s.chains.iter().find(|c| c.title.starts_with("モチ")).unwrap();
		let camera = chain.steps.iter().find(|x| x.lane == Lane::Camera).unwrap();
		let voice = chain.steps.iter().find(|x| x.lane == Lane::Speech).unwrap();
		assert_eq!(chain.origin_of(camera).1, Lane::Reward);
		assert_eq!(chain.origin_of(voice).1, Lane::Ai);
		assert_eq!(voice.outcome, Outcome::Running);
	}

	#[test]
	fn lanes_come_from_the_features_a_flow_uses() {
		let lanes = lanes_in_flow(r#"feature="flowgraph.bos.output" x = "flowgraph.ingress.twitch" title = "obs と読み上げ""#);
		assert_eq!(lanes, [Lane::Chat, Lane::Subtitle]);
	}

	#[test]
	fn late_text_joins_the_original_chat_during_a_burst() {
		let mut s = Score::default();
		for id in 1..=256 {
			s.ingest(&[row(1, json!({"kind":"twitch_chat_received","cause_id":id}))]);
		}
		for id in [256, 1, 128] {
			for text in ["first", "duplicate"] {
				s.ingest(&[row(2, json!({"kind":"channel_datum","cause_id":id,"content":text}))]);
			}
			assert_eq!(s.chain(id).unwrap().title, "first");
		}
		assert_eq!(s.chains.len(), 256);
		assert_eq!(s.chains.back().unwrap().cause, 256);
		assert!(s.chain(127).unwrap().title.is_empty());
	}

	#[test]
	fn old_chains_leave_the_score() {
		let mut s = Score::default();
		s.ingest(&[row(1, json!({"kind":"twitch_chat_received","cause_id":8}))]);
		let at = s.chains[0].at;
		s.prune(at + KEEP_SECS - 1.0, None);
		assert_eq!(s.chains.len(), 1);
		s.prune(at + KEEP_SECS + 1.0, Some(8));
		assert_eq!(s.chains.len(), 1, "the one being worked on stays");
		s.prune(at + KEEP_SECS + 1.0, None);
		assert!(s.chains.is_empty());
	}
}
