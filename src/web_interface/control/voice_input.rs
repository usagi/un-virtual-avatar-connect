use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use actix_web::web::{self, Data, Json};
use actix_web::{get, http::StatusCode, put, HttpResponse, Responder};
use serde::{Deserialize, Serialize};

use crate::control_events::ControlEvent;
use crate::SharedState;

#[derive(Debug, Clone, Serialize)]
pub struct VoiceInputState {
	pub muted: bool,
	pub worker_count: usize,
	/// 止まってしまった聞き取りの数。
	pub failed_count: usize,
	#[serde(skip_serializing_if = "Option::is_none")]
	pub persistence_error: Option<String>,
}

#[derive(Debug, Deserialize)]
pub struct PutVoiceInputState {
	pub muted: bool,
}

fn failed_workers(handles: &crate::bridges::BridgeHandles) -> usize {
	handles.voice_worker_statuses().iter().filter(|status| status.active_backend == "failed").count()
}

async fn current_state(state: &SharedState) -> VoiceInputState {
	let (voice_input, bridge_handles) = {
		let state = state.read().await;
		(state.voice_input.clone(), state.bridge_handles.clone())
	};
	let (worker_count, failed_count) = {
		let handles = bridge_handles.lock().await;
		(handles.voice_worker_count(), failed_workers(&handles))
	};
	VoiceInputState {
		muted: voice_input.is_muted(),
		worker_count,
		failed_count,
		persistence_error: None,
	}
}

#[get("/voice-input")]
pub async fn get_voice_input(state: Data<SharedState>) -> impl Responder {
	HttpResponse::Ok().json(current_state(state.get_ref()).await)
}

#[put("/voice-input")]
pub async fn put_voice_input(state: Data<SharedState>, body: Json<PutVoiceInputState>) -> impl Responder {
	let (voice_input, bridge_handles, control_event_tx, conf_source_path) = {
		let state = state.read().await;
		(
			state.voice_input.clone(),
			state.bridge_handles.clone(),
			state.control_event_tx.clone(),
			state.conf_source_path.clone(),
		)
	};
	let (changed, persistence_error) = apply_voice_input_setting(&voice_input, body.muted, |muted| {
		crate::profile_store::set_voice_input_muted_for_conf(conf_source_path.as_deref(), muted)
	});
	let handles = bridge_handles.lock().await;
	if body.muted {
		handles.release_voice_speech_floors();
	}
	let response = VoiceInputState {
		muted: voice_input.is_muted(),
		worker_count: handles.voice_worker_count(),
		failed_count: failed_workers(&handles),
		persistence_error,
	};
	drop(handles);

	if changed {
		let _ = control_event_tx.send(ControlEvent::VoiceInputState {
			muted: response.muted,
			worker_count: response.worker_count,
		});
	}
	HttpResponse::Ok().json(response)
}

/// 声を受ける入口1つの、いまの様子。
#[derive(Serialize)]
struct VoiceSource {
	node_id: String,
	/// 選んでいる入力の名前。空なら既定の入力。
	source: String,
	engine: String,
	/// starting / downloading / loading / vosk などの実行先 / failed / stopped。動いていなければ `None`。
	state: Option<String>,
	received_bytes: Option<u64>,
	total_bytes: Option<u64>,
	error: Option<String>,
}

