//! Background engine supervisor (`un-connect-cli.exe`), Control API polling, and UNPM check.

use crate::flowgraph::{Catalog, FlowProblem, parse_catalog, parse_problems};
use crate::recipes::{TrialMode, TrialOutcome};
use std::collections::HashSet;
use std::io::{BufRead, BufReader};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::Arc;
use std::sync::atomic::{AtomicU16, Ordering};
use std::sync::mpsc::{self, Receiver, Sender};
use std::thread;
use std::time::{Duration, Instant};
use winit::event_loop::EventLoopProxy;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LogLevel {
	Info,
	Warn,
	Error,
}

#[derive(Clone, Debug)]
pub struct LogLine {
	pub level: LogLevel,
	pub text: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ModeItem {
	pub id: String,
	pub label: String,
}

/// 本体が把握している、いま続いている問題。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct EngineIssue {
	pub component: String,
	/// 訳の名前。
	pub code: String,
	pub impact: String,
}

/// 本体の設定に登録された、起動を任せられるアプリ。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ManagedApp {
	pub id: String,
	pub label: String,
	pub running: bool,
}

#[derive(Clone, Debug, Default)]
pub struct ApiSnapshot {
	pub online: bool,
	/// AI の返事を止めている。AI がいなければ `false`。
	pub paused: bool,
	pub has_ai: bool,
	pub active_mode: String,
	pub modes: Vec<ModeItem>,
	pub managed_apps: Vec<ManagedApp>,
	pub issues: Vec<EngineIssue>,
	pub diagnostics_count: usize,
	pub local_motion: Option<bool>,
	pub instance_id: String,
	pub runtime_trace_nodes: Vec<String>,
	pub inactive_exec_nodes: HashSet<String>,
	/// 配線を読み込めない理由。空なら読み込めている。
	pub problems: Vec<FlowProblem>,
	pub voice_muted: bool,
	pub voice_worker_count: usize,
	/// 聞き取りが止まっている。
	pub voice_failed: bool,
	pub bos_count: usize,
	pub vmc_routes: usize,
	/// 振り返りのために、いまの配信を残している。
	pub recording: bool,
	/// 配信か録画の途中。
	pub live: bool,
	/// 始まりと終わりを、OBS か Twitch から知れる。
	pub known: bool,
}

#[allow(dead_code)]
#[derive(Clone, Debug)]
pub struct SuiteAppStatus {
	pub id: &'static str,
	pub name: &'static str,
	pub exe_path: Option<PathBuf>,
	pub running: bool,
	pub detail: String,
}

#[derive(Clone, Debug)]
pub struct SuiteSnapshot {
	pub motion: SuiteAppStatus,
	pub avatar: SuiteAppStatus,
	pub connect: SuiteAppStatus,
	pub vet: SuiteAppStatus,
	pub obs: SuiteAppStatus,
}

impl Default for SuiteSnapshot {
	fn default() -> Self {
		Self {
			motion: SuiteAppStatus { id: "un-motion", name: "U.N. Motion", exe_path: None, running: false, detail: "UNLink".into() },
			avatar: SuiteAppStatus { id: "un-avatar", name: "U.N. Avatar", exe_path: None, running: false, detail: "wgpu + Spout2".into() },
			connect: SuiteAppStatus { id: "un-connect", name: "U.N. Connect", exe_path: None, running: false, detail: "Flowgraph Engine".into() },
			vet: SuiteAppStatus { id: "unvet", name: "U.N. VET", exe_path: None, running: false, detail: "Head & Eye Cockpit".into() },
			obs: SuiteAppStatus { id: "obs", name: "OBS Output", exe_path: None, running: false, detail: "Browser Source".into() },
		}
	}
}

#[derive(Debug)]
pub enum AppEvent {
	Cast(Vec<crate::portraits::Actor>),
	EngineState { running: bool, pid: Option<u32> },
	ApiUpdate(ApiSnapshot),
	/// 本体の出来事。`true` は履歴を最初から取り直したことを示す。
	Events(Vec<serde_json::Value>, bool),
	Setup(crate::setup::SetupEvent),
	SuiteUpdate(SuiteSnapshot),
	CatalogUpdate(Catalog),
	NodeTriggered(String),
	FlowSaved { fq: String, content: String, result: Result<FlowReport, SaveError> },
	FlowRemoved { fq: String, result: Result<FlowReport, SaveError> },
	FlowReloaded(Result<FlowReport, String>),
	TrialResult(TrialOutcome),
	ProfileCreated { label: String, ok: bool, detail: String },
	Log(LogLine),
	UnpmStatus { text: String, is_error: bool },
	TrayShow,
	TrayTogglePause,
	TrayStopEngine,
	TrayQuit,
	/// UNPM が、更新のために終わるよう頼んだ。
	CloseToUpdate,
}

/// 本体が配線を読み直した結果。
#[derive(Clone, Debug, Default)]
pub struct FlowReport {
	pub ok: bool,
	pub problems: Vec<FlowProblem>,
	pub restart_required: bool,
}

