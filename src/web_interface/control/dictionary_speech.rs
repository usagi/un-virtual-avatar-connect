//! 読み上げに使う辞書を、1度の操作で用意する。
//!
//! 登録(`dictionary_setup`)と接続(`dictionary_connection`)は、保存先と差分を見せて進める部品。
//! ここではそれを順に行い、読み直しまで済ませるので、起動し直さずに使い始められる。

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use actix_web::{get, http::StatusCode, post, web, HttpResponse};
use serde::{Deserialize, Serialize};

use crate::conf::{Conf, ControlTableEntry};
use crate::flowgraph::speech_route_sources::DictionaryFailurePolicy;
use crate::flowgraph::speech_routes::SpeechRoute;
use crate::profile_store::dictionary_connection;
use crate::profile_store::dictionary_setup::{self, DictionarySource, RegistrationInput};
use crate::web_interface::control::auth::ControlApiRuntime;
use crate::SharedState;

const NEW_KEY: &str = "reading";

#[derive(Serialize)]
struct Dictionary {
	key: String,
	label: String,
	editable: bool,
	/// この辞書を通ってから読み上げる先。
	destinations: Vec<String>,
}

#[derive(Serialize)]
struct View {
	dictionaries: Vec<Dictionary>,
	/// 言葉を足す時に使う辞書の key。
	chosen: Option<String>,
	/// 書き込める辞書を、どれも通らない読み上げ先。
	unconnected: Vec<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct EnsureInput {
	/// 新しく作る時の、辞書の名前。
	label: String,
}

#[derive(Serialize)]
struct Skipped {
	destination: String,
	reason: String,
}

fn same_file(a: &Path, b: &Path) -> bool {
	matches!((a.canonicalize(), b.canonicalize()), (Ok(a), Ok(b)) if a == b)
}

fn is_dictionary(table: &ControlTableEntry) -> bool {
	table.role.as_deref() == Some("glossary")
}

fn view(tables: &[ControlTableEntry], routes: &[SpeechRoute]) -> View {
	let dictionaries: Vec<Dictionary> = tables
		.iter()
		.filter(|t| is_dictionary(t))
		.map(|t| Dictionary {
			key: t.key.clone(),
			label: t.label.clone().unwrap_or_else(|| t.key.clone()),
			editable: t.editable,
			destinations: routes
				.iter()
				.filter(|r| r.dictionary_paths.iter().any(|p| same_file(Path::new(p), &t.path)))
				.map(|r| r.runtime_node.clone())
				.collect(),
		})
		.collect();
	let covered = |node: &String| dictionaries.iter().any(|d| d.editable && d.destinations.contains(node));
	let unconnected = routes.iter().map(|r| r.runtime_node.clone()).filter(|node| !covered(node)).collect();
	View { chosen: choose(&dictionaries), unconnected, dictionaries }
}

/// すでに読み上げが使っている辞書を選ぶ。無ければ、書き込める最初の辞書。
fn choose(dictionaries: &[Dictionary]) -> Option<String> {
	let editable = || dictionaries.iter().filter(|d| d.editable);
	editable().find(|d| !d.destinations.is_empty()).or_else(|| editable().next()).map(|d| d.key.clone())
}

fn register(conf_path: &Path, label: &str) -> anyhow::Result<String> {
	let original = std::fs::read_to_string(conf_path)?;
	let conf: Conf = toml::from_str(&original)?;
	let folder = conf_path.parent().unwrap_or(Path::new(".")).join("dictionaries");
	let taken = |key: &str| {
		let tables = conf.control_api.iter().flat_map(|c| &c.tables);
		tables.into_iter().any(|t| t.key.eq_ignore_ascii_case(key)) || folder.join(format!("{key}.tsv")).exists()
	};
	let key = std::iter::once(NEW_KEY.to_string())
		.chain((2..).map(|n| format!("{NEW_KEY}-{n}")))
		.find(|key| !taken(key))
		.expect("unbounded names");
	let input = RegistrationInput {
		expected_revision: blake3::hash(original.as_bytes()).to_hex().to_string(),
		key: key.clone(),
		label: label.to_string(),
		source: DictionarySource::New,
	};
	dictionary_setup::save_registration(conf_path, &input, None)?;
	Ok(key)
}

fn saved_tables(conf_path: &Path) -> anyhow::Result<Vec<ControlTableEntry>> {
	let conf: Conf = toml::from_str(&std::fs::read_to_string(conf_path)?)?;
	Ok(conf.control_api.map(|c| c.tables).unwrap_or_default())
}

/// (つないだ数, つなげなかった先)
fn connect(conf_path: &Path, key: &str, destinations: Vec<String>) -> anyhow::Result<(usize, Vec<Skipped>)> {
	let revision = blake3::hash(&std::fs::read(conf_path)?).to_hex().to_string();
	let policy = DictionaryFailurePolicy::SpeakOriginal;
	let mut done: BTreeMap<String, ()> = BTreeMap::new();
	let mut skipped = Vec::new();
	for destination in destinations {
		if done.contains_key(&destination) {
			continue;
		}
		let result = dictionary_connection::prepare(conf_path, &revision, key, &destination, policy).and_then(|plan| {
			dictionary_connection::save(conf_path, &revision, key, &destination, policy, plan.reviewed.revision(), &plan.dictionary_revision, true)
		});
		match result {
			Ok(saved) => done.extend(saved.affected_destinations.into_iter().map(|d| (d, ()))),
			Err(error) => skipped.push(Skipped { destination, reason: format!("{error:#}") }),
		}
	}
	Ok((done.len(), skipped))
}

async fn routes(state: &SharedState) -> Option<(PathBuf, Vec<SpeechRoute>)> {
	let flowgraph = state.read().await.flowgraph.clone();
	let runtime = flowgraph.read().await;
	runtime.as_ref().map(|r| (r.root_dir.clone(), r.speech_routes.clone()))
}

fn failed(status: StatusCode, reason: impl ToString) -> HttpResponse {
	HttpResponse::build(status).json(serde_json::json!({"error": "dictionary_speech_failed", "reason": reason.to_string()}))
}

#[get("/dictionary/speech")]
async fn get_speech(state: web::Data<SharedState>, runtime: web::Data<ControlApiRuntime>) -> HttpResponse {
	let routes = routes(&state).await.map(|(_, routes)| routes).unwrap_or_default();
	HttpResponse::Ok().json(view(&runtime.tables.list(), &routes))
}

#[post("/dictionary/speech")]
async fn post_speech(state: web::Data<SharedState>, runtime: web::Data<ControlApiRuntime>, body: web::Json<EnsureInput>) -> HttpResponse {
	let Some(conf_path) = state.read().await.conf_source_path.clone() else {
		return failed(StatusCode::CONFLICT, "設定の保存先を特定できません。");
	};
	let Some((root, before)) = routes(&state).await else {
		return failed(StatusCode::CONFLICT, "配線がまだ読み込まれていません。");
	};
	let now = view(&runtime.tables.list(), &before);
	let (chosen, unconnected, label) = (now.chosen, now.unconnected, body.into_inner().label);
	let work = web::block(move || -> anyhow::Result<_> {
		let key = match chosen {
			Some(key) => key,
			None => register(&conf_path, &label)?,
		};
		let tables = saved_tables(&conf_path)?;
		let (connected, skipped) = connect(&conf_path, &key, unconnected)?;
		Ok((key, tables, connected, skipped))
	});
	let (key, tables, connected, skipped) = match work.await {
		Ok(Ok(done)) => done,
		Ok(Err(error)) => return failed(StatusCode::UNPROCESSABLE_ENTITY, format!("{error:#}")),
		Err(_) => return failed(StatusCode::INTERNAL_SERVER_ERROR, "辞書の用意を終えられませんでした。"),
	};
	if let Some(entry) = tables.into_iter().find(|t| t.key == key) {
		runtime.tables.add(entry);
	}
	let mut applied = true;
	if connected > 0 {
		let _guard = match crate::flowgraph::write_lock::acquire(&root) {
			Ok(guard) => guard,
			Err(error) => return failed(StatusCode::CONFLICT, error),
		};
		applied = super::flowgraph::reload::reload_runtime_with_restart_status(&state, &root).await.0;
	}
	let routes = routes(&state).await.map(|(_, routes)| routes).unwrap_or_default();
	HttpResponse::Ok().json(serde_json::json!({
		"key": key, "connected": connected, "applied": applied, "skipped": skipped,
		"speech": view(&runtime.tables.list(), &routes),
	}))
}

/// 読み上げ先が使う辞書を、試し読みの文章にも当てる。
pub(crate) fn read_as(routes: &[SpeechRoute], node_id: &str, text: String) -> String {
	let paths = routes.iter().find(|r| r.runtime_node == node_id).map(|r| r.dictionary_paths.as_slice()).unwrap_or_default();
	paths.iter().rev().fold(text, |text, path| {
		let table = std::fs::read_to_string(path).ok().and_then(|raw| crate::flowgraph::nodes::table_ops::parse_tsv_with_mode(&raw, "auto").ok());
		table.map_or_else(|| text.clone(), |table| crate::flowgraph::nodes::dictionary::replace_text(&text, &table))
	})
}

pub fn configure(cfg: &mut web::ServiceConfig) {
	cfg.service(get_speech).service(post_speech);
}

#[cfg(test)]
mod tests {
	use super::*;

