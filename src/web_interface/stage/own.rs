//! 使う人が HTML/CSS/JS で作るページ。
//!
//! 手直しは `stage-pages/<名前>`、配信に出すのは、その時に写した `stage-live`。手直しの途中は配信に出ない。
//! 作ったページは、U.N. Connect の更新でも窓の操作でも書き換えない。
//!
//! ページは [`HOST`] という別の名前で開く。ブラウザーから見て別のサイトになるので、
//! 人からもらったページでも、U.N. Connect の操作の口は使えない。

use std::path::{Component, Path, PathBuf};

use actix_web::http::header;
use actix_web::{get, web, HttpRequest, HttpResponse};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use super::{feed, FeedQuery, Files, Look, Stage, BODY, PAGE_CSS, PAGE_JS, UNC_JS};
use crate::SharedState;

/// ブラウザーが必ずこの PC として扱う名前。
pub const HOST: &str = "stage.localhost";
pub const PREFIX: &str = "/own/";
/// 1つのページに入れられるファイルの数。
const MOST_FILES: usize = 2000;

/// 自作のページに任せること。
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Own {
	/// 配信に出しているページ。空なら、用意した見た目。
	pub page: String,
	pub alerts: bool,
	pub effects: bool,
	pub subtitles: bool,
}

impl Default for Own {
	fn default() -> Self {
		Self { page: String::new(), alerts: true, effects: true, subtitles: true }
	}
}

impl Own {
	pub fn parts(&self) -> Vec<&'static str> {
		let parts = [("alerts", self.alerts), ("effects", self.effects), ("subtitles", self.subtitles)];
		parts.into_iter().filter(|(_, on)| *on).map(|(name, _)| name).collect()
	}

	/// 任せていない分は渡さない。用意した見た目と、二重に出さないため。
	fn keep(&self, body: &mut serde_json::Value) {
		if let Some(events) = body["events"].as_array_mut() {
			events.retain(|e| if e["type"] == "effect" { self.effects } else { self.alerts });
		}
		if let Some(lines) = body["lines"].as_object_mut().filter(|_| !self.subtitles) {
			lines.values_mut().for_each(|said| *said = serde_json::json!([]));
		}
	}
}

#[derive(Debug, Serialize)]
pub struct PageInfo {
	pub name: String,
	/// 配信に出しているか。
	pub live: bool,
	/// 配信に出した後で、手直しがあるか。
	pub changed: bool,
	#[serde(skip_serializing_if = "Option::is_none")]
	pub problem: Option<String>,
}

fn is_name(name: &str) -> bool {
	!name.is_empty() && !name.starts_with('.') && !name.contains(['/', '\\', ':']) && name != ".."
}

/// 出さないもの。編集に使う道具が作る。
fn is_hidden(name: &str) -> bool {
	name.starts_with('.') || name == "node_modules"
}

/// 中のファイルと、そのアドレスの形の名前。リンクはたどらない。
fn walk(root: &Path) -> Result<Vec<(String, PathBuf, std::fs::Metadata)>, String> {
	let mut found = Vec::new();
	let mut rest = vec![(String::new(), root.to_path_buf())];
	while let Some((prefix, dir)) = rest.pop() {
		for entry in std::fs::read_dir(&dir).map_err(|e| e.to_string())? {
			let entry = entry.map_err(|e| e.to_string())?;
			let name = entry.file_name().to_string_lossy().into_owned();
			let meta = entry.metadata().map_err(|e| e.to_string())?;
			if is_hidden(&name) || meta.is_symlink() {
				continue;
			}
			let relative = format!("{prefix}{name}");
			if meta.is_dir() {
				rest.push((format!("{relative}/"), entry.path()));
			} else {
				found.push((relative, entry.path(), meta));
			}
			if found.len() + rest.len() > MOST_FILES {
				return Err(format!("ファイルが多すぎます（{MOST_FILES} まで）。"));
			}
		}
	}
	found.sort_by(|a, b| a.0.cmp(&b.0));
	Ok(found)
}

/// 中身が変わると変わる印。名前、大きさ、書いた時で見る。
pub fn revision(root: &Path) -> Result<String, String> {
	let mut hash = Sha256::new();
	for (name, _, meta) in walk(root)? {
		let at = meta.modified().ok().and_then(|at| at.duration_since(std::time::UNIX_EPOCH).ok()).map_or(0, |at| at.as_nanos());
		hash.update(format!("{name}\n{}\n{at}\n", meta.len()));
	}
	Ok(hash.finalize().iter().take(8).map(|b| format!("{b:02x}")).collect())
}