impl FlowReport {
	fn read(json: &serde_json::Value) -> Self {
		let flag = |key: &str| json.get(key).and_then(serde_json::Value::as_bool).unwrap_or(false);
		Self { ok: flag("ok"), problems: parse_problems(json), restart_required: flag("restart_required") }
	}
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SaveError {
	/// 開いた後に、ほかで変えられていた。
	Changed,
	Other(String),
}

/// 配線を保存する。`content` が無ければ消す。どちらも、直前の中身の控えを本体が残す。
fn save_flow(client: &reqwest::blocking::Client, port: u16, fq: &str, root: Option<&str>, content: Option<&str>, expected: Option<&str>) -> Result<FlowReport, SaveError> {
	let path: Vec<String> = fq.split('/').map(path_segment).collect();
	let url = format!("http://127.0.0.1:{port}/api/v1/control/flowgraph/file/{}", path.join("/"));
	let mut body = serde_json::json!({ "expected_root": root, "expected_content": expected });
	let request = match content {
		Some(content) => {
			body["content"] = content.into();
			client.put(url)
		}
		None => client.delete(url),
	};
	let resp = request.timeout(Duration::from_secs(30)).json(&body).send().map_err(|e| SaveError::Other(e.to_string()))?;
	let good = resp.status().is_success();
	let status = resp.status();
	let json = resp.json::<serde_json::Value>().unwrap_or_default();
	if good {
		return Ok(FlowReport::read(&json));
	}
	let text = |paths: [&str; 3]| paths.iter().find_map(|p| json.pointer(p).and_then(serde_json::Value::as_str)).unwrap_or_default().to_string();
	if text(["/error/code", "/code", "/error"]) == "stale_content" {
		return Err(SaveError::Changed);
	}
	let reason = text(["/error/message", "/message", "/detail"]);
	Err(SaveError::Other(if reason.is_empty() { status.to_string() } else { reason }))
}

#[derive(Debug)]
pub enum BackendCmd {
	StartEngine { api_port: u16 },
	StopEngine,
	/// 設定を読み直すために、止めてから開始する。
	RestartEngine,
	TogglePause { api_port: u16, currently_paused: bool },
	SetVoiceMuted { api_port: u16, muted: bool },
	Reload { api_port: u16 },
	/// 本体に配線を保存してもらう。検査と控えの作成、読み直しまで本体が行う。
	SaveFlow { api_port: u16, fq: String, root: Option<String>, content: String, expected: Option<String> },
	RemoveFlow { api_port: u16, fq: String, root: Option<String>, expected: String },
	TriggerNode { api_port: u16, instance_id: String, graph_fq: String, node_id: String },
	RunTwitchTrial {
		api_port: u16,
		instance_id: String,
		graph_fq: String,
		node_id: String,
		event_label: String,
		inputs: serde_json::Value,
	},
	RunPreflightTts {
		api_port: u16,
		node_id: String,
		text: String,
	},
	RunPreflightSubtitle {
		api_port: u16,
		text: String,
	},
	CreateProfileFromTemplate {
		api_port: u16,
		id: String,
		label: String,
		template_id: String,
	},
	LaunchSiblingApp(PathBuf),
	LaunchSuite { api_port: u16 },
	CheckUpdates,
	OpenPath(PathBuf),
	/// 文章を、使い慣れた編集アプリで開く。
	EditText(PathBuf),
	/// 窓を閉じる。この窓が始めた本体を止める。`all` なら、ほかで始まった本体にも終わるよう頼む。
	Shutdown { all: bool },
}

pub struct Backend {
	pub engine: Sender<BackendCmd>,
	pub setup: Sender<crate::setup::SetupCmd>,
	worker: thread::JoinHandle<()>,
}

impl Backend {
	/// 本体が片付け終わるまで待って終わる。
	pub fn close(self, all: bool) {
		let _ = self.engine.send(BackendCmd::Shutdown { all });
		let _ = self.worker.join();
	}
}

pub fn spawn_backend(proxy: EventLoopProxy<AppEvent>, initial_port: u16) -> Backend {
	let (tx, rx): (Sender<BackendCmd>, Receiver<BackendCmd>) = mpsc::channel();
	let port = Arc::new(AtomicU16::new(initial_port));
	let (events_proxy, events_port) = (proxy.clone(), port.clone());
	thread::spawn(move || events_loop(events_proxy, events_port));
	let setup = crate::setup::spawn(proxy.clone(), port.clone());
	let worker = thread::spawn(move || backend_loop(proxy, rx, port));
	Backend { engine: tx, setup, worker }
}

/// Control API のパスの一部として安全な形にする。流れの名前には `/` が入る。
pub fn path_segment(raw: &str) -> String {
	raw.bytes()
		.map(|b| match b {
			b'a'..=b'z' | b'A'..=b'Z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b':' | b'@' => (b as char).to_string(),
			_ => format!("%{b:02X}"),
		})
		.collect()
}

/// 前回の最後の行より新しい行。見つからなければ `None`(取り直しが必要)。
fn rows_after(rows: &[serde_json::Value], last: &serde_json::Value) -> Option<Vec<serde_json::Value>> {
	rows.iter().rposition(|row| row == last).map(|i| rows[i + 1..].to_vec())
}

/// 出来事だけを短い間隔で取り寄せる。状態の確認は遅い処理を含むため、別に回す。
fn events_loop(proxy: EventLoopProxy<AppEvent>, port: Arc<AtomicU16>) {
	const RECENT: usize = 64;
	const ALL: usize = 4096;
	let Ok(client) = reqwest::blocking::Client::builder().timeout(Duration::from_millis(1500)).build() else { return };
	let fetch = |limit: usize| -> Option<Vec<serde_json::Value>> {
		let port = port.load(Ordering::Relaxed);
		let mut body = client
			.get(format!("http://127.0.0.1:{port}/api/v1/control/events/history?limit={limit}"))
			.send()
			.ok()?
			.error_for_status()
			.ok()?
			.json::<serde_json::Value>()
			.ok()?;
		match body.get_mut("events")?.take() {
			serde_json::Value::Array(rows) => Some(rows),
			_ => None,
		}
	};
	let mut last: Option<serde_json::Value> = None;
	loop {
		let new = match &last {
			Some(row) => fetch(RECENT).map(|rows| match rows_after(&rows, row) {
				Some(rows) => (rows, false),
				None => (fetch(ALL).unwrap_or_default(), true),
			}),
			None => fetch(ALL).map(|rows| (rows, true)),
		};
		let online = new.is_some();
		if let Some((rows, restarted)) = new {
			let rows = match (&last, restarted) {
				(Some(row), true) => match rows_after(&rows, row) {
					Some(rows) => (rows, false),
					None => (rows, true),
				},
				(_, restarted) => (rows, restarted),
			};
			if let Some(row) = rows.0.last() {
				last = Some(row.clone());
				if proxy.send_event(AppEvent::Events(rows.0, rows.1)).is_err() {
					return;
				}
			}
		}
		thread::sleep(Duration::from_millis(if online { 400 } else { 1500 }));
	}
}

fn find_cli_exe() -> Option<PathBuf> {
	let name = if cfg!(windows) { "un-connect-cli.exe" } else { "un-connect-cli" };
	if let Ok(exe) = std::env::current_exe() {
		if let Some(dir) = exe.parent() {
			let sibling = dir.join(name);
			if sibling.is_file() {
				return Some(sibling);
			}
		}
	}
	None
}

fn log_event(proxy: &EventLoopProxy<AppEvent>, level: LogLevel, text: impl Into<String>) {
	let _ = proxy.send_event(AppEvent::Log(LogLine { level, text: text.into() }));
}

fn pipe_reader<R: std::io::Read + Send + 'static>(reader: R, proxy: EventLoopProxy<AppEvent>, default_level: LogLevel) {
	thread::spawn(move || {
		let br = BufReader::new(reader);
		for line in br.lines().map_while(Result::ok) {
			let level = if line.contains("ERROR") || line.contains("[E]") {
				LogLevel::Error
			} else if line.contains("WARN") || line.contains("[W]") {
				LogLevel::Warn
			} else {
				default_level
			};
			log_event(&proxy, level, line);
		}
	});
}