	/// 窓が足す配線のどれでも、1度で辞書を通るようになり、2度目は何も変えない。
	#[test]
	fn one_step_makes_every_bundled_speech_flow_use_a_dictionary() {
		let root = std::env::temp_dir().join(format!("vac-dictionary-speech-{}", rand::random::<u64>()));
		let graphs = root.join("graphs");
		std::fs::create_dir_all(&graphs).unwrap();
		let sources = [
			("chat", include_str!("../../../apps/un-connect/recipes/chat-speech.flowgraph.toml")),
			("assistant", include_str!("../../../profile.template/streaming-companion/assistant-output.flowgraph.toml")),
		];
		for (name, source) in sources {
			std::fs::write(graphs.join(format!("{name}.flowgraph.toml")), source).unwrap();
		}
		let conf_path = root.join("conf.toml");
		std::fs::write(&conf_path, "flowgraph_dir='graphs'\n").unwrap();
		let inspect = || crate::flowgraph::speech_routes::inspect(&crate::flowgraph::load_flowgraph_dir(&graphs).unwrap());

		let before = view(&[], &inspect());
		assert_eq!(before.unconnected.len(), 2);
		assert!(before.chosen.is_none());
		let key = register(&conf_path, "読み方").unwrap();
		assert_eq!(key, "reading");
		let (connected, skipped) = connect(&conf_path, &key, before.unconnected).unwrap();
		assert_eq!((connected, skipped.len()), (2, 0), "{:?}", skipped.first().map(|s| &s.reason));

		let tables = saved_tables(&conf_path).unwrap();
		let after = view(&tables, &inspect());
		assert!(after.unconnected.is_empty());
		assert_eq!(after.dictionaries[0].destinations.len(), 2);
		assert_eq!(after.chosen.as_deref(), Some("reading"));
		assert_eq!(connect(&conf_path, &key, after.unconnected).unwrap().0, 0);

		let node = after.dictionaries[0].destinations[0].clone();
		std::fs::write(&tables[0].path, "reading\tsurface\nゆーえぬ\tUN\n").unwrap();
		assert_eq!(read_as(&inspect(), &node, "UNです".into()), "ゆーえぬです");
		// 同じ名前のファイルや登録があれば、上書きせず別の名前にする。
		assert_eq!(register(&conf_path, "もう1つ").unwrap(), "reading-2");
		std::fs::remove_dir_all(root).unwrap();
	}
}
