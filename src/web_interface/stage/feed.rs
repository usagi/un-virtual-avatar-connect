//! 画面へ渡す出来事と言葉。自作のページもこの形に頼るので、版 1 の項目は消さず、意味も変えない。

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use super::{EFFECTS, KINDS};
use crate::ChannelDatum;

pub const VERSION: u32 = 1;
/// 本体が始め直した直後に拾い直す、出来事の古さの上限(秒)。
const FRESH_SECONDS: i64 = 30;
const DEFAULT_LINES: &str = "chat:8,user:4,ai-synth:4";
/// 見本の出来事の間隔(ミリ秒)。
const SAMPLE_MS: u64 = 5200;

/// 文に埋もれさせず、項目で渡す事実。配線の「お知らせ」が `meta.facts` に書く。
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Facts {
	/// 相手の表示名。匿名なら空。
	pub who: String,
	pub login: String,
	pub anonymous: bool,
	#[serde(skip_serializing_if = "Option::is_none")]
	pub amount: Option<u64>,
	/// `bits` / `viewers` / `gifts` / `months`
	#[serde(skip_serializing_if = "Option::is_none")]
	pub unit: Option<String>,
	#[serde(skip_serializing_if = "Option::is_none")]
	pub reward: Option<Reward>,
	/// 相手が添えた言葉。
	#[serde(skip_serializing_if = "String::is_empty")]
	pub message: String,
	/// サブスクの段階。`1000` / `2000` / `3000` / `Prime`
	#[serde(skip_serializing_if = "String::is_empty")]
	pub tier: String,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Reward {
	pub id: String,
	pub title: String,
}

impl Facts {
	/// 「試す」と見本で使う、作り物の事実。
	pub fn sample(kind: &str, japanese: bool) -> Self {
		let name = |ja: &str, en: &str| if japanese { ja } else { en }.to_string();
		let (who, login) = match kind {
			"follow" => (name("うさぎ", "Usagi"), "usagi"),
			"sub" | "gift" => (name("つきみ", "Tsukimi"), "tsukimi"),
			"raid" => (name("ほしぞら", "Hoshizora"), "hoshizora"),
			_ => (name("みずたま", "Mizutama"), "mizutama"),
		};
		let (amount, unit) = match kind {
			"gift" => (Some(5), Some("gifts")),
			"cheer" => (Some(500), Some("bits")),
			"raid" => (Some(24), Some("viewers")),
			_ => (None, None),
		};
		let reward = (kind == "reward").then(|| Reward { id: "sample".into(), title: name("水を飲む", "Drink water") });
		let tier = if matches!(kind, "sub" | "gift") { "1000" } else { "" }.into();
		Self { who, login: login.into(), amount, unit: unit.map(str::to_string), reward, tier, ..Self::default() }
	}
}

#[derive(Debug, PartialEq, Serialize)]
pub struct Event {
	pub id: u64,
	/// 同じ出来事を2つの仕組みが知らせても、1度だけ出すための印。
	#[serde(skip_serializing_if = "Option::is_none")]
	pub key: Option<String>,
	#[serde(rename = "type")]
	pub kind: &'static str,
	pub at: String,
	/// 同じ原因から生まれた出来事と言葉は、同じ番号を持つ。
	#[serde(skip_serializing_if = "Option::is_none")]
	pub cause: Option<u64>,
	pub label: String,
	pub text: String,
	#[serde(flatten)]
	pub facts: Facts,
	#[serde(skip_serializing_if = "Option::is_none")]
	pub effect: Option<&'static str>,
	#[serde(skip_serializing_if = "Option::is_none")]
	pub clip: Option<String>,
	#[serde(skip_serializing_if = "Option::is_none")]
	pub ms: Option<u64>,
	/// 「試す」で出したものか。
	pub test: bool,
}

#[derive(Debug, PartialEq, Serialize)]
pub struct Line {
	/// 途中の言葉が書き換わっても、番号は同じ。
	pub id: u64,
	pub at: String,
	/// 言い始めてからの長さ(ミリ秒)。
	pub age: i64,
	#[serde(skip_serializing_if = "Option::is_none")]
	pub cause: Option<u64>,
	pub who: String,
	pub text: String,
	/// 言い終わったか。
	#[serde(rename = "final")]
	pub done: bool,
}

pub type Lines = BTreeMap<String, Vec<Line>>;

/// 画面に出すと決められたもの(`obs.` の印)だけを、出す形にする。
pub fn event_of(cd: &ChannelDatum) -> Option<Event> {
	if !on_screen(cd) {
		return None;
	}
	let text = |key: &str| cd.meta_get(key).and_then(Value::as_str).filter(|t| !t.is_empty()).map(str::to_string);
	let number = |key: &str| cd.meta_get(key).and_then(Value::as_u64);
	let effect = EFFECTS.into_iter().find(|name| cd.has_flag(&format!("obs.effect.{name}")));
	let event_type = text("event_type").unwrap_or_default();
	let known = KINDS.iter().find(|(_, types)| types.contains(&event_type.as_str())).map(|(kind, _)| *kind);
	let safe = |id: &String| id.len() <= 200 && id.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-');
	let clip = text("clip_id").filter(|id| cd.has_flag("obs.clip") && safe(id));
	// お知らせの長さは、画面の設定に従う。決まった長さがあるのは、クリップと演出だけ。
	let ms = match (&clip, effect) {
		(Some(_), _) => Some(number("clip_duration_ms").unwrap_or(30_000).clamp(1_000, 180_000) + 5_000),
		(_, Some(_)) => number("quick_effect_duration_ms").map(|ms| ms.clamp(500, 60_000)),
		_ => None,
	};
	Some(Event {
		id: cd.get_id(),
		key: text("event_id").map(|id| format!("{event_type}:{id}")),
		kind: match (effect, &clip, known) {
			(Some(_), ..) => "effect",
			(_, Some(_), _) => "clip",
			(.., Some(kind)) => kind,
			_ if cd.has_flag("obs.raid") => "raid",
			_ => "other",
		},
		at: cd.get_datetime().to_string(),
		cause: cd.cause_id,
		label: text("quick_effect_label").unwrap_or_default(),
		text: text("screen_text").unwrap_or_else(|| cd.content.clone()),
		facts: cd.meta_get("facts").and_then(|facts| serde_json::from_value(facts.clone()).ok()).unwrap_or_default(),
		effect,
		clip,
		ms,
		test: cd.source().is_some_and(|s| s.kind == super::TEST_SOURCE),
	})
}

fn on_screen(cd: &ChannelDatum) -> bool {
	cd.flags.iter().any(|f| f.starts_with("obs."))
}

/// 頼まれた流れ(`名前:数` の並び)の、新しい言葉。古い順。名前に `:` が入る内部の流れは渡さない。
pub fn lines_of(data: &[&ChannelDatum], wanted: Option<&str>, now: jiff::Timestamp) -> Lines {
	wanted_lines(wanted)
		.map(|(channel, count)| {
			let said = data.iter().rev().filter(|cd| cd.channel == channel && !cd.content.trim().is_empty() && !on_screen(cd));
			let mut lines: Vec<Line> = said.take(count).map(|cd| line_of(cd, now)).collect();
			lines.reverse();
			(channel.to_string(), lines)
		})
		.collect()
}

fn wanted_lines(wanted: Option<&str>) -> impl Iterator<Item = (&str, usize)> {
	let wanted = wanted.unwrap_or(DEFAULT_LINES).split(',').take(16);
	wanted.filter_map(|item| {
		let (channel, count) = item.trim().split_once(':').unwrap_or((item.trim(), "4"));
		Some((channel, count.parse::<usize>().ok()?.clamp(1, 50))).filter(|_| !channel.is_empty())
	})
}

fn line_of(cd: &ChannelDatum, now: jiff::Timestamp) -> Line {
	let actor = cd.meta_get("source_actor").and_then(Value::as_str).unwrap_or_default();
	let internal = actor == "flowgraph" || actor.contains(':') || actor.starts_with("control.") || cd.is_preflight_probe();
	Line {
		id: cd.get_id(),
		at: cd.get_datetime().to_string(),
		age: (now.as_millisecond() - cd.get_datetime().as_millisecond()).max(0),
		cause: cd.cause_id,
		who: if internal { String::new() } else { actor.to_string() },
		text: cd.content.trim().to_string(),
		done: cd.has_flag(ChannelDatum::FLAG_IS_FINAL),
	}
}

/// 本物の出来事。
pub fn real(data: &[&ChannelDatum], after: &str, lines: Option<&str>, now: jiff::Timestamp) -> Value {
	let latest = data.iter().map(|cd| cd.get_id()).max().unwrap_or(0);
	// 開いたばかりの画面には、過ぎた出来事を出さない。
	let after = after.parse::<u64>().unwrap_or(latest);
	let fresh = data.iter().filter(|cd| cd.get_id() > after && now.as_second() - cd.get_datetime().as_second() <= FRESH_SECONDS);
	let mut events: Vec<Event> = fresh.filter_map(|cd| event_of(cd)).collect();
	events.sort_by_key(|event| event.id);
	json!({"version": VERSION, "sample": false, "latest": latest.max(after), "events": events, "lines": lines_of(data, lines, now)})
}

/// 見本。Twitch も AI も使わず、同じ物を繰り返す。長い言葉、2人が同時に話す時、訳が遅れて届く時を含む。
pub fn sample(after: &str, lines: Option<&str>, now: jiff::Timestamp) -> Value {
	const EVENTS: [(&str, &str, &str); 6] = [
		("follow", "FOLLOW", "うさぎさん、フォローありがとう！"),
		("reward", "CHANNEL POINTS", "みずたまさんが「水を飲む」を交換した。"),
		("raid", "RAID", "ほしぞらさんが24人とRaidに来てくれた。ようこそ！"),
		("cheer", "CHEER", "みずたまさん、500ビッツありがとう！"),
		("sub", "SUBSCRIBE", "つきみさん、サブスクありがとう！"),
		("gift", "GIFT SUBS", "つきみさんから5件のサブギフト。ありがとう！"),
	];
	let ms = now.as_millisecond().max(0) as u64;
	let tick = ms / SAMPLE_MS;
	let after = after.parse::<u64>().unwrap_or(tick - 1);
	let at = |ms: u64| jiff::Timestamp::from_millisecond(ms as i64).unwrap_or(now).to_string();
	let events: Vec<Event> = (after.max(tick.saturating_sub(2)) + 1..=tick)
		.map(|id| {
			let (kind, label, text) = EVENTS[(id % EVENTS.len() as u64) as usize];
			let facts = Facts::sample(kind, true);
			Event { id, key: None, kind, at: at(id * SAMPLE_MS), cause: Some(id), label: label.into(), text: text.into(), facts, effect: None, clip: None, ms: None, test: true }
		})
		.collect();
	// 2回で1まわり。(流れ、話し手、言い始め、途中の言葉、言い終わり)
	const ROUND: u64 = SAMPLE_MS * 2;
	const LINES: [(&str, &str, u64, &str, &str); 6] = [
		("chat", "ほしぞら", 300, "", "こんばんは！ 今日は何をするの？"),
		("user", "", 1000, "今日は、ずいぶん", "今日は、ずいぶん遠くまで来たね。次の街でひと休みしようか。"),
		("user-en", "", 3400, "", "We’ve come a long way today. How about a break in the next town?"),
		("ai-synth", "AI共演者", 2200, "この先、左の車線が", "この先、左の車線が合流します。少し間を空けておきましょう。長い下り坂が続くので、速さにも気をつけてくださいね。"),
		("ai-en", "AI co-host", 4600, "", "The left lane merges just ahead. Let’s leave a little room, and mind your speed on the long way down."),
		("chat", "みずたま", 6000, "", "このトラック、いい色だね！"),
	];
	let start = ms / ROUND * ROUND;
	let lines = wanted_lines(lines)
		.map(|(channel, count)| {
			let mut said: Vec<Line> = LINES
				.iter()
				.enumerate()
				.filter(|(_, line)| line.0 == channel && start + line.2 <= ms)
				.map(|(i, (_, who, from, partial, text))| {
					let age = ms - start - from;
					let done = partial.is_empty() || age > 1500;
					let id = start / ROUND * LINES.len() as u64 + i as u64;
					let cause = Some(start / ROUND * 3 + if channel == "chat" { 0 } else if channel.starts_with("user") { 1 } else { 2 });
					Line { id, at: at(start + from), age: age as i64, cause, who: (*who).into(), text: if done { *text } else { *partial }.into(), done }
				})
				.collect();
			let from = said.len().saturating_sub(count);
			(channel.to_string(), said.split_off(from))
		})
		.collect::<Lines>();
	json!({"version": VERSION, "sample": true, "latest": tick.max(after), "events": events, "lines": lines})
}

#[cfg(test)]
mod tests {
	use super::*;

	fn datum(flags: &[&str], meta: Value) -> ChannelDatum {
		let mut cd = ChannelDatum::new("stream-alerts".into(), "本文".into());
		cd.flags = flags.iter().map(|f| f.to_string()).collect();
		cd.meta = serde_json::from_value(meta).unwrap();
		cd
	}

	#[test]
	fn notices_effects_and_clips_become_events_and_the_rest_stays_off_screen() {
		assert_eq!(event_of(&datum(&[], json!({}))), None);
		let raid = datum(
			&["obs.event.notice"],
			json!({"event_type": "channel.raid", "event_id": "m1", "quick_effect_label": "RAID", "quick_effect_duration_ms": 6500, "screen_text": "短い文",
				"facts": {"who": "ほしぞら", "amount": 24, "unit": "viewers"}}),
		);
		let raid = serde_json::to_value(event_of(&raid).unwrap()).unwrap();
		assert_eq!((&raid["type"], &raid["text"], &raid["key"]), (&json!("raid"), &json!("短い文"), &json!("channel.raid:m1")));
		assert_eq!((&raid["who"], &raid["amount"], &raid["unit"], raid.get("ms")), (&json!("ほしぞら"), &json!(24), &json!("viewers"), None));
		let effect = event_of(&datum(&["obs.effect.frame"], json!({"quick_effect_duration_ms": 9000}))).unwrap();
		assert_eq!((effect.kind, effect.effect, effect.ms), ("effect", Some("frame"), Some(9000)));
		let clip = event_of(&datum(&["obs.clip"], json!({"clip_id": "Good_Clip-1", "clip_duration_ms": 20000}))).unwrap();
		assert_eq!((clip.kind, clip.clip.as_deref(), clip.ms), ("clip", Some("Good_Clip-1"), Some(25_000)));
		assert_eq!(event_of(&datum(&["obs.clip"], json!({"clip_id": "../x"}))).unwrap().clip, None);
	}

	#[test]
	fn lines_name_the_viewer_but_nothing_internal() {
		let say = |channel: &str, who: &str, text: &str| {
			let mut cd = ChannelDatum::new(channel.into(), text.into());
			cd.meta.insert("source_actor".into(), who.into());
			cd
		};
		let data = [say("chat", "うさぎ", " 古い "), say("chat", "うさぎ", " こんにちは "), say("chat", "flowgraph:a/main::b", "内部"), say("obs:game_frame", "", "x")];
		let data: Vec<&ChannelDatum> = data.iter().collect();
		let lines = lines_of(&data, Some("chat:2,obs:game_frame,ai-synth"), jiff::Timestamp::now());
		let chat: Vec<_> = lines["chat"].iter().map(|l| (l.who.as_str(), l.text.as_str())).collect();
		assert_eq!(chat, [("うさぎ", "こんにちは"), ("", "内部")]);
		assert_eq!(lines.keys().collect::<Vec<_>>(), ["ai-synth", "chat"]);
		assert!(lines_of(&data, None, jiff::Timestamp::now())["chat"].len() == 3);
	}

	#[test]
	fn samples_come_one_by_one_and_have_the_same_shape_as_real_events() {
		let at = |ms: i64| jiff::Timestamp::from_millisecond(1_700_000_000_000 / 10_400 * 10_400 + ms).unwrap();
		let first = sample("", None, at(0));
		assert_eq!(first["events"].as_array().unwrap().len(), 1);
		let latest = first["latest"].to_string();
		assert!(sample(&latest, None, at(5000))["events"].as_array().unwrap().is_empty());
		assert_eq!(sample(&latest, None, at(5300))["events"].as_array().unwrap().len(), 1);
		let said = |ms| sample("", Some("user:1,user-en:1"), at(ms))["lines"].clone();
		let ai = sample("", Some("ai-synth:1,ai-en:1"), at(5000));
		assert_eq!(ai["lines"]["ai-synth"][0]["who"], "AI共演者");
		assert_eq!(ai["lines"]["ai-en"][0]["who"], "AI co-host");
		let (part, whole) = (said(1200), said(4000));
		assert_eq!((&part["user"][0]["final"], &whole["user"][0]["final"]), (&json!(false), &json!(true)));
		assert_eq!(part["user"][0]["id"], whole["user"][0]["id"]);
		assert_eq!(whole["user"][0]["cause"], whole["user-en"][0]["cause"]);
		let real = serde_json::to_value(event_of(&datum(&["obs.event.notice"], json!({"facts": Facts::sample("raid", true)}))).unwrap()).unwrap();
		for key in real.as_object().unwrap().keys() {
			assert!(first["events"][0].get(key).is_some() || matches!(key.as_str(), "amount" | "unit"), "{key}");
		}
	}
}
