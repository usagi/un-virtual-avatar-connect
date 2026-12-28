//! 配信に重ねる画面。字幕・お知らせ・演出を、OBS に貼る1つのアドレス(`/obs`)で出す。
//!
//! 見た目は設定ファイルの隣の `stage.toml`、使う人の絵と音は `stage` フォルダーに置く。
//! 使う人が自分で作るページは [`own`]、画面へ渡す出来事の形は [`feed`]。

pub mod feed;
pub mod own;

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering::Relaxed};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use actix_web::{get, web, HttpResponse, Responder};
use serde::{Deserialize, Serialize};

use crate::{ChannelDatum, SharedState};

// 用意した画面と、そこから写す自作のページは、同じ部品で出来ている。
const PAGE_CSS: &str = include_str!("stage/page.css");
const PAGE_JS: &str = include_str!("stage/page.js");
const UNC_JS: &str = include_str!("stage/unc.js");
const BODY: &str = include_str!("stage/body.html");
const PAGE: &str = concat!(
	"<!doctype html>\n<html lang=\"ja\">\n<head>\n<meta charset=\"utf-8\">\n<title>U.N. Connect</title>\n<style>\n",
	include_str!("stage/page.css"),
	"body.preview { background: radial-gradient(circle at 70% 20%, #41526b, #1b2231 70%); }\n",
	"#own iframe { position: fixed; inset: 0; width: 100%; height: 100%; aspect-ratio: auto; border: 0; }\n",
	"</style>\n</head>\n<body>\n<div id=\"own\"></div>\n",
	include_str!("stage/body.html"),
	"<script>\n",
	include_str!("stage/unc.js"),
	include_str!("stage/page.js"),
	include_str!("stage/shell.js"),
	"</script>\n</body>\n</html>\n"
);
/// 窓の「試す」が出したものの印。
pub const TEST_SOURCE: &str = "control.stage";
pub const STYLES: [&str; 4] = ["beam", "party", "moon", "plain"];
pub const EFFECTS: [&str; 3] = ["confetti", "flash", "frame"];
/// お知らせの種類と、EventSub の名前。
pub const KINDS: [(&str, &[&str]); 6] = [
	("follow", &["channel.follow"]),
	("sub", &["channel.subscribe", "channel.subscription.message"]),
	("gift", &["channel.subscription.gift"]),
	("cheer", &["channel.cheer"]),
	("raid", &["channel.raid"]),
	("reward", &["channel.channel_points_custom_reward_redemption.add"]),
];
/// 字幕を出せる場所。
pub const LINES_PLACES: [&str; 6] = ["bottom left", "bottom", "bottom right", "top left", "top", "top right"];
const PICTURES: [&str; 5] = ["png", "gif", "webp", "jpg", "svg"];
const SOUNDS: [&str; 3] = ["mp3", "wav", "ogg"];

/// 字幕に出す1人。
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Voice {
	pub show: bool,
	/// `#rrggbb`。空なら `accent` と同じ。
	pub color: String,
}

impl Default for Voice {
	fn default() -> Self {
		Self { show: true, color: String::new() }
	}
}

fn is_color(color: &str) -> bool {
	color.strip_prefix('#').is_some_and(|c| c.len() == 6 && c.bytes().all(|b| b.is_ascii_hexdigit()))
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Look {
	pub style: String,
	/// `#rrggbb`
	pub accent: String,
	/// 0 で音を出さない。
	pub volume: u8,
	pub seconds: u8,
	pub place: String,
	pub subtitles: bool,
	/// 字幕の場所。`LINES_PLACES` のどれか。
	pub lines_place: String,
	/// 字幕の大きさ。100 がふつう。
	pub lines_size: u8,
	/// 字幕の下地の濃さ。0 で下地なし。
	pub lines_back: u8,
	/// 話し手の名前を出すか。
	pub names: bool,
	pub chat: Voice,
	pub user: Voice,
	pub ai: Voice,
}

impl Default for Look {
	fn default() -> Self {
		Self {
			style: "beam".into(),
			accent: "#ffc857".into(),
			volume: 40,
			seconds: 7,
			place: "top".into(),
			subtitles: true,
			lines_place: "bottom".into(),
			lines_size: 100,
			lines_back: 78,
			names: true,
			chat: Voice::default(),
			user: Voice::default(),
			ai: Voice::default(),
		}
	}
}

impl Look {
	fn check(&self) -> Result<(), &'static str> {
		let voices = [&self.chat, &self.user, &self.ai];
		let color = is_color(&self.accent) && voices.iter().all(|voice| voice.color.is_empty() || is_color(&voice.color));
		if !STYLES.contains(&self.style.as_str()) {
			Err("その見た目はありません。")
		} else if !color {
			Err("色は #rrggbb で書いてください。")
		} else if self.volume > 100 || !(3..=30).contains(&self.seconds) {
			Err("音の大きさは 0〜100、出しておく長さは 3〜30 秒です。")
		} else if !["top", "center"].contains(&self.place.as_str()) {
			Err("場所は top か center です。")
		} else if !LINES_PLACES.contains(&self.lines_place.as_str()) {
			Err("字幕の場所は bottom か top で、left か right を付けられます。")
		} else if !(50..=200).contains(&self.lines_size) || self.lines_back > 100 {
			Err("字幕の大きさは 50〜200、下地の濃さは 0〜100 です。")
		} else {
			Ok(())
		}
	}
}