fn backend_loop(proxy: EventLoopProxy<AppEvent>, rx: Receiver<BackendCmd>, port: Arc<AtomicU16>) {
	let mut api_port = port.load(Ordering::Relaxed);
	let http = reqwest::blocking::Client::builder()
		.timeout(Duration::from_millis(900))
		.build()
		.ok();
	let mut child: Option<Child> = None;
	let mut last_poll = Instant::now() - Duration::from_secs(10);
	let mut catalog_loaded = false;
	let mut online = false;

	loop {
		while let Ok(cmd) = rx.try_recv() {
			match cmd {
				BackendCmd::StartEngine { api_port: p } => {
					api_port = p;
					if let Some(c) = child.as_mut() {
						if matches!(c.try_wait(), Ok(None)) {
							log_event(&proxy, LogLevel::Warn, "Engine is already running.");
							continue;
						}
					}
					let Some(exe) = find_cli_exe() else {
						log_event(&proxy, LogLevel::Error, "un-connect-cli.exe not found next to un-connect.exe.");
						continue;
					};
					match start_child(&exe, &proxy) {
						Ok(c) => {
							child = Some(c);
							catalog_loaded = false;
							log_event(&proxy, LogLevel::Info, format!("Started {}", exe.display()));
						}
						Err(e) => log_event(&proxy, LogLevel::Error, format!("Failed to start engine: {e}")),
					}
				}
				BackendCmd::StopEngine => {
					stop_engine(http.as_ref(), api_port, &mut child, &proxy);
					catalog_loaded = false;
					last_poll = Instant::now() - Duration::from_secs(10);
				}
				BackendCmd::RestartEngine => {
					stop_engine(http.as_ref(), api_port, &mut child, &proxy);
					catalog_loaded = false;
					// プロファイルが変わると窓口の番号も変わる。
					let (_, dir) = crate::flowgraph::active_profile_info();
					if let Some(port) = crate::flowgraph::detect_profile_api_port(dir.as_deref()) {
						api_port = port;
					}
					match find_cli_exe().map(|exe| start_child(&exe, &proxy)) {
						Some(Ok(c)) => child = Some(c),
						Some(Err(e)) => log_event(&proxy, LogLevel::Error, format!("Failed to restart engine: {e}")),
						None => log_event(&proxy, LogLevel::Error, "un-connect-cli.exe not found next to un-connect.exe."),
					}
				}
				BackendCmd::TogglePause { api_port: p, currently_paused } => {
					api_port = p;
					if let Some(client) = &http {
						let endpoint = if currently_paused { "resume" } else { "pause" };
						let url = format!("http://127.0.0.1:{api_port}/api/v1/control/{endpoint}");
						let ok = client.post(url).json(&serde_json::json!({ "target": "ais" })).send().is_ok_and(|r| r.status().is_success());
						let level = if ok { LogLevel::Info } else { LogLevel::Error };
						log_event(&proxy, level, format!("AI replies {endpoint}: {}", if ok { "applied" } else { "failed" }));
						last_poll = Instant::now() - Duration::from_secs(10);
					}
				}
				BackendCmd::SetVoiceMuted { api_port: p, muted } => {
					api_port = p;
					if let Some(client) = &http {
						let url = format!("http://127.0.0.1:{api_port}/api/v1/control/voice-input");
						let ok = client
							.put(&url)
							.json(&serde_json::json!({ "muted": muted }))
							.send()
							.map(|r| r.status().is_success())
							.unwrap_or(false);
						log_event(
							&proxy,
							if ok { LogLevel::Info } else { LogLevel::Warn },
							format!("Voice input muted={} ({})", muted, if ok { "applied" } else { "offline/failed" }),
						);
						last_poll = Instant::now() - Duration::from_secs(10);
					}
				}
				BackendCmd::Reload { api_port: p } => {
					api_port = p;
					if let Some(client) = &http {
						// 配線の読み直し。大きな構成では数秒かかる。
						let url = format!("http://127.0.0.1:{api_port}/api/v1/control/flowgraph/reload");
						// 受け付けたかどうかは、HTTP の成否ではなく中身の `ok` にある。
						let result = client
							.post(url)
							.timeout(Duration::from_secs(20))
							.send()
							.and_then(|r| r.error_for_status())
							.and_then(|r| r.json::<serde_json::Value>())
							.map(|json| FlowReport::read(&json))
							.map_err(|e| e.to_string());
						let _ = proxy.send_event(AppEvent::FlowReloaded(result));
						last_poll = Instant::now() - Duration::from_secs(10);
					}
				}
				BackendCmd::SaveFlow { api_port: p, fq, root, content, expected } => {
					api_port = p;
					let result = match &http {
						Some(client) => save_flow(client, api_port, &fq, root.as_deref(), Some(&content), expected.as_deref()),
						None => Err(SaveError::Other("HTTP client".into())),
					};
					let _ = proxy.send_event(AppEvent::FlowSaved { fq, content, result });
					last_poll = Instant::now() - Duration::from_secs(10);
				}
				BackendCmd::RemoveFlow { api_port: p, fq, root, expected } => {
					api_port = p;
					let result = match &http {
						Some(client) => save_flow(client, api_port, &fq, root.as_deref(), None, Some(&expected)),
						None => Err(SaveError::Other("HTTP client".into())),
					};
					let _ = proxy.send_event(AppEvent::FlowRemoved { fq, result });
					last_poll = Instant::now() - Duration::from_secs(10);
				}
				BackendCmd::TriggerNode { api_port: p, instance_id, graph_fq, node_id } => {
					api_port = p;
					let inst = if instance_id.is_empty() { "default" } else { &instance_id };
					if let Some(client) = &http {
						let mut ok = client
							.post(format!("http://127.0.0.1:{api_port}/api/v1/control/flowgraph/{inst}/trigger/{}", path_segment(&node_id)))
							.json(&serde_json::json!({}))
							.send()
							.map(|r| r.status().is_success())
							.unwrap_or(false);
						if !ok && !graph_fq.is_empty() && !node_id.contains("::") {
							let fq_node = format!("{graph_fq}::{node_id}");
							ok = client
								.post(format!("http://127.0.0.1:{api_port}/api/v1/control/flowgraph/{inst}/trigger/{}", path_segment(&fq_node)))
								.json(&serde_json::json!({}))
								.send()
								.map(|r| r.status().is_success())
								.unwrap_or(false);
						}
						log_event(
							&proxy,
							if ok { LogLevel::Info } else { LogLevel::Warn },
							if ok { format!("Triggered node {node_id}") } else { format!("Trigger {node_id} (offline preview pulse)") },
						);
					}
					let _ = proxy.send_event(AppEvent::NodeTriggered(node_id));
				}
				BackendCmd::RunTwitchTrial { api_port: p, instance_id, graph_fq, node_id, event_label, inputs } => {
					api_port = p;
					let inst = if instance_id.is_empty() { "default" } else { &instance_id };
					let start = Instant::now();
					let body = serde_json::json!({ "inputs": inputs });
					let (mode, summary) = if let Some(client) = &http {
						let primary = format!("http://127.0.0.1:{api_port}/api/v1/control/flowgraph/{inst}/trigger/{}", path_segment(&node_id));
						let mut res = client.post(&primary).json(&body).send();
						if let Ok(ref r) = res
							&& r.status().as_u16() == 404
							&& !graph_fq.is_empty()
							&& !node_id.contains("::")
						{
							let fq_node = format!("{graph_fq}::{node_id}");
							let fallback = format!("http://127.0.0.1:{api_port}/api/v1/control/flowgraph/{inst}/trigger/{}", path_segment(&fq_node));
							res = client.post(&fallback).json(&body).send();
						}
						match res {
							Ok(resp) if resp.status().is_success() => {
								(TrialMode::LiveApi, format!("HTTP {} · Flowgraph 実エンジンへ模擬イベントを到達", resp.status().as_u16()))
							}
							Ok(resp) => {
								let code = resp.status().as_u16();
								(TrialMode::Error, format!("HTTP {code} · 対象ノードまたは入力形式を確認してください"))
							}
							Err(_) => (
								TrialMode::OfflinePreview,
								"エンジン未接続のため、ローカル波形プレビューのみ実行しました".into(),
							),
						}
					} else {
						(TrialMode::OfflinePreview, "HTTP クライアント未初期化 · ローカルプレビュー".into())
					};
					let elapsed_ms = (start.elapsed().as_secs_f64() * 1000.0).ceil() as u64;
					let outcome = TrialOutcome {
						title: event_label,
						mode,
						elapsed_ms: elapsed_ms.max(1),
						summary,
					};
					let lvl = match outcome.mode {
						TrialMode::LiveApi => LogLevel::Info,
						TrialMode::OfflinePreview => LogLevel::Warn,
						TrialMode::Error => LogLevel::Error,
					};
					log_event(&proxy, lvl, format!("Trial [{}] -> {node_id} ({} ms)", outcome.title, outcome.elapsed_ms));
					let _ = proxy.send_event(AppEvent::TrialResult(outcome));
					let _ = proxy.send_event(AppEvent::NodeTriggered(node_id));
				}
				BackendCmd::RunPreflightTts { api_port: p, node_id, text } => {
					api_port = p;
					let start = Instant::now();
					let url = format!("http://127.0.0.1:{api_port}/api/v1/control/preflight/self-test/tts");
					let (mode, summary) = if let Some(client) = &http {
						match client.post(&url).json(&serde_json::json!({ "node_id": node_id, "text": text })).send() {
							Ok(resp) if resp.status().is_success() => {
								(TrialMode::LiveApi, format!("HTTP {} · TTS セルフテスト完了", resp.status().as_u16()))
							}
							Ok(resp) => (TrialMode::Error, format!("HTTP {} · TTS テスト失敗", resp.status().as_u16())),
							Err(_) => (TrialMode::OfflinePreview, "エンジン未接続 · 音声テストは未送信".into()),
						}
					} else {
						(TrialMode::OfflinePreview, "HTTP クライアント未初期化".into())
					};
					let elapsed_ms = (start.elapsed().as_secs_f64() * 1000.0).ceil() as u64;
					let outcome = TrialOutcome {
						title: "TTS 音声テスト".into(),
						mode,
						elapsed_ms: elapsed_ms.max(1),
						summary,
					};
					let _ = proxy.send_event(AppEvent::TrialResult(outcome));
				}
				BackendCmd::RunPreflightSubtitle { api_port: p, text } => {
					api_port = p;
					let start = Instant::now();
					let url = format!("http://127.0.0.1:{api_port}/api/v1/control/preflight/self-test/subtitles");
					let (mode, summary) = if let Some(client) = &http {
						match client.post(&url).json(&serde_json::json!({ "text": text, "hold_ms": 4000 })).send() {
							Ok(resp) if resp.status().is_success() => {
								(TrialMode::LiveApi, format!("HTTP {} · OBS 字幕出力テスト送信済み", resp.status().as_u16()))
							}
							Ok(resp) => (TrialMode::Error, format!("HTTP {} · 字幕テスト失敗", resp.status().as_u16())),
							Err(_) => (TrialMode::OfflinePreview, "エンジン未接続 · 字幕テストは未送信".into()),
						}
					} else {
						(TrialMode::OfflinePreview, "HTTP クライアント未初期化".into())
					};
					let elapsed_ms = (start.elapsed().as_secs_f64() * 1000.0).ceil() as u64;
					let outcome = TrialOutcome {
						title: "OBS 字幕テスト".into(),
						mode,
						elapsed_ms: elapsed_ms.max(1),
						summary,
					};
					let _ = proxy.send_event(AppEvent::TrialResult(outcome));
				}
				BackendCmd::CreateProfileFromTemplate { api_port: p, id, label, template_id } => {
					api_port = p;
					let url = format!("http://127.0.0.1:{api_port}/api/v1/control/desktop/profiles");
					let (ok, detail) = if let Some(client) = &http {
						match client
							.post(&url)
							.json(&serde_json::json!({ "id": id, "label": label, "template_id": template_id }))
							.send()
						{
							Ok(resp) if resp.status().is_success() => (true, format!("新規プロファイル '{label}' ({template_id}) を作成しました")),
							Ok(resp) => (false, format!("プロファイル作成エラー: HTTP {}", resp.status().as_u16())),
							Err(_) => (false, "エンジン未接続のためプロファイルを作成できません。起動後に再試行してください".into()),
						}
					} else {
						(false, "HTTP クライアント未初期化".into())
					};
					log_event(&proxy, if ok { LogLevel::Info } else { LogLevel::Warn }, detail.clone());
					let _ = proxy.send_event(AppEvent::ProfileCreated { label, ok, detail });
				}
				BackendCmd::LaunchSiblingApp(path) => {
					match quiet_command(&path).spawn() {
						Ok(_) => log_event(&proxy, LogLevel::Info, format!("Launched {}", path.display())),
						Err(e) => log_event(&proxy, LogLevel::Error, format!("Failed to launch {}: {e}", path.display())),
					}
				}
				BackendCmd::LaunchSuite { api_port: p } => {
					api_port = p;
					let suite = probe_suite_status(api_port, &ApiSnapshot::default());
					for app in [suite.motion, suite.avatar] {
						if !app.running {
							if let Some(path) = app.exe_path {
								let _ = quiet_command(&path).spawn();
								log_event(&proxy, LogLevel::Info, format!("Suite launch: {}", app.name));
							}
						}
					}
					if let Some(exe) = find_cli_exe() {
						if child.as_mut().is_none_or(|c| !matches!(c.try_wait(), Ok(None))) {
							match start_child(&exe, &proxy) {
								Ok(c) => child = Some(c),
								Err(e) => log_event(&proxy, LogLevel::Error, format!("Failed to start engine: {e}")),
							}
						}
					}
				}
				BackendCmd::CheckUpdates => {
					let _ = proxy.send_event(AppEvent::UnpmStatus {
						text: "Checking UNPM catalog...".into(),
						is_error: false,
					});
					match un_packagemanager::bundled("un-connect", true) {
						Ok(true) => {
							let _ = proxy.send_event(AppEvent::UnpmStatus {
								text: "UNPM: update check started".into(),
								is_error: false,
							});
						}
						Ok(false) => {
							let _ = proxy.send_event(AppEvent::UnpmStatus {
								text: "UNPM: up to date (standalone)".into(),
								is_error: false,
							});
						}
						Err(e) => {
							let _ = proxy.send_event(AppEvent::UnpmStatus {
								text: format!("UNPM check error: {e}"),
								is_error: true,
							});
						}
					}
				}
				BackendCmd::EditText(path) => {
					let opened = if cfg!(windows) { Command::new("notepad").arg(&path).spawn() } else { Command::new("xdg-open").arg(&path).spawn() };
					if let Err(e) = opened {
						log_event(&proxy, LogLevel::Error, format!("Cannot open {}: {e}", path.display()));
					}
				}
				BackendCmd::OpenPath(path) => {
					open_folder(&path);
				}
				BackendCmd::Shutdown { all } => {
					if all || child.is_some() {
						stop_engine(http.as_ref(), api_port, &mut child, &proxy);
					}
					return;
				}
			}
		}

		if let Some(c) = child.as_mut() {
			if let Ok(Some(status)) = c.try_wait() {
				log_event(&proxy, LogLevel::Info, format!("Engine exited: {status}"));
				child = None;
				catalog_loaded = false;
				let _ = proxy.send_event(AppEvent::EngineState { running: false, pid: None });
			}
		}

		// 初めての起動では、本体がプロファイルを作ってから番号が決まる。つながるまで見直す。
		if !online && last_poll.elapsed() >= Duration::from_secs(1) {
			let (_, dir) = crate::flowgraph::active_profile_info();
			api_port = crate::flowgraph::detect_profile_api_port(dir.as_deref()).unwrap_or(api_port);
		}
		port.store(api_port, Ordering::Relaxed);
		if last_poll.elapsed() >= Duration::from_millis(if online || child.is_none() { 2000 } else { 500 }) {
			last_poll = Instant::now();
			if let Some(client) = &http {
				let snap = poll_api(client, api_port);
				online = snap.online;
				if snap.online && !catalog_loaded {
					if let Some(cat) = fetch_catalog(client, api_port) {
						let _ = proxy.send_event(AppEvent::CatalogUpdate(cat));
						catalog_loaded = true;
					}
				}
				let _ = proxy.send_event(AppEvent::ApiUpdate(snap.clone()));
				let suite = probe_suite_status(api_port, &snap);
				let _ = proxy.send_event(AppEvent::SuiteUpdate(suite));
			}
		}

		thread::sleep(Duration::from_millis(120));
	}
}

