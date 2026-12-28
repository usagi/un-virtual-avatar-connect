//! 配信の支度。1つ選ぶと、題名・場面・仕組み・アプリ・報酬がそろう。
//!
//! 設定の隣の `*.preparations.json` に置く。いま選んでいる支度と、それで休んでいる配線も
//! ここに残すので、本体を始め直しても支度は続く。

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::twitch::channel::{Category, MAX_TAG, MAX_TAGS, MAX_TITLE};

const MAX_ITEMS: usize = 50;
const MAX_NAME: usize = 40;
/// 設定の `[modes.*]` から来た支度の番号は、これで始まる。
pub(crate) const MODE: &str = "mode:";

/// 起動するアプリ。設定に登録済みなら `id`、そうでなければ `path`。
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct App {
	pub name: String,
	#[serde(default, skip_serializing_if = "String::is_empty")]
	pub id: String,
	#[serde(default, skip_serializing_if = "String::is_empty")]
	pub path: String,
}

/// 空の項目は「変えない」。
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub(crate) struct Preparation {
	/// 新しい支度では空。保存する時に決まる。
	pub id: String,
	pub name: String,
	pub title: String,
	pub category: Option<Category>,
	pub tags: Vec<String>,
	pub scene: String,
	pub mode: String,
	pub apps: Vec<App>,
	/// 閉じるアプリ。
	pub apps_close: Vec<App>,
	/// 休ませる配線（fq）。書かれていない配線は動く。
	pub flows_off: Vec<String>,
	/// 隠す報酬の番号。`None` なら報酬には触らない。
	pub rewards_off: Option<Vec<String>>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Book {
	version: u32,
	#[serde(default)]
	pub current: Option<String>,
	/// いま実際に休んでいる配線。支度を直しても、選び直すまでは変わらない。
	#[serde(default)]
	pub paused: Vec<String>,
	#[serde(default)]
	pub items: Vec<Preparation>,
	/// 最後に選んだ支度。片付けても残り、次の配信で先に勧める。
	#[serde(default)]
	pub last: Option<String>,
	/// 最後に支度をそろえた時刻（ミリ秒）。
	#[serde(default)]
	pub since: i64,
	#[serde(default, skip_serializing_if = "Trace::is_empty")]
	pub trace: Trace,
	/// 設定のモードから作った支度。手を加えたものだけをファイルに残す。
	#[serde(skip)]
	modes: Vec<Preparation>,
}

/// 支度が変えたもの。片付ける時に、元へ戻す。
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub(crate) struct Trace {
	/// 支度が開いたアプリ。もともと開いていたものは入れない。
	pub opened: Vec<App>,
	/// 最後にアプリを開いた時刻（ミリ秒）。PC を始め直したら、もう支度のものではない。
	pub opened_at: i64,
	/// 報酬の番号と、支度の前に出ていたか。
	pub rewards: BTreeMap<String, bool>,
	/// 支度の前のモード。
	pub mode: Option<String>,
}

impl Trace {
	pub fn is_empty(&self) -> bool {
		self.opened.is_empty() && self.rewards.is_empty() && self.mode.is_none()
	}

	pub fn open(&mut self, app: App, now_ms: i64) {
		self.opened_at = now_ms;
		if !self.opened.iter().any(|a| a.is(&app)) {
			self.opened.push(app);
		}
	}

	/// PC を始め直した後に開いたアプリは、支度が開いたものではない。
	pub fn forget_before(&mut self, boot_ms: i64) {
		if self.opened_at < boot_ms {
			self.opened.clear();
		}
	}
}

impl App {
	pub fn is(&self, other: &Self) -> bool {
		self.id == other.id && self.path.eq_ignore_ascii_case(&other.path)
	}
}

impl Default for Book {
	fn default() -> Self {
		Self { version: 1, current: None, paused: Vec::new(), items: Vec::new(), last: None, since: 0, trace: Trace::default(), modes: Vec::new() }
	}
}

pub(crate) fn path_beside(conf: &Path) -> PathBuf {
	conf.with_extension("preparations.json")
}

impl Book {
	/// 中身と、書き換えの競合を見つけるための印。
	pub fn load(path: &Path) -> Result<(Self, String), String> {
		let data = match std::fs::read(path) {
			Ok(data) => data,
			Err(e) if e.kind() == std::io::ErrorKind::NotFound => Vec::new(),
			Err(e) => return Err(format!("支度を読めません: {e}")),
		};
		let book = if data.is_empty() { Self::default() } else { serde_json::from_slice(&data).map_err(|e| format!("支度のファイルを読み取れません: {e}"))? };
		if book.version != 1 {
			return Err("支度のファイルが、新しい版で書かれています。".into());
		}
		Ok((book, blake3::hash(&data).to_hex().to_string()))
	}

	pub fn store(&self, path: &Path) -> Result<String, String> {
		let mut own = self.clone();
		own.items.retain(|item| !self.modes.contains(item));
		let data = serde_json::to_vec_pretty(&own).map_err(|e| e.to_string())?;
		crate::profile_store::write_config_transaction(path, &data).map_err(|e| format!("支度を保存できません: {e}"))?;
		Ok(blake3::hash(&data).to_hex().to_string())
	}

	/// 設定のモードも、支度として後ろに並べる。
	pub fn with_modes<'a>(mut self, modes: impl IntoIterator<Item = (&'a str, &'a str)>) -> Self {
		self.modes = modes
			.into_iter()
			.map(|(id, name)| Preparation { id: format!("{MODE}{id}"), name: name.chars().take(MAX_NAME).collect(), mode: id.into(), ..Preparation::default() })
			.collect();
		self.list_modes();
		self
	}

	fn list_modes(&mut self) {
		// 設定から消えたモードの支度は、選んでも何も起きない。
		self.items.retain(|item| !item.id.starts_with(MODE) || self.modes.iter().any(|m| m.id == item.id));
		self.items.sort_by_key(|item| item.id.starts_with(MODE));
		for mode in &self.modes {
			if !self.items.iter().any(|item| item.id == mode.id) {
				self.items.push(mode.clone());
			}
		}
	}

	/// 片付けると、何か戻るか。
	pub fn can_tidy(&self) -> bool {
		!self.paused.is_empty() || !self.trace.is_empty()
	}

	pub fn find(&self, id: &str) -> Option<&Preparation> {
		self.items.iter().find(|p| p.id == id)
	}

	/// 項目を入れ替える。消えた支度を選んでいたら、選んでいない状態へ戻す。
	pub fn replace(&mut self, mut items: Vec<Preparation>, now_ms: i64) -> Result<(), String> {
		if items.iter().filter(|item| !item.id.starts_with(MODE)).count() > MAX_ITEMS {
			return Err(format!("支度は{MAX_ITEMS}個までです。"));
		}
		for (i, item) in items.iter_mut().enumerate() {
			if item.id.is_empty() {
				item.id = format!("p{now_ms:x}-{i}");
			}
			item.check()?;
		}
		let mut ids: Vec<&str> = items.iter().map(|p| p.id.as_str()).collect();
		ids.sort_unstable();
		if ids.windows(2).any(|pair| pair[0] == pair[1]) {
			return Err("同じ番号の支度があります。".into());
		}
		self.items = items;
		self.list_modes();
		if self.current.as_ref().is_some_and(|id| self.find(id).is_none()) {
			self.release();
		}
		Ok(())
	}

	pub fn release(&mut self) {
		self.current = None;
		self.paused.clear();
	}
}