/// 絵か音の名前(`follow.picture` など)から、読み込むアドレスへ。
type Files = BTreeMap<String, String>;

/// OBS が「ブラウザ」のソースに初めから入れている大きさ。
const OBS_DEFAULT_SIZE: &str = "800x600";

pub struct Stage {
	/// 設定ファイルのあるフォルダー。
	dir: Option<PathBuf>,
	boot: u64,
	look: Mutex<Look>,
	/// この番号までの出来事は、もう出さない。
	stopped: AtomicU64,
	/// OBS が最後に見に来た時。
	watched: Mutex<Option<Instant>>,
	/// OBS のソースの大きさが、OBS の初期値のままか。
	unsized_source: AtomicBool,
	files: Mutex<Option<(Instant, Arc<Files>)>>,
	own: Mutex<own::Own>,
	publishing: Mutex<()>,
	/// 配信に出しているページの印。まだ見ていなければ `None`。
	live_revision: Mutex<Option<String>>,
}

impl Stage {
	pub fn open(conf: Option<&Path>) -> Self {
		let dir = conf.and_then(Path::parent).map(Path::to_path_buf);
		let look: Look = read(dir.as_deref(), "stage.toml", |look: &Look| look.check());
		let own = read(dir.as_deref(), "stage-own.toml", |_| Ok(()));
		Self {
			dir,
			boot: rand::random::<u32>().into(),
			look: Mutex::new(look),
			stopped: AtomicU64::new(0),
			watched: Mutex::new(None),
			unsized_source: AtomicBool::new(false),
			files: Mutex::new(None),
			own: Mutex::new(own),
			publishing: Mutex::new(()),
			live_revision: Mutex::new(None),
		}
	}

	pub fn look(&self) -> Look {
		self.look.lock().unwrap().clone()
	}

	pub fn set_look(&self, look: Look) -> Result<(), String> {
		look.check()?;
		let dir = self.dir.as_deref().ok_or("設定の保存先を特定できません。")?;
		let text = toml::to_string(&look).map_err(|e| e.to_string())?;
		crate::profile_store::write_config_transaction(&dir.join("stage.toml"), text.as_bytes()).map_err(|e| format!("{e:#}"))?;
		*self.look.lock().unwrap() = look;
		Ok(())
	}

	/// 使う人の絵と音を置く所。
	pub fn folder(&self) -> Option<PathBuf> {
		self.dir.as_ref().map(|dir| dir.join("stage"))
	}

	pub fn stop(&self) {
		self.stopped.store(ChannelDatum::get_last_id(), Relaxed);
	}

	/// OBS がいま、この画面を映しているか。
	pub fn is_watched(&self) -> bool {
		self.watched.lock().unwrap().is_some_and(|at| at.elapsed() < Duration::from_secs(3))
	}

	/// 映しているソースの幅と高さが、OBS の初期値のままか。配信の画面の隅に、小さく出てしまう。
	pub fn has_default_size(&self) -> bool {
		self.is_watched() && self.unsized_source.load(Relaxed)
	}

	/// 本体の始め直しと「いま止める」を、画面に伝える。
	fn stamp(&self, body: &mut serde_json::Value) {
		body["boot"] = self.boot.into();
		body["stopped"] = self.stopped.load(Relaxed).into();
	}

	fn files(&self) -> Arc<Files> {
		let mut cache = self.files.lock().unwrap();
		if let Some((at, files)) = &*cache {
			if at.elapsed() < Duration::from_secs(2) {
				return files.clone();
			}
		}
		let files = Arc::new(self.folder().map(|dir| list_files(&dir)).unwrap_or_default());
		*cache = Some((Instant::now(), files.clone()));
		files
	}
}

fn read<T: Default + serde::de::DeserializeOwned>(dir: Option<&Path>, name: &str, check: impl Fn(&T) -> Result<(), &'static str>) -> T {
	let Some(Ok(text)) = dir.map(|dir| std::fs::read_to_string(dir.join(name))) else { return T::default() };
	let read = toml::from_str::<T>(&text).map_err(|e| e.to_string()).and_then(|value| check(&value).map(|()| value).map_err(str::to_string));
	read.unwrap_or_else(|e| {
		log::warn!("《Stage》 {name} を読めないため、はじめの設定で出します: {e}");
		T::default()
	})
}

