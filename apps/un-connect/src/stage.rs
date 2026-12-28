//! 配信に重ねる画面。見た目を選び、お知らせを試し、演出を出す。

use crate::setup::Api;
use reqwest::Method;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

pub const STYLES: [&str; 4] = ["beam", "party", "moon", "plain"];
pub const ACCENTS: [u32; 5] = [0xffc857, 0xff8fab, 0x7bdff2, 0xc9b6ff, 0x8ff0b5];
pub const PLACES: [&str; 2] = ["top", "center"];
pub const SECONDS: [u8; 3] = [4, 7, 10];
pub const VOLUMES: [u8; 3] = [0, 40, 80];
/// 字幕の場所。画面の並びと同じ順。
pub const LINES_PLACES: [&str; 6] = ["top left", "top", "top right", "bottom left", "bottom", "bottom right"];
pub const LINES_SIZES: [u8; 4] = [80, 100, 130, 160];
pub const LINES_BACKS: [u8; 3] = [0, 45, 78];
pub const EFFECTS: [&str; 3] = ["confetti", "flash", "frame"];
/// 試せるお知らせ。本体での種類と、画面に出る小見出し。
pub const NOTICES: [(&str, &str); 6] =
	[("follow", "FOLLOW"), ("sub", "SUBSCRIBE"), ("gift", "GIFT SUBS"), ("cheer", "CHEER"), ("raid", "RAID"), ("reward", "CHANNEL POINTS")];