impl Preparation {
	fn check(&mut self) -> Result<(), String> {
		self.name = self.name.trim().to_string();
		self.title = self.title.trim().to_string();
		if !(1..=MAX_NAME).contains(&self.name.chars().count()) {
			return Err(format!("支度の名前は1〜{MAX_NAME}文字で書いてください。"));
		}
		if self.title.chars().count() > MAX_TITLE {
			return Err(format!("題名は{MAX_TITLE}文字までです。"));
		}
		if self.tags.len() > MAX_TAGS {
			return Err(format!("タグは{MAX_TAGS}個までです。"));
		}
		if self.tags.iter().any(|t| !(1..=MAX_TAG).contains(&t.chars().count()) || !t.chars().all(char::is_alphanumeric)) {
			return Err(format!("タグは{MAX_TAG}文字までで、空白や記号は使えません。"));
		}
		if self.category.as_ref().is_some_and(|c| c.id.is_empty()) {
			return Err("カテゴリーを、候補から選んでください。".into());
		}
		if self.apps.iter().chain(&self.apps_close).any(|a| a.id.is_empty() == a.path.is_empty() || !a.path.is_empty() && !is_program(&a.path)) {
			return Err("アプリの場所が正しくありません。".into());
		}
		Ok(())
	}
}

/// この PC のドライブにある `.exe` だけを、起動の対象にする。
pub(crate) fn is_program(path: &str) -> bool {
	let bytes = path.as_bytes();
	bytes.len() > 7 && bytes[0].is_ascii_alphabetic() && &bytes[1..3] == br":\" && path.to_ascii_lowercase().ends_with(".exe") && !path.contains(['"', '\0', '\n'])
}