fn list_files(dir: &Path) -> Files {
	let mut files = Files::new();
	for kind in KINDS.iter().map(|(kind, _)| *kind).chain(["other", "all"]) {
		for (what, extensions) in [("picture", &PICTURES[..]), ("sound", &SOUNDS[..])] {
			let found = extensions.iter().find_map(|ext| {
				let name = format!("{kind}.{ext}");
				let meta = dir.join(&name).metadata().ok().filter(|m| m.is_file())?;
				// 同じ名前で置き換えても、OBS が古い物を使い続けないようにする。
				let at = meta.modified().ok()?.duration_since(std::time::UNIX_EPOCH).ok()?.as_millis();
				Some(format!("/obs/file/{name}?{at}"))
			});
			if let Some(address) = found {
				files.insert(format!("{kind}.{what}"), address);
			}
		}
	}
	files
}

#[derive(Deserialize)]
pub struct FeedQuery {
	#[serde(default)]
	after: String,
	/// 受け取る言葉。`chat:8,user:4` の形。
	lines: Option<String>,
	/// 見本を流すなら 1。
	sample: Option<u8>,
	/// 試写する自作のページ。
	page: Option<String>,
	obs: Option<u8>,
	/// 画面の大きさ。`800x600` の形。
	size: Option<String>,
}

#[get("/obs{preview:(/preview)?}")]
pub async fn page() -> impl Responder {
	html()
}

pub fn html() -> HttpResponse {
	HttpResponse::Ok().content_type("text/html; charset=utf-8").insert_header(("cache-control", "no-store")).body(PAGE)
}

#[get("/obs/feed")]
pub async fn get_feed(state: web::Data<SharedState>, stage: web::Data<Stage>, query: web::Query<FeedQuery>) -> impl Responder {
	if query.obs == Some(1) {
		*stage.watched.lock().unwrap() = Some(Instant::now());
		stage.unsized_source.store(query.size.as_deref() == Some(OBS_DEFAULT_SIZE), Relaxed);
	}
	let mut body = match query.sample {
		Some(1) => feed::sample(&query.after, query.lines.as_deref(), jiff::Timestamp::now()),
		_ => real_feed(&state, &query).await,
	};
	stage.stamp(&mut body);
	body["look"] = serde_json::json!(stage.look());
	body["files"] = serde_json::json!(*stage.files());
	// ページを指さない見本は、用意した見た目の見本。
	let ready_made = query.sample == Some(1) && query.page.is_none();
	body["own"] = if ready_made { None } else { stage.own_for(query.page.as_deref()) }.into();
	HttpResponse::Ok().insert_header(("cache-control", "no-store")).json(body)
}

async fn real_feed(state: &SharedState, query: &FeedQuery) -> serde_json::Value {
	let channel_data = state.read().await.channel_data.clone();
	let channel_data = channel_data.read().await;
	let data: Vec<&ChannelDatum> = channel_data.iter().collect();
	feed::real(&data, &query.after, query.lines.as_deref(), jiff::Timestamp::now())
}

#[get("/obs/file/{name}")]
pub async fn file(stage: web::Data<Stage>, name: web::Path<String>) -> actix_web::Result<actix_files::NamedFile> {
	let prefix = format!("/obs/file/{name}?");
	let known = stage.files().values().any(|address| address.starts_with(&prefix));
	let folder = stage.folder().filter(|_| known).ok_or_else(|| actix_web::error::ErrorNotFound("not found"))?;
	Ok(actix_files::NamedFile::open_async(folder.join(name.as_str())).await?)
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn the_look_is_kept_and_only_named_files_are_offered() {
		let root = std::env::temp_dir().join(format!("vac-stage-{}", rand::random::<u64>()));
		std::fs::create_dir_all(root.join("stage")).unwrap();
		let conf = root.join("conf.toml");
		let stage = Stage::open(Some(&conf));
		assert_eq!(stage.look(), Look::default());
		let moon = Look { style: "moon".into(), volume: 0, ..Look::default() };
		stage.set_look(moon.clone()).unwrap();
		assert!(stage.set_look(Look { accent: "red;}".into(), ..moon.clone() }).is_err());
		assert_eq!(Stage::open(Some(&conf)).look(), moon);
		let voice = |color: &str| Look { ai: Voice { show: false, color: color.into() }, ..moon.clone() };
		assert!(stage.set_look(voice("blue")).is_err() && stage.set_look(Look { lines_place: "left".into(), ..moon.clone() }).is_err());
		stage.set_look(voice("#7bdff2")).unwrap();
		assert_eq!(Stage::open(Some(&conf)).look(), voice("#7bdff2"));
		// 字幕の項目が無い、前の版の設定も読める。
		std::fs::write(root.join("stage.toml"), "style = \"moon\"\nvolume = 0\n").unwrap();
		assert_eq!(Stage::open(Some(&conf)).look(), moon);
		for name in ["raid.gif", "all.mp3", "secret.png", "follow.exe"] {
			std::fs::write(root.join("stage").join(name), "x").unwrap();
		}
		let files = stage.files();
		assert_eq!(files.keys().collect::<Vec<_>>(), ["all.sound", "raid.picture"]);
		assert!(files["raid.picture"].starts_with("/obs/file/raid.gif?"));
		std::fs::remove_dir_all(root).unwrap();
	}
}