#[derive(Serialize)]
struct VoiceSetup {
	devices: Vec<String>,
	#[serde(skip_serializing_if = "Option::is_none")]
	devices_error: Option<String>,
	inputs: Vec<VoiceSource>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct PutVoiceSource {
	source: String,
}

fn failed(status: StatusCode, reason: impl ToString) -> HttpResponse {
	HttpResponse::build(status).json(serde_json::json!({"error": "voice_source_failed", "reason": reason.to_string()}))
}

async fn voice_entries(state: &SharedState) -> Option<(PathBuf, Vec<(crate::bridges::voice::FlowgraphVoiceIngress, PathBuf)>)> {
	let flowgraph = state.read().await.flowgraph.clone();
	let runtime = flowgraph.read().await;
	let runtime = runtime.as_ref()?;
	let entries = crate::bridges::collect_all(&runtime.node_meta).voice;
	let entries = entries.into_iter().filter_map(|entry| Some((runtime.node_meta.get(&entry.node_id)?.file.clone(), entry)));
	Some((runtime.root_dir.clone(), entries.map(|(file, entry)| (entry, file)).collect()))
}

#[get("/voice-input/setup")]
async fn get_voice_setup(state: Data<SharedState>) -> impl Responder {
	let entries = voice_entries(&state).await.map(|(_, entries)| entries).unwrap_or_default();
	let handles = state.read().await.bridge_handles.clone();
	let statuses = handles.lock().await.voice_worker_statuses();
	let inputs = entries.into_iter().map(|(entry, _)| {
		let status = statuses.iter().find(|status| status.node_id == entry.node_id);
		VoiceSource {
			source: entry.source,
			engine: entry.engine,
			state: status.map(|s| s.active_backend.clone()),
			received_bytes: status.and_then(|s| s.download).map(|(received, _)| received),
			total_bytes: status.and_then(|s| s.download).and_then(|(_, total)| total),
			error: status.and_then(|s| s.last_error.clone()),
			node_id: entry.node_id,
		}
	});
	let inputs = inputs.collect();
	let (devices, devices_error) = match web::block(crate::processor::voice::input_device_names).await {
		Ok(Ok(names)) => (names, None),
		Ok(Err(error)) => (Vec::new(), Some(error)),
		Err(error) => (Vec::new(), Some(error.to_string())),
	};
	HttpResponse::Ok().json(VoiceSetup { devices, devices_error, inputs })
}

/// 声の入口が使うマイクを、配線のファイルに書く。ほかの行と注釈は変えない。
fn with_source(text: &str, local_ids: &[&str], source: &str) -> Result<String, String> {
	let mut doc: toml_edit::DocumentMut = text.parse().map_err(|error: toml_edit::TomlError| error.to_string())?;
	let nodes = doc.get_mut("nodes").and_then(|nodes| nodes.as_array_of_tables_mut()).ok_or("配線にノードがありません。")?;
	for node in nodes.iter_mut().filter(|node| node.get("id").and_then(|id| id.as_str()).is_some_and(|id| local_ids.contains(&id))) {
		if !node.contains_key("properties") {
			let mut table = toml_edit::Table::new();
			table.set_dotted(true);
			node["properties"] = toml_edit::Item::Table(table);
		}
		node["properties"]["source"] = toml_edit::value(source);
	}
	Ok(doc.to_string())
}

fn save_source(root: &Path, entries: &[(crate::bridges::voice::FlowgraphVoiceIngress, PathBuf)], source: &str) -> Result<(), String> {
	let mut files: BTreeMap<PathBuf, Vec<&str>> = BTreeMap::new();
	for (entry, file) in entries {
		let local = entry.node_id.split_once("::").map_or(entry.node_id.as_str(), |(_, id)| id);
		files.entry(root.join(file)).or_default().push(local);
	}
	let _guard = crate::flowgraph::write_lock::acquire(root).map_err(|error| error.to_string())?;
	let mut writes = Vec::new();
	for (path, ids) in &files {
		let text = std::fs::read_to_string(path).map_err(|error| error.to_string())?;
		writes.push((path, with_source(&text, ids, source)?));
	}
	writes.into_iter().try_for_each(|(path, text)| crate::file_publish::replace(path, text.as_bytes())).map_err(|error| error.to_string())
}

#[put("/voice-input/source")]
async fn put_voice_source(state: Data<SharedState>, body: Json<PutVoiceSource>) -> HttpResponse {
	let source = body.into_inner().source.trim().to_string();
	if source.chars().any(char::is_control) || source.len() > 512 {
		return failed(StatusCode::BAD_REQUEST, "マイクの名前を確かめてください。");
	}
	let Some((root, entries)) = voice_entries(&state).await.filter(|(_, entries)| !entries.is_empty()) else {
		return failed(StatusCode::CONFLICT, "声を受ける配線がありません。");
	};
	let saved = {
		let root = root.clone();
		web::block(move || save_source(&root, &entries, &source)).await
	};
	match saved {
		Ok(Ok(())) => {}
		Ok(Err(error)) => return failed(StatusCode::UNPROCESSABLE_ENTITY, error),
		Err(error) => return failed(StatusCode::INTERNAL_SERVER_ERROR, error),
	}
	let _guard = match crate::flowgraph::write_lock::acquire(&root) {
		Ok(guard) => guard,
		Err(error) => return failed(StatusCode::CONFLICT, error),
	};
	let applied = super::flowgraph::reload::reload_runtime_with_restart_status(&state, &root).await.0;
	HttpResponse::Ok().json(serde_json::json!({"applied": applied}))
}

pub fn configure(cfg: &mut web::ServiceConfig) {
	cfg.service(get_voice_input).service(put_voice_input).service(get_voice_setup).service(put_voice_source);
}

// Apply the live gate immediately, but report persistence separately. Retrying
// the same value must retry the write even when the live gate already matches.
fn apply_voice_input_setting(
    control: &crate::state::VoiceInputControl,
    muted: bool,
    persist: impl FnOnce(bool) -> anyhow::Result<bool>,
) -> (bool, Option<String>) {
    let changed = control.set_muted(muted);
    let error = persist(muted).err().map(|error| format!("{error:#}"));
    (changed, error)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn choosing_a_microphone_changes_only_that_line() {
        let text = include_str!("../../../apps/un-connect/recipes/ai-hears-voice.flowgraph.toml").replace("\r\n", "\n");
        let changed = with_source(&text, &["mic"], "マイク \"USB\"").unwrap();
        let differs: Vec<_> = text.lines().zip(changed.lines()).filter(|(a, b)| a != b).collect();
        assert_eq!((differs.len(), differs[0].0), (1, "properties.source = \"\""));
        assert_eq!(with_source(&changed, &["mic"], "").unwrap(), text);
        // 書いていない配線にも足せる。
        let bare = "[[nodes]]\nid = \"in\"\nfeature = \"flowgraph.ingress.voice\"\n";
        assert!(with_source(bare, &["in"], "A").unwrap().contains("properties.source = \"A\""));
    }
    #[test]
    fn failed_mute_persistence_keeps_live_gate_and_same_value_retry_recovers() {
        let control = crate::state::VoiceInputControl::new(false);
        let (changed, error) = apply_voice_input_setting(&control, true, |_| anyhow::bail!("disk unavailable"));
        assert!(changed && control.is_muted());
        assert_eq!(error.as_deref(), Some("disk unavailable"));
        let mut stored = false;
        let (changed, error) = apply_voice_input_setting(&control, true, |value| { stored = value; Ok(true) });
        assert!(!changed && control.is_muted() && stored);
        assert!(error.is_none());
    }
}
