//! 前の内容へ戻す。保存のたびに残る控えを、配線と設定をまとめて新しい順に見せる。
//!
//! 戻す前の内容も控えに残すので、戻した事自体もやり直せる。中身(鍵を含み得る)は返さない。

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

use actix_web::{get, http::StatusCode, post, web, HttpResponse};
use serde::{Deserialize, Serialize};

use super::flowgraph::file_recovery;
use crate::SharedState;

/// 一覧に出す数。これより古い控えは、フォルダーには残る。
const LIMIT: usize = 100;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
enum Kind {
	Flow,
	Settings,
}

#[derive(Debug, Serialize)]
struct Past {
	kind: Kind,
	/// 配線の名前。設定では空。
	name: String,
	backup: String,
	saved_at_ms: i64,
	/// (いまのノードの数, 控えのノードの数)。消えた配線は、いまの数がない。
	nodes_now: Option<usize>,
	nodes_then: Option<usize>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Restore {
	kind: Kind,
	#[serde(default)]
	name: String,
	backup: String,
}

fn failed(status: StatusCode, reason: impl ToString) -> HttpResponse {
	HttpResponse::build(status).json(serde_json::json!({"error": "recovery_failed", "reason": reason.to_string()}))
}

/// 控えの名前に入っている時刻。書き手ごとに形が違う。
fn stamp_ms(backup: &str) -> Option<i64> {
	let stamp = backup.rsplit_once(".bak-")?.1;
	let digits: Vec<&str> = stamp.split('-').collect();
	let long = digits[0].len();
	match digits.as_slice() {
		// 配線: この PC の時刻。
		[day, time, ..] if long == 8 && time.len() == 6 => {
			let at = jiff::civil::DateTime::strptime("%Y%m%d%H%M%S", format!("{day}{time}")).ok()?;
			Some(at.to_zoned(jiff::tz::TimeZone::system()).ok()?.timestamp().as_millisecond())
		}
		[at, ..] if long == 14 => {
			let at = jiff::civil::DateTime::strptime("%Y%m%d%H%M%S", at).ok()?;
			Some(at.to_zoned(jiff::tz::TimeZone::UTC).ok()?.timestamp().as_millisecond())
		}
		[nanos, ..] if long == 19 => nanos.parse::<i64>().ok().map(|n| n / 1_000_000),
		_ => None,
	}
}

fn saved_at(path: &Path, backup: &str) -> i64 {
	let modified = || jiff::Timestamp::try_from(path.metadata().ok()?.modified().ok()?).ok().map(|t| t.as_millisecond());
	stamp_ms(backup).or_else(modified).unwrap_or(0)
}

fn node_count(text: &str) -> Option<usize> {
	let table: toml::Table = text.parse().ok()?;
	Some(table.get("nodes").and_then(|n| n.as_array()).map_or(0, Vec::len))
}

/// 同じ内容へ「戻す」行を出さないよう、いまと同じ物と、続けて同じ物を除く。
fn distinct(mut found: Vec<(Past, String)>, current: &HashMap<(Kind, String), String>) -> Vec<Past> {
	found.sort_by(|(a, _), (b, _)| (b.saved_at_ms, &b.backup).cmp(&(a.saved_at_ms, &a.backup)));
	let mut seen = HashSet::new();
	let keep = found.into_iter().filter(|(past, text)| {
		let of = (past.kind, past.name.clone());
		current.get(&of) != Some(text) && seen.insert((of, blake3::hash(text.as_bytes())))
	});
	keep.map(|(past, _)| past).take(LIMIT).collect()
}

fn list(root: Option<&Path>, conf: Option<&Path>) -> Result<Vec<Past>, HttpResponse> {
	let mut found = Vec::new();
	let mut current = HashMap::new();
	if let Some(root) = root {
		for entry in file_recovery::history(root)? {
			let file = root.join(format!("{}.flowgraph.toml", entry.fq));
			let now = std::fs::read_to_string(&file).ok();
			let nodes_now = now.as_deref().and_then(node_count);
			for backup in entry.backups {
				let path = file.with_file_name(&backup);
				let Ok(text) = std::fs::read_to_string(&path) else { continue };
				let past = Past { kind: Kind::Flow, name: entry.fq.clone(), saved_at_ms: saved_at(&path, &backup), nodes_now, nodes_then: node_count(&text), backup };
				// 読めない控えへは戻せない。
				if past.nodes_then.is_some() {
					found.push((past, text));
				}
			}
			if let Some(now) = now {
				current.insert((Kind::Flow, entry.fq), now);
			}
		}
	}
	if let Some(conf) = conf {
		for backup in conf_backups(conf) {
			let path = conf.with_file_name(&backup);
			let Ok(text) = std::fs::read_to_string(&path) else { continue };
			if toml::from_str::<crate::conf::Conf>(&text).is_ok() {
				let past = Past { kind: Kind::Settings, name: String::new(), saved_at_ms: saved_at(&path, &backup), nodes_now: None, nodes_then: None, backup };
				found.push((past, text));
			}
		}
		if let Ok(now) = std::fs::read_to_string(conf) {
			current.insert((Kind::Settings, String::new()), now);
		}
	}
	Ok(distinct(found, &current))
}

/// いま使っている設定ファイルの控えだけ。
fn conf_backups(conf: &Path) -> Vec<String> {
	let Some((dir, file)) = conf.parent().zip(conf.file_name().and_then(|n| n.to_str())) else { return Vec::new() };
	let head = format!("{file}.bak-");
	let entries = std::fs::read_dir(dir).into_iter().flatten().flatten();
	let plain = entries.filter(|e| e.file_type().is_ok_and(|t| t.is_file()));
	let names = plain.map(|e| e.file_name().to_string_lossy().into_owned());
	names.filter(|n| n.strip_prefix(&head).is_some_and(|s| !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit() || b == b'-'))).collect()
}

