//! マイクの用意。聞き取りの部品の取得、使うマイク、声が届いているか。

use crate::setup::Api;
use reqwest::Method;
use serde_json::{Value, json};

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum MicStage {
	/// 本体が、まだ動かし始めていない。
	Waiting,
	/// 聞き取りの部品を取得している。(受け取った量, 全体の量)
	Downloading(u64, Option<u64>),
	Loading,
	Listening,
	Failed(String),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MicSetup {
	pub devices: Vec<String>,
	/// 選んでいるマイク。空なら、この PC の既定。
	pub source: String,
	pub stage: MicStage,
}

impl MicSetup {
	/// 用意の途中ではない。
	pub fn settled(&self) -> bool {
		matches!(self.stage, MicStage::Listening | MicStage::Failed(_))
	}

	/// 取得の進み。全体の量が分かる時だけ。
	pub fn percent(&self) -> Option<u64> {
		match self.stage {
			MicStage::Downloading(received, Some(total)) if total > 0 => Some((received * 100 / total).min(99)),
			_ => None,
		}
	}
}

#[derive(Clone, Debug)]
pub enum MicCmd {
	Load,
	Use(String),
}

#[derive(Clone, Debug)]
pub enum MicEvent {
	/// 声を受ける配線が無ければ `None`。
	Setup(Option<MicSetup>),
	/// 本体が配線のファイルを書き換えた。
	Rewired,
	Failed(String),
}

pub fn run(api: &Api, cmd: MicCmd, send: &impl Fn(MicEvent)) {
	if let MicCmd::Use(source) = cmd {
		match api.call(Method::PUT, "voice-input/source", Some(&json!({"source": source}))) {
			Ok(_) => send(MicEvent::Rewired),
			Err(reason) => send(MicEvent::Failed(reason)),
		}
	}
	if let Ok(value) = api.call(Method::GET, "voice-input/setup", None) {
		send(MicEvent::Setup(parse(&value)));
	}
}

fn parse(value: &Value) -> Option<MicSetup> {
	let input = value["inputs"].as_array()?.first()?;
	let text = |key: &str| input[key].as_str().unwrap_or_default();
	let stage = match text("state") {
		"" | "starting" => MicStage::Waiting,
		"downloading" => MicStage::Downloading(input["received_bytes"].as_u64().unwrap_or(0), input["total_bytes"].as_u64()),
		"loading" => MicStage::Loading,
		"failed" | "stopped" => MicStage::Failed(text("error").to_string()),
		_ => MicStage::Listening,
	};
	let devices = value["devices"].as_array().into_iter().flatten().filter_map(Value::as_str).map(str::to_string).collect();
	Some(MicSetup { devices, source: text("source").to_string(), stage })
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn preparing_the_microphone_is_told_step_by_step() {
		let read = |input: Value| parse(&json!({"devices": ["マイク"], "inputs": [input]})).unwrap();
		let first = read(json!({"source": "", "state": "downloading", "received_bytes": 25, "total_bytes": 50}));
		assert_eq!((first.percent(), first.settled()), (Some(50), false));
		assert_eq!(read(json!({"source": "", "state": null})).stage, MicStage::Waiting);
		assert_eq!(read(json!({"state": "vosk"})).stage, MicStage::Listening);
		assert!(read(json!({"state": "vulkan"})).settled());
		assert_eq!(read(json!({"state": "failed", "error": "切れた"})).stage, MicStage::Failed("切れた".into()));
		assert_eq!(parse(&json!({"devices": [], "inputs": []})), None);
	}
}
