//! この PC にある設定ファイルを、新しいプロファイルとして取り込む。
//!
//! 選んだ `conf.toml` が指すファイルだけを、同じフォルダーから写す。元のファイルは変えない。

use super::{
	bundle, desktop_managed_conf, lifecycle, profile_label_from_id, staging_profile_dir, validate_profile_label, write_profile_manifest, ProfileManifest,
	StoredProfile, PROFILES_DIR, PROFILE_CONF_FILE, PROFILE_MANIFEST_FILE,
};
use crate::migrate::EntryKind;
use anyhow::{anyhow, bail, Context, Result};
use serde::Serialize;
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Component, Path, PathBuf};

const OUR_KEYS: [&str; 17] = [
	"workers", "web_ui_address", "web_ui_resources_path", "flowgraph_dir", "processors", "ai", "twitch", "perception", "motion", "unmfz", "un_avatar",
	"modes", "default_runtime_mode", "run_with", "state_data_path", "control_api", "browser_source",
];
const FLOWGRAPH_DIR: &str = "flowgraph";
const MAX_DIR_FILES: usize = 1024;
const MAX_DIR_BYTES: u64 = 64 * 1024 * 1024;
const MAX_CONF_BYTES: u64 = 4 * 1024 * 1024;

#[derive(Debug, Serialize)]
pub struct Imported {
	#[serde(skip)]
	pub profile: StoredProfile,
	/// 設定に書かれているが、写さなかった物。
	pub left_out: Vec<String>,
	/// 鍵は写さないので、入れ直しが要る。
	pub keys_left: bool,
	/// 0.x の設定を配線へ直した時だけ。
	pub converted: Option<Converted>,
}

/// 0.x の処理のうち、配線に直せた数と、手直しが要る点の数。
#[derive(Debug, Serialize, PartialEq, Eq)]
pub struct Converted {
	pub done: usize,
	pub todo: usize,
}

pub fn import_local_profile(path: &Path) -> Result<Imported> {
	import_at(super::user_config_root()?, path)
}

fn import_at(root: PathBuf, path: &Path) -> Result<Imported> {
	if !path.is_absolute() {
		bail!("ファイルの場所を、ドライブ名から指定してください");
	}
	let is = |name: &str| path.extension().is_some_and(|ext| ext.eq_ignore_ascii_case(name));
	let size = std::fs::metadata(path).context("ファイルを読めません")?.len();
	if is("zip") {
		if size > bundle::MAX_ARCHIVE_BYTES as u64 {
			bail!("ZIP が大きすぎます（32 MiB まで）");
		}
		let bytes = std::fs::read(path).context("ファイルを読めません")?;
		let (id, label) = new_identity(&root, &label_of(path))?;
		let profile = bundle::import_profile_bundle_at(root, &id, &label, &bytes)?;
		return Ok(Imported { profile, left_out: Vec::new(), keys_left: false, converted: None });
	}
	if !is("toml") || size > MAX_CONF_BYTES {
		bail!("conf.toml か、書き出した ZIP を選んでください");
	}
	import_conf(root, path)
}