fn restore_settings(conf: &Path, backup: &str) -> anyhow::Result<()> {
	anyhow::ensure!(conf_backups(conf).iter().any(|name| name == backup), "控えが見つかりません。");
	let _operation = crate::profile_store::lifecycle::lock_config_write(conf)?;
	let text = std::fs::read_to_string(conf.with_file_name(backup))?;
	let past: crate::conf::Conf = toml::from_str(&text)?;
	crate::conf::runtime_mode::validate_runtime_modes(&past)?;
	super::node_config::make_backup(conf)?;
	crate::profile_store::write_config_transaction(conf, text.as_bytes())
}

async fn places(state: &SharedState) -> (Option<PathBuf>, Option<PathBuf>) {
	let (flowgraph, conf) = {
		let state = state.read().await;
		(state.flowgraph.clone(), state.conf_source_path.clone())
	};
	let root = flowgraph.read().await.as_ref().map(|runtime| runtime.root_dir.clone());
	(root, conf)
}

#[get("/recovery")]
async fn get_recovery(state: web::Data<SharedState>) -> HttpResponse {
	let (root, conf) = places(&state).await;
	match web::block(move || list(root.as_deref(), conf.as_deref()).map_err(|_| ())).await {
		Ok(Ok(entries)) => HttpResponse::Ok().json(serde_json::json!({"entries": entries})),
		_ => failed(StatusCode::INTERNAL_SERVER_ERROR, "控えを読めませんでした。"),
	}
}

#[post("/recovery")]
async fn post_recovery(state: web::Data<SharedState>, body: web::Json<Restore>) -> HttpResponse {
	let Restore { kind, name, backup } = body.into_inner();
	let (root, conf) = places(&state).await;
	match kind {
		Kind::Flow => {
			let Some(root) = root else { return failed(StatusCode::CONFLICT, "配線がまだ読み込まれていません。") };
			let _guard = match crate::flowgraph::write_lock::acquire(&root) {
				Ok(guard) => guard,
				Err(error) => return failed(StatusCode::CONFLICT, error),
			};
			if let Err(refused) = file_recovery::plan(&root, &name, &backup).and_then(|plan| file_recovery::restore(&root, &name, &plan)) {
				return refused;
			}
			let (applied, _, restart) = super::flowgraph::reload::reload_runtime_with_restart_status(&state, &root).await;
			HttpResponse::Ok().json(serde_json::json!({"applied": applied, "restart_required": restart}))
		}
		Kind::Settings => {
			let Some(conf) = conf else { return failed(StatusCode::CONFLICT, "設定の保存先を特定できません。") };
			match web::block(move || restore_settings(&conf, &backup)).await {
				Ok(Ok(())) => HttpResponse::Ok().json(serde_json::json!({"applied": true, "restart_required": true})),
				Ok(Err(error)) => failed(StatusCode::UNPROCESSABLE_ENTITY, format!("{error:#}")),
				Err(error) => failed(StatusCode::INTERNAL_SERVER_ERROR, error),
			}
		}
	}
}