/// 設定を読む時に、休んでいる配線を合わせて読む。壊れていれば全部を動かし、理由を記録する。
pub(crate) fn paused_flows(conf: &Path) -> Vec<String> {
	match Book::load(&path_beside(conf)) {
		Ok((book, _)) => book.paused,
		Err(reason) => {
			log::error!("《支度》 {reason}");
			Vec::new()
		}
	}
}

/// OBS へのつなぎ先。OBS 自身が保存した設定から読む。
pub(crate) struct ObsLink {
	url: String,
	password: String,
}

impl ObsLink {
	pub fn find() -> Result<Self, String> {
		let config = std::env::var_os("APPDATA").map(PathBuf::from).or_else(dirs::config_dir);
		let path = config.ok_or("OBS の設定の場所がわかりません。")?.join("obs-studio/plugin_config/obs-websocket/config.json");
		let raw = std::fs::read_to_string(path).map_err(|_| "OBS の設定が見つかりません。OBS を一度起動してください。")?;
		Self::read(&raw)
	}

	fn read(raw: &str) -> Result<Self, String> {
		let value: serde_json::Value = serde_json::from_str(raw.trim_start_matches('\u{feff}')).map_err(|_| "OBS の設定を読み取れません。")?;
		if value["server_enabled"] != true {
			return Err("OBS の「ツール」→「WebSocket サーバー設定」で、サーバーを有効にしてください。".into());
		}
		let password = if value["auth_required"] == true { value["server_password"].as_str().unwrap_or_default() } else { "" };
		Ok(Self { url: format!("ws://127.0.0.1:{}", value["server_port"].as_u64().unwrap_or(4455)), password: password.into() })
	}

	async fn ask(&self, what: &str, data: serde_json::Value) -> Result<serde_json::Value, String> {
		crate::flowgraph::nodes::obs::ask(&self.url, &self.password, what, data).await.map_err(|reason| {
			log::warn!("《支度》 OBS {what}: {reason}");
			match reason.as_str() {
				r if r.starts_with("connect failed") || r.starts_with("timeout") => "OBS につながりません。OBS を起動してください。".into(),
				r if r.contains("code=600") => "その場面は、いまの OBS にありません。".into(),
				r if r.contains("websocket") || r.contains("authentication") => "OBS に断られました。OBS を開き直してください。".into(),
				_ => format!("OBS に断られました: {reason}"),
			}
		})
	}

	/// 配信と録画の変化を受け取り続ける。つなげなければ `false`。
	pub async fn follow(&self, heard: impl FnMut(&serde_json::Value)) -> bool {
		crate::flowgraph::nodes::obs::follow_outputs(&self.url, &self.password, heard).await
	}

	/// 場面の名前を OBS の並びで。いま映しているものも返す。
	pub async fn scenes(&self) -> Result<(Vec<String>, String), String> {
		let value = self.ask("GetSceneList", serde_json::json!({})).await?;
		// OBS は下から順に返す。
		let names = value["scenes"].as_array().into_iter().flatten().rev().filter_map(|s| s["sceneName"].as_str().map(str::to_string)).collect();
		Ok((names, value["currentProgramSceneName"].as_str().unwrap_or_default().into()))
	}

	pub async fn show(&self, scene: &str) -> Result<(), String> {
		self.ask("SetCurrentProgramScene", serde_json::json!({"sceneName": scene})).await.map(|_| ())
	}
}

#[cfg(test)]
mod tests {
	use super::*;

	fn named(name: &str) -> Preparation {
		Preparation { name: name.into(), ..Preparation::default() }
	}

