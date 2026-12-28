//! Flowgraph `FlowgraphProgram` を独立 tokio タスクで実行するためのスポナー（δ-9 Part A）。
//!
//! `FlowgraphProgram` は内部の `StatefulNode` が `Box<dyn Any + Send>` を持つため `Sync` ではない。
//! `Arc<RwLock<State>>` の中には置けないので、本モジュールが
//! 「専用ワーカー task に program を move して所有させる」設計を提供する。
//!
//! 呼び出し側（`State::new` / lib.rs 起動フロー）は
//! [`SpawnedRuntime`] のみを保持し、`trigger` クローンで外部ブリッジ
//! （HTTP / Voice / Twitch ingress）から `TriggerEvent` を投げ込み、
//! アプリ終了時に `shutdown_tx.send(())` でワーカーを停止させる。

use crate::flowgraph::activation::TriggerGate;
use crate::flowgraph::engine::{create_program_command_bus, create_trigger_bus, FlowgraphProgram, ProgramCommandHandle};
use crate::flowgraph::loader::{Diagnostic, LoadedNodeMeta, Severity};
use crate::flowgraph::node::{ExecCtx, PureEvalHost, RuntimeTraceBuffer, TriggerHandle};
use crate::state::State;
use crate::SharedAudioSink;
use std::collections::{HashMap, VecDeque};
use std::path::PathBuf;
use std::sync::{Arc, Weak};
use tokio::sync::{broadcast, RwLock};
use tokio::task::JoinHandle;

/// 起動済みワーカーのハンドル。`State` が保持し、shutdown / ブリッジ配線に使う。
pub struct SpawnedRuntime {
	/// 外部ブリッジから `TriggerEvent` を送り込むための送信ハンドル（Clone+Send+Sync）。
	pub trigger: TriggerHandle,
	/// ワーカー停止用 broadcast。`send(())` で全 program 停止（1 program の今は 1 receiver）。
	pub shutdown_tx: broadcast::Sender<()>,
	/// 起動したワーカーの `JoinHandle`。終了時に `await` すれば grace に待てる。
	pub join: JoinHandle<()>,
	/// `root_dir`（情報表示・GUI 用）。
	pub root_dir: PathBuf,
	/// ロード時診断（diagnostics）のスナップショット。
	pub diagnostics: Vec<Diagnostic>,
	/// ノードメタ（`fq_name` → ファイル / feature 等）。GUI と Control API が参照。
	pub node_meta: HashMap<String, LoadedNodeMeta>,
}

impl std::fmt::Debug for SpawnedRuntime {
	fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
		f.debug_struct("SpawnedRuntime")
			.field("root_dir", &self.root_dir)
			.field("nodes", &self.node_meta.len())
			.field("diagnostics", &self.diagnostics.len())
			.finish()
	}
}

impl SpawnedRuntime {
	pub fn has_errors(&self) -> bool {
		self.diagnostics.iter().any(|d| d.severity == Severity::Error)
	}

	/// シャットダウンを通知してワーカー終了を待つ。二重送信は無害。
	pub async fn shutdown(self) {
		let _ = self.shutdown_tx.send(());
		if let Err(e) = self.join.await {
			log::warn!("《Flowgraph》 ワーカー join でエラー: {e}");
		}
	}
}

/// program を新しい tokio タスクに move して起動する。
///
/// 呼び出し直後に返る `(trigger, shutdown_tx, join)` のうち `trigger` は clone 可能で、
/// HTTP / voice / twitch 等の外部ブリッジに配ってイベントを投げ込んでもらう。
pub fn spawn_program(
	program: FlowgraphProgram,
	state: Weak<RwLock<State>>,
	audio_sink: Option<SharedAudioSink>,
	trigger_gate: Option<Arc<TriggerGate>>,
	pure_host: PureEvalHost,
	runtime_provenance: HashMap<String, (String, String)>,
) -> (TriggerHandle, ProgramCommandHandle, broadcast::Sender<()>, JoinHandle<()>, RuntimeTraceBuffer) {
	spawn_program_with_root(program, state, audio_sink, trigger_gate, pure_host, runtime_provenance, None)
}

pub fn spawn_program_with_root(
	mut program: FlowgraphProgram,
	state: Weak<RwLock<State>>,
	audio_sink: Option<SharedAudioSink>,
	trigger_gate: Option<Arc<TriggerGate>>,
	pure_host: PureEvalHost,
	runtime_provenance: HashMap<String, (String, String)>,
	graph_root: Option<PathBuf>,
) -> (
	TriggerHandle,
	ProgramCommandHandle,
	broadcast::Sender<()>,
	JoinHandle<()>,
	RuntimeTraceBuffer,
) {
	program.pure_host = pure_host;
	let runtime_trace: RuntimeTraceBuffer = Arc::new(std::sync::RwLock::new(VecDeque::new()));
	let trace_for_ctx = runtime_trace.clone();
	let (trigger, rx) = create_trigger_bus();
	let (command, command_rx) = create_program_command_bus();
	let (shutdown_tx, mut shutdown_rx) = broadcast::channel::<()>(1);
	let trigger_for_ctx = trigger.clone();
	let join = tokio::spawn(async move {
		let mut ctx = ExecCtx {
			trace: Vec::new(),
			recorded_effects: Vec::new(),
			trigger: Some(trigger_for_ctx.clone()),
			trigger_gate: None,
			node_id: String::new(),
			audio_sink,
			state_handle: Some(state),
			effect_mocks: None,
			runtime_trace: Some(trace_for_ctx),
			runtime_provenance,
			graph_root,
		};
		let shutdown = async move {
			let _ = shutdown_rx.recv().await;
		};
		const HEALTH_KEY: &str = "flowgraph_worker";
		let health = match ctx.state_handle.as_ref().and_then(Weak::upgrade) {
			Some(state) => Some(state.read().await.runtime_health.clone()),
			None => None,
		};
		if let Some(health) = &health {
			health.clear(HEALTH_KEY).await;
		}
		match program
			.run_forever_with_bus_and_commands(&mut ctx, trigger_for_ctx, rx, Some(command_rx), shutdown, trigger_gate)
			.await
		{
			Ok(run) => log::info!(
				"《Flowgraph》 ランタイムワーカー終了 (generation={}, exec_nodes={})",
				run.generation,
				run.exec_count.len()
			),
			Err(e) => {
				log::error!("《Flowgraph》 ランタイムワーカー異常終了: {e:?}");
				if let Some(health) = health {
					health
						.report(crate::runtime_health::RuntimeIssue::error(
							HEALTH_KEY,
							HEALTH_KEY,
							"flowgraph_worker_stopped",
							format!("配線の実行が止まった: {e}"),
							"再読込するまで、配線で組んだ動作がすべて止まる。",
							"flowgraph",
							None,
						))
						.await;
				}
			}
		}
	});
	(trigger, command, shutdown_tx, join, runtime_trace)
}
