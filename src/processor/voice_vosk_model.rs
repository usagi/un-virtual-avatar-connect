//! Vosk モデルディレクトリの解決（ローカルパスまたは alphacephei.com からの初回取得）。

use std::fs::File;
use std::io::{BufReader, Read, Write};
use std::path::{Path, PathBuf};

/// 公式モデル一覧: https://alphacephei.com/vosk/models
const ALPHACEPHEI_MODEL_ZIP_BASE: &str = "https://alphacephei.com/vosk/models";

fn vosk_models_cache_root() -> PathBuf {
	dirs::cache_dir()
		.unwrap_or_else(std::env::temp_dir)
		.join("virtual-avatar-connect")
		.join("vosk-models")
}

/// 展開済み Vosk モデルか（`am` などが想定どおりあるか簡易判定）。
fn looks_like_vosk_model_dir(p: &Path) -> bool {
	p.join("am").is_dir()
}

/// `voice_vosk_model_path` の文字列を解決する。
///
/// - 既存ディレクトリならそのまま。
/// - それ以外は **モデル ID**（例: `vosk-model-small-ja-0.22`）として
///   `https://alphacephei.com/vosk/models/{id}.zip` をキャッシュへ取得・展開する。
///
/// 取得の進みを (受け取った量, 全体の量) で知らせる。`false` が返れば、取得をやめる。
pub(crate) fn resolve_vosk_model_dir(spec: &str, on_progress: impl FnMut(u64, Option<u64>) -> bool) -> Result<PathBuf, String> {
	let s = spec.trim();
	if s.is_empty() {
		return Err("voice_vosk_model_path が空です".into());
	}

	let path = Path::new(s);
	if path.is_dir() {
		return path.canonicalize().map_err(|e| format!("モデルパスの canonicalize: {e}"));
	}

	let looks_like_path = s.contains('/') || s.contains('\\') || is_windows_drive_path(s);
	if looks_like_path {
		return Err(format!("Vosk モデルディレクトリが見つかりません: {}", s));
	}

	let base = s.trim_end_matches(".zip").trim();
	if base.is_empty() {
		return Err("モデル ID が空です".into());
	}

	fetch_model(ALPHACEPHEI_MODEL_ZIP_BASE, &vosk_models_cache_root(), base, on_progress)
}

/// `base` のモデルを `cache_root` へそろえる。すでにあれば、それを使う。
fn fetch_model(zip_base: &str, cache_root: &Path, base: &str, on_progress: impl FnMut(u64, Option<u64>) -> bool) -> Result<PathBuf, String> {
	// 読み直しの直後は、前の聞き取りがまだ取得を終えていない事がある。同じファイルへ同時に書かない。
	static FETCH: std::sync::Mutex<()> = std::sync::Mutex::new(());
	let _one_at_a_time = FETCH.lock().unwrap_or_else(|poisoned| poisoned.into_inner());

	let dest = cache_root.join(base);

	if looks_like_vosk_model_dir(&dest) {
		log::info!("《Voice》: Vosk モデルキャッシュを使用します {:?}", dest);
		return Ok(dest);
	}

	std::fs::create_dir_all(cache_root).map_err(|e| format!("キャッシュ作成: {e}"))?;

	let url = format!("{}/{}.zip", zip_base, base);
	log::info!(
		"《Voice》: Vosk モデルを初回ダウンロードします（数分かかることがあります）\n  {}",
		url
	);

	let zip_path = cache_root.join(format!("{}.zip.part", base));
	if zip_path.exists() {
		let _ = std::fs::remove_file(&zip_path);
	}

	{
		// 既定の30秒の期限は受信1回ごとに働く。遅いだけなら続き、止まれば切れる。
		let mut resp = reqwest::blocking::get(&url).map_err(|e| format!("HTTP GET: {e}"))?;
		if !resp.status().is_success() {
			return Err(format!(
				"モデルのダウンロードに失敗: HTTP {} ({})（モデル名を https://alphacephei.com/vosk/models と照合してください）",
				resp.status(),
				url
			));
		}
		let mut file = File::create(&zip_path).map_err(|e| format!("一時 zip: {e}"))?;
		let total = resp.content_length();
		copy_with_progress(&mut resp, &mut file, total, on_progress)?;
		file.flush().ok();
	}

	// 展開の途中で止まっても、欠けたモデルを使わないよう、そろってから置く。
	let staging = cache_root.join(format!("{}.unpacking", base));
	remove_dir_if_any(&staging)?;
	let unpacked = File::open(&zip_path)
		.map_err(|e| format!("zip オープン: {e}"))
		.and_then(|file| zip::ZipArchive::new(BufReader::new(file)).map_err(|e| format!("zip 読み取り: {e}")))
		.and_then(|mut archive| archive.extract(&staging).map_err(|e| format!("zip 展開: {e}")));
	let _ = std::fs::remove_file(&zip_path);
	unpacked?;

	let model = std::iter::once(staging.clone())
		.chain(std::fs::read_dir(&staging).map_err(|e| format!("展開先: {e}"))?.flatten().map(|e| e.path()))
		.find(|p| looks_like_vosk_model_dir(p))
		.ok_or_else(|| format!("取得した zip に Vosk モデルがありません: {url}"))?;
	remove_dir_if_any(&dest)?;
	std::fs::rename(&model, &dest).map_err(|e| format!("モデルの配置: {e}"))?;
	remove_dir_if_any(&staging)?;

	log::info!("《Voice》: Vosk モデルのダウンロード・展開が完了しました {:?}", dest);
	Ok(dest)
}