fn retry<T>(mut act: impl FnMut() -> std::io::Result<T>) -> std::io::Result<T> {
	// 読まれている最中のフォルダーは、少し待てば動かせる。
	for _ in 0..20 {
		if let Ok(done) = act() {
			return Ok(done);
		}
		std::thread::sleep(std::time::Duration::from_millis(50));
	}
	act()
}

fn copy_of_look(dir: &Path, look: &Look, files: &Files, pictures: Option<PathBuf>) -> std::io::Result<()> {
	let mut own = serde_json::Map::new();
	for (name, address) in files {
		let file = address.trim_start_matches("/obs/file/").split('?').next().unwrap_or_default();
		if let Some(pictures) = &pictures {
			std::fs::create_dir_all(dir.join("files"))?;
			std::fs::copy(pictures.join(file), dir.join("files").join(file))?;
			own.insert(name.clone(), format!("files/{file}").into());
		}
	}
	let pretty = |value| serde_json::to_string_pretty(value).unwrap_or_default();
	let settings = format!(
		"\"use strict\";\n// 見た目の設定。style は beam / party / moon / plain、place は top / center、volume は 0〜100、seconds は出しておく秒数。\n// lines_ で始まるものは字幕。lines_place は bottom / top に left / right を付けられる。chat・user・ai の color が空なら accent と同じ色。\nconst look = {};\n\n// 自分の絵と音。「raid.picture」「all.sound」のような名前で足せます。\nconst files = {};\n",
		pretty(&serde_json::json!(look)),
		pretty(&own.into())
	);
	let body = BODY.trim_end();
	let index = format!(
		"<!doctype html>\n<html lang=\"ja\">\n<head>\n<meta charset=\"utf-8\">\n<title>Overlay</title>\n<link rel=\"stylesheet\" href=\"style.css\">\n</head>\n<body>\n{body}\n<script src=\"settings.js\"></script>\n<script src=\"unc.js\"></script>\n<script src=\"page.js\"></script>\n<script>dress(); UNC.start(page);</script>\n</body>\n</html>\n"
	);
	std::fs::write(dir.join("index.html"), index)?;
	std::fs::write(dir.join("style.css"), PAGE_CSS)?;
	std::fs::write(dir.join("page.js"), PAGE_JS)?;
	std::fs::write(dir.join("settings.js"), settings)
}

fn blank(dir: &Path) -> std::io::Result<()> {
	std::fs::write(dir.join("index.html"), include_str!("blank/index.html"))?;
	std::fs::write(dir.join("style.css"), include_str!("blank/style.css"))?;
	std::fs::write(dir.join("page.js"), include_str!("blank/page.js"))
}

impl Stage {
	fn dir(&self) -> Result<&Path, String> {
		self.dir.as_deref().ok_or_else(|| "設定の保存先を特定できません。".into())
	}

	fn live(&self) -> Result<PathBuf, String> {
		Ok(self.dir()?.join("stage-live"))
	}

	/// 手直しする所。
	pub fn page_folder(&self, name: &str) -> Result<PathBuf, String> {
		let folder = self.dir()?.join("stage-pages").join(name);
		if !is_name(name) || !folder.is_dir() {
			return Err("そのページはありません。".into());
		}
		Ok(folder)
	}

	pub fn own(&self) -> Own {
		self.own.lock().unwrap().clone()
	}

	pub fn set_own(&self, own: Own) -> Result<(), String> {
		let text = toml::to_string(&own).map_err(|e| e.to_string())?;
		crate::profile_store::write_config_transaction(&self.dir()?.join("stage-own.toml"), text.as_bytes()).map_err(|e| format!("{e:#}"))?;
		*self.own.lock().unwrap() = own;
		Ok(())
	}

	pub fn pages(&self) -> Result<Vec<PageInfo>, String> {
		let Ok(entries) = std::fs::read_dir(self.dir()?.join("stage-pages")) else { return Ok(Vec::new()) };
		let own = self.own();
		let mut names: Vec<String> = entries.flatten().filter(|e| e.path().is_dir()).map(|e| e.file_name().to_string_lossy().into_owned()).filter(|name| is_name(name)).collect();
		names.sort();
		let pages = names.into_iter().map(|name| {
			let folder = self.dir().map(|dir| dir.join("stage-pages").join(&name));
			let found = folder.and_then(|folder| if folder.join("index.html").is_file() { revision(&folder) } else { Err("index.html がありません。".into()) });
			let live = own.page == name;
			PageInfo { live, changed: live && found.as_ref().ok() != self.live_revision().as_ref(), problem: found.err(), name }
		});
		Ok(pages.collect())
	}