/// 普段のプロファイルで本体を始める。どこから窓を開いても同じ設定になる。
fn start_child(exe: &Path, proxy: &EventLoopProxy<AppEvent>) -> std::io::Result<Child> {
	let mut command = quiet_command(exe);
	command.arg("--active-profile").stdout(Stdio::piped()).stderr(Stdio::piped());
	let mut child = command.spawn()?;
	if let Some(out) = child.stdout.take() {
		pipe_reader(out, proxy.clone(), LogLevel::Info);
	}
	if let Some(err) = child.stderr.take() {
		pipe_reader(err, proxy.clone(), LogLevel::Info);
	}
	let _ = proxy.send_event(AppEvent::EngineState { running: true, pid: Some(child.id()) });
	Ok(child)
}

/// 本体に片付けを頼んで待つ。応えない時だけ、自分が始めたものに限って強制的に終える。
fn stop_engine(http: Option<&reqwest::blocking::Client>, port: u16, child: &mut Option<Child>, proxy: &EventLoopProxy<AppEvent>) {
	let base = format!("http://127.0.0.1:{port}/api/v1/control");
	if let Some(client) = http {
		let asked = client.post(format!("{base}/shutdown")).send().is_ok_and(|r| r.status().is_success());
		let deadline = Instant::now() + Duration::from_secs(8);
		while asked && Instant::now() < deadline {
			let gone = match child.as_mut() {
				Some(c) => !matches!(c.try_wait(), Ok(None)),
				None => client.get(format!("{base}/ping")).send().is_err(),
			};
			if gone {
				break;
			}
			thread::sleep(Duration::from_millis(100));
		}
	}
	if let Some(mut c) = child.take()
		&& matches!(c.try_wait(), Ok(None))
	{
		log_event(proxy, LogLevel::Warn, "Engine did not finish in time; ending the process.");
		let _ = c.kill();
		let _ = c.wait();
	}
	log_event(proxy, LogLevel::Info, "Engine stopped.");
	let _ = proxy.send_event(AppEvent::EngineState { running: false, pid: None });
}