fn import_conf(root: PathBuf, path: &Path) -> Result<Imported> {
	let source = std::fs::read_to_string(path).context("設定ファイルを読めません")?;
	let source = source.trim_start_matches('\u{feff}');
	let table = toml::from_str::<toml::Table>(source).context("設定ファイルの書き方に誤りがあります")?;
	// どの項目も必須ではないので、別のアプリの TOML も読めてしまう。
	if !OUR_KEYS.iter().any(|key| table.contains_key(*key)) {
		bail!("U.N. Connect の設定ファイルではないようです");
	}
	let old = table.get("processors").and_then(toml::Value::as_array).is_some_and(|list| !list.is_empty());
	let from = path.parent().ok_or_else(|| anyhow!("設定ファイルのフォルダーが分かりません"))?;

	let _operation = lifecycle::operation_lock(&root)?;
	let profiles_dir = root.join(PROFILES_DIR);
	std::fs::create_dir_all(&profiles_dir).context("プロファイルの保存先を作れません")?;
	let (id, label) = new_identity(&root, &label_of(path))?;
	let staging = staging_profile_dir(&profiles_dir, &id, "import");
	let result = (|| {
		let converted = if old {
			let report = crate::migrate::migrate_conf_file(path, &staging, false)?;
			let count = |kinds: &[EntryKind]| report.entries.iter().filter(|entry| kinds.contains(&entry.kind)).count();
			Some(Converted { done: count(&[EntryKind::Converted]), todo: count(&[EntryKind::Warning, EntryKind::Error]) })
		} else {
			std::fs::create_dir(&staging).context("取り込み先を作れません")?;
			None
		};
		let conf_path = staging.join(PROFILE_CONF_FILE);
		let conf = if old { std::fs::read_to_string(&conf_path)? } else { source.to_string() };
		let conf = desktop_managed_conf(&conf)?;
		let parsed = toml::from_str::<crate::Conf>(&conf).context("設定ファイルを読み取れません")?;
		std::fs::write(&conf_path, &conf).context("設定を書けません")?;

		let mut copy = Copy { from, to: &staging, seen: BTreeSet::new(), left_out: BTreeSet::new(), keys_left: false, queue: Vec::new() };
		if !old {
			if let Some(dir) = parsed.flowgraph_dir.as_deref().and_then(Path::to_str) {
				copy.reference(dir, Path::new(""), true)?;
			}
		}
		copy.references(&toml::from_str::<toml::Value>(&conf)?, Path::new(""))?;
		copy.follow()?;
		let standard = parsed.flowgraph_dir.as_deref().is_none_or(|dir| dir == Path::new(FLOWGRAPH_DIR));
		if standard {
			std::fs::create_dir_all(staging.join(FLOWGRAPH_DIR))?;
		}
		write_profile_manifest(
			&staging,
			&ProfileManifest { schema_version: super::default_schema_version(), id: id.clone(), label: label.clone(), template_id: None },
		)?;
		let profile_dir = profiles_dir.join(&id);
		let (left_out, keys_left) = (copy.left_out.into_iter().collect(), copy.keys_left);
		std::fs::rename(&staging, &profile_dir).context("取り込みを終えられません")?;
		Ok(Imported {
			profile: StoredProfile { id: id.clone(), label: label.clone(), conf_path: profile_dir.join(PROFILE_CONF_FILE), is_active: false, template_id: None },
			left_out,
			keys_left,
			converted,
		})
	})();
	if result.is_err() {
		let _ = std::fs::remove_dir_all(&staging);
	}
	result
}

struct Copy<'a> {
	from: &'a Path,
	to: &'a Path,
	seen: BTreeSet<PathBuf>,
	left_out: BTreeSet<String>,
	keys_left: bool,
	queue: Vec<PathBuf>,
}

impl Copy<'_> {
	/// 写した TOML と JSON が、さらに指す物も写す。
	fn follow(&mut self) -> Result<()> {
		while let Some(file) = self.queue.pop() {
			let ext = file.extension().and_then(|ext| ext.to_str()).unwrap_or_default().to_ascii_lowercase();
			let Ok(text) = std::fs::read_to_string(self.from.join(&file)) else { continue };
			let value = match ext.as_str() {
				"toml" => toml::from_str::<toml::Value>(&text).ok(),
				_ => serde_json::from_str::<toml::Value>(&text).ok(),
			};
			if let Some(value) = value {
				self.references(&value, file.parent().unwrap_or(Path::new("")))?;
			}
		}
		Ok(())
	}

	fn references(&mut self, value: &toml::Value, base: &Path) -> Result<()> {
		match value {
			toml::Value::String(text) => self.reference(text, base, false),
			toml::Value::Array(items) => items.iter().try_for_each(|item| self.references(item, base)),
			toml::Value::Table(table) => table.values().try_for_each(|item| self.references(item, base)),
			_ => Ok(()),
		}
	}

	/// 文字列が隣のファイルやフォルダーを指していれば写す。セリフや名前なら何もしない。
	fn reference(&mut self, text: &str, base: &Path, wiring: bool) -> Result<()> {
		let text = text.trim();
		let path = Path::new(text);
		if text.is_empty() || text.len() > 512 || text.contains(['\n', '\r', '\0', '*', '?', '"', '<', '>', '|']) || text.contains("://") {
			return Ok(());
		}
		// 絶対パスは、そのまま同じ場所を指し続ける。
		if path.is_absolute() || path.has_root() || text.contains(':') {
			return Ok(());
		}
		let parts: Vec<_> = path.components().filter(|part| *part != Component::CurDir).collect();
		if parts.contains(&Component::ParentDir) {
			if self.from.join(path).exists() {
				self.left_out.insert(text.to_string());
			}
			return Ok(());
		}
		let relative: PathBuf = parts.iter().collect();
		if relative.as_os_str().is_empty() {
			return Ok(());
		}
		let mut candidates = vec![relative.clone()];
		if !base.as_os_str().is_empty() {
			candidates.push(base.join(&relative));
		}
		for candidate in candidates {
			let Ok(meta) = std::fs::symlink_metadata(self.from.join(&candidate)) else { continue };
			if is_key(&candidate) {
				self.keys_left = true;
			} else if meta.is_file() && allowed(&candidate) {
				self.file(&candidate)?;
			} else if meta.is_dir() && allowed(&candidate) {
				self.dir(&candidate, wiring)?;
			} else {
				self.left_out.insert(text.to_string());
			}
		}
		Ok(())
	}

	fn dir(&mut self, dir: &Path, wiring: bool) -> Result<()> {
		let (mut files, mut bytes, mut waiting) = (Vec::new(), 0, vec![dir.to_path_buf()]);
		while let Some(next) = waiting.pop() {
			for entry in std::fs::read_dir(self.from.join(&next)).with_context(|| format!("フォルダーを読めません: {}", next.display()))? {
				let entry = entry?;
				let (path, kind) = (next.join(entry.file_name()), entry.file_type()?);
				if !allowed(&path) || is_key(&path) || kind.is_symlink() {
					continue;
				}
				if kind.is_dir() {
					waiting.push(path);
				} else if kind.is_file() {
					bytes += entry.metadata()?.len();
					files.push(path);
				}
				if files.len() > MAX_DIR_FILES || bytes > MAX_DIR_BYTES {
					if wiring {
						bail!("配線のフォルダーが大きすぎます: {}", dir.display());
					}
					self.left_out.insert(dir.display().to_string());
					return Ok(());
				}
			}
		}
		files.iter().try_for_each(|file| self.file(file))
	}

	fn file(&mut self, file: &Path) -> Result<()> {
		if !self.seen.insert(file.to_path_buf()) {
			return Ok(());
		}
		let to = self.to.join(file);
		// 選んだ設定と、0.x から直した配線を、元のファイルで上書きしない。
		if !to.exists() {
			if let Some(parent) = to.parent() {
				std::fs::create_dir_all(parent)?;
			}
			std::fs::copy(self.from.join(file), &to).with_context(|| format!("写せません: {}", file.display()))?;
		}
		if file.extension().is_some_and(|ext| ext.eq_ignore_ascii_case("toml") || ext.eq_ignore_ascii_case("json")) {
			self.queue.push(file.to_path_buf());
		}
		Ok(())
	}
}