	/// 新しいページを作り、その名前を返す。
	pub fn create_page(&self, from_look: bool) -> Result<String, String> {
		let root = self.dir()?.join("stage-pages");
		std::fs::create_dir_all(&root).map_err(|e| e.to_string())?;
		for n in 1..1000 {
			let name = if n == 1 { "my-page".to_string() } else { format!("my-page-{n}") };
			let dir = root.join(&name);
			match std::fs::create_dir(&dir) {
				Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
				made => made.map_err(|e| e.to_string())?,
			}
			let made = if from_look { copy_of_look(&dir, &self.look(), &self.files(), self.folder()) } else { blank(&dir) };
			made.and_then(|()| std::fs::write(dir.join("unc.js"), UNC_JS)).map_err(|e| format!("ページを作れません: {e}"))?;
			return Ok(name);
		}
		Err("ページが多すぎます。".into())
	}

	/// いまの中身を写し、OBS に出す。
	pub fn publish_page(&self, name: &str) -> Result<(), String> {
		let _one_at_a_time = self.publishing.lock().unwrap();
		let folder = self.page_folder(name)?;
		if !folder.join("index.html").is_file() {
			return Err("index.html がありません。".into());
		}
		let (live, part, old) = (self.live()?, self.dir()?.join("stage-live.part"), self.dir()?.join("stage-live.old"));
		let failed = |e: std::io::Error| format!("配信に出せません: {e}");
		for left in [&part, &old] {
			if left.exists() {
				// 前の入れ替えが途中で終わった時、`old` にだけ中身が残る。
				if left == &old && !live.exists() {
					std::fs::rename(&old, &live).map_err(failed)?;
				} else {
					std::fs::remove_dir_all(left).map_err(failed)?;
				}
			}
		}
		std::fs::create_dir(&part).map_err(failed)?;
		for (name, from, _) in walk(&folder)? {
			let to = part.join(&name);
			std::fs::create_dir_all(to.parent().unwrap_or(&part)).map_err(failed)?;
			std::fs::copy(&from, &to).map_err(failed)?;
		}
		if live.exists() {
			retry(|| std::fs::rename(&live, &old)).map_err(failed)?;
		}
		if let Err(e) = retry(|| std::fs::rename(&part, &live)) {
			if old.exists() {
				std::fs::rename(&old, &live).map_err(failed)?;
			}
			return Err(failed(e));
		}
		if old.exists() {
			if let Err(e) = retry(|| std::fs::remove_dir_all(&old)) {
				log::warn!("《Stage》 前のページを消せませんでした。次に出す時に消します: {e}");
			}
		}
		*self.live_revision.lock().unwrap() = None;
		self.set_own(Own { page: name.into(), ..self.own() })
	}

	fn live_revision(&self) -> Option<String> {
		let mut known = self.live_revision.lock().unwrap();
		if known.is_none() {
			*known = self.live().and_then(|live| revision(&live)).ok();
		}
		known.clone()
	}

	/// 画面に、自作のページの場所と、任せることを伝える。
	pub(super) fn own_for(&self, draft: Option<&str>) -> Option<serde_json::Value> {
		let own = self.own();
		let revision = match draft {
			Some(name) => revision(&self.page_folder(name).ok()?).ok()?,
			None if own.page.is_empty() => return None,
			None => self.live_revision()?,
		};
		Some(serde_json::json!({"draft": draft, "revision": revision, "parts": own.parts()}))
	}

	/// `live/…` か `draft/<名前>/…` を、フォルダーとその中の名前に分ける。
	fn locate(&self, address: &str) -> Option<(PathBuf, String, bool)> {
		let (root, rest, draft) = if let Some(rest) = address.strip_prefix("live/") {
			(self.live().ok()?, rest, false)
		} else {
			let (name, rest) = address.strip_prefix("draft/")?.split_once('/')?;
			(self.page_folder(name).ok()?, rest, true)
		};
		let rest = if rest.is_empty() || rest.ends_with('/') { format!("{rest}index.html") } else { rest.to_string() };
		let plain = Path::new(&rest).components().all(|part| matches!(part, Component::Normal(name) if !is_hidden(&name.to_string_lossy())));
		(plain && !rest.contains([':', '\\'])).then_some((root, rest, draft))
	}
}