fn poll_api(client: &reqwest::blocking::Client, port: u16) -> ApiSnapshot {
	let mut snap = ApiSnapshot::default();
	let ping_url = format!("http://127.0.0.1:{port}/api/v1/control/ping");
	if client.get(ping_url).send().map(|r| r.status().is_success()).unwrap_or(false) {
		snap.online = true;
		let get = |path: &str| -> Option<serde_json::Value> {
			let resp = client.get(format!("http://127.0.0.1:{port}/api/v1/control/{path}")).send().ok()?;
			resp.error_for_status().ok()?.json().ok()
		};
		if let Some(json) = get("modes") {
			snap.modes = parse_modes(&json);
		}
		if let Some(json) = get("modes/current") {
			snap.active_mode = json.get("mode").and_then(serde_json::Value::as_str).unwrap_or_default().to_string();
		}
		if let Some(json) = get("managed_apps") {
			snap.managed_apps = parse_managed_apps(&json);
		}
		if let Ok(resp) = client.get(format!("http://127.0.0.1:{port}/api/v1/control/snapshot")).send() {
			if let Ok(json) = resp.json::<serde_json::Value>() {
				(snap.has_ai, snap.paused) = parse_ai_state(&json);
			}
		}
		if let Ok(resp) = client.get(format!("http://127.0.0.1:{port}/api/v1/control/voice-input")).send() {
			if let Ok(json) = resp.json::<serde_json::Value>() {
				snap.voice_muted = json.get("muted").and_then(serde_json::Value::as_bool).unwrap_or(false);
				snap.voice_worker_count = json.get("worker_count").and_then(serde_json::Value::as_u64).unwrap_or(0) as usize;
				snap.voice_failed = json.get("failed_count").and_then(serde_json::Value::as_u64).unwrap_or(0) > 0;
			}
		}
		if let Some(json) = get("recaps/now") {
			snap.recording = json.get("current").is_some_and(serde_json::Value::is_string);
			let flag = |key: &str| json.get(key).and_then(serde_json::Value::as_bool).unwrap_or(false);
			(snap.live, snap.known) = (flag("live"), flag("known"));
		}
		if let Ok(resp) = client.get(format!("http://127.0.0.1:{port}/api/v1/control/bos")).send() {
			if let Ok(json) = resp.json::<serde_json::Value>() {
				snap.bos_count = json.get("entries").and_then(serde_json::Value::as_array).map_or(0, Vec::len);
			}
		}
		if let Ok(resp) = client.get(format!("http://127.0.0.1:{port}/api/v1/control/vmc/status")).send() {
			if let Ok(json) = resp.json::<serde_json::Value>() {
				snap.vmc_routes = json
					.as_array()
					.or_else(|| json.get("routes").and_then(serde_json::Value::as_array))
					.map_or(0, Vec::len);
			}
		}
		if let Ok(resp) = client.get(format!("http://127.0.0.1:{port}/api/v1/control/flowgraph/diagnostics")).send() {
			if let Ok(json) = resp.json::<serde_json::Value>() {
				snap.issues = parse_issues(&json);
				if let Some(arr) = json.as_array() {
					snap.diagnostics_count = arr.len();
				} else if let Some(arr) = json.get("diagnostics").and_then(serde_json::Value::as_array) {
					snap.diagnostics_count = arr.len();
				}
				snap.local_motion = local_motion_route(&json);
				snap.problems = parse_problems(&json);
				if let Some(arr) = json.get("inactive_exec_nodes").and_then(serde_json::Value::as_array) {
					for v in arr {
						if let Some(nid) = v.as_str() {
							snap.inactive_exec_nodes.insert(nid.to_string());
						}
					}
				}
				if let Some(arr) = json.get("runtime_trace").and_then(serde_json::Value::as_array) {
					for ev in arr.iter().rev().take(12) {
						if let Some(nid) = ev.get("node_id").and_then(serde_json::Value::as_str) {
							if !snap.runtime_trace_nodes.iter().any(|x| x == nid) {
								snap.runtime_trace_nodes.push(nid.to_string());
							}
						}
					}
				}
				if let Some(id) = json.get("instance_id").and_then(serde_json::Value::as_str) {
					snap.instance_id = id.to_string();
				}
			}
		}
	}
	snap
}