fn remove_dir_if_any(path: &Path) -> Result<(), String> {
	match std::fs::remove_dir_all(path) {
		Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(format!("古い展開先の片付け {}: {e}", path.display())),
		_ => Ok(()),
	}
}

fn copy_with_progress(
	from: &mut impl Read,
	to: &mut impl Write,
	total: Option<u64>,
	mut on_progress: impl FnMut(u64, Option<u64>) -> bool,
) -> Result<(), String> {
	let mut buffer = vec![0u8; 128 * 1024];
	let mut received = 0u64;
	loop {
		if !on_progress(received, total) {
			return Err("モデルの取得をやめました".into());
		}
		match from.read(&mut buffer).map_err(|e| format!("ダウンロード: {e}"))? {
			0 => break,
			n => {
				to.write_all(&buffer[..n]).map_err(|e| format!("ダウンロード書き込み: {e}"))?;
				received += n as u64;
			}
		}
	}
	match total {
		Some(total) if total != received => Err(format!("モデルの取得が途中で切れました（{received} / {total} バイト）")),
		_ => Ok(()),
	}
}

fn is_windows_drive_path(s: &str) -> bool {
	let b = s.as_bytes();
	b.len() >= 2 && b[1] == b':' && b[0].is_ascii_alphabetic()
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn a_download_reports_progress_and_never_accepts_a_short_or_cancelled_file() {
		let bytes = vec![7u8; 300_000];
		let (mut out, mut seen) = (Vec::new(), Vec::new());
		copy_with_progress(&mut bytes.as_slice(), &mut out, Some(300_000), |r, _| { seen.push(r); true }).unwrap();
		assert_eq!((out.len(), seen.first(), seen.last()), (300_000, Some(&0), Some(&300_000)));
		assert!(copy_with_progress(&mut bytes.as_slice(), &mut Vec::new(), Some(300_001), |_, _| true).is_err());
		assert!(copy_with_progress(&mut bytes.as_slice(), &mut Vec::new(), None, |r, _| r == 0).is_err());
	}

	/// 本物の取得と同じ道を、この PC の中だけで通す。
	#[test]
	fn a_model_is_fetched_once_and_then_used_from_the_cache() {
		use std::io::Cursor;
		let mut zip = zip::ZipWriter::new(Cursor::new(Vec::new()));
		zip.start_file("small/am/final.mdl", zip::write::SimpleFileOptions::default()).unwrap();
		zip.write_all(b"model").unwrap();
		let body = zip.finish().unwrap().into_inner();
		let server = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
		let base = format!("http://{}", server.local_addr().unwrap());
		let size = body.len() as u64;
		let serve = std::thread::spawn(move || {
			let (mut stream, _) = server.accept().unwrap();
			let _ = stream.read(&mut [0u8; 2048]).unwrap();
			write!(stream, "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n", body.len()).unwrap();
			stream.write_all(&body).unwrap();
		});
		let root = std::env::temp_dir().join(format!("vac-vosk-fetch-{}", rand::random::<u64>()));
		// 前に展開が途中で止まった跡。
		std::fs::create_dir_all(root.join("small.unpacking/small/am")).unwrap();
		std::fs::create_dir_all(root.join("small/conf")).unwrap();
		let mut last = (0, None);
		let first = fetch_model(&base, &root, "small", |received, total| { last = (received, total); true }).unwrap();
		serve.join().unwrap();
		assert_eq!((last, first.join("am/final.mdl").is_file()), ((size, Some(size)), true));
		// 2度目は、もう居ない相手へ取りに行かない。
		assert_eq!(fetch_model(&base, &root, "small", |_, _| false).unwrap(), first);
		assert_eq!(std::fs::read_dir(&root).unwrap().count(), 1);
		std::fs::remove_dir_all(root).unwrap();
	}

	#[test]
	fn cache_root_join() {
		let p = vosk_models_cache_root();
		assert!(p.to_string_lossy().contains("vosk-models"));
	}
}