/// 字幕に出す1人。
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Voice {
	pub show: bool,
	/// `#rrggbb`。空なら全体の色と同じ。
	pub color: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Look {
	pub style: String,
	pub accent: String,
	pub volume: u8,
	pub seconds: u8,
	pub place: String,
	pub subtitles: bool,
	pub lines_place: String,
	pub lines_size: u8,
	pub lines_back: u8,
	pub names: bool,
	pub chat: Voice,
	pub user: Voice,
	pub ai: Voice,
}

impl Look {
	pub fn sample() -> Self {
		let voice = Voice { show: true, color: String::new() };
		Self {
			style: "beam".into(),
			accent: hex(ACCENTS[0]),
			volume: 40,
			seconds: 7,
			place: "top".into(),
			subtitles: true,
			lines_place: "bottom".into(),
			lines_size: 100,
			lines_back: 78,
			names: true,
			chat: voice.clone(),
			user: voice.clone(),
			ai: voice,
		}
	}

	/// コメント、マイク、AI の順。
	pub fn voices(&self) -> [&Voice; 3] {
		[&self.chat, &self.user, &self.ai]
	}

	fn voice_mut(&mut self, i: usize) -> &mut Voice {
		match i {
			0 => &mut self.chat,
			1 => &mut self.user,
			_ => &mut self.ai,
		}
	}

	/// `StageAct::Voice` の選択肢のうち、いまのもの。自分で決めた色なら `None`。
	pub fn voice_choice(&self, i: usize) -> Option<usize> {
		let voice = self.voices()[i];
		match voice {
			Voice { show: false, .. } => Some(0),
			Voice { color, .. } if color.is_empty() => Some(1),
			Voice { color, .. } => ACCENTS.iter().position(|c| hex(*c).eq_ignore_ascii_case(color)).map(|i| i + 2),
		}
	}

	/// 出る色。0 は全体、1 からは話し手。
	pub fn color(&self, i: usize) -> &str {
		match i.checked_sub(1).map(|i| self.voices()[i].color.as_str()) {
			None | Some("") => &self.accent,
			Some(color) => color,
		}
	}

	/// 書かれた色に変える。話し手の色を空にすると、全体と同じになる。色として読めなければ `None`。
	pub fn with_color(&self, i: usize, text: &str) -> Option<Self> {
		let text = text.trim().trim_start_matches('#').to_ascii_lowercase();
		let mut look = self.clone();
		if i > 0 && text.is_empty() {
			look.voice_mut(i - 1).color.clear();
			return Some(look);
		}
		let color = Some(format!("#{text}")).filter(|_| text.len() == 6 && text.bytes().all(|b| b.is_ascii_hexdigit()))?;
		if color != self.color(i) {
			*(if i == 0 { &mut look.accent } else { &mut look.voice_mut(i - 1).color }) = color;
		}
		Some(look)
	}

	pub fn has_accent(&self, i: usize) -> bool {
		self.accent.eq_ignore_ascii_case(&hex(ACCENTS[i]))
	}

	/// 選んだものだけを変える。見た目に関わらない操作なら `None`。
	pub fn with(&self, act: StageAct) -> Option<Self> {
		let mut look = self.clone();
		match act {
			StageAct::Style(i) => look.style = STYLES[i].into(),
			StageAct::Accent(i) => look.accent = hex(ACCENTS[i]),
			StageAct::Place(i) => look.place = PLACES[i].into(),
			StageAct::Seconds(i) => look.seconds = SECONDS[i],
			StageAct::Volume(i) => look.volume = VOLUMES[i],
			StageAct::Subtitles => look.subtitles = !look.subtitles,
			StageAct::LinesPlace(i) => look.lines_place = LINES_PLACES[i].into(),
			StageAct::LinesSize(i) => look.lines_size = LINES_SIZES[i],
			StageAct::LinesBack(i) => look.lines_back = LINES_BACKS[i],
			StageAct::Names => look.names = !look.names,
			StageAct::Voice(i, choice) => {
				let voice = look.voice_mut(i);
				voice.show = choice > 0;
				match choice {
					0 => {}
					1 => voice.color.clear(),
					_ => voice.color = hex(ACCENTS[choice - 2]),
				}
			}
			_ => return None,
		}
		Some(look)
	}
}

/// `#rrggbb` を、窓が描く色へ。
pub fn paint(color: &str) -> u32 {
	u32::from_str_radix(color.trim_start_matches('#'), 16).unwrap_or(ACCENTS[0])
}

fn hex(color: u32) -> String {
	format!("#{color:06x}")
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StageAct {
	Style(usize),
	Accent(usize),
	Place(usize),
	Seconds(usize),
	Volume(usize),
	Subtitles,
	LinesPlace(usize),
	LinesSize(usize),
	LinesBack(usize),
	Names,
	/// 話し手(コメント、マイク、AI)と、選んだもの。0 は出さない、1 は全体と同じ色、2 からは `ACCENTS`。
	Voice(usize, usize),
	Try(usize),
	Effect(usize),
	Again,
	Stop,
	Folder,
	Sample,
	/// 自作のページを作る。いまの見た目から写すなら `true`。
	NewPage(bool),
	PageFolder(usize),
	PageSample(usize),
	Publish(usize),
	/// 自作のページに任せること。`PARTS` の順。
	Part(usize),
	/// 用意した見た目に戻す。
	Leave,
}

/// 自作のページに任せること。
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Own {
	/// 配信に出しているページ。空なら、用意した見た目。
	#[serde(default, skip_serializing)]
	pub page: String,
	pub alerts: bool,
	pub effects: bool,
	pub subtitles: bool,
}

impl Own {
	pub fn parts(&self) -> [bool; 3] {
		[self.alerts, self.effects, self.subtitles]
	}

	fn toggled(&self, i: usize) -> Self {
		let mut own = self.clone();
		let part = [&mut own.alerts, &mut own.effects, &mut own.subtitles].into_iter().nth(i);
		if let Some(part) = part {
			*part = !*part;
		}
		own
	}

	/// 任せることを変えるか、用意した見た目へ戻すか。関わらない操作なら `None`。
	pub fn with(&self, act: StageAct) -> Option<Self> {
		match act {
			StageAct::Part(i) => Some(self.toggled(i)),
			StageAct::Leave => Some(Self { page: String::new(), ..self.clone() }),
			_ => None,
		}
	}
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Deserialize)]
pub struct PageInfo {
	pub name: String,
	pub live: bool,
	/// 配信に出した後で、手直しがあるか。
	pub changed: bool,
	pub problem: Option<String>,
}

/// 画面が持つ、いまの姿。
#[derive(Default)]
pub struct StageView {
	/// まだ読んでいなければ `None`。
	pub look: Option<Look>,
	/// OBS がいま映しているか。
	pub watched: bool,
	/// OBS のソースの幅と高さが、初期値のままか。
	pub default_size: bool,
	pub own: Own,
	pub pages: Vec<PageInfo>,
	/// 保存の返事を待っている数。その間に届いた古い見た目は使わない。
	pub saving: u32,
	pub error: Option<String>,
}

#[derive(Clone, Debug)]
pub enum StageCmd {
	Load,
	Save(Look),
	/// `control/stage/` の下への操作。
	Post(&'static str, Value),
	SaveOwn(Own),
	/// 返ってきたフォルダーを開く操作。
	Folder(&'static str, Value),
}

#[derive(Clone, Debug)]
pub enum StageEvent {
	Now { look: Look, watched: bool, default_size: bool, own: Own, pages: Vec<PageInfo> },
	Saved,
	Done,
	Folder(String),
	Failed(String),
}

pub fn run(api: &Api, cmd: StageCmd, send: &impl Fn(StageEvent)) {
	let saving = matches!(cmd, StageCmd::Save(_) | StageCmd::SaveOwn(_));
	let result = match cmd {
		StageCmd::Load => {
			// 2秒ごとに読む。読めない時は、次を待つ。
			if let Ok(value) = api.call(Method::GET, "stage", None)
				&& let Ok(look) = serde_json::from_value(value["look"].clone())
			{
				let own = serde_json::from_value(value["own"].clone()).unwrap_or_default();
				let pages = serde_json::from_value(value["pages"].clone()).unwrap_or_default();
				send(StageEvent::Now { look, watched: value["watched"] == true, default_size: value["default_size"] == true, own, pages });
			}
			return;
		}
		StageCmd::Save(look) => api.call(Method::PUT, "stage", Some(&json!(look))).map(|_| StageEvent::Done),
		StageCmd::Post(path, body) => api.call(Method::POST, &format!("stage/{path}"), Some(&body)).map(|_| StageEvent::Done),
		StageCmd::SaveOwn(own) => {
			let mut body = json!(own);
			body["leave"] = own.page.is_empty().into();
			api.call(Method::PUT, "stage/own", Some(&body)).map(|_| StageEvent::Done)
		}
		StageCmd::Folder(path, body) => api.call(Method::POST, &format!("stage/{path}"), Some(&body)).map(|v| StageEvent::Folder(v["folder"].as_str().unwrap_or_default().into())),
	};
	if saving {
		send(StageEvent::Saved);
	}
	send(result.unwrap_or_else(StageEvent::Failed));
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn handing_over_one_part_keeps_the_page_and_leaving_keeps_the_parts() {
		let own = Own { page: "my-page".into(), alerts: true, effects: true, subtitles: true };
		let some = own.with(StageAct::Part(2)).unwrap();
		assert_eq!((some.page.as_str(), some.parts()), ("my-page", [true, true, false]));
		assert_eq!(some.with(StageAct::Leave).unwrap(), Own { page: String::new(), ..some.clone() });
		assert_eq!(own.with(StageAct::Stop), None);
	}

	#[test]
	fn a_choice_changes_one_thing_and_other_actions_change_nothing() {
		let look = Look::sample();
		assert!(look.has_accent(0) && !look.has_accent(1));
		let moon = look.with(StageAct::Style(2)).unwrap();
		assert_eq!(moon, Look { style: "moon".into(), ..look.clone() });
		assert!(!look.with(StageAct::Subtitles).unwrap().subtitles);
		assert_eq!(look.with(StageAct::Try(0)), None);
	}

	#[test]
	fn each_voice_follows_the_overall_color_until_it_gets_its_own() {
		let look = Look::sample().with(StageAct::Accent(1)).unwrap();
		assert_eq!((look.voice_choice(2), look.color(3)), (Some(1), "#ff8fab"));
		let ai = look.with(StageAct::Voice(2, 4)).unwrap();
		assert_eq!((ai.voice_choice(2), ai.color(3), ai.color(1)), (Some(4), "#7bdff2", "#ff8fab"));
		let hidden = ai.with(StageAct::Voice(2, 0)).unwrap();
		assert_eq!((hidden.voice_choice(2), hidden.ai.color.as_str()), (Some(0), "#7bdff2"));
		let own = ai.with_color(3, " 12ABef ").unwrap();
		assert_eq!((own.voice_choice(2), own.color(3)), (None, "#12abef"));
		assert_eq!(own.with_color(3, "").unwrap().voice_choice(2), Some(1));
		// 触っただけでは、全体の色に合わせたままにする。
		assert_eq!(look.with_color(3, "#ff8fab").unwrap(), look);
		assert!(look.with_color(0, "").is_none() && look.with_color(1, "blue").is_none());
	}
}
