//! 前の内容へ戻す。保存のたびに残る控えの一覧と、戻す操作。

use crate::setup::Api;
use reqwest::Method;
use serde_json::{Value, json};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Past {
	/// 配線の名前。設定なら `None`。
	pub flow: Option<String>,
	pub backup: String,
	pub saved_at_ms: i64,
	/// いまのノードの数。配線が消えていれば `None`。
	pub nodes_now: Option<u64>,
	pub nodes_then: u64,
}

impl Past {
	/// 保存した日時。この PC の時刻で読む。
	pub fn when(&self) -> String {
		let at = jiff::Timestamp::from_millisecond(self.saved_at_ms).unwrap_or_default();
		at.to_zoned(jiff::tz::TimeZone::system()).strftime("%Y/%m/%d %H:%M").to_string()
	}
}

/// 画面が持つ、控えのいまの姿。
#[derive(Default)]
pub struct History {
	/// まだ読んでいなければ `None`。
	pub list: Option<Vec<Past>>,
	pub working: bool,
	pub error: Option<String>,
}

#[derive(Clone, Debug)]
pub enum PastCmd {
	Load,
	Restore(Past),
}

#[derive(Clone, Debug)]
pub enum PastEvent {
	List(Vec<Past>),
	Restored { flow: bool, applied: bool, restart: bool },
	Failed(String),
}

pub fn run(api: &Api, cmd: PastCmd, send: &impl Fn(PastEvent)) {
	let mut failed = None;
	if let PastCmd::Restore(past) = cmd {
		let kind = if past.flow.is_some() { "flow" } else { "settings" };
		let body = json!({"kind": kind, "name": past.flow.clone().unwrap_or_default(), "backup": past.backup});
		match api.call(Method::POST, "recovery", Some(&body)) {
			Ok(done) => {
				let flag = |key: &str| done[key].as_bool().unwrap_or(false);
				send(PastEvent::Restored { flow: past.flow.is_some(), applied: flag("applied"), restart: flag("restart_required") });
			}
			Err(reason) => failed = Some(reason),
		}
	}
	match api.call(Method::GET, "recovery", None) {
		Ok(value) => send(PastEvent::List(parse(&value))),
		Err(reason) => failed = failed.or(Some(reason)),
	}
	if let Some(reason) = failed {
		send(PastEvent::Failed(reason));
	}
}

fn parse(value: &Value) -> Vec<Past> {
	let entries = value["entries"].as_array().into_iter().flatten();
	let past = entries.filter_map(|entry| {
		Some(Past {
			flow: (entry["kind"] == "flow").then(|| entry["name"].as_str().unwrap_or_default().to_string()),
			backup: entry["backup"].as_str()?.to_string(),
			saved_at_ms: entry["saved_at_ms"].as_i64()?,
			nodes_now: entry["nodes_now"].as_u64(),
			nodes_then: entry["nodes_then"].as_u64().unwrap_or(0),
		})
	});
	past.collect()
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn removed_flows_and_settings_are_told_apart() {
		let list = parse(&json!({"entries": [
			{"kind": "flow", "name": "features/chat/main", "backup": "a", "saved_at_ms": 5, "nodes_now": null, "nodes_then": 6},
			{"kind": "settings", "name": "", "backup": "b", "saved_at_ms": 4, "nodes_now": null, "nodes_then": null},
			{"kind": "flow"},
		]}));
		assert_eq!(list.len(), 2);
		assert_eq!((list[0].flow.as_deref(), list[0].nodes_now, list[0].nodes_then), (Some("features/chat/main"), None, 6));
		assert_eq!(list[1].flow, None);
	}
}