pub fn configure(cfg: &mut web::ServiceConfig) {
	cfg.service(get_recovery).service(post_recovery);
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn every_writer_s_time_is_read() {
		let utc = 1_798_290_000_000; // 2026-12-26 13:00:00 UTC
		assert_eq!(stamp_ms("conf.toml.bak-20261226130000"), Some(utc));
		assert_eq!(stamp_ms("conf.toml.bak-20261226130000-0002"), Some(utc));
		assert_eq!(stamp_ms("conf.toml.bak-1798290000000000000"), Some(utc));
		let local = jiff::Timestamp::from_millisecond(utc).unwrap().to_zoned(jiff::tz::TimeZone::system());
		assert_eq!(stamp_ms(&format!("main.flowgraph.toml.bak-{}-1", local.strftime("%Y%m%d-%H%M%S"))), Some(utc));
		assert_eq!(stamp_ms("main.flowgraph.toml.bak"), None);
	}

	#[test]
	fn the_list_shows_only_what_would_change_and_a_restore_can_be_undone() {
		let root = std::env::temp_dir().join(format!("vac-recovery-{}", rand::random::<u64>()));
		let flows = root.join("graphs");
		std::fs::create_dir_all(&flows).unwrap();
		let node = |id: &str| format!("[[nodes]]\nid = \"{id}\"\nfeature = \"flowgraph.debug.log\"\n");
		let write = |path: PathBuf, text: &str| std::fs::write(path, text).unwrap();
		write(flows.join("main.flowgraph.toml"), &(node("a") + &node("b")));
		write(flows.join("main.flowgraph.toml.bak-20261226-120000"), &node("a"));
		write(flows.join("main.flowgraph.toml.bak-20261226-120100"), &node("a"));
		write(flows.join("main.flowgraph.toml.bak-20261226-120200"), &(node("a") + &node("b")));
		write(flows.join("main.flowgraph.toml.bak-20261226-120300"), "[broken");
		write(flows.join("gone.flowgraph.toml.bak-20261225-120000"), &node("c"));
		let conf = root.join("conf.toml");
		write(conf.clone(), "workers = 2\n");
		write(root.join("conf.toml.bak-20261224120000"), "workers = 1\n");
		write(root.join("other.toml.bak-20261224120000"), "workers = 9\n");

		let seen = list(Some(&flows), Some(&conf)).unwrap();
		let brief: Vec<_> = seen.iter().map(|p| (p.kind, p.name.as_str(), p.nodes_now, p.nodes_then)).collect();
		assert_eq!(brief, [
			(Kind::Flow, "main", Some(2), Some(1)),
			(Kind::Flow, "gone", None, Some(1)),
			(Kind::Settings, "", None, None),
		]);
		assert!(seen[0].backup.ends_with("120100"));

		assert!(restore_settings(&conf, "other.toml.bak-20261224120000").is_err());
		assert!(restore_settings(&conf, "../conf.toml.bak-20261224120000").is_err());
		restore_settings(&conf, &seen[2].backup).unwrap();
		assert_eq!(std::fs::read_to_string(&conf).unwrap(), "workers = 1\n");
		// 戻す前の内容が、いちばん新しい控えになる。
		let back = list(None, Some(&conf)).unwrap();
		restore_settings(&conf, &back[0].backup).unwrap();
		assert_eq!(std::fs::read_to_string(&conf).unwrap(), "workers = 2\n");
		std::fs::remove_dir_all(root).unwrap();
	}
}