fn parse_modes(json: &serde_json::Value) -> Vec<ModeItem> {
	let text = |v: &serde_json::Value, key: &str| v.get(key).and_then(serde_json::Value::as_str).map(str::to_string);
	json.get("modes")
		.and_then(serde_json::Value::as_array)
		.into_iter()
		.flatten()
		.filter_map(|mode| {
			let id = text(mode, "id")?;
			let label = text(mode, "display_name").filter(|name| !name.trim().is_empty()).unwrap_or_else(|| id.clone());
			Some(ModeItem { id, label })
		})
		.collect()
}

/// (AI がいるか、全員の返事を止めているか)
fn parse_ai_state(json: &serde_json::Value) -> (bool, bool) {
	let personas = json.get("ai_personas").and_then(serde_json::Value::as_array).map(Vec::as_slice).unwrap_or_default();
	let paused = |p: &serde_json::Value| p.get("paused").and_then(serde_json::Value::as_bool).unwrap_or(false);
	(!personas.is_empty(), !personas.is_empty() && personas.iter().all(paused))
}

fn parse_issues(json: &serde_json::Value) -> Vec<EngineIssue> {
	json.get("runtime_issues")
		.and_then(serde_json::Value::as_array)
		.into_iter()
		.flatten()
		.filter(|issue| issue.get("severity").and_then(serde_json::Value::as_str) == Some("error"))
		.map(|issue| {
			let text = |key: &str| issue.get(key).and_then(serde_json::Value::as_str).unwrap_or_default().to_string();
			EngineIssue { component: text("component"), code: text("code"), impact: text("impact") }
		})
		.collect()
}