	#[test]
	fn saved_and_read_back_with_a_mark_that_changes() {
		let dir = std::env::temp_dir().join(format!("unc-prep-{}", std::process::id()));
		std::fs::create_dir_all(&dir).unwrap();
		let path = path_beside(&dir.join("conf.toml"));
		let (mut book, empty) = Book::load(&path).unwrap();
		book.replace(vec![named(" 雑談 "), named("ゲーム")], 1).unwrap();
		assert_eq!(book.items[0].name, "雑談");
		assert_ne!(book.items[0].id, book.items[1].id);
		book.current = Some(book.items[0].id.clone());
		book.paused = vec!["a/main".into()];
		let mark = book.store(&path).unwrap();
		assert_ne!(mark, empty);
		assert_eq!(Book::load(&path).unwrap(), (book.clone(), mark));
		assert_eq!(paused_flows(&dir.join("conf.toml")), ["a/main"]);
		// 選んでいた支度を消すと、休んでいた配線も動く。
		book.replace(vec![book.items[1].clone()], 2).unwrap();
		assert_eq!((book.current, book.paused.len()), (None, 0));
		// 設定のモードは、並ぶがファイルには書かない。直した分だけを残す。
		let modes = || [("live", "配信"), ("daily", "ふだん")];
		let mut book = Book::load(&path).unwrap().0.with_modes(modes());
		assert_eq!(book.items.iter().map(|p| p.name.as_str()).collect::<Vec<_>>(), ["雑談", "ゲーム", "配信", "ふだん"]);
		book.current = Some("mode:live".into());
		book.items[2].title = "題名".into();
		book.replace(book.items[..3].to_vec(), 3).unwrap();
		assert_eq!((book.items.len(), book.current.as_deref()), (4, Some("mode:live")));
		book.store(&path).unwrap();
		assert_eq!(Book::load(&path).unwrap().0.items.len(), 3);
		let book = Book::load(&path).unwrap().0.with_modes([("daily", "ふだん")]);
		assert_eq!(book.items.iter().map(|p| p.name.as_str()).collect::<Vec<_>>(), ["雑談", "ゲーム", "ふだん"]);
		std::fs::write(&path, "{").unwrap();
		assert!(Book::load(&path).is_err() && paused_flows(&dir.join("conf.toml")).is_empty());
		std::fs::remove_dir_all(&dir).unwrap();
	}

	#[test]
	fn only_apps_opened_since_the_pc_started_are_ours_to_close() {
		let app = |id: &str| App { name: id.into(), id: id.into(), path: String::new() };
		let mut trace = Trace::default();
		trace.open(app("obs"), 100);
		trace.open(app("obs"), 200);
		trace.forget_before(150);
		assert_eq!(trace.opened, [app("obs")]);
		trace.forget_before(300);
		assert!(trace.is_empty());
	}

	#[test]
	fn what_twitch_or_windows_would_refuse_is_refused_on_saving() {
		let mut book = Book::default();
		let tags = |tags: &[&str]| Preparation { tags: tags.iter().map(|t| t.to_string()).collect(), ..named("x") };
		let app = |path: &str| Preparation { apps: vec![App { name: "a".into(), path: path.into(), ..App::default() }], ..named("x") };
		assert!(book.replace(vec![tags(&["日本語", "Speedrun"])], 1).is_ok());
		assert!(book.replace(vec![app(r"C:\obs\obs64.exe")], 1).is_ok());
		for bad in [named(" "), tags(&["two words"]), tags(&["a"; 11]), app(r"\\server\x.exe"), app("notepad.exe"), app(r"C:\x.bat"), app("")] {
			assert!(book.replace(vec![bad.clone()], 1).is_err(), "{bad:?}");
		}
	}

	#[test]
	fn the_obs_password_is_used_only_when_obs_asks_for_one() {
		let read = |raw: &str| ObsLink::read(raw).map(|link| (link.url, link.password));
		let on = r#"{"server_enabled":true,"server_port":4460,"auth_required":true,"server_password":"p"}"#;
		assert_eq!(read(on), Ok(("ws://127.0.0.1:4460".into(), "p".into())));
		assert_eq!(read(&on.replace("\"auth_required\":true", "\"auth_required\":false")).unwrap().1, "");
		assert!(read(&on.replace("\"server_enabled\":true", "\"server_enabled\":false")).unwrap_err().contains("有効"));
	}
}