fn is_key(path: &Path) -> bool {
	path.components().any(|part| part.as_os_str().eq_ignore_ascii_case("credentials"))
}

/// 控えや途中のファイル、実行できる物は写さない。
fn allowed(path: &Path) -> bool {
	let mut so_far = PathBuf::new();
	path != Path::new(PROFILE_MANIFEST_FILE)
		&& path.components().all(|part| {
			so_far.push(part);
			!bundle::export_ignored(&so_far)
		})
		&& bundle::validate_bundle_path(path).is_ok()
}

/// `conf.toml` ならフォルダーの名前、ほかはファイルの名前を呼び名にする。
fn label_of(path: &Path) -> String {
	let stem = path.file_stem().and_then(|name| name.to_str()).unwrap_or_default().trim_end_matches(".unvac-profile");
	let folder = || path.parent().and_then(Path::file_name).and_then(|name| name.to_str());
	let name = if stem.eq_ignore_ascii_case("conf") { folder().unwrap_or(stem) } else { stem };
	name.trim().chars().take(70).collect()
}

/// ほかと重ならない番号と呼び名。
fn new_identity(root: &Path, wanted: &str) -> Result<(String, String)> {
	let taken: BTreeMap<String, String> = super::snapshot_at(root.to_path_buf())?.profiles.into_iter().map(|p| (p.id, p.label)).collect();
	let slug: String = wanted.to_ascii_lowercase().chars().map(|c| if c.is_ascii_alphanumeric() { c } else { '-' }).take(40).collect();
	let slug = slug.split('-').filter(|part| !part.is_empty()).collect::<Vec<_>>().join("-");
	let slug = if slug.is_empty() { "imported".to_string() } else { slug };
	let wanted = if wanted.is_empty() { profile_label_from_id(&slug) } else { wanted.to_string() };
	let number = |n: usize, text: &str, gap: &str| if n == 1 { text.to_string() } else { format!("{text}{gap}{n}") };
	let free_id = |id: &String| !taken.contains_key(id) && !root.join(PROFILES_DIR).join(id).exists();
	let id = (1..).map(|n| number(n, &slug, "-")).find(free_id).expect("endless");
	let label = (1..).map(|n| number(n, &wanted, " ")).find(|label| !taken.values().any(|used| used == label)).expect("endless");
	Ok((id, validate_profile_label(&label)?.to_string()))
}

#[cfg(test)]
mod tests {
	use super::*;

	struct Place(PathBuf);
	impl Place {
		fn new(name: &str) -> Self {
			let nonce = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos();
			let root = std::env::temp_dir().join(format!("unc-local-import-{name}-{}-{nonce}", std::process::id()));
			std::fs::create_dir_all(root.join("old")).unwrap();
			Self(root)
		}
		fn put(&self, path: &str, text: &str) -> PathBuf {
			let path = self.0.join("old").join(path);
			std::fs::create_dir_all(path.parent().unwrap()).unwrap();
			std::fs::write(&path, text).unwrap();
			path
		}
		fn import(&self, path: &Path) -> Result<Imported> {
			import_at(self.0.join("store"), path)
		}
	}
	impl Drop for Place {
		fn drop(&mut self) {
			let _ = std::fs::remove_dir_all(&self.0);
		}
	}