fn parse_managed_apps(json: &serde_json::Value) -> Vec<ManagedApp> {
	json.get("entries")
		.and_then(serde_json::Value::as_array)
		.into_iter()
		.flatten()
		.filter_map(|entry| {
			let spec = entry.get("spec").unwrap_or(entry);
			let id = spec.get("id")?.as_str()?.to_string();
			let label = spec.get("label").and_then(serde_json::Value::as_str).unwrap_or(&id).to_string();
			let running = entry.pointer("/status/running").and_then(serde_json::Value::as_bool).unwrap_or(false);
			Some(ManagedApp { id, label, running })
		})
		.collect()
}

fn find_suite_exe(exe_name: &str, sibling_repo: &str) -> Option<PathBuf> {
	if let Ok(cur) = std::env::current_exe() {
		if let Some(dir) = cur.parent() {
			let p = dir.join(exe_name);
			if p.is_file() {
				return Some(p);
			}
		}
	}
	if let Some(local) = std::env::var_os("LOCALAPPDATA").map(PathBuf::from) {
		let unpm_dir = local.join("UNPM");
		if let Ok(rd) = std::fs::read_dir(&unpm_dir) {
			for entry in rd.flatten() {
				let cand = entry.path().join(exe_name);
				if cand.is_file() {
					return Some(cand);
				}
			}
		}
	}
	if let Some(home) = std::env::var_os("USERPROFILE").or_else(|| std::env::var_os("HOME")).map(PathBuf::from) {
		for base in ["projects", "tmp"] {
			for sub in ["target/review/unpm/release", "target/review/release", "target/release"] {
				let cand = home.join(base).join(sibling_repo).join(sub).join(exe_name);
				if cand.is_file() {
					return Some(cand);
				}
			}
		}
	}
	None
}

/// 動いているプログラムの名前。`tasklist` などの端末プログラムは呼ばない。
/// 窓だけのこのアプリから呼ぶと、そのたびに端末の窓が開いてしまう。
fn running_process_names() -> HashSet<String> {
	use sysinfo::{ProcessRefreshKind, ProcessesToUpdate, System};
	let mut system = System::new();
	system.refresh_processes_specifics(ProcessesToUpdate::All, true, ProcessRefreshKind::nothing());
	system.processes().values().map(|p| p.name().to_string_lossy().to_ascii_lowercase()).collect()
}

/// 端末の窓を開かずに別のプログラムを始めるための `Command`。
fn quiet_command(path: &Path) -> Command {
	#[allow(unused_mut)]
	let mut command = Command::new(path);
	#[cfg(windows)]
	{
		use std::os::windows::process::CommandExt;
		const CREATE_NO_WINDOW: u32 = 0x0800_0000;
		command.creation_flags(CREATE_NO_WINDOW);
	}
	command
}