#[get("/own/{address:.*}")]
pub async fn serve(req: HttpRequest, state: web::Data<SharedState>, stage: web::Data<Stage>, address: web::Path<String>, query: web::Query<FeedQuery>) -> actix_web::Result<HttpResponse> {
	let missing = || actix_web::error::ErrorNotFound("ありません。");
	if !crate::web_interface::origin_guard::is_own_page(req.headers()) {
		return Err(missing());
	}
	let (root, rest, draft) = stage.locate(&address).ok_or_else(missing)?;
	if rest == "feed" {
		let mut body = if draft { feed::sample(&query.after, query.lines.as_deref(), jiff::Timestamp::now()) } else { super::real_feed(&state, &query).await };
		stage.own().keep(&mut body);
		stage.stamp(&mut body);
		return Ok(HttpResponse::Ok().insert_header((header::CACHE_CONTROL, "no-store")).insert_header(("cross-origin-resource-policy", "same-origin")).json(body));
	}
	let path = root.join(&rest);
	// リンクで外へ出る物は渡さない。
	if !path.canonicalize().and_then(|path| Ok(path.starts_with(root.canonicalize()?))).unwrap_or(false) {
		return Err(missing());
	}
	let mut res = actix_files::NamedFile::open_async(path).await?.prefer_utf8(true).into_response(&req);
	// 手直しや入れ替えの後に、古い物を使わせない。
	res.headers_mut().insert(header::CACHE_CONTROL, header::HeaderValue::from_static("no-cache"));
	Ok(res)
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn a_page_starts_from_the_look_goes_live_as_a_copy_and_is_never_rewritten() {
		let root = tempfile::tempdir().unwrap();
		let conf = root.path().join("conf.toml");
		let stage = Stage::open(Some(&conf));
		std::fs::create_dir(root.path().join("stage")).unwrap();
		std::fs::write(root.path().join("stage/raid.gif"), "gif").unwrap();
		stage.set_look(Look { style: "moon".into(), accent: "#7bdff2".into(), ..Look::default() }).unwrap();
		let name = stage.create_page(true).unwrap();
		let folder = stage.page_folder(&name).unwrap();
		let read = |file: &str| std::fs::read_to_string(folder.join(file)).unwrap();
		assert!(read("settings.js").contains("\"accent\": \"#7bdff2\"") && read("settings.js").contains("\"moon\""));
		assert!(read("settings.js").contains("\"raid.picture\": \"files/raid.gif\"") && read("files/raid.gif") == "gif");
		assert_eq!(stage.own_for(None), None);

		stage.publish_page(&name).unwrap();
		let shown = |stage: &Stage| stage.own_for(None).unwrap()["revision"].clone();
		let first = shown(&stage);
		assert!(!stage.pages().unwrap()[0].changed);
		std::fs::write(folder.join("page.js"), "// 手直し").unwrap();
		std::fs::create_dir(folder.join(".git")).unwrap();
		let page = &stage.pages().unwrap()[0];
		assert!(page.live && page.changed);
		assert_eq!(shown(&stage), first);
		assert_ne!(std::fs::read_to_string(root.path().join("stage-live/page.js")).unwrap(), "// 手直し");
		stage.publish_page(&name).unwrap();
		assert_ne!(shown(&stage), first);
		assert!(!root.path().join("stage-live/.git").exists() && !root.path().join("stage-live.old").exists());
		// 始め直しても、同じ物を出す。
		assert_eq!(shown(&Stage::open(Some(&conf))), shown(&stage));
		assert_eq!((stage.create_page(false).unwrap().as_str(), read("page.js").as_str()), ("my-page-2", "// 手直し"));
	}

	#[test]
	fn a_page_gets_only_the_parts_it_was_given() {
		let body = serde_json::json!({"events": [{"type": "raid"}, {"type": "effect"}], "lines": {"chat": [1], "user": [2]}});
		let kept = |alerts, effects, subtitles| {
			let mut body = body.clone();
			Own { page: "a".into(), alerts, effects, subtitles }.keep(&mut body);
			body
		};
		assert_eq!(kept(true, true, true), body);
		assert_eq!(kept(true, false, false), serde_json::json!({"events": [{"type": "raid"}], "lines": {"chat": [], "user": []}}));
		assert_eq!(kept(false, true, true)["events"], serde_json::json!([{"type": "effect"}]));
	}

	#[test]
	fn addresses_stay_inside_the_page() {
		let root = tempfile::tempdir().unwrap();
		let stage = Stage::open(Some(&root.path().join("conf.toml")));
		stage.create_page(false).unwrap();
		let at = |address: &str| stage.locate(address).map(|(_, rest, draft)| (rest, draft));
		assert_eq!(at("live/"), Some(("index.html".into(), false)));
		assert_eq!(at("draft/my-page/img/a b.png"), Some(("img/a b.png".into(), true)));
		for bad in ["", "live", "live/../conf.toml", "live/C:/x", "live/a\\..\\b", "live/.git/config", "live/feed:x", "draft/none/", "draft/../", "draft/my-page/../../conf.toml", "conf.toml"] {
			assert_eq!(at(bad), None, "{bad}");
		}
	}
}