	#[test]
	fn brings_only_what_the_settings_point_at() {
		let place = Place::new("refs");
		let conf = place.put(
			"conf.toml",
			"workers = 1\nweb_ui_address = \"127.0.0.1:57000\"\nflowgraph_dir = \"wiring\"\nstate_data_path = \"../outside.ron\"\n[ai]\n[[ai.personas]]\nid = \"a\"\napi_key_file = \"credentials/key.txt\"\nopenai_tools_json_path = \"tools.json\"\n",
		);
		place.put("wiring/main.flowgraph.toml", "[meta]\ntitle = \"dic/words.tsv\"\nnote = \"いつもの一言\"\n");
		place.put("wiring/.old.toml", "x");
		place.put("wiring/run.bat", "x");
		place.put("dic/words.tsv", "a\tb\n");
		place.put("tools.json", "[{\"file\":\"dic/more.json\"}]");
		place.put("dic/more.json", "{}");
		place.put("credentials/key.txt", "secret");
		place.put("unrelated.txt", "x");
		std::fs::write(place.0.join("outside.ron"), "x").unwrap();

		let first = place.import(&conf).unwrap();
		let dir = first.profile.conf_path.parent().unwrap();
		for path in ["wiring/main.flowgraph.toml", "dic/words.tsv", "tools.json", "dic/more.json"] {
			assert!(dir.join(path).is_file(), "{path}");
		}
		for path in ["credentials", "unrelated.txt", "wiring/.old.toml", "wiring/run.bat"] {
			assert!(!dir.join(path).exists(), "{path}");
		}
		assert_eq!((first.left_out.as_slice(), first.keys_left, first.converted.is_none()), (&["../outside.ron".to_string()][..], true, true));
		assert!(std::fs::read_to_string(&first.profile.conf_path).unwrap().contains("127.0.0.1:46000"));
		assert!(std::fs::read_to_string(&conf).unwrap().contains("127.0.0.1:57000"));

		let again = place.import(&conf).unwrap();
		assert_eq!((first.profile.id.as_str(), first.profile.label.as_str()), ("old", "old"));
		assert_eq!((again.profile.id.as_str(), again.profile.label.as_str()), ("old-2", "old 2"));
	}

	#[test]
	fn turns_the_oldest_settings_into_wiring_and_counts_what_is_left() {
		let place = Place::new("v0");
		let conf = place.put("conf.toml", "workers = 1\n[[processors]]\nfeature = \"os-tts\"\nchannel_from = \"user\"\n[[processors]]\nfeature = \"openai-chat\"\n");
		let result = place.import(&conf).unwrap();
		let converted = result.converted.unwrap();
		assert_eq!(converted.done, 1);
		assert!(converted.todo >= 1);
		let dir = result.profile.conf_path.parent().unwrap();
		assert!(dir.join("flowgraph/tts-os/main.flowgraph.toml").is_file());
		assert!(dir.join("MIGRATION-NOTES.md").is_file());
		assert!(!std::fs::read_to_string(&result.profile.conf_path).unwrap().contains("[[processors]]"));
		assert!(std::fs::read_to_string(&conf).unwrap().contains("[[processors]]"));
	}

	#[test]
	fn refuses_other_files_and_leaves_nothing_behind() {
		let place = Place::new("bad");
		for (name, text) in [("Cargo.toml", "[package]\nname = \"x\"\n"), ("conf.toml", "workers = [oops"), ("conf-type.toml", "workers = \"many\"\n"), ("memo.txt", "x"), ("broken.zip", "x")] {
			let path = place.put(name, text);
			assert!(place.import(&path).is_err(), "{name}");
		}
		assert!(place.import(Path::new("conf.toml")).is_err());
		let left = std::fs::read_dir(place.0.join("store/profiles")).map(|dir| dir.count()).unwrap_or_default();
		assert_eq!(left, 0);
	}

	#[test]
	fn a_large_folder_that_is_only_a_name_does_not_stop_the_import() {
		let place = Place::new("large");
		let conf = place.put("conf.toml", "workers = 1\nstate_data_path = \"models\"\n");
		for i in 0..=MAX_DIR_FILES {
			place.put(&format!("models/{i}.bin"), "");
		}
		let result = place.import(&conf).unwrap();
		assert_eq!(result.left_out, ["models"]);
		assert!(!result.profile.conf_path.parent().unwrap().join("models").exists());
	}
}