fn local_motion_route(json: &serde_json::Value) -> Option<bool> {
	match json.pointer("/unmfz_transport/mode")?.as_str()? {
		"automatic" => Some(true),
		"listen" | "connect" | "listen_connect" => Some(false),
		_ => None,
	}
}

#[test]
fn absent_engine_is_not_evidence_of_local_motion() {
	for (mode, expected) in [("automatic", Some(true)), ("connect", Some(false)), ("future", None)] {
		assert_eq!(local_motion_route(&serde_json::json!({"unmfz_transport":{"mode":mode}})), expected);
	}
	assert_eq!(local_motion_route(&serde_json::Value::Null), None);
}

fn probe_suite_status(api_port: u16, api: &ApiSnapshot) -> SuiteSnapshot {
	let connect_online = api.online;
	let procs = running_process_names();
	let motion_exe = find_suite_exe("un-motion.exe", "un-motion");
	let avatar_exe = find_suite_exe("un-avatar.exe", "un-avatar");
	let connect_exe = find_cli_exe();
	let vet_exe = find_suite_exe("unvet.exe", "un-virtual-eye-tracker");
	let motion_on = procs.contains("un-motion.exe") || procs.contains("un-motion-capturer.exe") || procs.contains("un-motion-supervisor.exe");
	let avatar_on = procs.contains("un-avatar.exe") || procs.contains("un-avatar-renderer.exe") || procs.contains("un-avatar-supervisor.exe");
	let vet_on = procs.contains("unvet.exe") || procs.contains("unvet-cli.exe") || procs.contains("unvet-desktop.exe");
	let obs_on = procs.contains("obs64.exe");
	SuiteSnapshot {
		motion: SuiteAppStatus {
			id: "un-motion",
			name: "U.N. Motion",
			exe_path: motion_exe,
			running: motion_on,
			detail: if motion_on { "Motion running".into() } else { "Standby".into() },
		},
		avatar: SuiteAppStatus {
			id: "un-avatar",
			name: "U.N. Avatar",
			exe_path: avatar_exe,
			running: avatar_on,
			detail: if avatar_on { "Avatar running".into() } else { "Standby".into() },
		},
		connect: SuiteAppStatus {
			id: "un-connect",
			name: "U.N. Connect",
			exe_path: connect_exe,
			running: connect_online,
			detail: format!("Control API :{api_port}"),
		},
		vet: SuiteAppStatus {
			id: "unvet",
			name: "U.N. VET",
			exe_path: vet_exe,
			running: vet_on,
			detail: if vet_on { "Driving Cockpit".into() } else { "Head & Eye Cockpit".into() },
		},
		obs: SuiteAppStatus {
			id: "obs",
			name: "OBS Output",
			exe_path: None,
			running: obs_on,
			detail: format!(":{api_port}/output"),
		},
	}
}

fn fetch_catalog(client: &reqwest::blocking::Client, port: u16) -> Option<Catalog> {
	let url = format!("http://127.0.0.1:{port}/api/v1/control/flowgraph/node-catalog");
	parse_catalog(&client.get(url).send().ok()?.json::<serde_json::Value>().ok()?)
}

fn open_folder(path: &Path) {
	#[cfg(windows)]
	{
		let _ = Command::new("explorer").arg(path).spawn();
	}
	#[cfg(not(windows))]
	{
		let _ = Command::new("xdg-open").arg(path).spawn();
	}
}

#[cfg(test)]
mod tests {
	use super::*;
	use serde_json::json;

	#[test]
	fn only_new_events_are_taken_and_a_gap_is_noticed() {
		let rows = [json!({"at": "1"}), json!({"at": "2"}), json!({"at": "3"})];
		assert_eq!(rows_after(&rows, &rows[1]), Some(vec![rows[2].clone()]));
		assert_eq!(rows_after(&rows, &rows[2]), Some(vec![]));
		assert_eq!(rows_after(&rows, &json!({"at": "0"})), None);
	}

	#[test]
	fn flow_names_with_slashes_stay_one_path_segment() {
		assert_eq!(path_segment("stream/channel-points::eventsub"), "stream%2Fchannel-points::eventsub");
		assert_eq!(path_segment("字"), "%E5%AD%97");
	}

	#[test]
	fn ai_replies_are_off_only_when_every_persona_is_paused() {
		assert_eq!(parse_ai_state(&json!({"ai_personas": []})), (false, false));
		assert_eq!(parse_ai_state(&json!({"ai_personas": [{"paused": true}, {"paused": false}]})), (true, false));
		assert_eq!(parse_ai_state(&json!({"ai_personas": [{"paused": true}]})), (true, true));
	}

	#[test]
	fn modes_and_apps_come_from_the_engine() {
		let modes = parse_modes(&json!({"mode_ids": ["a", "b"], "modes": [{"id": "a", "display_name": "配信"}, {"id": "b", "display_name": null}]}));
		assert_eq!(modes.iter().map(|m| m.label.as_str()).collect::<Vec<_>>(), ["配信", "b"]);
		let apps = parse_managed_apps(&json!({"entries": [{"spec": {"id": "c", "label": "COEIROINK"}, "status": {"running": true}}]}));
		assert_eq!(apps, [ManagedApp { id: "c".into(), label: "COEIROINK".into(), running: true }]);
	}
}

#[cfg(test)]
mod process_tests {
	#[test]
	fn running_programs_are_found_without_a_helper_program() {
		let me = std::env::current_exe().unwrap().file_name().unwrap().to_string_lossy().to_ascii_lowercase();
		assert!(super::running_process_names().contains(&me), "{me}");
	}
}
